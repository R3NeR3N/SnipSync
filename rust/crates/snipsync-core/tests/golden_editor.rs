//! Python 版が書き出した字幕の編集（CueEditor）と話者の整理の正解データ（`rust/golden/editor.json`、
//! `scripts/golden_editor.py`）と、同じ値になるかを確かめる。編集は、操作の列を当て、操作ごとの戻り値と状態を比べる。

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::LazyLock;

use serde_json::Value;
use snipsync_core::editor::{CueEditor, RenderOptions, format_for_path, render};
use snipsync_core::session::pyjson;
use snipsync_core::speaker_cleanup::{
    count_after, plan_sandwiched, plan_small_speakers, speaker_seconds,
};
use snipsync_core::timemap::TimeMap;
use snipsync_core::{Chunk, Cue};

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/editor.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
});

fn cases(key: &str) -> &'static Vec<Value> {
    let list = DATA[key].as_array().unwrap_or_else(|| panic!("{key} が無い"));
    assert!(!list.is_empty(), "{key} が空");
    list
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn arr(v: &Value) -> &Vec<Value> {
    v.as_array().unwrap()
}

fn cues(v: &Value) -> Vec<Cue> {
    arr(v)
        .iter()
        .map(|c| Cue {
            start: f(&c[0]),
            end: f(&c[1]),
            text: s(&c[2]).into(),
            speaker: c[3].as_i64(),
        })
        .collect()
}

fn timemap(chunks: &Value, tb: f64) -> TimeMap {
    let chunks: Vec<Chunk> = arr(chunks)
        .iter()
        .map(|c| Chunk::new(c[0].as_i64().unwrap(), c[1].as_i64().unwrap(), f(&c[2])))
        .collect();
    TimeMap::new(&chunks, tb)
}

fn ints(v: &Value) -> Vec<i64> {
    arr(v).iter().map(|x| x.as_i64().unwrap()).collect()
}

fn usizes(v: &Value) -> Vec<usize> {
    arr(v).iter().map(|x| x.as_u64().unwrap() as usize).collect()
}

/// 数の型（整数と小数）を区別せずに比べる。
fn same_numbers(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) => x.as_f64() == y.as_f64(),
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(p, q)| same_numbers(p, q))
        }
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| same_numbers(v, w)))
        }
        _ => a == b,
    }
}

/// 操作を当てる文脈: いまのタイムライン（区間）と、undo_tick の値 → そのケースで見た順の番号。
struct Ctx {
    tb: f64,
    chunks: Value,
    ranks: HashMap<u64, u64>,
    numeric: bool,
}

impl Ctx {
    fn rank(&mut self, tick: u64) -> u64 {
        if tick == 0 {
            return 0;
        }
        let next = self.ranks.len() as u64 + 1;
        *self.ranks.entry(tick).or_insert(next)
    }

    fn check(&mut self, ed: &CueEditor, want: &Value, at: &str) {
        let export = pyjson::dumps(&pyjson::Value::Dict(ed.export_state()));
        if self.numeric {
            let got: Value = serde_json::from_str(&export).unwrap();
            let expected: Value = serde_json::from_str(s(&want["export"])).unwrap();
            assert!(same_numbers(&got, &expected), "{at}: export\n{export}\n{}", want["export"]);
        } else {
            assert_eq!(export, s(&want["export"]), "{at}: export");
        }
        assert_eq!(ed.can_undo(), want["can_undo"].as_bool().unwrap(), "{at}: can_undo");
        assert_eq!(ed.can_redo(), want["can_redo"].as_bool().unwrap(), "{at}: can_redo");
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
        let changed: Vec<bool> = (0..ed.len()).map(|i| ed.is_changed(i)).collect();
        let want_changed: Vec<bool> =
            arr(&want["changed"]).iter().map(|b| b.as_bool().unwrap()).collect();
        assert_eq!(changed, want_changed, "{at}: changed");
        assert_eq!(ed.speakers(), ints(&want["speakers"]), "{at}: speakers");
        let stats: Vec<(i64, f64, usize, usize)> = ed
            .speaker_stats()
            .iter()
            .map(|st| (st.speaker, st.seconds, st.cues, st.longest))
            .collect();
        let want_stats: Vec<(i64, f64, usize, usize)> = arr(&want["stats"])
            .iter()
            .map(|r| {
                (
                    r[0].as_i64().unwrap(),
                    f(&r[1]),
                    r[2].as_u64().unwrap() as usize,
                    r[3].as_u64().unwrap() as usize,
                )
            })
            .collect();
        assert_eq!(stats, want_stats, "{at}: stats");
        let speakers: Vec<Option<i64>> =
            ed.speakers().into_iter().map(Some).chain([None, Some(99)]).collect();
        let labels: Vec<String> = speakers.into_iter().map(|sp| ed.speaker_name(sp, "?")).collect();
        let want_labels: Vec<&str> = arr(&want["labels"]).iter().map(s).collect();
        assert_eq!(labels, want_labels, "{at}: labels");
    }

