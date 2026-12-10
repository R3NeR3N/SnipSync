//! Python 版が書き出した字幕・句読点・文字起こしの正解データ（`rust/golden/subtitles.json`、
//! `scripts/golden_subtitles.py`）と、同じ値になるかを確かめる。

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::LazyLock;

use serde_json::Value;
use snipsync_core::Cue;
use snipsync_core::budoux::{self, Lang};
use snipsync_core::punctuation::{
    normalize_marks, prompt_for, punctuate_words, strip_subtitle_punctuation,
};
use snipsync_core::pystr;
use snipsync_core::subtitles::{
    RefineOptions, SplitOptions, SrtOptions, TextSegment, Turn, Word, build_cut_aligned_cues,
    build_cut_aligned_srt, cues_from_segments, detect_cjk_lang, display_width, format_srt,
    format_timestamp, normalize_turns, parse_timestamp, refine_cue_times, smooth_word_speakers,
    speaker_for_span, tag_words, wrap_text,
};
use snipsync_core::transcript::{
    Backchannel, Passage, ReadingOptions, TranscriptOptions, cues_to_md, cues_to_txt, hms,
    join_text, merge_turns, parse_srt, reading_turns, split_speaker_prefix,
};

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/subtitles.json");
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

/// [開始, 終了, 本文] か [開始, 終了, 本文, 話者]。
fn words(v: &Value) -> Vec<Word> {
    arr(v)
        .iter()
        .map(|w| Word::new(f(&w[0]), f(&w[1]), s(&w[2]), w.get(3).and_then(Value::as_i64)))
        .collect()
}

