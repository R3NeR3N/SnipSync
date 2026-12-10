//! Python 版が書き出した正解データ（`rust/golden/diarize.json`、`scripts/golden_diarize.py`）と、同じ値になるかを
//! 確かめる。声の特徴のベクトル（embed_plan の vectors）だけ 1e-6 の幅、ほかはちょうど一致。

use std::path::PathBuf;
use std::sync::LazyLock;

use serde_json::Value;
use snipsync_core::Chunk;
use snipsync_diarize::diarize::{
    Embedder, Turn, label_embeddings_with, merge_similar_small_labels, worker_threads_for,
};
use snipsync_diarize::vad::{
    min_silence_samples, pad_speeches, raw_from_sherpa, speech_to_chunks, write_v1,
};

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/diarize.json");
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

fn i(v: &Value) -> i64 {
    v.as_i64().unwrap()
}

fn f32s_from_hex(s: &str) -> Vec<f32> {
    (0..s.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&s[i..i + 2], 16).unwrap())
        .collect::<Vec<u8>>()
        .chunks(4)
        .map(|b| f32::from_le_bytes(b.try_into().unwrap()))
        .collect()
}

fn chunks_of(v: &Value) -> Vec<Chunk> {
    v.as_array().unwrap().iter().map(|c| Chunk::new(i(&c[0]), i(&c[1]), f(&c[2]))).collect()
}

fn pairs(v: &Value) -> Vec<(i64, i64)> {
    v.as_array().unwrap().iter().map(|p| (i(&p[0]), i(&p[1]))).collect()
}

fn turns_of(v: &Value) -> Vec<Turn> {
    v.as_array().unwrap().iter().map(|t| (f(&t[0]), f(&t[1]), i(&t[2]))).collect()
}

fn vectors_of(v: &Value) -> Vec<(i64, Vec<f32>)> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|p| (i(&p[0]), f32s_from_hex(p[1].as_str().unwrap())))
        .collect()
}

#[test]
fn speech_to_chunks_matches_python() {
    let list = cases("speech_to_chunks");
    let mut nonempty = 0;
    for (n, c) in list.iter().enumerate() {
        let ranges: Vec<(f64, f64)> =
            c["ranges"].as_array().unwrap().iter().map(|r| (f(&r[0]), f(&r[1]))).collect();
        let silent = if c["silent_speed"].is_null() { None } else { Some(f(&c["silent_speed"])) };
        let got = speech_to_chunks(
            &ranges,
            f(&c["total"]),
            f(&c["fps"]),
            f(&c["margin"]),
            f(&c["min_cut"]),
            silent,
        );
        let want = chunks_of(&c["chunks"]);
        assert_eq!(got, want, "{n}: {c}");
        nonempty += usize::from(!want.is_empty());
    }
    assert!(nonempty > list.len() / 2, "区間のある例が少なすぎる: {nonempty}");
}

/// sherpa-onnx 2.0.4 の `SileroVadModel::IsSpeech` と `VoiceActivityDetector::AcceptWaveform`・`Flush`
/// （sherpa-onnx/csrc/silero-vad-model.cc・voice-activity-detector.cc）を、確率の並びで真似る。
/// 1 回の AcceptWaveform に 1 窓（Rust 版の流し方）。区間は先頭に 64 を足した位置。
fn sherpa_segments(probs: &[f32], threshold: f32, min_silence: i64) -> (Vec<(i64, i64)>, i64) {
    const SHIFT: i64 = 512;
    const SIZE: i64 = 576;
    let neg = (threshold - 0.15_f32).max(0.01_f32);
    let (mut triggered, mut temp_start, mut temp_end, mut current) = (false, 0_i64, 0_i64, 0_i64);
    let mut is_speech = |prob: f32| -> bool {
        current += SHIFT;
        if prob > threshold && temp_end != 0 {
            temp_end = 0;
        }
        if prob > threshold && temp_start == 0 {
            temp_start = current;
            return false;
        }
        if prob > threshold && temp_start != 0 && !triggered {
            // min_speech_duration = 0
            triggered = true;
            return true;
        }
        if prob < threshold && !triggered {
            temp_start = 0;
            temp_end = 0;
            return false;
        }
        if prob > neg && triggered {
            return true;
        }
        if prob > threshold && !triggered {
            triggered = true;
            return true;
        }
        if prob < threshold && triggered {
            if temp_end == 0 {
                temp_end = current;
            }
            if current - temp_end < min_silence {
                return true;
            }
            temp_start = 0;
            temp_end = 0;
            triggered = false;
            return false;
        }
        false
    };
    let (mut head, mut tail, mut start) = (0_i64, 0_i64, -1_i64);
    let mut segments = Vec::new();
    for &p in probs {
        tail += SHIFT;
        if is_speech(p) {
            if start == -1 {
                start = (tail - 2 * SIZE).max(head);
            }
        } else {
            if start != -1 && tail > head {
                let end = tail - min_silence;
                segments.push((start, end));
                head = end;
            }
            if start == -1 {
                head += (tail - 2 * SIZE - head).max(0);
            }
            start = -1;
        }
    }
    let fed = tail + (SIZE - SHIFT); // 最後の窓の後ろの 64（flush で足される）
    if start != -1 && fed > start {
        segments.push((start, fed));
    }
    (segments, fed)
}

