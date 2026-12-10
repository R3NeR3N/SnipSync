//! Python 版が書き出した正解データ（`rust/golden/session.json`、`scripts/golden_session.py`）と、セッション・抜けの
//! 埋め直し・言語の混ざった録音の処理が、同じ結果になるかを確かめる。

use std::path::PathBuf;

use serde_json::Value as J;
use snipsync_core::gapfill::{Seg, Word, fill_gaps, find_gaps, split_pieces, uncovered_speech};
use snipsync_core::mixedlang::{
    ChunkInfo, Lang, chunk_ranges, main_languages, not_before, shift, transcribe_mixed,
};
use snipsync_core::session::pyjson::{Value, loads};
use snipsync_core::session::{ReadError, Session, pyunicode, read_session, write_session};

const NOW: &str = "2026-12-10T09:00:00";

fn load() -> J {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/session.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn cases<'a>(data: &'a J, key: &str) -> &'a Vec<J> {
    let list = data[key].as_array().unwrap();
    assert!(!list.is_empty(), "{key} が空");
    list
}

fn f(v: &J) -> f64 {
    v.as_f64().unwrap()
}

fn s(v: &J) -> String {
    v.as_str().unwrap().into()
}

fn pairs(v: &J) -> Vec<(f64, f64)> {
    v.as_array().unwrap().iter().map(|p| (f(&p[0]), f(&p[1]))).collect()
}

fn seg(v: &J) -> Seg {
    let words = v[3].as_array().unwrap().iter().map(|w| Word {
        start: f(&w[0]),
        end: f(&w[1]),
        word: s(&w[2]),
    });
    Seg {
        start: f(&v[0]),
        end: f(&v[1]),
        text: s(&v[2]),
        words: words.collect(),
        no_speech_prob: f(&v[4]),
        avg_logprob: f(&v[5]),
    }
}

fn segs(v: &J) -> Vec<Seg> {
    v.as_array().unwrap().iter().map(seg).collect()
}

fn lang(v: &J) -> Lang {
    v.as_str().map(String::from)
}

// ── Unicode の表 ──────────────────────────────────────────────────────────────────────────
#[test]
fn unicode_tables_match_python() {
    let data = load();
    for (key, table) in [("isdigit", pyunicode::ISDIGIT), ("nonprintable", pyunicode::NONPRINTABLE)]
    {
        let want: Vec<(u32, u32)> = data["unicode"][key]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r[0].as_u64().unwrap() as u32, r[1].as_u64().unwrap() as u32))
            .collect();
        assert_eq!(table, want.as_slice(), "{key}");
    }
}

// ── セッション ────────────────────────────────────────────────────────────────────────────
fn input_bytes(case: &J) -> Vec<u8> {
    if let Some(text) = case["text"].as_str() {
        return text.as_bytes().to_vec();
    }
    let hex = case["hex"].as_str().unwrap();
    (0..hex.len()).step_by(2).map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap()).collect()
}

#[test]
fn sessions_are_read_like_python() {
    let data = load();
    for (i, case) in cases(&data["session"], "read").iter().enumerate() {
        let got = read_session(&input_bytes(case));
        let out = &case["out"];
        match out["error"].as_str() {
            Some("SessionError") => {
                assert_eq!(got, Err(ReadError::Session(s(&out["message"]))), "read #{i}: {case}")
            }
            Some("Decode") => {
                assert!(matches!(got, Err(ReadError::Decode(_))), "read #{i}: {got:?} {case}")
            }
            Some(kind) => assert_eq!(
                got.err(),
                Some(ReadError::Uncaught(match kind {
                    "TypeError" => "TypeError",
                    "OverflowError" => "OverflowError",
                    "RecursionError" => "RecursionError",
                    other => panic!("知らない例外 {other}"),
                })),
                "read #{i}"
            ),
            None => {
                let got = got.unwrap_or_else(|e| panic!("read #{i}: {e:?} {case}"));
                assert_eq!(got.title, s(&out["title"]), "title #{i}: {case}");
                assert_eq!(got.source, s(&out["source"]), "source #{i}: {case}");
                assert_eq!(got.saved_at, s(&out["saved_at"]), "saved_at #{i}: {case}");
                assert_eq!(write_session(&got, NOW), s(&out["written"]), "written #{i}: {case}");
            }
        }
    }
}

fn dict(text: &J) -> snipsync_core::session::pyjson::Dict {
    match loads(text.as_str().unwrap()).unwrap() {
        Value::Dict(d) => d,
        other => panic!("辞書ではない: {other:?}"),
    }
}

#[test]
fn sessions_are_written_like_python() {
    let data = load();
    for (i, case) in cases(&data["session"], "write").iter().enumerate() {
        let session = Session {
            title: s(&case["title"]),
            source: s(&case["source"]),
            settings: dict(&case["settings"]),
            editor: dict(&case["editor"]),
            saved_at: s(&case["saved_at"]),
            timeline: dict(&case["timeline"]),
        };
        assert_eq!(write_session(&session, NOW), s(&case["out"]), "write #{i}");
    }
}

// ── 抜けの埋め直し ────────────────────────────────────────────────────────────────────────
#[test]
fn gap_search_matches_python() {
    let data = &load()["gapfill"];
    for (i, case) in cases(data, "uncovered_speech").iter().enumerate() {
        let got =
            uncovered_speech(&pairs(&case["speech"]), &segs(&case["segments"]), f(&case["pad"]));
        assert_eq!(got, pairs(&case["out"]), "uncovered_speech #{i}");
    }
    for (i, case) in cases(data, "find_gaps").iter().enumerate() {
        let p = &case["params"];
        let got = find_gaps(
            &pairs(&case["speech"]),
            &segs(&case["segments"]),
            f(&case["total"]),
            f(&p[0]),
            f(&p[1]),
            f(&p[2]),
        );
        assert_eq!(got, pairs(&case["out"]), "find_gaps #{i}");
    }
    for (i, case) in cases(data, "split_pieces").iter().enumerate() {
        let got = split_pieces(f(&case["a"]), f(&case["b"]), &pairs(&case["speech"]));
        assert_eq!(got, pairs(&case["out"]), "split_pieces #{i}");
    }
}

