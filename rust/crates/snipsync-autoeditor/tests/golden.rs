//! Python 版が書き出した正解データ（`rust/golden/autoeditor.json`、`scripts/golden_autoeditor.py`）と、
//! ちょうど同じになるかを確かめる。

use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use serde_json::Value;
use snipsync_autoeditor::LogLevel;
use snipsync_autoeditor::aebin::{
    AE_VERSION, ASSETS, BUNDLED_NAME, RELEASE, arch_of, asset_for, bin_dir_from, cached_path_in,
    sha256_of,
};
use snipsync_autoeditor::commands::*;
use snipsync_autoeditor::run::{CREATE_NEW_PROCESS_GROUP, LineSplitter, classify};

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/autoeditor.json");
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

fn p(v: &Value) -> &Path {
    Path::new(s(v))
}

/// 数（無限大・非数は文字列で書いてある）。
fn f(v: &Value) -> f64 {
    match v {
        Value::String(t) => match t.as_str() {
            "inf" => f64::INFINITY,
            "-inf" => f64::NEG_INFINITY,
            "nan" => f64::NAN,
            _ => panic!("数でない: {t}"),
        },
        _ => v.as_f64().unwrap_or_else(|| panic!("数でない: {v}")),
    }
}

fn opt_f(v: &Value) -> Option<f64> {
    (!v.is_null()).then(|| f(v))
}

fn opt_s(v: &Value) -> Option<&str> {
    (!v.is_null()).then(|| s(v))
}

fn strs(v: &Value) -> Vec<String> {
    v.as_array().unwrap().iter().map(|x| s(x).to_string()).collect()
}

#[test]
fn constants() {
    let c = &DATA["constants"];
    assert_eq!(s(&c["ae_version"]), AE_VERSION);
    assert_eq!(s(&c["release"]), RELEASE);
    for (arch, name, sha) in ASSETS {
        assert_eq!(strs(&c["assets"][arch]), [name, sha]);
    }
    assert_eq!(c["assets"].as_object().unwrap().len(), ASSETS.len());
    assert_eq!(s(&c["bundled_name"]), BUNDLED_NAME);
    assert_eq!(strs(&c["audio_exts"]), AUDIO_EXTS);
    assert_eq!(strs(&c["video_exts"]), VIDEO_EXTS);
    let mut media: Vec<&str> = AUDIO_EXTS.iter().chain(&VIDEO_EXTS).copied().collect();
    media.sort();
    assert_eq!(strs(&c["media_exts"]), media);
    assert_eq!(strs(&c["audio_render_exts"]), AUDIO_RENDER_EXTS);
    let max = &c["unlicensed_render_max"];
    assert_eq!((max[0].as_u64().unwrap(), max[1].as_u64().unwrap()), (3200, 1800));
    assert_eq!(UNLICENSED_RENDER_MAX, (3200, 1800));
    assert_eq!(s(&c["export_media"]), EXPORT_MEDIA);
    assert_eq!(c["audio_only_timebase"].as_u64().unwrap(), u64::from(AUDIO_ONLY_TIMEBASE));
    assert_eq!(f(&c["cut_speed"]), CUT_SPEED);
    assert_eq!(c["create_no_window"].as_u64().unwrap(), u64::from(CREATE_NO_WINDOW));
    assert_eq!(
        c["create_new_process_group"].as_u64().unwrap(),
        u64::from(CREATE_NEW_PROCESS_GROUP)
    );
    assert_eq!(strs(&c["video_profile_exts"]), VIDEO_PROFILE_EXTS);
}

#[test]
fn arch_and_asset() {
    for c in cases("arch") {
        let arch = arch_of(s(&c[0]));
        assert_eq!(arch, s(&c[1]), "{c}");
        let a = asset_for(arch);
        assert_eq!([a.name, a.url.as_str(), a.sha256], [s(&c[2][0]), s(&c[2][1]), s(&c[2][2])]);
    }
}

#[test]
fn bin_dir_and_cached_path() {
    for c in cases("bin_dir") {
        let appdata = c[0].as_str().map(OsStr::new);
        let dir = bin_dir_from(appdata, p(&c[1]));
        assert_eq!(dir, PathBuf::from(s(&c[2])), "{c}");
        assert_eq!(cached_path_in(&dir), PathBuf::from(s(&c[3])), "{c}");
    }
}

#[test]
fn sha256_of_files() {
    let tmp = std::env::temp_dir().join(format!("snipsync-golden-sha-{}.bin", std::process::id()));
    for c in cases("sha256") {
        let (n, seed) = (c[0].as_u64().unwrap() as usize, c[1].as_u64().unwrap() as usize);
        let blob: Vec<u8> = (0..n).map(|i| ((i * 31 + seed * 7 + (i >> 8)) % 256) as u8).collect();
        std::fs::write(&tmp, blob).unwrap();
        assert_eq!(sha256_of(&tmp).unwrap(), s(&c[2]), "{c}");
    }
    let _ = std::fs::remove_file(&tmp);
}