/// faster-whisper の区間の終わり（無音が始まった窓 k の頭）から、sherpa-onnx が終わりと決める窓までの遅れ（窓の数）。
///
/// どちらも、無音が始まってから min_silence が過ぎたあとの、最初の「neg_threshold 以下の窓」で終わりと決める。
/// sherpa-onnx は終わりを「決めた窓の後ろ − min_silence」に置くので、決めた窓が k + m（512m ≧ min_silence と
/// なる最小の m）より遅れると、その分だけ終わりが後ろへずれる。遅れるのは、k + m の窓の確率が
/// neg_threshold と閾値の間にあるとき（息・雑音）。faster-whisper は無音が始まった窓を覚えているので、ずれない。
fn stop_delay(probs: &[f32], threshold: f32, ms: i64, fw_end: i64) -> i64 {
    let neg = (threshold - 0.15_f32).max(0.01_f32);
    let k = fw_end / 512;
    let m = (ms + 511) / 512;
    let first = (k + m) as usize;
    let stop = (first..probs.len()).find(|&i| probs[i] <= neg).expect("終わりを決めた窓がある");
    (stop - first) as i64
}

#[test]
fn vad_edges_match_faster_whisper() {
    let list = cases("vad_windows");
    let (mut segments, mut padded_changed, mut delayed, mut max_delay) = (0, 0, 0, 0);
    for (n, c) in list.iter().enumerate() {
        let probs = f32s_from_hex(c["probs"].as_str().unwrap());
        let audio_len = i(&c["audio_len"]);
        let threshold = f(&c["threshold"]) as f32;
        let ms = min_silence_samples(c["min_silence_ms"].as_u64().unwrap() as u32);
        let (sherpa, fed) = sherpa_segments(&probs, threshold, ms);
        assert_eq!(fed, 64 + 512 * probs.len() as i64);
        let raw = raw_from_sherpa(&sherpa, audio_len, fed, ms);
        let want_raw = pairs(&c["raw"]);
        assert_eq!(raw.len(), want_raw.len(), "{n}: sherpa {sherpa:?}");
        // 開始はちょうど一致。終わりは、上の遅れの分だけ後ろ（音声の終わりまで続いた区間は、ちょうど一致）。
        let mut fixed = Vec::new();
        for (&(rs, re), &(ws, we)) in raw.iter().zip(&want_raw) {
            assert_eq!(rs, ws, "{n} 開始");
            let delay = if we == audio_len { 0 } else { stop_delay(&probs, threshold, ms, we) };
            assert_eq!(re, we + 512 * delay, "{n} 終わり（遅れ {delay} 窓）");
            delayed += usize::from(delay > 0);
            max_delay = max_delay.max(delay);
            fixed.push((rs, re - 512 * delay));
        }
        // 余白の足し方は、faster-whisper の区間を入れて、ちょうど一致
        let pad = c["speech_pad_ms"].as_u64().unwrap() as u32;
        let want = pairs(&c["padded"]);
        assert_eq!(pad_speeches(fixed, audio_len, pad), want, "{n} padded");
        segments += want.len();
        padded_changed += usize::from(want != want_raw);
    }
    println!("区間 {segments}、終わりが遅れた区間 {delayed}（最大 {max_delay} 窓）");
    assert!(
        segments > 1000 && padded_changed > 100,
        "区間 {segments}, 余白で変わった例 {padded_changed}"
    );
    assert!(delayed > 0, "遅れる例が無い（正解データの作り方を確かめる）");
}