#[test]
fn gaps_are_filled_like_python() {
    let data = &load()["gapfill"];
    for (i, case) in cases(data, "fill_gaps").iter().enumerate() {
        let calls = case["calls"].as_array().unwrap();
        let mut n = 0;
        let (merged, count, seconds) = fill_gaps::<()>(
            &segs(&case["segments"]),
            &pairs(&case["speech"]),
            f(&case["total"]),
            |a, b| {
                let call = calls.get(n).unwrap_or_else(|| panic!("fill_gaps #{i}: 呼び出しが多い"));
                assert_eq!((a, b), (f(&call["a"]), f(&call["b"])), "fill_gaps #{i} 呼び出し {n}");
                n += 1;
                Ok(segs(&call["raw"]))
            },
        )
        .unwrap();
        assert_eq!(n, calls.len(), "fill_gaps #{i}: 呼び出しの数");
        let out = &case["out"];
        assert_eq!(merged, segs(&out["merged"]), "fill_gaps #{i}");
        assert_eq!(count as u64, out["count"].as_u64().unwrap(), "fill_gaps #{i}");
        assert_eq!(seconds, f(&out["seconds"]), "fill_gaps #{i}");
    }
}

// ── 言語の混ざった録音 ────────────────────────────────────────────────────────────────────
#[test]
fn utterance_grouping_matches_python() {
    let data = &load()["mixedlang"];
    for (i, case) in cases(data, "chunk_ranges").iter().enumerate() {
        let p = &case["params"];
        let got = chunk_ranges(&pairs(&case["speech"]), f(&case["total"]), f(&p[0]), f(&p[1]));
        assert_eq!(got, pairs(&case["out"]), "chunk_ranges #{i}");
    }
    for (i, case) in cases(data, "not_before").iter().enumerate() {
        assert_eq!(
            not_before(&seg(&case["seg"]), f(&case["lead"])),
            seg(&case["out"]),
            "not_before #{i}"
        );
    }
    for (i, case) in cases(data, "shift").iter().enumerate() {
        assert_eq!(shift(&seg(&case["seg"]), f(&case["offset"])), seg(&case["out"]), "shift #{i}");
    }
    for (i, case) in cases(data, "main_languages").iter().enumerate() {
        let spoken: Vec<(Lang, f64)> =
            case["spoken"].as_array().unwrap().iter().map(|p| (lang(&p[0]), f(&p[1]))).collect();
        let mut got = main_languages(&spoken);
        got.sort();
        let want: Vec<Lang> = case["out"].as_array().unwrap().iter().map(lang).collect();
        assert_eq!(got, want, "main_languages #{i}");
    }
}

#[test]
fn mixed_recordings_are_transcribed_like_python() {
    let data = &load()["mixedlang"];
    for (i, case) in cases(data, "transcribe_mixed").iter().enumerate() {
        let calls = case["calls"].as_array().unwrap();
        let stops: Vec<bool> =
            case["stops"].as_array().unwrap().iter().map(|b| b.as_bool().unwrap()).collect();
        let mut n_call = 0usize;
        let mut n_stop = 0usize;
        let mut emitted = Vec::new();
        let info = transcribe_mixed::<()>(
            case["samples"].as_u64().unwrap() as usize,
            &pairs(&case["speech"]),
            |start, stop, language| {
                let n = n_call;
                let call =
                    calls.get(n).unwrap_or_else(|| panic!("transcribe_mixed #{i}: 呼び出しが多い"));
                let want = (
                    call["start"].as_u64().unwrap() as usize,
                    call["stop"].as_u64().unwrap() as usize,
                );
                assert_eq!((start, stop), want, "transcribe_mixed #{i} 呼び出し {n}");
                assert_eq!(
                    language,
                    call["language"].as_str(),
                    "transcribe_mixed #{i} 呼び出し {n} の言語"
                );
                n_call += 1;
                let probs = call["info"]["all_language_probs"]
                    .as_array()
                    .map(|ps| ps.iter().map(|p| (s(&p[0]), f(&p[1]))).collect())
                    .unwrap_or_default();
                Ok((
                    segs(&call["segs"]),
                    ChunkInfo {
                        language: lang(&call["info"]["language"]),
                        all_language_probs: probs,
                    },
                ))
            },
            || {
                n_stop += 1;
                stops.get(n_stop - 1).copied().unwrap_or(false)
            },
            |seg| {
                emitted.push(seg);
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(n_call, calls.len(), "transcribe_mixed #{i}: 呼び出しの数");
        assert!(
            stops.is_empty() || n_stop == stops.len(),
            "transcribe_mixed #{i}: 停止の確かめの数"
        );
        let out = &case["out"];
        assert_eq!(emitted, segs(&out["segs"]), "transcribe_mixed #{i}");
        assert_eq!(info.duration, f(&out["duration"]), "transcribe_mixed #{i}");
        assert_eq!(info.language, lang(&out["language"]), "transcribe_mixed #{i}");
        assert_eq!(
            info.language_probability,
            f(&out["language_probability"]),
            "transcribe_mixed #{i}"
        );
    }
}