fn turns(v: &Value) -> Vec<Turn> {
    if v.is_null() {
        return Vec::new();
    }
    arr(v).iter().map(|t| Turn::new(f(&t[0]), f(&t[1]), t[2].as_i64().unwrap())).collect()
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

fn pairs(v: &Value) -> Vec<(f64, f64)> {
    arr(v).iter().map(|p| (f(&p[0]), f(&p[1]))).collect()
}

fn floats(v: &Value) -> Vec<f64> {
    arr(v).iter().map(f).collect()
}

fn passages(v: &Value) -> Vec<Passage> {
    arr(v)
        .iter()
        .map(|p| Passage {
            speaker: p[0].as_i64(),
            start: f(&p[1]),
            end: f(&p[2]),
            paras: arr(&p[3]).iter().map(|x| (f(&x[0]), s(&x[1]).to_string())).collect(),
        })
        .collect()
}

/// {"0": "山田"} → 番号 → 名前。
fn names(v: &Value) -> Option<HashMap<i64, String>> {
    v.as_object()
        .map(|m| m.iter().map(|(k, name)| (k.parse().unwrap(), s(name).to_string())).collect())
}

fn lang(code: &str) -> Lang {
    match code {
        "ja" => Lang::Ja,
        "zh-hans" => Lang::ZhHans,
        "zh-hant" => Lang::ZhHant,
        _ => panic!("{code}"),
    }
}

#[test]
fn unicode_tables_match_python_for_every_character() {
    let u = &DATA["unicode"];
    let wide: Vec<(u32, u32)> = arr(&u["wide_ranges"])
        .iter()
        .map(|r| (r[0].as_u64().unwrap() as u32, r[1].as_u64().unwrap() as u32))
        .collect();
    let spaces: Vec<u32> = arr(&u["spaces"]).iter().map(|c| c.as_u64().unwrap() as u32).collect();
    let digits: HashMap<u32, u32> = arr(&u["digits"])
        .iter()
        .map(|d| (d[0].as_u64().unwrap() as u32, d[1].as_u64().unwrap() as u32))
        .collect();
    for c in (0..=0x10FFFFu32).filter_map(char::from_u32) {
        let n = c as u32;
        assert_eq!(pystr::is_wide(c), wide.iter().any(|&(a, b)| a <= n && n <= b), "幅 U+{n:04X}");
        assert_eq!(pystr::is_space(c), spaces.contains(&n), "空白 U+{n:04X}");
        assert_eq!(pystr::digit_value(c), digits.get(&n).copied(), "数字 U+{n:04X}");
    }
}

#[test]
fn budoux_matches_python() {
    for case in cases("budoux") {
        let got = budoux::parse(s(&case["text"]), lang(s(&case["lang"])));
        let want: Vec<&str> = arr(&case["out"]).iter().map(s).collect();
        assert_eq!(got, want, "budoux {case}");
    }
}

#[test]
fn wrap_text_matches_python() {
    for case in cases("wrap_text") {
        let got =
            wrap_text(s(&case["text"]), case["max_chars"].as_i64().unwrap(), case["lang"].as_str());
        assert_eq!(got, s(&case["out"]), "wrap_text {case}");
    }
}

#[test]
fn small_text_functions_match_python() {
    for case in cases("display_width") {
        assert_eq!(display_width(s(&case["text"])) as u64, case["out"].as_u64().unwrap(), "{case}");
    }
    for case in cases("detect_cjk_lang") {
        let got = detect_cjk_lang(s(&case["text"]), case["hint"].as_str()).map(Lang::code);
        assert_eq!(got, case["out"].as_str(), "detect_cjk_lang {case}");
    }
    for case in cases("format_timestamp") {
        assert_eq!(format_timestamp(f(&case["sec"])), s(&case["out"]), "{case}");
    }
    for case in cases("parse_timestamp") {
        assert_eq!(parse_timestamp(s(&case["text"])), case["out"].as_f64(), "{case}");
    }
    for case in cases("normalize_marks") {
        assert_eq!(normalize_marks(s(&case["text"])), s(&case["out"]), "{case}");
    }
    for case in cases("strip_subtitle_punctuation") {
        assert_eq!(strip_subtitle_punctuation(s(&case["text"])), s(&case["out"]), "{case}");
    }
    for case in cases("prompt_for") {
        assert_eq!(prompt_for(case["lang"].as_str()), case["out"].as_str(), "{case}");
    }
}

#[test]
fn speakers_match_python() {
    for (i, case) in cases("normalize_turns").iter().enumerate() {
        assert_eq!(normalize_turns(&turns(&case["turns"])), turns(&case["out"]), "normalize #{i}");
    }
    for case in cases("speaker_for_span") {
        let got = speaker_for_span(
            f(&case["start"]),
            f(&case["end"]),
            &turns(&case["turns"]),
            f(&case["max_gap"]),
        );
        assert_eq!(got, case["out"].as_i64(), "speaker_for_span {case}");
    }
    for (i, case) in cases("smooth_word_speakers").iter().enumerate() {
        let got = smooth_word_speakers(&words(&case["words"]), case["lang"].as_str());
        assert_eq!(got, words(&case["out"]), "smooth #{i}: {case}");
    }
    for (i, case) in cases("tag_words").iter().enumerate() {
        let got = tag_words(&words(&case["words"]), &turns(&case["turns"]), case["lang"].as_str());
        assert_eq!(got, words(&case["out"]), "tag_words #{i}: {case}");
    }
    for (i, case) in cases("punctuate_words").iter().enumerate() {
        let got = punctuate_words(&words(&case["words"]), case["lang"].as_str());
        assert_eq!(got, words(&case["out"]), "punctuate #{i}: {case}");
    }
}

fn split_options(case: &Value) -> SplitOptions<'_> {
    SplitOptions {
        max_chars: case["max_chars"].as_i64().unwrap(),
        max_lines: case["max_lines"].as_i64().unwrap(),
        lang: case["lang"].as_str(),
    }
}

#[test]
fn cues_match_python() {
    for (i, case) in cases("build_cut_aligned_cues").iter().enumerate() {
        let got = build_cut_aligned_cues(
            &words(&case["words"]),
            &pairs(&case["natural"]),
            &floats(&case["boundaries"]),
            split_options(case),
        );
        assert_eq!(got, cues(&case["out"]), "build_cut_aligned_cues #{i}: {case}");
    }
    for (i, case) in cases("cues_from_segments").iter().enumerate() {
        let segments: Vec<TextSegment> = arr(&case["segments"])
            .iter()
            .map(|g| TextSegment {
                start: f(&g[0]),
                end: f(&g[1]),
                text: s(&g[2]).into(),
                words: if g[3].is_null() { Vec::new() } else { words(&g[3]) },
            })
            .collect();
        let got = cues_from_segments(
            &segments,
            &turns(&case["turns"]),
            split_options(case),
            case["punctuate"].as_bool().unwrap(),
        );
        assert_eq!(got, cues(&case["out"]), "cues_from_segments #{i}: {case}");
    }
    for (i, case) in cases("refine_cue_times").iter().enumerate() {
        let o = &case["opts"];
        let mut opts = RefineOptions::default();
        if let Some(v) = o["onset_slack"].as_f64() {
            opts.onset_slack = v;
        }
        if let Some(v) = o["gap_join"].as_f64() {
            opts.gap_join = v;
        }
        if let Some(v) = o["min_dur"].as_f64() {
            opts.min_dur = v;
        }
        let got = refine_cue_times(
            &cues(&case["cues"]),
            &pairs(&case["speech"]),
            &floats(&case["boundaries"]),
            case["total"].as_f64(),
            &opts,
        );
        assert_eq!(got, cues(&case["out"]), "refine_cue_times #{i}: {case}");
    }
}

