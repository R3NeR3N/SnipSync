//! Python 版が書き出した清書（LLM）の正解データ（`rust/golden/polish.json`、`scripts/golden_polish.py`）と、
//! 同じ値になるかを確かめる。

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::sync::LazyLock;

use serde_json::Value;
use snipsync_core::polish::{
    HttpRequest, Line, LocalLlm, PolishError, acceptable, apply_to_passages, build_user_message,
    guide_links, is_local_endpoint, lines_from_passages, merge_result, parse_completion,
    parse_models, parse_response, paste_set, polish_local, settings_from_text, settings_to_json,
    split_chunks,
};
use snipsync_core::session::pyjson::py_str;
use snipsync_core::transcript::Passage;

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/polish.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
});

fn cases(key: &str) -> &'static Vec<Value> {
    let list = DATA[key].as_array().unwrap_or_else(|| panic!("{key} が無い"));
    assert!(!list.is_empty(), "{key} が空");
    list
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap()
}

fn arr(v: &Value) -> &Vec<Value> {
    v.as_array().unwrap()
}

fn usize_of(v: &Value) -> usize {
    v.as_u64().unwrap() as usize
}

fn lines(v: &Value) -> Vec<Line> {
    arr(v)
        .iter()
        .map(|l| Line {
            id: l[0].as_i64().unwrap(),
            label: s(&l[1]).into(),
            start: l[2].as_f64().unwrap(),
            text: s(&l[3]).into(),
        })
        .collect()
}

fn passages(v: &Value) -> Vec<Passage> {
    arr(v)
        .iter()
        .map(|p| Passage {
            speaker: p[0].as_i64(),
            start: p[1].as_f64().unwrap(),
            end: p[2].as_f64().unwrap(),
            paras: arr(&p[3]).iter().map(|x| (x[0].as_f64().unwrap(), s(&x[1]).into())).collect(),
        })
        .collect()
}

/// [[番号, 文], ...] → 番号 → 文。
fn texts(v: &Value) -> BTreeMap<i64, String> {
    arr(v).iter().map(|p| (p[0].as_i64().unwrap(), s(&p[1]).to_string())).collect()
}

fn hex(v: &Value) -> Vec<u8> {
    let h = s(v).as_bytes();
    h.chunks(2).map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap()).collect()
}

/// 失敗の種類を、正解データの書き方（{"error": "failed" | "cancelled" | "exception"}）にする。
fn error_kind(e: &PolishError) -> &'static str {
    match e {
        PolishError::Failed(_) => "failed",
        PolishError::Cancelled => "cancelled",
        PolishError::PyException(_) => "exception",
    }
}

fn request(v: &Value) -> HttpRequest {
    HttpRequest {
        method: if s(&v[0]) == "POST" { "POST" } else { "GET" },
        url: s(&v[1]).into(),
        headers: arr(&v[2])
            .iter()
            .map(|h| {
                let name = match s(&h[0]) {
                    "Content-type" => "Content-type",
                    "User-agent" => "User-agent",
                    other => panic!("知らないヘッダー {other}"),
                };
                (name, s(&h[1]).to_string())
            })
            .collect(),
        body: v[3].as_str().map(str::to_string),
    }
}

#[test]
fn lines_are_one_per_paragraph() {
    for c in cases("lines_from_passages") {
        let names: HashMap<i64, String> = c["names"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, v)| (k.parse().unwrap(), s(v).to_string()))
            .collect();
        let got = lines_from_passages(&passages(&c["passages"]), |sp| {
            names.get(&sp).cloned().unwrap_or_else(|| format!("話者{}", sp + 1))
        });
        assert_eq!(got, lines(&c["out"]), "{c}");
    }
}

