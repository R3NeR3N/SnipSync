//! Python 版が書き出した正解データ（`rust/golden/media.json`、`scripts/golden_media.py`）と、同じ値になるかを確かめる。
//! 波形・カット後の音声・fps の決め方は、ちょうど一致。読み込み（decode_mix・探査）は、同じ引数の ffmpeg で
//! 試験用のファイルを作り直して比べる。

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

use serde_json::Value;
use snipsync_core::Chunk;
use snipsync_media::audiocut::{render_cut_audio, write_wav};
use snipsync_media::decode::{audio_stream_count, decode_mix};
use snipsync_media::ffmpeg::Rational;
use snipsync_media::probe::{
    fps_from_rates, probe_duration, probe_fps, probe_resolution, probe_video_codec,
};
use snipsync_media::waveform::{chunk_regions, compute_peaks, preview_stats};

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/media.json");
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

fn opt_f(v: &Value) -> Option<f64> {
    if v.is_null() { None } else { Some(f(v)) }
}

fn u(v: &Value) -> usize {
    usize::try_from(v.as_u64().unwrap()).unwrap()
}

fn bytes_from_hex(s: &str) -> Vec<u8> {
    (0..s.len()).step_by(2).map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap()).collect()
}

fn f32s_from_hex(s: &str) -> Vec<f32> {
    bytes_from_hex(s).chunks(4).map(|b| f32::from_le_bytes(b.try_into().unwrap())).collect()
}

fn f32_bytes(values: &[f32]) -> Vec<u8> {
    values.iter().flat_map(|v| v.to_le_bytes()).collect()
}

fn fnv1a(data: &[u8]) -> String {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for &b in data {
        h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
    }
    format!("{h:016x}")
}

/// scripts/golden_media.py の `synth` と同じ式。
fn synth(n: usize, seed: u64) -> Vec<f32> {
    (0..n as u64)
        .map(|i| {
            let x = (i.wrapping_mul(2_654_435_761).wrapping_add(seed * 40503)) % (1 << 32);
            let v = ((x >> 16) as i64 - 32768) as f32 / 32768.0;
            let env = (i % 4096) as f32 / 4096.0;
            v * env
        })
        .collect()
}

fn samples(spec: &Value) -> Vec<f32> {
    if let Some(hex) = spec["hex"].as_str() {
        return f32s_from_hex(hex);
    }
    let s = spec["synth"].as_array().unwrap();
    synth(u(&s[0]), s[1].as_u64().unwrap())
}

fn chunks(v: &Value) -> Vec<Chunk> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| Chunk::new(c[0].as_i64().unwrap(), c[1].as_i64().unwrap(), f(&c[2])))
        .collect()
}

fn same_f32(a: &[f32], b: &[f32]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits() || x.is_nan() && y.is_nan())
}

fn rational(v: &Value) -> Rational {
    Rational::new(v[0].as_i64().unwrap() as i32, v[1].as_i64().unwrap() as i32)
}

#[test]
fn fps_is_chosen_like_python() {
    for (i, c) in cases("fps").iter().enumerate() {
        let got = fps_from_rates(rational(&c["avg"]), rational(&c["guessed"]));
        assert_eq!(got, opt_f(&c["fps"]), "fps {i}: {c}");
    }
}

#[test]
fn peaks_match_python() {
    for (i, c) in cases("peaks").iter().enumerate() {
        let got = compute_peaks(&samples(&c["samples"]), u(&c["bins"]));
        let want = f32s_from_hex(c["peaks"].as_str().unwrap());
        assert!(same_f32(&got, &want), "peaks {i}（bins {}）", c["bins"]);
    }
}