    /// op を当てて、戻り値を Python 版と同じ JSON の形で返す（roundtrip は、ed を作り直す）。
    fn apply(&mut self, ed: &mut CueEditor, op: &Value) -> Value {
        let index = || op["index"].as_u64().unwrap() as usize;
        let b = Value::Bool;
        match s(&op["op"]) {
            "set_text" => b(ed.set_text(index(), s(&op["text"]))),
            "typing" => {
                let text: Vec<char> = s(&op["text"]).chars().collect();
                let rets = (1..=text.len())
                    .map(|k| b(ed.set_text(index(), &text[..k].iter().collect::<String>())))
                    .collect();
                Value::Array(rets)
            }
            "set_speaker" => b(ed.set_speaker(index(), op["speaker"].as_i64())),
            "set_speakers" => b(ed.set_speakers(&usizes(&op["indices"]), op["speaker"].as_i64())),
            "reassign" => b(ed.reassign(
                arr(&op["mapping"]).iter().map(|p| (p[0].as_i64().unwrap(), p[1].as_i64())),
            )),
            "apply_plan" => {
                let cues = ed.cues();
                let plan = if s(&op["kind"]) == "small" {
                    plan_small_speakers(&cues, f(&op["value"]))
                } else {
                    plan_sandwiched(&cues, op["value"].as_i64().unwrap())
                };
                b(ed.reassign(plan.into_iter().map(|(i, sp)| (i as i64, Some(sp)))))
            }
            "merge_speakers" => {
                b(ed.merge_speakers(&ints(&op["sources"]), op["target"].as_i64().unwrap()))
            }
            "renumber_speakers" => b(ed.renumber_speakers()),
            "rename_speaker" => {
                b(ed.rename_speaker(op["speaker"].as_i64().unwrap(), s(&op["name"])))
            }
            "revert" => b(ed.revert(index())),
            "delete" => {
                ed.delete(index());
                Value::Null
            }
            "delete_and_cut" => {
                ed.delete_and_cut(index(), (f(&op["range"][0]), f(&op["range"][1])));
                Value::Null
            }
            "delete_many" => {
                let ranges: Vec<(f64, f64)> =
                    arr(&op["ranges"]).iter().map(|r| (f(&r[0]), f(&r[1]))).collect();
                b(ed.delete_many(&ints(&op["indices"]), &ranges))
            }
            "merge_next" => b(ed.merge_next(op["index"].as_i64().unwrap())),
            "merge_runs" => b(ed.merge_runs(&ints(&op["indices"]))),
            "split" => b(ed.split(index(), op["offset"].as_i64().unwrap())),
            "end_typing" => {
                ed.end_typing();
                Value::Null
            }
            "undo" => b(ed.undo()),
            "redo" => b(ed.redo()),
            "mark_saved" => {
                ed.mark_saved();
                Value::Null
            }
            "set_dirty" => {
                ed.set_dirty(op["value"].as_bool().unwrap());
                Value::Null
            }
            name @ ("retime_lossless" | "retime") => {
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
                Value::Null
            }
            "roundtrip" => {
                let text = pyjson::dumps(&pyjson::Value::Dict(ed.export_state()));
                let pyjson::Value::Dict(state) = pyjson::loads(&text).unwrap() else { panic!() };
                *ed = CueEditor::from_state(&state).unwrap();
                Value::Null
            }
            other => panic!("知らない操作: {other}"),
        }
    }

