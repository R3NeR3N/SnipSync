//! Python 版が書き出した自動更新の正解データ（`rust/golden/updater.json`、`scripts/golden_updater.py`）と、
//! 同じ値になるかを確かめる。全件ちょうど一致。

use std::path::PathBuf;
use std::sync::LazyLock;

use serde_json::Value;
use snipsync_core::session::pyjson;
use snipsync_updater::findings::{ModelFinding, ModelsCheck, collect, notes_for, notes_shown};
use snipsync_updater::release::{
    Release, ReleaseError, UrlError, check_asset_url, clean_digest, release_from_json,
    release_from_json_with,
};
use snipsync_updater::state::{UpdateState, check_due};
use snipsync_updater::version::is_newer;
use snipsync_updater::{API_URL, CHECK_INTERVAL, NOTES_LIMIT, REPO, installer_name};

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/updater.json");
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

/// 正解データの値（serde_json）を、Python の json.loads と同じ値（pyjson）にする。
fn py(v: &Value) -> pyjson::Value {
    pyjson::loads(&serde_json::to_string(v).unwrap()).unwrap()
}

fn release_json(r: &Release) -> Value {
    serde_json::json!([r.version, r.tag, r.notes, r.page_url, r.asset_url, r.size, r.sha256])
}

#[test]
fn constants_match_python() {
    let app = s(&DATA["app_version"]);
    assert_eq!(app, "0.3.0");
    assert_eq!(s(&DATA["repo"]), REPO);
    assert_eq!(s(&DATA["api_url"]), API_URL);
    // Python 版の配布物（PyInstaller の単一 exe）。Rust 版は、その版の NSIS のインストーラーだけを選ぶ
    assert_eq!(s(&DATA["asset_name"]), "SnipSync.exe");
    assert_eq!(DATA["check_interval"].as_f64().unwrap(), CHECK_INTERVAL);
    assert_eq!(DATA["notes_limit"].as_u64().unwrap() as usize, NOTES_LIMIT);
}