#[test]
fn chunks_and_user_messages_match_python() {
    for c in cases("split_chunks") {
        let ls = lines(&c["lines"]);
        let chunks = split_chunks(&ls, usize_of(&c["max_chars"]), usize_of(&c["context"]));
        let got: Vec<(Vec<i64>, Vec<i64>)> = chunks
            .iter()
            .map(|ch| {
                (ch.context.iter().map(|l| l.id).collect(), ch.lines.iter().map(|l| l.id).collect())
            })
            .collect();
        let want: Vec<(Vec<i64>, Vec<i64>)> = arr(&c["out"])
            .iter()
            .map(|p| {
                let ids = |v: &Value| arr(v).iter().map(|x| x.as_i64().unwrap()).collect();
                (ids(&p[0]), ids(&p[1]))
            })
            .collect();
        assert_eq!(got, want, "{c}");
        for m in arr(&c["messages"]) {
            let lang = s(&m[0]);
            let msgs: Vec<String> = chunks.iter().map(|ch| build_user_message(ch, lang)).collect();
            let want: Vec<&str> = arr(&m[1]).iter().map(s).collect();
            assert_eq!(msgs, want, "{lang} {c}");
        }
    }
}

#[test]
fn replies_are_read_like_python() {
    let mut errors = 0;
    for c in cases("parse_response") {
        let wanted: Vec<i64> = arr(&c["wanted"]).iter().map(|x| x.as_i64().unwrap()).collect();
        let got = parse_response(s(&c["text"]), &wanted);
        if c["out"].is_object() {
            assert!(matches!(got, Err(PolishError::PyException(_))), "{got:?} {}", c["text"]);
            errors += 1;
        } else {
            assert_eq!(got.unwrap(), texts(&c["out"]), "{}", c["text"]);
        }
    }
    assert!(errors >= 2, "4300 桁を超える番号の見本が無い");
}

#[test]
fn acceptable_matches_python() {
    for c in cases("acceptable") {
        assert_eq!(
            acceptable(s(&c["original"]), s(&c["fixed"])),
            c["out"].as_bool().unwrap(),
            "{c}"
        );
    }
}

#[test]
fn merge_result_matches_python() {
    for c in cases("merge_result") {
        let (ok, bad) = merge_result(&lines(&c["lines"]), &texts(&c["raw"]));
        assert_eq!(ok, texts(&c["accepted"]), "{c}");
        assert_eq!(bad, usize_of(&c["fallback"]), "{c}");
    }
}

#[test]
fn polish_local_sends_the_same_requests_and_collects_the_same_lines() {
    let mut kinds = BTreeMap::new();
    for c in cases("polish_local") {
        let ls = lines(&c["lines"]);
        let replies = arr(&c["replies"]);
        let mut calls: Vec<(String, String)> = Vec::new();
        let mut progress: Vec<(usize, usize)> = Vec::new();
        let mut asked = 0;
        let stop_at = c["stop_at"].as_u64().map(|x| x as usize);
        let got = polish_local(
            &ls,
            |system, user| {
                calls.push((system.into(), user.into()));
                match replies[calls.len() - 1].as_str() {
                    Some(r) => Ok(r.to_string()),
                    None => Err(PolishError::Failed("HTTP 500".into())),
                }
            },
            s(&c["lang"]),
            usize_of(&c["max_chars"]),
            |d, t| progress.push((d, t)),
            || {
                asked += 1;
                Some(asked - 1) == stop_at
            },
        );
        let want_calls: Vec<(String, String)> =
            arr(&c["calls"]).iter().map(|p| (s(&p[0]).into(), s(&p[1]).into())).collect();
        assert_eq!(calls, want_calls, "{c}");
        let want_progress: Vec<(usize, usize)> =
            arr(&c["progress"]).iter().map(|p| (usize_of(&p[0]), usize_of(&p[1]))).collect();
        assert_eq!(progress, want_progress, "{c}");
        let out = &c["out"];
        match got {
            Ok(r) => {
                assert_eq!(r.texts, texts(&out["texts"]), "{c}");
                assert_eq!(r.fallbacks, usize_of(&out["fallbacks"]), "{c}");
                assert_eq!(r.chunks, usize_of(&out["chunks"]), "{c}");
                *kinds.entry("ok").or_insert(0) += 1;
            }
            Err(e) => {
                assert_eq!(error_kind(&e), s(&out["error"]), "{c}");
                if let PolishError::Failed(msg) = &e {
                    assert_eq!(msg, s(&out["message"]));
                }
                *kinds.entry(error_kind(&e)).or_insert(0) += 1;
            }
        }
    }
    assert!(kinds.len() == 3, "成功・失敗・停止の見本がそろっていない: {kinds:?}");
}