#[test]
fn regions_and_stats_match_python() {
    for (i, c) in cases("regions").iter().enumerate() {
        let (ch, fps) = (chunks(&c["chunks"]), f(&c["fps"]));
        let got: Vec<(f64, f64, &str)> =
            chunk_regions(&ch, fps).into_iter().map(|(a, b, k)| (a, b, k.as_str())).collect();
        let want: Vec<(f64, f64, &str)> = c["regions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (f(&r[0]), f(&r[1]), r[2].as_str().unwrap()))
            .collect();
        assert_eq!(got, want, "regions {i}");
        let s = preview_stats(&ch, fps);
        let w = &c["stats"];
        assert_eq!(
            (s.original, s.result, s.cuts, s.saved_pct),
            (f(&w[0]), f(&w[1]), u(&w[2]), f(&w[3])),
            "stats {i}"
        );
    }
}

#[test]
fn cut_audio_matches_python() {
    for (i, c) in cases("render").iter().enumerate() {
        let sr = u32::try_from(c["sr"].as_u64().unwrap()).unwrap();
        let got = render_cut_audio(&samples(&c["samples"]), &chunks(&c["chunks"]), f(&c["tb"]), sr);
        let out = &c["out"];
        if let Some(hex) = out["hex"].as_str() {
            assert!(same_f32(&got, &f32s_from_hex(hex)), "render {i}");
        } else {
            assert_eq!(got.len(), u(&out["len"]), "render {i} の長さ");
            assert_eq!(fnv1a(&f32_bytes(&got)), out["fnv"].as_str().unwrap(), "render {i} の中身");
        }
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("snipsync-golden-media-{name}-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn wav_bytes_match_python() {
    let dir = temp_dir("wav");
    for (i, c) in cases("wav").iter().enumerate() {
        let path = dir.join(format!("{i}.wav"));
        let sr = u32::try_from(c["sr"].as_u64().unwrap()).unwrap();
        write_wav(&path, &f32s_from_hex(c["samples"].as_str().unwrap()), sr).unwrap();
        let got = std::fs::read(&path).unwrap();
        assert_eq!(got, bytes_from_hex(c["bytes"].as_str().unwrap()), "wav {i}");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

fn ffmpeg_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.tools/ffmpeg/bin/ffmpeg.exe")
}

/// 正解データと同じ引数で、試験用のファイルを作り直す。同じファイルになったことも確かめる。
fn make_media(dir: &Path, c: &Value) -> PathBuf {
    let name = c["name"].as_str().unwrap();
    let out = dir.join(name);
    let args: Vec<&str> =
        c["args"].as_array().unwrap().iter().map(|a| a.as_str().unwrap()).collect();
    let status = Command::new(ffmpeg_exe())
        .args(["-hide_banner", "-loglevel", "error", "-y"])
        .args(&args)
        .arg(&out)
        .status()
        .unwrap();
    assert!(status.success(), "{name}: ffmpeg が失敗した");
    let bytes = std::fs::read(&out).unwrap();
    assert_eq!(
        fnv1a(&bytes),
        c["fnv"].as_str().unwrap(),
        "{name}: 正解データを作ったときと違うファイルになった"
    );
    out
}

#[test]
fn probes_match_python() {
    let dir = temp_dir("probe");
    for c in cases("media") {
        let path = make_media(&dir, c);
        let name = c["name"].as_str().unwrap();
        assert_eq!(probe_fps(&path), opt_f(&c["fps"]), "{name}: fps");
        assert_eq!(probe_duration(&path), opt_f(&c["duration"]), "{name}: 長さ");
        let res = c["resolution"]
            .as_array()
            .map(|r| (r[0].as_u64().unwrap() as u32, r[1].as_u64().unwrap() as u32));
        assert_eq!(probe_resolution(&path), res, "{name}: 解像度");
        assert_eq!(
            probe_video_codec(&path).as_deref(),
            c["video_codec"].as_str(),
            "{name}: 映像のコーデック名"
        );
        assert_eq!(audio_stream_count(&path).unwrap(), u(&c["audio_streams"]), "{name}: 音声の数");
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn decoded_mix_matches_python() {
    let dir = temp_dir("decode");
    let cancel = AtomicBool::new(false);
    for c in cases("media") {
        let path = make_media(&dir, c);
        let name = c["name"].as_str().unwrap();
        for (sr, want) in c["mix"].as_object().unwrap() {
            let got = decode_mix(&path, sr.parse().unwrap(), &cancel).unwrap();
            let want: Vec<i64> =
                want.as_array().unwrap().iter().map(|v| v.as_i64().unwrap()).collect();
            let got: Vec<i64> =
                got.iter().map(|v| (f64::from(*v) * 32768.0).round() as i64).collect();
            let diff = got.iter().zip(&want).map(|(a, b)| (a - b).abs()).max().unwrap_or(0);
            let differ = got.iter().zip(&want).filter(|(a, b)| a != b).count();
            // PyAV の FFmpeg（8.1.1）と版が違う（8.1.4）が、試したすべての形式で、ちょうど一致した（2026-12-10）。
            assert!(
                got == want,
                "{name} {sr}: 長さ {} / {}、違う値 {differ} 個、最大の差 {diff}",
                got.len(),
                want.len()
            );
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn decoding_stops_when_cancelled() {
    use snipsync_media::decode::{DecodeError, decode_track};
    let dir = temp_dir("cancel");
    let c = cases("media").iter().find(|c| c["name"] == "three_tracks.mkv").unwrap();
    let path = make_media(&dir, c);
    let cancel = AtomicBool::new(true);
    assert!(matches!(decode_mix(&path, 16_000, &cancel), Err(DecodeError::Cancelled)));
    assert!(matches!(decode_track(&path, 0, 16_000, &cancel), Err(DecodeError::Cancelled)));
    std::fs::remove_dir_all(&dir).unwrap();
}
