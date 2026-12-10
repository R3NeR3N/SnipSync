//! 画面の字幕の操作（`review_op` コマンドが受け取る [`EditOp`]）が、Python 版の CueEditor と同じ結果になるかを、
//! snipsync-core と同じ正解データ（`rust/golden/editor.json`）で確かめる。操作は JSON から [`EditOp`] に読み、
//! [`ReviewDoc::apply`] を通す（画面から届くのと同じ道）。画面に無い操作（保存の印・時刻の付け直しなど）だけ、
//! 中の CueEditor へ直接当てる。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use serde_json::{Value, json};
use snipsync_core::Chunk;
use snipsync_core::session::pyjson;
use snipsync_core::timemap::TimeMap;
use snipsync_desktop_lib::review::{EditOp, ReviewDoc, ReviewInput};

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../golden/editor.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
});

/// 画面には無い操作（ReviewDoc を通さず、CueEditor に直接当てる）。
const DIRECT: &[&str] = &[
    "mark_saved",
    "set_dirty",
    "retime_lossless",
    "retime",
    "roundtrip",
    "delete",
    "delete_and_cut",
];

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn timemap(chunks: &Value, tb: f64) -> TimeMap {
    let chunks: Vec<Chunk> = chunks
        .as_array()
        .unwrap()
        .iter()
        .map(|c| Chunk::new(c[0].as_i64().unwrap(), c[1].as_i64().unwrap(), f(&c[2])))
        .collect();
    TimeMap::new(&chunks, tb)
}

fn doc_from(cues: &Value) -> ReviewDoc {
    let rows: Vec<Value> = cues
        .as_array()
        .unwrap()
        .iter()
        .map(|c| json!({"start": c[0], "end": c[1], "text": c[2], "speaker": c[3]}))
        .collect();
    if rows.is_empty() {
        return ReviewDoc::from_cues(&[]); // 処理の結果からは作らない（字幕が無い）が、編集の操作は確かめる
    }
    // 字幕があれば、処理の結果の受け口（ReviewInput）から作る
    let input: ReviewInput = serde_json::from_value(json!({
        "source": "a.mp4", "title": "a", "export": "resolve", "cues": rows
    }))
    .unwrap();
    ReviewDoc::from_input(&input).expect("字幕がある")
}

struct Ctx {
    tb: f64,
    chunks: Value,
    ranks: HashMap<u64, u64>,
    through_dispatch: usize,
}

impl Ctx {
    fn rank(&mut self, tick: u64) -> u64 {
        if tick == 0 {
            return 0;
        }
        let next = self.ranks.len() as u64 + 1;
        *self.ranks.entry(tick).or_insert(next)
    }

    fn check(&mut self, doc: &ReviewDoc, want: &Value, at: &str) {
        let ed = &doc.editor;
        let export = pyjson::dumps(&pyjson::Value::Dict(ed.export_state()));
        assert_eq!(export, want["export"].as_str().unwrap(), "{at}: export");
        let view = doc.view();
        // 元に戻す・やり直すは、手動の区間と 1 本の流れの判定（view）で見る。手動の区間が無ければ、字幕の編集と同じ
        assert_eq!(view.can_undo, want["can_undo"].as_bool().unwrap(), "{at}: can_undo");
        assert_eq!(view.can_redo, want["can_redo"].as_bool().unwrap(), "{at}: can_redo");
        assert_eq!(ed.dirty(), want["dirty"].as_bool().unwrap(), "{at}: dirty");
        assert_eq!(
            self.rank(ed.undo_tick()),
            want["undo_tick"].as_u64().unwrap(),
            "{at}: undo_tick"
        );
        assert_eq!(
            self.rank(ed.redo_tick()),
            want["redo_tick"].as_u64().unwrap(),
            "{at}: redo_tick"
        );
        let changed: Vec<bool> = view.cues.iter().map(|c| c.changed).collect();
        let want_changed: Vec<bool> =
            want["changed"].as_array().unwrap().iter().map(|b| b.as_bool().unwrap()).collect();
        assert_eq!(changed, want_changed, "{at}: changed");
        let speakers: Vec<i64> =
            want["speakers"].as_array().unwrap().iter().map(|x| x.as_i64().unwrap()).collect();
        assert_eq!(view.speakers, speakers, "{at}: speakers");
    }

