//! Python 版が書き出した正解データ（`rust/golden/whisper.json`、`scripts/golden_whisper.py`）と、
//! ちょうど同じになるかを確かめる。

use std::ffi::OsStr;
use std::path::Path;
use std::sync::LazyLock;

use serde_json::{Map, Value, json};
use snipsync_core::mixedlang;
use snipsync_whisper::models::{DEFAULT_MODEL, MODELS, get_spec, lang_hint, models_dir_from};
use snipsync_whisper::options::{
    DecodeOptions, LanguageSettings, cpu_threads, hotwords, is_mixed, transcribe_kwargs,
};
use snipsync_whisper::transcriber::Word;
use snipsync_whisper::words::{
    APPEND_PUNCTUATIONS, Aligned, Line, Mergeable, PREPEND_PUNCTUATIONS, merge_punctuations,
    place_words, split_to_word_tokens,
};

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../golden/whisper.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
});

fn cases(key: &str) -> &'static Vec<Value> {
    let list = DATA[key].as_array().unwrap_or_else(|| panic!("{key} が無い"));
    assert!(!list.is_empty(), "{key} が空");
    list
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("文字列でない: {v}"))
}

fn opt_s(v: &Value) -> Option<&str> {
    v.as_str()
}

/// faster-whisper に渡す辞書の形（Python 版でキーが無いものは書かない）。
fn kwargs_json(o: &DecodeOptions, with_language: bool) -> Value {
    let mut m = Map::new();
    m.insert("beam_size".into(), json!(o.beam_size));
    if with_language {
        m.insert("language".into(), json!(o.language));
    }
    m.insert("word_timestamps".into(), json!(o.word_timestamps));
    if let Some(p) = &o.initial_prompt {
        m.insert("initial_prompt".into(), json!(p));
    }
    if let Some(h) = &o.hotwords {
        m.insert("hotwords".into(), json!(h));
    }
    if let Some(c) = o.chunk_length {
        m.insert("chunk_length".into(), json!(c));
    }
    if let Some(c) = o.condition_on_previous_text {
        m.insert("condition_on_previous_text".into(), json!(c));
    }
    Value::Object(m)
}

#[test]
fn model_list_matches_python() {
    let m = &DATA["models"];
    let keys: Vec<&str> = MODELS.iter().map(|x| x.key).collect();
    let want: Vec<&str> = m["keys"].as_array().unwrap().iter().map(s).collect();
    assert_eq!(keys, want);
    assert_eq!(DEFAULT_MODEL, s(&m["default"]));
    for spec in &MODELS {
        let p = &m["specs"][spec.key];
        assert_eq!(spec.langs, s(&p["langs"]), "{}", spec.key);
        assert_eq!(lang_hint(spec.key), opt_s(&p["lang_hint"]), "{}", spec.key);
        let f = spec.fixed;
        let mut fixed = Map::new();
        if let Some(c) = f.chunk_length {
            fixed.insert("chunk_length".into(), json!(c));
        }
        if let Some(c) = f.condition_on_previous_text {
            fixed.insert("condition_on_previous_text".into(), json!(c));
        }
        if let Some(l) = f.language {
            fixed.insert("language".into(), json!(l));
        }
        assert_eq!(Value::Object(fixed), p["transcribe_kwargs"], "{}", spec.key);
    }
    for c in m["get_spec"].as_array().unwrap() {
        let key = s(&c[0]);
        assert_eq!(get_spec(key).key, s(&c[1]), "{key:?}");
        assert_eq!(lang_hint(key), opt_s(&c[2]), "{key:?}");
    }
    for c in m["models_dir"].as_array().unwrap() {
        let appdata = c[0].as_str().map(OsStr::new);
        let got = models_dir_from(appdata, Path::new(s(&c[1])));
        assert_eq!(got.to_str().unwrap(), s(&c[2]), "{c}");
    }
}

#[test]
fn transcribe_kwargs_match_python() {
    for c in cases("kwargs") {
        let spec = get_spec(s(&c["model"]));
        let settings = LanguageSettings {
            language: s(&c["language"]).into(),
            multilingual: c["multilingual"].as_bool().unwrap(),
            punctuate: c["punctuate"].as_bool().unwrap(),
        };
        let mut called = 0;
        let kwargs = transcribe_kwargs(&settings, spec, c["want_words"].as_bool().unwrap(), || {
            called += 1;
            opt_s(&c["detected"]).map(str::to_string)
        })
        .with_hotwords(s(&c["hot_text"]));
        assert_eq!(kwargs_json(&kwargs, true), c["kwargs"], "{c}");
        assert_eq!(called, c["detect_called"].as_u64().unwrap() as usize, "{c}");
        assert_eq!(is_mixed(&settings, spec), c["mixed"].as_bool().unwrap(), "{c}");
        // 抜けの埋め直し: 判定した言語、無ければモデルの固定の言語
        let info_lang = opt_s(&c["info_lang"]).or(lang_hint(s(&c["model"])));
        assert_eq!(kwargs_json(&kwargs.for_gapfill(info_lang), true), c["gapfill_kwargs"], "{c}");
        assert_eq!(kwargs_json(&kwargs.for_mixed(), false), c["mixed_kwargs"], "{c}");
    }
}