    fn run(&mut self, mut ed: CueEditor, case: &Value, label: &str) {
        self.check(&ed, &case["initial"], &format!("{label} 最初"));
        for (k, step) in arr(&case["steps"]).iter().enumerate() {
            let at = format!("{label} 操作 {k} {}", step["op"]);
            let ret = self.apply(&mut ed, &step["op"]);
            assert_eq!(ret, step["ret"], "{at}: 戻り値");
            self.check(&ed, &step["state"], &at);
        }
    }
}

#[test]
fn editor_operation_sequences_match_python_at_every_step() {
    let mut steps = 0;
    for (n, case) in cases("editor").iter().enumerate() {
        let tb = f(&case["tb"]);
        let mut ctx =
            Ctx { tb, chunks: case["chunks"].clone(), ranks: HashMap::new(), numeric: false };
        ctx.run(CueEditor::new(&cues(&case["cues"])), case, &format!("ケース {n}"));
        steps += arr(&case["steps"]).len();
    }
    assert!(steps > 2000, "操作が少ない: {steps}");
}

#[test]
fn from_state_matches_python_including_old_and_odd_shapes() {
    for case in cases("from_state") {
        let label = s(&case["label"]);
        let pyjson::Value::Dict(state) = pyjson::loads(s(&case["state"])).unwrap() else {
            panic!()
        };
        let back = CueEditor::from_state(&state);
        if case.get("error").is_some() {
            assert!(back.is_none(), "{label}: Python 版は {} で読めない", case["error"]);
            continue;
        }
        let back = back.unwrap_or_else(|| panic!("{label}: 読めなかった"));
        let numeric = case["numeric"].as_bool().unwrap();
        let mut ctx = Ctx {
            tb: f(&case["tb"]),
            chunks: case["chunks"].clone(),
            ranks: HashMap::new(),
            numeric,
        };
        ctx.run(back, case, label);
    }
}

#[test]
fn render_matches_python() {
    for (n, case) in cases("render").iter().enumerate() {
        let names: Option<HashMap<i64, String>> = case["names"].as_array().map(|pairs| {
            pairs.iter().map(|p| (p[0].as_i64().unwrap(), s(&p[1]).to_string())).collect()
        });
        let opts = RenderOptions {
            timestamps: case["timestamps"].as_bool().unwrap(),
            line_chars: case["line_chars"].as_i64().unwrap(),
            ui_lang: s(&case["ui_lang"]),
            title: s(&case["title"]),
            names: names.as_ref(),
            show_speakers: case["show_speakers"].as_bool().unwrap(),
            reading: case["reading"].as_bool().unwrap(),
        };
        let got = render(&cues(&case["cues"]), s(&case["fmt"]), &opts);
        match case.get("out") {
            Some(out) => assert_eq!(got.as_deref(), Ok(s(out)), "render {n}"),
            None => assert!(got.is_err(), "render {n}: 知らない形式は Err"),
        }
    }
}

#[test]
fn format_for_path_matches_python() {
    for case in cases("format_for_path") {
        assert_eq!(format_for_path(s(&case["path"])), s(&case["out"]), "{:?}", case["path"]);
    }
}

fn plan_pairs(v: &Value) -> BTreeMap<usize, i64> {
    arr(v).iter().map(|p| (p[0].as_u64().unwrap() as usize, p[1].as_i64().unwrap())).collect()
}

#[test]
fn speaker_cleanup_matches_python() {
    for (n, case) in cases("speaker_cleanup").iter().enumerate() {
        let cs = cues(&case["cues"]);
        let seconds: BTreeMap<i64, f64> =
            arr(&case["seconds"]).iter().map(|p| (p[0].as_i64().unwrap(), f(&p[1]))).collect();
        assert_eq!(speaker_seconds(&cs), seconds, "seconds {n}");
        let mut plans = Vec::new();
        for row in arr(&case["small"]) {
            let plan = plan_small_speakers(&cs, f(&row[0]));
            assert_eq!(plan, plan_pairs(&row[1]), "small {n} min={}", row[0]);
            plans.push(plan);
        }
        for row in arr(&case["sandwiched"]) {
            let plan = plan_sandwiched(&cs, row[0].as_i64().unwrap());
            assert_eq!(plan, plan_pairs(&row[1]), "sandwiched {n} max={}", row[0]);
            plans.push(plan);
        }
        let counts: Vec<usize> = plans.iter().map(|p| count_after(&cs, p)).collect();
        assert_eq!(counts, usizes(&case["count_after"]), "count_after {n}");
    }
}