#[test]
fn srt_matches_python() {
    for (i, case) in cases("format_srt").iter().enumerate() {
        let o = &case["opts"];
        let names = names(&o["names"]);
        let opts = SrtOptions {
            max_chars: o["max_chars"].as_i64().unwrap(),
            lang: o["lang"].as_str(),
            speaker_labels: o["speaker_labels"].as_bool().unwrap(),
            ui_lang: s(&o["ui_lang"]),
            names: names.as_ref(),
            strip_punct: o["strip_punct"].as_bool().unwrap(),
        };
        assert_eq!(format_srt(&cues(&case["cues"]), &opts), s(&case["out"]), "format_srt #{i}");
    }
    for (i, case) in cases("build_cut_aligned_srt").iter().enumerate() {
        let got = build_cut_aligned_srt(
            &words(&case["words"]),
            &pairs(&case["natural"]),
            &floats(&case["boundaries"]),
        );
        assert_eq!(got, s(&case["out"]), "build_cut_aligned_srt #{i}");
    }
}

#[test]
fn transcripts_match_python() {
    for case in cases("hms") {
        assert_eq!(hms(f(&case["sec"])), s(&case["out"]), "hms {case}");
    }
    for case in cases("join_text") {
        assert_eq!(join_text(s(&case["a"]), s(&case["b"])), s(&case["out"]), "join_text {case}");
    }
    for (i, case) in cases("merge_turns").iter().enumerate() {
        assert_eq!(merge_turns(&cues(&case["cues"])), cues(&case["out"]), "merge_turns #{i}");
    }
    for (i, case) in cases("reading_turns").iter().enumerate() {
        let (o, names) = (&case["opts"], names(&case["names"]));
        let opts = ReadingOptions {
            names: names.as_ref(),
            ui_lang: s(&o["ui_lang"]),
            backchannel: Backchannel::from_name(s(&o["backchannel"])),
            interject_chars: o["interject_chars"].as_u64().unwrap() as usize,
            para_chars: o["para_chars"].as_u64().unwrap() as usize,
            para_gap: f(&o["para_gap"]),
        };
        let got = reading_turns(&cues(&case["cues"]), &opts);
        assert_eq!(got, passages(&case["out"]), "reading_turns #{i}: {case}");
    }
    for key in ["cues_to_txt", "cues_to_md"] {
        for (i, case) in cases(key).iter().enumerate() {
            let (o, names) = (&case["opts"], names(&case["names"]));
            let given = (!case["passages"].is_null()).then(|| passages(&case["passages"]));
            let opts = TranscriptOptions {
                timestamps: o["timestamps"].as_bool().unwrap(),
                speakers: o["speakers"].as_bool().unwrap(),
                ui_lang: s(&o["ui_lang"]),
                names: names.as_ref(),
                reading: o["reading"].as_bool().unwrap(),
                backchannel: Backchannel::from_name(s(&o["backchannel"])),
                passages: given.as_deref(),
            };
            let list = cues(&case["cues"]);
            let got = if key == "cues_to_txt" {
                cues_to_txt(&list, &opts)
            } else {
                cues_to_md(&list, s(&case["title"]), &opts)
            };
            assert_eq!(got, s(&case["out"]), "{key} #{i}: {case}");
        }
    }
    for case in cases("split_speaker_prefix") {
        let (speaker, rest) = split_speaker_prefix(s(&case["text"]));
        assert_eq!((speaker, rest), (case["out"][0].as_i64(), s(&case["out"][1])), "{case}");
    }
    for (i, case) in cases("parse_srt").iter().enumerate() {
        let got = parse_srt(s(&case["text"]), case["speakers"].as_bool().unwrap());
        assert_eq!(got, cues(&case["out"]), "parse_srt #{i}: {case}");
    }
}