    /// 画面からの操作として当て、戻り値（何かが変わったか）を返す。Python 版の戻り値が無い操作は Null。
    fn dispatch(&mut self, doc: &mut ReviewDoc, op: Value) -> bool {
        let op: EditOp = serde_json::from_value(op.clone())
            .unwrap_or_else(|e| panic!("画面の操作として読めない: {op} ({e})"));
        self.through_dispatch += 1;
        doc.apply(op).expect("番号は範囲内").ok
    }

    fn apply(&mut self, doc: &mut ReviewDoc, op: &Value) -> Value {
        let name = op["op"].as_str().unwrap();
        if name == "typing" {
            // 1 文字ずつ打つ: 画面は、打つたびに set_text を送る
            let text: Vec<char> = op["text"].as_str().unwrap().chars().collect();
            let rets = (1..=text.len())
                .map(|k| {
                    let partial: String = text[..k].iter().collect();
                    Value::Bool(self.dispatch(
                        doc,
                        json!({"op": "set_text", "index": op["index"], "text": partial}),
                    ))
                })
                .collect();
            return Value::Array(rets);
        }
        if !DIRECT.contains(&name) {
            let ret = self.dispatch(doc, op.clone());
            return if name == "end_typing" { Value::Null } else { Value::Bool(ret) };
        }
        let ed = &mut doc.editor;
        match name {
            "mark_saved" => ed.mark_saved(),
            "set_dirty" => ed.set_dirty(op["value"].as_bool().unwrap()),
            "delete" => ed.delete(op["index"].as_u64().unwrap() as usize),
            "delete_and_cut" => ed.delete_and_cut(
                op["index"].as_u64().unwrap() as usize,
                (f(&op["range"][0]), f(&op["range"][1])),
            ),
            "retime_lossless" | "retime" => {
                let old = timemap(&self.chunks, self.tb);
                let new = timemap(&op["new"], self.tb);
                self.chunks = op["new"].clone();
                let keep_cuts = op["keep_cuts"].as_bool().unwrap();
                if name == "retime_lossless" {
                    ed.retime_lossless(&old, &new, keep_cuts);
                } else {
                    let start = |t: f64| new.source_to_edited(old.edited_to_source(t, false));
                    let end = |t: f64| new.source_to_edited(old.edited_to_source(t, true));
                    let end_fn: Option<&dyn Fn(f64) -> f64> =
                        if op["end"].as_bool().unwrap() { Some(&end) } else { None };
                    ed.retime(start, keep_cuts, end_fn);
                }
            }
            "roundtrip" => {
                let text = pyjson::dumps(&pyjson::Value::Dict(ed.export_state()));
                let pyjson::Value::Dict(state) = pyjson::loads(&text).unwrap() else { panic!() };
                *ed = snipsync_core::editor::CueEditor::from_state(&state).unwrap();
            }
            _ => unreachable!(),
        }
        Value::Null
    }
}

#[test]
fn screen_operations_match_python_editor_at_every_step() {
    let mut total = 0;
    let mut through = 0;
    for (n, case) in DATA["editor"].as_array().unwrap().iter().enumerate() {
        let mut ctx = Ctx {
            tb: f(&case["tb"]),
            chunks: case["chunks"].clone(),
            ranks: HashMap::new(),
            through_dispatch: 0,
        };
        let mut doc = doc_from(&case["cues"]);
        ctx.check(&doc, &case["initial"], &format!("ケース {n} 最初"));
        for (k, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let at = format!("ケース {n} 操作 {k} {}", step["op"]);
            let ret = ctx.apply(&mut doc, &step["op"]);
            assert_eq!(ret, step["ret"], "{at}: 戻り値");
            ctx.check(&doc, &step["state"], &at);
        }
        total += case["steps"].as_array().unwrap().len();
        through += ctx.through_dispatch;
    }
    assert!(total > 2000, "操作が少ない: {total}");
    // 大半の操作が、画面と同じ道（EditOp → ReviewDoc::apply）を通ったこと
    assert!(through * 2 > total, "画面の道を通った操作が少ない: {through} / {total}");
}