#[test]
fn is_newer_matches_python_for_every_pair() {
    let data = &DATA["is_newer"];
    let versions: Vec<&str> = data["versions"].as_array().unwrap().iter().map(s).collect();
    let matrix = data["matrix"].as_array().unwrap();
    assert_eq!(matrix.len(), versions.len());
    let mut wrong = Vec::new();
    for (i, row) in matrix.iter().enumerate() {
        for (j, want) in s(row).chars().enumerate() {
            let got = is_newer(versions[i], versions[j]);
            if got != (want == '1') {
                wrong.push(format!("is_newer({:?}, {:?}) = {got}", versions[i], versions[j]));
            }
        }
    }
    let app = s(&DATA["app_version"]);
    for c in data["default_local"].as_array().unwrap() {
        let got = is_newer(s(&c["remote"]), app);
        if got != c["out"].as_bool().unwrap() {
            wrong.push(format!("is_newer({:?}) = {got}", s(&c["remote"])));
        }
    }
    assert!(wrong.is_empty(), "{} 件ちがう:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn clean_digest_matches_python() {
    for c in cases("clean_digest") {
        let want = c["out"].as_str();
        assert_eq!(clean_digest(Some(&py(&c["value"]))).as_deref(), want, "{}", c["value"]);
    }
    assert_eq!(clean_digest(None), None);
}

#[test]
fn check_asset_url_matches_python() {
    let mut wrong = Vec::new();
    for c in cases("check_asset_url") {
        let url = s(&c["url"]);
        let got = match check_asset_url(url) {
            Ok(()) => serde_json::json!("ok"),
            Err(UrlError::Unexpected(m)) => serde_json::json!({"error": "failed", "message": m}),
            Err(UrlError::Malformed) => serde_json::json!({"error": "exception"}),
        };
        if got != c["out"] {
            wrong.push(format!("{url:?}: {got} / Python {}", c["out"]));
        }
    }
    assert!(wrong.is_empty(), "{} 件ちがう:\n{}", wrong.len(), wrong.join("\n"));
}

/// Rust 版の更新は、Python 版の配布物（`SnipSync.exe`）を、どの版でも選ばない（名前が重ならない）。
#[test]
fn rust_never_picks_the_python_asset() {
    let python = s(&DATA["asset_name"]);
    for v in DATA["is_newer"]["versions"].as_array().unwrap().iter().map(s) {
        assert_ne!(installer_name(v), python, "{v:?}");
    }
    // 本物の返事（v0.2.0、SnipSync.exe だけが付いている）からは、取得先を作らない
    let sample = include_str!("../../../golden/updater_release_sample.json");
    let r = release_from_json(sample).unwrap();
    assert_eq!((r.asset_url, r.size, r.sha256), (None, 0, None));
}

/// asset の選び方のほか（tag・説明文・ページ・大きさ・digest・壊れた返事の扱い）は Python 版と同じ。
/// Python 版の名前を渡して、正解データと全件ちょうど一致を確かめる。
#[test]
fn parse_release_matches_python() {
    let python = s(&DATA["asset_name"]).to_string();
    let python_name = move |_: &str| python.clone();
    let mut wrong = Vec::new();
    for c in cases("parse_release") {
        let text = s(&c["text"]);
        let got = match release_from_json_with(text, &python_name) {
            Ok(r) => release_json(&r),
            Err(ReleaseError::Unexpected) => serde_json::json!({"error": "unexpected"}),
            Err(ReleaseError::Malformed(_)) => serde_json::json!({"error": "exception"}),
        };
        if got != c["out"] {
            wrong.push(format!("{text:.300}\n  Rust {got}\n  Python {}", c["out"]));
        }
    }
    assert!(wrong.is_empty(), "{} 件ちがう:\n{}", wrong.len(), wrong.join("\n"));
}

/// 設定のファイルの中身（null は、ファイルが無い）。
fn state_file(v: &Value) -> Option<Vec<u8>> {
    match v {
        Value::Null => None,
        Value::String(t) => Some(t.as_bytes().to_vec()),
        Value::Object(o) => {
            let hex = o["bytes_hex"].as_str().unwrap();
            Some(
                (0..hex.len())
                    .step_by(2)
                    .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
                    .collect(),
            )
        }
        other => panic!("{other}"),
    }
}

#[test]
fn state_file_is_read_and_written_like_python() {
    for c in cases("state_roundtrip") {
        let state = UpdateState::from_file(state_file(&c["file"]).as_deref());
        assert_eq!(state.to_text(), s(&c["saved"]), "{}", c["file"]);
    }
}

#[test]
fn check_due_matches_python() {
    for c in cases("check_due") {
        let state = UpdateState::from_file(state_file(&c["file"]).as_deref());
        let now = c["now"].as_f64().unwrap();
        assert_eq!(check_due(&state, now), c["out"].as_bool().unwrap(), "{} now={now}", c["file"]);
    }
}

fn release_of(v: &Value) -> Release {
    Release {
        version: s(&v[0]).into(),
        tag: s(&v[1]).into(),
        notes: s(&v[2]).into(),
        page_url: s(&v[3]).into(),
        asset_url: v[4].as_str().map(String::from),
        size: v[5].as_i64().unwrap(),
        sha256: v[6].as_str().map(String::from),
    }
}

#[test]
fn collect_matches_python() {
    let app = s(&DATA["app_version"]);
    for c in cases("collect") {
        let st = &c["state"];
        let state = UpdateState {
            check_enabled: st["check_enabled"].as_bool().unwrap(),
            last_check: st["last_check"].as_f64().unwrap(),
            skip_version: s(&st["skip_version"]).into(),
            skip_models: match py(&st["skip_models"]) {
                pyjson::Value::Dict(d) => d,
                other => panic!("{other:?}"),
            },
        };
        let fetch = || match c["fetch"].get("error") {
            Some(e) => Err(s(e).to_string()),
            None => Ok(release_of(&c["fetch"]["release"])),
        };
        let m = &c["models"];
        let models = || ModelsCheck {
            updates: m["updates"]
                .as_array()
                .unwrap()
                .iter()
                .map(|u| ModelFinding {
                    key: s(&u[0]).into(),
                    remote: s(&u[1]).into(),
                    size: u[2].as_u64().unwrap(),
                })
                .collect(),
            checked: m["checked"].as_u64().unwrap() as usize,
            failed: m["failed"].as_u64().unwrap() as usize,
        };
        let f = collect(&state, c["manual"].as_bool().unwrap(), app, fetch, models);
        let got = serde_json::json!({
            "release": f.release.as_ref().map(release_json),
            "latest": f.latest,
            "app_error": f.app_error,
            "model_updates": f.model_updates.iter().map(|u| serde_json::json!([u.key, u.remote, u.size])).collect::<Vec<_>>(),
            "models_checked": f.models_checked,
            "models_failed": f.models_failed,
            "has_news": f.has_news(),
        });
        assert_eq!(got, c["out"], "{c}");
    }
}

#[test]
fn notes_match_python() {
    let mut wrong = Vec::new();
    for c in cases("notes") {
        let (text, lang) = (s(&c["text"]), s(&c["lang"]));
        let out = notes_for(text, lang);
        let shown = notes_shown(text, "v9.9.9", lang);
        if out != s(&c["out"]) || shown != s(&c["shown"]) {
            wrong.push(format!("{text:?} ({lang})\n  Rust {out:?}\n  Python {:?}", s(&c["out"])));
        }
    }
    assert!(wrong.is_empty(), "{} 件ちがう:\n{}", wrong.len(), wrong.join("\n"));
}