#[test]
fn audio_only() {
    for c in cases("is_audio_only") {
        assert_eq!(is_audio_only(p(&c[0])), c[1].as_bool().unwrap(), "{c}");
    }
}

#[test]
fn timebase() {
    for c in cases("format_timebase") {
        assert_eq!(format_timebase(f(&c[0])), s(&c[1]), "{c}");
    }
}

#[test]
fn edit_args_match() {
    for c in cases("edit_args") {
        assert_eq!(edit_args(f(&c[0]), f(&c[1]), opt_f(&c[2])), strs(&c[3]), "{c}");
    }
}

#[test]
fn media_video_args_and_tail() {
    for c in cases("media_video_args") {
        assert_eq!(media_video_args(p(&c[0]), opt_s(&c[1])), strs(&c[2]), "{c}");
    }
    for c in cases("tail") {
        assert_eq!(to_strings(&tail(p(&c[0]))), strs(&c[1]), "{c}");
    }
}

#[test]
fn commands() {
    for c in cases("cut_cmd") {
        let cmd = build_cut_cmd(
            p(&c[0]),
            p(&c[1]),
            f(&c[2]),
            f(&c[3]),
            s(&c[4]),
            p(&c[5]),
            opt_f(&c[6]),
            opt_s(&c[7]),
        );
        assert_eq!(to_strings(&cmd), strs(&c[8]), "{c}");
    }
    for c in cases("extract_wav_cmd") {
        let cmd =
            build_extract_wav_cmd(p(&c[0]), p(&c[1]), f(&c[2]), f(&c[3]), p(&c[4]), opt_f(&c[5]));
        assert_eq!(to_strings(&cmd), strs(&c[6]), "{c}");
    }
    for c in cases("v1_export_cmd") {
        let cmd = build_v1_export_cmd(
            p(&c[0]),
            p(&c[1]),
            f(&c[2]),
            f(&c[3]),
            p(&c[4]),
            f(&c[5]),
            opt_f(&c[6]),
        );
        assert_eq!(to_strings(&cmd), strs(&c[7]), "{c}");
    }
    for c in cases("cut_cmd_from_chunks") {
        let cmd = build_cut_cmd_from_chunks(
            p(&c[0]),
            p(&c[1]),
            s(&c[2]),
            p(&c[3]),
            opt_f(&c[4]),
            opt_s(&c[5]),
        );
        assert_eq!(to_strings(&cmd), strs(&c[6]), "{c}");
    }
    for c in cases("extract_wav_cmd_from_chunks") {
        let cmd = build_extract_wav_cmd_from_chunks(p(&c[0]), p(&c[1]), p(&c[2]), opt_f(&c[3]));
        assert_eq!(to_strings(&cmd), strs(&c[4]), "{c}");
    }
}

#[test]
fn render_limit() {
    for c in cases("render_limit") {
        let res =
            c[0].as_array().map(|r| (r[0].as_u64().unwrap() as u32, r[1].as_u64().unwrap() as u32));
        assert_eq!(exceeds_unlicensed_render_limit(res), c[1].as_bool().unwrap(), "{c}");
    }
}

fn level_name(level: LogLevel) -> Option<&'static str> {
    match level {
        LogLevel::Info => None,
        LogLevel::Muted => Some("muted"),
        LogLevel::Warn => Some("warn"),
        LogLevel::Error => Some("error"),
    }
}

/// 出力のバイト列を、chunk バイトずつ読んだときのログ。どの区切り方でも、Python 版と同じになるはず。
fn logs_of(data: &[u8], chunk: usize) -> Vec<(String, Option<&'static str>)> {
    let mut splitter = LineSplitter::default();
    let mut lines = Vec::new();
    for part in data.chunks(chunk.max(1)) {
        lines.extend(splitter.push(part));
    }
    lines.extend(splitter.finish());
    lines
        .iter()
        .filter_map(|l| classify(l).map(|(t, lv)| (t.to_string(), level_name(lv))))
        .collect()
}

#[test]
fn follow_lines_and_levels() {
    for c in cases("follow") {
        let hex = s(&c[0]).as_bytes();
        let data: Vec<u8> = hex
            .chunks(2)
            .map(|b| u8::from_str_radix(std::str::from_utf8(b).unwrap(), 16).unwrap())
            .collect();
        let want: Vec<(String, Option<&str>)> = c[2]
            .as_array()
            .unwrap()
            .iter()
            .map(|l| (s(&l[0]).to_string(), l[1].as_str()))
            .collect();
        for chunk in [1, 2, 3, 7, 8192] {
            assert_eq!(logs_of(&data, chunk), want, "{} バイトずつ: {c}", chunk);
        }
    }
}
