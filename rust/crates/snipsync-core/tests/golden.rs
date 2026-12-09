//! Python 版が書き出した正解データ（`rust/golden/*.json`、`scripts/golden.py`）と、同じ値になるかを確かめる。

use std::path::PathBuf;

use serde_json::Value;
use snipsync_core::boundaries::chunks_to_boundaries;
use snipsync_core::manualcuts::{
    Action, ManualEdit, apply_manual_edits, format_precise, normalize, parse_time,
};
use snipsync_core::timemap::{TimeMap, retime_cues, timecode};
use snipsync_core::{Chunk, Cue};

fn load(name: &str) -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden").join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn chunks(v: &Value) -> Vec<Chunk> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| Chunk::new(c[0].as_i64().unwrap(), c[1].as_i64().unwrap(), f(&c[2])))
        .collect()
}

/// 知らない操作（"bogus"）は、Python 版の normalize が捨てる。Rust では型にできないので、読むときに除く。
fn edits(v: &Value) -> Vec<ManualEdit> {
    v.as_array()
        .unwrap()
        .iter()
        .filter_map(|e| {
            let action = Action::from_name(e[2].as_str().unwrap())?;
            Some(ManualEdit::new(f(&e[0]), f(&e[1]), action, f(&e[3])))
        })
        .collect()
}

fn cues(v: &Value) -> Vec<Cue> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| Cue {
            start: f(&c[0]),
            end: f(&c[1]),
            text: c[2].as_str().unwrap().into(),
            speaker: c[3].as_i64(),
        })
        .collect()
}

fn cases<'a>(data: &'a Value, key: &str) -> &'a Vec<Value> {
    let list = data[key].as_array().unwrap();
    assert!(!list.is_empty(), "{key} が空");
    list
}

#[test]
fn manual_edits_match_python() {
    let data = load("manualcuts");
    for (i, case) in cases(&data, "apply_manual_edits").iter().enumerate() {
        let got =
            apply_manual_edits(&chunks(&case["chunks"]), f(&case["tb"]), &edits(&case["edits"]));
        assert_eq!(got, chunks(&case["out"]), "apply_manual_edits #{i}: {case}");
    }
    for (i, case) in cases(&data, "normalize").iter().enumerate() {
        assert_eq!(
            normalize(&edits(&case["edits"])),
            edits(&case["out"]),
            "normalize #{i}: {case}"
        );
    }
    for case in cases(&data, "parse_time") {
        assert_eq!(
            parse_time(case["text"].as_str().unwrap()),
            case["out"].as_f64(),
            "parse_time {case}"
        );
    }
    for case in cases(&data, "format_precise") {
        assert_eq!(
            format_precise(f(&case["sec"])),
            case["out"].as_str().unwrap(),
            "format_precise {case}"
        );
    }
}

#[test]
fn time_maps_match_python() {
    let data = load("timemap");
    for (i, case) in cases(&data, "timemap").iter().enumerate() {
        let tm = TimeMap::new(&chunks(&case["chunks"]), f(&case["tb"]));
        assert_eq!(tm.duration(), f(&case["duration"]), "duration #{i}");
        for p in case["edited_to_source"].as_array().unwrap() {
            let t = f(&p[0]);
            assert_eq!(tm.edited_to_source(t, false), f(&p[1]), "edited_to_source #{i} t={t}");
            assert_eq!(tm.edited_to_source(t, true), f(&p[2]), "edited_to_source(end) #{i} t={t}");
        }
        for p in case["source_to_edited"].as_array().unwrap() {
            let t = f(&p[0]);
            assert_eq!(tm.source_to_edited(t), f(&p[1]), "source_to_edited #{i} t={t}");
        }
    }
}

#[test]
fn boundaries_match_python() {
    let data = load("timemap");
    for (i, case) in cases(&data, "chunks_to_boundaries").iter().enumerate() {
        let want: Vec<f64> = case["out"].as_array().unwrap().iter().map(f).collect();
        assert_eq!(
            chunks_to_boundaries(&chunks(&case["chunks"]), f(&case["tb"])),
            want,
            "boundaries #{i}: {case}"
        );
    }
}

#[test]
fn timecodes_match_python() {
    let data = load("timemap");
    for case in cases(&data, "timecode") {
        assert_eq!(
            timecode(f(&case["sec"]), case["fps"].as_f64()),
            case["out"].as_str().unwrap(),
            "timecode {case}"
        );
    }
}

#[test]
fn retimed_cues_match_python() {
    let data = load("timemap");
    for (i, case) in cases(&data, "retime_cues").iter().enumerate() {
        let tb = f(&case["tb"]);
        let old = TimeMap::new(&chunks(&case["old_chunks"]), tb);
        let new = TimeMap::new(&chunks(&case["new_chunks"]), tb);
        assert_eq!(
            retime_cues(&cues(&case["cues"]), &old, &new),
            cues(&case["out"]),
            "retime_cues #{i}: {case}"
        );
    }
}
