//! Python 版が書き出した NLE の正解データ（`rust/golden/nle.json`、`scripts/golden_nle.py`）と、同じ結果になるかを
//! 確かめる。XML と EDL は、文字列として 1 文字も違わないこと（宣言・属性の順・空白まで）。

use std::collections::HashMap;
use std::path::PathBuf;

use serde_json::Value;
use snipsync_core::Cue;
use snipsync_core::nle::{
    Added, Mark, add_fcpxml_markers, add_markers, add_xmeml_markers, cut_point_markers, marker_edl,
    merge_head_marker, reorder_fcpxml_tracks, resolve_marks, rewrite_fcpxml_track_paths,
    speaker_turn_markers, subtitle_head_marker,
};

fn load() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/nle.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn cases<'a>(data: &'a Value, key: &str) -> &'a Vec<Value> {
    let list = data[key].as_array().unwrap();
    assert!(!list.is_empty(), "{key} が空");
    list
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn opt_str(v: &Value) -> Option<String> {
    v.as_str().map(str::to_string)
}

/// [秒, 名前] か [秒, 名前, 色]。
fn marks(v: &Value) -> Vec<Mark> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|m| Mark {
            time: m[0].as_f64().unwrap(),
            name: s(&m[1]).into(),
            color: m.get(2).map(|c| s(c).into()),
        })
        .collect()
}

fn pairs(v: &Value) -> Vec<(f64, String)> {
    marks(v).into_iter().map(|m| (m.time, m.name)).collect()
}

fn cues(v: &Value) -> Vec<Cue> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| Cue {
            start: c[0].as_f64().unwrap(),
            end: c[1].as_f64().unwrap(),
            text: s(&c[2]).into(),
            speaker: c[3].as_i64(),
        })
        .collect()
}

fn input<'a>(data: &'a Value, case: &Value) -> &'a str {
    s(&data["inputs"][s(&case["input"])])
}

fn added(case: &Value) -> Added {
    Added { count: case["count"].as_u64().unwrap() as usize, xml: opt_str(&case["out"]) }
}

#[test]
fn add_markers_match_python() {
    let data = load();
    for (i, case) in cases(&data, "add_markers").iter().enumerate() {
        let got = add_markers(input(&data, case), &pairs(&case["markers"]));
        assert_eq!(got, added(case), "add_markers #{i} ({})", s(&case["input"]));
    }
}

#[test]
fn direct_marker_calls_match_python_including_errors() {
    let data = load();
    for (i, case) in cases(&data, "direct").iter().enumerate() {
        let (xml, ms) = (input(&data, case), pairs(&case["markers"]));
        let got = match s(&case["kind"]) {
            "fcpxml" => add_fcpxml_markers(xml, &ms),
            _ => add_xmeml_markers(xml, &ms),
        };
        let label = format!("direct #{i} {} {}", s(&case["kind"]), s(&case["input"]));
        if case.get("error").is_some() {
            assert!(got.is_err(), "{label}: Python は例外 {}、Rust は {got:?}", case["error"]);
        } else {
            assert_eq!(got.unwrap_or_else(|e| panic!("{label}: {e}")), added(case), "{label}");
        }
    }
}

#[test]
fn marker_edl_matches_python() {
    let data = load();
    for (i, case) in cases(&data, "marker_edl").iter().enumerate() {
        let ms = marks(&case["marks"]);
        let got = marker_edl(input(&data, case), &ms, s(&case["title"]));
        let label = format!("marker_edl #{i} {}", s(&case["input"]));
        if case.get("error").is_some() {
            assert!(got.is_err(), "{label}: Python は例外 {}、Rust は {got:?}", case["error"]);
            continue;
        }
        let got = got.unwrap_or_else(|e| panic!("{label}: {e}"));
        let count = if got.is_some() { ms.len() as u64 } else { 0 };
        assert_eq!(count, case["count"].as_u64().unwrap(), "{label}");
        assert_eq!(got, opt_str(&case["edl"]), "{label}");
    }
}

#[test]
fn marker_lists_match_python() {
    let data = load();
    for case in cases(&data, "cut_point_markers") {
        let b: Vec<f64> =
            case["boundaries"].as_array().unwrap().iter().map(|v| v.as_f64().unwrap()).collect();
        assert_eq!(cut_point_markers(&b, s(&case["label"])), marks(&case["out"]), "{case}");
    }
    for case in cases(&data, "speaker_turn_markers") {
        let names: Option<HashMap<i64, String>> = case["names"]
            .as_array()
            .map(|a| a.iter().map(|p| (p[0].as_i64().unwrap(), s(&p[1]).to_string())).collect());
        let got = speaker_turn_markers(&cues(&case["cues"]), s(&case["lang"]), names.as_ref());
        assert_eq!(got, marks(&case["out"]), "{case}");
    }
    for case in cases(&data, "subtitle_head_marker") {
        let got = subtitle_head_marker(&cues(&case["cues"]), s(&case["label"]));
        assert_eq!(got, marks(&case["out"]), "{case}");
    }
    for case in cases(&data, "merge_head_marker") {
        let color = case["color"].as_str();
        let got = merge_head_marker(&marks(&case["marks"]), &marks(&case["head"]), color);
        assert_eq!(got, marks(&case["out"]), "{case}");
    }
    for case in cases(&data, "resolve_marks") {
        let got =
            resolve_marks(&marks(&case["cut"]), &marks(&case["speaker"]), &marks(&case["head"]));
        assert_eq!(got, marks(&case["out"]), "{case}");
    }
}

#[test]
fn track_path_rewrites_match_python() {
    let data = load();
    for (i, case) in cases(&data, "rewrite_track_paths").iter().enumerate() {
        let got = rewrite_fcpxml_track_paths(s(&case["text"]), s(&case["old"]), s(&case["new"]));
        assert_eq!(got.is_some(), case["changed"].as_bool().unwrap(), "rewrite #{i}");
        assert_eq!(got, opt_str(&case["out"]), "rewrite #{i}: {} → {}", case["old"], case["new"]);
    }
}

#[test]
fn track_reorders_match_python() {
    let data = load();
    for case in cases(&data, "reorder_tracks") {
        assert!(
            case.get("error").is_none(),
            "Python が例外を出す入力は、まだ無い: {}",
            case["name"]
        );
        let got = reorder_fcpxml_tracks(s(&case["text"]), s(&case["stem"]));
        assert_eq!(got, opt_str(&case["out"]), "reorder {}", s(&case["name"]));
    }
}