#[test]
fn hotwords_match_python() {
    for c in cases("hotwords") {
        assert_eq!(hotwords(s(&c[0])).as_deref(), opt_s(&c[1]), "{c}");
    }
}

#[test]
fn cpu_threads_match_python() {
    for c in cases("cpu_threads") {
        let count = c[0].as_u64().map(|n| n as usize);
        let got = cpu_threads(s(&c[1]) == "cpu", count);
        let want = c[2]["cpu_threads"].as_u64().map(|n| n as usize);
        assert_eq!(got, want, "{c}");
    }
}

fn unhex(h: &str) -> Vec<u8> {
    (0..h.len()).step_by(2).map(|i| u8::from_str_radix(&h[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn word_splitting_matches_faster_whisper() {
    let list = cases("words");
    for c in list {
        let toks: Vec<Vec<u8>> =
            c["tokens"].as_array().unwrap().iter().map(|t| unhex(s(&t[0]))).collect();
        let special: Vec<bool> =
            c["tokens"].as_array().unwrap().iter().map(|t| t[1].as_bool().unwrap()).collect();
        let refs: Vec<&[u8]> = toks.iter().map(Vec::as_slice).collect();
        let got = split_to_word_tokens(Some(s(&c["lang"])), &refs, &special);
        let words: Vec<&str> = got.iter().map(|w| w.word.as_str()).collect();
        let want: Vec<&str> = c["words"].as_array().unwrap().iter().map(s).collect();
        assert_eq!(words, want, "{c}");
        let counts: Vec<u64> = got.iter().map(|w| w.tokens.len() as u64).collect();
        let want: Vec<u64> =
            c["counts"].as_array().unwrap().iter().map(|n| n.as_u64().unwrap()).collect();
        assert_eq!(counts, want, "{c}");
    }
}

/// faster-whisper の併合と同じ: 語と、付属のトークンの列。
#[derive(Debug, PartialEq)]
struct W(String, Vec<i64>);

impl Mergeable for W {
    fn word(&self) -> &str {
        &self.0
    }
    fn prepend_to(&mut self, next: &mut Self) {
        next.0 = std::mem::take(&mut self.0) + &next.0;
        let mut t = std::mem::take(&mut self.1);
        t.append(&mut next.1);
        next.1 = t;
    }
    fn append(&mut self, next: &mut Self) {
        self.0.push_str(&std::mem::take(&mut next.0));
        self.1.append(&mut next.1);
    }
}

fn ws(v: &Value) -> Vec<W> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|w| {
            W(
                s(&w[0]).into(),
                w[1].as_array().unwrap().iter().map(|t| t.as_i64().unwrap()).collect(),
            )
        })
        .collect()
}

#[test]
fn punctuation_merging_matches_faster_whisper() {
    for c in cases("merge") {
        let mut got = ws(&c["in"]);
        merge_punctuations(&mut got, PREPEND_PUNCTUATIONS, APPEND_PUNCTUATIONS);
        assert_eq!(got, ws(&c["out"]), "{c}");
    }
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("数でない: {v}"))
}

/// 語の時刻の手直しは、faster-whisper の add_word_timestamps と、時刻（小数のまま）までちょうど一致する。
#[test]
fn word_placement_matches_faster_whisper() {
    for c in cases("place") {
        let input = &c["in"];
        let alignment: Vec<Aligned> = input["alignment"]
            .as_array()
            .unwrap()
            .iter()
            .map(|a| Aligned {
                word: s(&a[0]).into(),
                tokens: usize::try_from(a[1].as_u64().unwrap()).unwrap(),
                start: f(&a[2]),
                end: f(&a[3]),
            })
            .collect();
        let mut lines: Vec<Line> = input["lines"]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| Line {
                start: f(&l[0]),
                end: f(&l[1]),
                n_tokens: usize::try_from(l[2].as_u64().unwrap()).unwrap(),
            })
            .collect();
        let mut last = f(&input["last_speech"]);
        let got = place_words(alignment, &mut lines, f(&input["time_offset"]), &mut last);
        let words: Vec<Vec<Word>> = c["words"]
            .as_array()
            .unwrap()
            .iter()
            .map(|line| {
                line.as_array()
                    .unwrap()
                    .iter()
                    .map(|w| Word { start: f(&w[0]), end: f(&w[1]), word: s(&w[2]).into() })
                    .collect()
            })
            .collect();
        let want_lines: Vec<(f64, f64)> =
            c["lines"].as_array().unwrap().iter().map(|l| (f(&l[0]), f(&l[1]))).collect();
        assert_eq!(got, words, "{c}");
        assert_eq!(lines.iter().map(|l| (l.start, l.end)).collect::<Vec<_>>(), want_lines, "{c}");
        assert_eq!(last, f(&c["last_speech"]), "{c}");
    }
}

#[test]
fn mixed_language_constants_are_the_ported_ones() {
    let m = &DATA["mixed"];
    assert_eq!(mixedlang::GAP, m["gap"].as_f64().unwrap());
    assert_eq!(mixedlang::MAX_CHUNK, m["max_chunk"].as_f64().unwrap());
    assert_eq!(mixedlang::PAD, m["pad"].as_f64().unwrap());
}