#[test]
fn fixed_lines_go_back_into_the_passages() {
    for c in cases("apply_to_passages") {
        let got =
            apply_to_passages(&passages(&c["passages"]), &lines(&c["lines"]), &texts(&c["texts"]));
        assert_eq!(got, passages(&c["out"]), "{c}");
    }
}

#[test]
fn only_local_endpoints_are_allowed() {
    for c in cases("is_local_endpoint") {
        let got = is_local_endpoint(s(&c["url"]));
        match c["out"].as_bool() {
            Some(want) => assert_eq!(got, Ok(want), "{:?}", c["url"]),
            None => {
                assert!(matches!(got, Err(PolishError::PyException(_))), "{:?} {got:?}", c["url"])
            }
        }
    }
}

#[test]
fn requests_to_the_local_llm_match_python() {
    for c in cases("local_llm") {
        let out = &c["out"];
        let got = LocalLlm::new(s(&c["endpoint"]), s(&c["model"]));
        if let Some(kind) = out["error"].as_str() {
            let e = got.expect_err(&c.to_string());
            assert_eq!(error_kind(&e), kind, "{c}");
            if let PolishError::Failed(msg) = &e {
                assert_eq!(msg, s(&out["message"]));
            }
            continue;
        }
        let llm = got.unwrap();
        assert_eq!(llm.endpoint, s(&out["endpoint"]));
        assert_eq!(llm.model, s(&out["model"]));
        let version = s(&c["version"]);
        assert_eq!(llm.models_request(version), request(&out["models"]), "{c}");
        assert_eq!(
            llm.complete_request(s(&c["system"]), s(&c["user"]), version),
            request(&out["complete"]),
            "{c}"
        );
    }
}

#[test]
fn reply_bodies_are_read_like_python() {
    for c in cases("parse_models") {
        let got = parse_models(&hex(&c["hex"]));
        match c["out"].as_array() {
            Some(names) => assert_eq!(got.unwrap(), names.iter().map(s).collect::<Vec<_>>(), "{c}"),
            None => assert_eq!(error_kind(&got.unwrap_err()), s(&c["out"]["error"]), "{c}"),
        }
    }
    for c in cases("parse_completion") {
        let got = parse_completion(&hex(&c["hex"]));
        match c["out"].as_str() {
            Some(text) => assert_eq!(got.unwrap(), text, "{c}"),
            None => assert_eq!(error_kind(&got.unwrap_err()), s(&c["out"]["error"]), "{c}"),
        }
    }
}

#[test]
fn paste_files_match_python() {
    for c in cases("paste_set") {
        let got = paste_set(&lines(&c["lines"]), s(&c["lang"]), usize_of(&c["max_chars"]));
        let want: Vec<(String, String)> =
            arr(&c["out"]).iter().map(|p| (s(&p[0]).into(), s(&p[1]).into())).collect();
        assert_eq!(got, want, "{c}");
    }
}

#[test]
fn guide_links_match_python() {
    for c in cases("guide_links") {
        let got: Vec<(String, String)> =
            guide_links(s(&c["lang"])).into_iter().map(|(k, v)| (k.into(), v)).collect();
        let want: Vec<(String, String)> =
            arr(&c["out"]).iter().map(|p| (s(&p[0]).into(), s(&p[1]).into())).collect();
        assert_eq!(got, want);
    }
}

#[test]
fn settings_are_checked_and_written_like_python() {
    for c in cases("load_settings") {
        let got = settings_from_text(s(&c["text"]));
        match c["out"].as_array() {
            Some(want) => {
                let st = got.unwrap();
                assert_eq!(
                    [st.mode.as_str(), &st.endpoint, &st.model, &py_str(&st.chunk)],
                    [s(&want[0]), s(&want[1]), s(&want[2]), s(&want[3])],
                    "{c}"
                );
            }
            None => assert!(matches!(got, Err(PolishError::PyException(_))), "{c}"),
        }
    }
    let saved = cases("save_settings");
    let loaded: Vec<&Value> =
        cases("load_settings").iter().filter(|c| c["out"].is_array()).collect();
    assert_eq!(saved.len(), loaded.len());
    for (c, l) in saved.iter().zip(loaded) {
        let st = settings_from_text(s(&l["text"])).unwrap();
        assert_eq!(settings_to_json(&st), s(&c["out"]), "{c}");
    }
}