#[test]
fn merge_matches_python() {
    let list = cases("merge");
    let mut changed = 0;
    for (n, c) in list.iter().enumerate() {
        let turns = turns_of(&c["turns"]);
        let got = merge_similar_small_labels(
            &turns,
            &vectors_of(&c["vectors"]),
            f(&c["min_seconds"]),
            f(&c["min_similarity"]),
        );
        let want = turns_of(&c["merged"]);
        assert_eq!(got, want, "{n}");
        changed += usize::from(want != turns);
    }
    assert!(changed > 50, "寄せた例が少なすぎる: {changed}");
}

/// scripts/golden_diarize.py の `_Extractor` と同じ偽物（サンプルは 0, 1, 2, … なので、先頭の値が開始位置）。
struct FakeEmbedder {
    ready: usize,
    dim: i64,
    calls: Vec<(i64, i64)>,
}

impl Embedder for FakeEmbedder {
    fn embed(&mut self, samples: &[f32]) -> Option<Vec<f32>> {
        let first = samples.first().map_or(-1, |v| *v as i64);
        let n = samples.len() as i64;
        self.calls.push((first, n));
        if samples.len() < self.ready {
            return None;
        }
        Some(
            (0..self.dim)
                .map(|j| ((first * 7 + n * 3 + j * 11).rem_euclid(23) - 11) as f32 * 0.25)
                .collect(),
        )
    }
}

#[test]
fn label_embeddings_match_python() {
    let list = cases("embed_plan");
    let ready = DATA["embed_ready"].as_u64().unwrap() as usize;
    let dim = i(&DATA["embed_dim"]);
    let (mut calls, mut labels) = (0, 0);
    for (n, c) in list.iter().enumerate() {
        let count = c["n"].as_u64().unwrap() as usize;
        let samples: Vec<f32> = (0..count).map(|i| i as f32).collect();
        let mut fake = FakeEmbedder { ready, dim, calls: Vec::new() };
        let got = label_embeddings_with(&samples, &turns_of(&c["turns"]), &mut fake);
        assert_eq!(fake.calls, pairs(&c["calls"]), "{n} calls");
        let want = vectors_of(&c["vectors"]);
        assert_eq!(
            got.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            want.iter().map(|(k, _)| *k).collect::<Vec<_>>()
        );
        for ((_, g), (_, w)) in got.iter().zip(&want) {
            assert_eq!(g.len(), w.len());
            for (a, b) in g.iter().zip(w) {
                assert!((a - b).abs() <= 1e-6, "{n}: {a} と {b}");
            }
        }
        calls += fake.calls.len();
        labels += want.len();
    }
    assert!(calls > 500 && labels > 100, "呼び出し {calls}, ラベル {labels}");
}

#[test]
fn worker_threads_match_python() {
    for c in cases("worker_threads") {
        let cpus = c["cpus"].as_u64().map(|v| v as usize);
        assert_eq!(worker_threads_for(cpus) as u64, c["threads"].as_u64().unwrap(), "{c}");
    }
}

#[test]
fn v1_json_matches_python() {
    let dir = std::env::temp_dir().join(format!("snipsync-v1-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for (n, c) in cases("v1").iter().enumerate() {
        let path = dir.join(format!("{n}.json"));
        write_v1(&path, c["source"].as_str().unwrap().as_ref(), &chunks_of(&c["chunks"])).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), c["text"].as_str().unwrap(), "{n}");
    }
    let _ = std::fs::remove_dir_all(&dir);
}
