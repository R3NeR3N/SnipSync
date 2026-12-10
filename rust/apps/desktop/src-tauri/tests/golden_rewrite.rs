//! 字幕を保存したあとの、タイムラインの書き直し（Python 版 `gui/export.py` の `rewrite_timeline`）を、Python 版の
//! 正解データと比べる。正解データは `scripts/golden_rewrite.py` が `rust/golden/rewrite.json` に書く。
//!
//! 本物の処理（auto-editor）の代わりに、受け取った設定を記録し、見本のタイムラインを出力先へ写して結果を返す
//! （Python 版の正解データを作ったときと同じ偽物）。

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use snipsync_core::nle::cut_point_markers;
use snipsync_core::{Chunk, Cue};
use snipsync_desktop_lib::i18n;
use snipsync_desktop_lib::review::{json_to_dict, manual_rows};
use snipsync_desktop_lib::rewrite::{RewriteJob, rewrite_timeline};
use snipsync_pipeline::params::{CutMode, Export, PipelineParams, PipelineResult};

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../golden/rewrite.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("rewrite.json を読める"))
        .expect("JSON")
}

fn samples() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../golden/nle_samples")
}

fn chunks(v: &Value) -> Vec<Chunk> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| Chunk {
            start: c[0].as_i64().unwrap(),
            end: c[1].as_i64().unwrap(),
            speed: c[2].as_f64().unwrap(),
        })
        .collect()
}

/// Python 版の正解データと同じ名前で、設定を JSON にする。
fn params_json(p: &PipelineParams) -> Value {
    json!({
        "margin": p.margin, "threshold": p.threshold, "export_key": p.export.key(), "do_srt": p.do_srt,
        "model_size": p.model_size, "use_gpu": p.use_gpu, "snap_srt": p.snap_srt,
        "cut_mode": if p.cut_mode == CutMode::Vad { "vad" } else { "threshold" },
        "silent_speed": p.silent_speed, "hotwords": p.hotwords, "diarize": p.diarize,
        "num_speakers": p.num_speakers, "speaker_labels": p.speaker_labels, "markers": p.markers,
        "line_chars": p.line_chars, "txt": p.txt, "md": p.md, "refine_timing": p.refine_timing,
        "tidy_speakers": p.tidy_speakers, "keep_chunks": p.keep_chunks, "reading": p.reading,
        "language": p.language, "multilingual": p.multilingual, "punctuate": p.punctuate,
        "hold_subtitles": p.hold_subtitles, "out_stem": p.out_stem, "ui_lang": p.ui_lang,
        "manual_edits": manual_rows(&p.manual_edits),
    })
}

fn temp_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("snipsync-rewrite-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("src")).unwrap();
    std::fs::create_dir_all(dir.join("out")).unwrap();
    dir
}

#[test]
fn rewrite_matches_python() {
    let g = golden();
    let cases = g["cases"].as_array().unwrap();
    assert_eq!(cases.len(), 5);
    for case in cases {
        let input = &case["input"];
        let want = &case["output"];
        let name = input["name"].as_str().unwrap();
        let lang = input["lang"].as_str().unwrap();
        let work = temp_dir(name);
        let out_dir = work.join("out");
        let source = work.join("src").join("talk.mp4");
        let sample = input["sample"].as_str();
        if sample.is_some() {
            std::fs::write(&source, b"").unwrap();
        }
        let tl = &input["timeline"];
        let job = RewriteJob {
            serial: 1,
            source: source.to_string_lossy().into_owned(),
            export: tl["export"].as_str().unwrap().into(),
            markers: tl["markers"].as_bool().unwrap(),
            chunks: chunks(&tl["chunks"]),
            settings: json_to_dict(&input["settings"]),
            out_dir: out_dir.clone(),
            stem: input["stem"].as_str().unwrap().into(),
            cues: input["cues"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| Cue {
                    start: c["start"].as_f64().unwrap(),
                    end: c["end"].as_f64().unwrap(),
                    text: c["text"].as_str().unwrap().into(),
                    speaker: c["speaker"].as_i64(),
                })
                .collect(),
            names: input["names"]
                .as_object()
                .unwrap()
                .iter()
                .map(|(k, v)| (k.parse().unwrap(), v.as_str().unwrap().to_string()))
                .collect::<HashMap<i64, String>>(),
        };
        let calls = RefCell::new(Vec::new());
        let logs = RefCell::new(Vec::new());
        let log = |text: &str, tag: &str| logs.borrow_mut().push(json!([text, tag]));
        let done =
            rewrite_timeline(&job, lang, &log, |inp: &Path, out: &Path, p: &PipelineParams| {
                calls.borrow_mut().push(json!({
                    "inp_name": inp.file_name().unwrap().to_string_lossy(),
                    "out_is_out_dir": out == out_dir,
                    "params": params_json(p),
                }));
                if !input["run_ok"].as_bool().unwrap() {
                    return Ok(PipelineResult::default());
                }
                let sample = sample.unwrap();
                let ext = Path::new(sample).extension().unwrap().to_string_lossy();
                let stem = p.out_stem.clone().unwrap();
                let timeline = out.join(format!("{stem}_snipsynced.{ext}"));
                std::fs::copy(samples().join(sample), &timeline).unwrap();
                let mut r = PipelineResult {
                    ok: true,
                    timeline_path: Some(timeline),
                    chunks: chunks(&input["result_chunks"]),
                    chunks_tb: 30.0,
                    ..PipelineResult::default()
                };
                if p.markers && p.export == Export::Resolve {
                    let mut times: Vec<f64> = input["cut_marks"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|v| v.as_f64().unwrap())
                        .collect();
                    times.push(6.0);
                    r.marker_cuts = cut_point_markers(&times, &i18n::t(lang, "marker_cut", &[]));
                    r.marker_edl_path = Some(out.join(format!("{stem}_markers.edl")));
                    r.markers_added = r.marker_cuts.len();
                }
                Ok(r)
            });
        assert_eq!(done.ok, want["ok"].as_bool().unwrap(), "{name}: ok");
        assert_eq!(done.detail, want["detail"].as_str().unwrap(), "{name}: detail");
        assert_eq!(Value::Array(logs.into_inner()), want["logs"], "{name}: logs");
        let calls = calls.into_inner();
        let want_calls = want["calls"].as_array().unwrap();
        assert_eq!(calls.len(), want_calls.len(), "{name}: calls");
        for (got, w) in calls.iter().zip(want_calls) {
            assert_eq!(got["inp_name"], w["inp_name"], "{name}");
            assert_eq!(got["out_is_out_dir"], w["out_is_out_dir"], "{name}");
            assert_eq!(got["params"], w["params"], "{name}: params");
        }
        let mut files = BTreeMap::new();
        for e in std::fs::read_dir(&out_dir).unwrap() {
            let p = e.unwrap().path();
            let text = String::from_utf8(std::fs::read(&p).unwrap()).unwrap();
            files.insert(
                p.file_name().unwrap().to_string_lossy().into_owned(),
                Value::String(text.replace("\r\n", "\n")),
            );
        }
        assert_eq!(Value::Object(files.into_iter().collect()), want["files"], "{name}: files");
        let _ = std::fs::remove_dir_all(&work);
    }
}
