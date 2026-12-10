//! 実モデルで、Python 版（rust/golden/diarize_models.json）と比べる。
//!
//!     cargo test -p snipsync-diarize --test models -- --ignored --nocapture
//!
//! ignore にしている理由: pwsh 7 の音声合成（Windows の System.Speech）・rust/.tools の ffmpeg・モデルの取得
//! （初回だけ約 36MB。rust/target/snipsync-test-models に置き、利用者の %APPDATA% は触らない）が要る。
//!
//! 音声は、正解データに書いた手順（声・文・間）で作り直し、decode_mix の結果の FNV-1a が Python 版と同じことを
//! 確かめてから比べる。許容幅とその理由は、それぞれの比較の所に書く。

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::sync::atomic::AtomicBool;

use serde_json::{Value, json};
use snipsync_core::Chunk;
use snipsync_core::pyround::round_int;
use snipsync_diarize::diarize::{
    AUTO_THRESHOLD, EMBED_MIN_SECONDS, EMBED_MIN_SIMILARITY, SherpaEmbedder, Turn, diarize_with,
    label_embeddings_with, merge_similar_small_labels,
};
use snipsync_diarize::models::{Hashes, Sources, ensure_models_in, ensure_vad_model_in};
use snipsync_diarize::vad::{SAMPLE_RATE, VadOptions, detect_speech, speech_to_chunks};

const SR: usize = SAMPLE_RATE as usize;

// ── 許容幅（2026-12-10 の実測は、下の既知の違いを除いて、どれもちょうど一致）─────────────────────
// Python 版（faster-whisper 1.2.1・sherpa-onnx 1.13.8）と Rust 版（sherpa-onnx 2.0.4）は、onnxruntime の版が違う。
// 別の CPU では計算の順（SIMD）が変わり、閾値すれすれの窓・フレームの判定が 1 つ変わりうるので、その分だけ幅を取る。

/// 声の区間の始まり: 窓 1 つ（32ms）。
const VAD_START_TOL: f64 = 0.032;
/// 声の区間の終わり: 窓 3 つ。sherpa-onnx は、無音の数え終わりに息・雑音（neg_threshold と閾値の間）の窓が
/// 続くと、その分だけ終わりが遅れる（src/vad.rs の「残る違い」。作った確率の列では最大 3 窓）。
const VAD_END_TOL: f64 = 0.096;
/// chunks の境目（30fps）: 区間の端の幅（0.096 秒 = 2.9 フレーム）を、フレームに丸めた分。
const CHUNK_FRAME_TOL: i64 = 3;
/// 声のある所の一致率（10ms ごと）。
const VAD_AGREE_MIN: f64 = 0.98;
/// 話者の区間の端: segmentation のフレーム 1 つ（約 17ms）。
const TURN_EDGE_TOL: f64 = 0.017;
/// 話者の一致率（10ms ごと・ラベルの付け方は最も合うもの）。人数を指定したときの short_words は、
/// 下の既知の違いで 0.9965。
const SPEAKER_AGREE_MIN: f64 = 0.99;
/// 声の特徴のコサイン類似度。
const EMBED_COS_MIN: f64 = 0.9999;

/// 自動推定の人数が Python 版より少なくなる、既知の例。sherpa-onnx 2.0 で、人数を決める前に「声が窓の 2 割
/// （約 2 秒）に満たない埋め込み」を除く処理（min_active_ratio = 0.2）が入った。短い発話しか無い話者は、人数の
/// 推定に数えられず、近い話者へ寄せられる。Python で sherpa-onnx 2.0.4 を使っても同じ結果になる（2026-12-10 確認）。
/// 区間ごとに 0 にする C API はあるが、Rust の crate が公開しておらず、使うには unsafe が要る。
const KNOWN_AUTO_DIFF: [&str; 2] = ["two_tracks", "short_words"];

fn rust_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

static DATA: LazyLock<Value> = LazyLock::new(|| {
    let path = rust_dir().join("golden/diarize_models.json");
    let text = fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
});

// ── 音声を作る（scripts/golden_diarize.py の build_scenario と同じ手順）──────────────────────

fn read_wav(path: &Path) -> Vec<i16> {
    let b = fs::read(path).unwrap();
    assert_eq!(&b[0..4], b"RIFF");
    assert_eq!(&b[8..12], b"WAVE");
    let mut pos = 12;
    let mut fmt_ok = false;
    while pos + 8 <= b.len() {
        let id = &b[pos..pos + 4];
        let len = u32::from_le_bytes(b[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = &b[pos + 8..pos + 8 + len];
        if id == b"fmt " {
            let channels = u16::from_le_bytes([body[2], body[3]]);
            let rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            let bits = u16::from_le_bytes([body[14], body[15]]);
            assert_eq!((channels, rate, bits), (1, SAMPLE_RATE, 16), "{}", path.display());
            fmt_ok = true;
        } else if id == b"data" {
            assert!(fmt_ok);
            return body.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
        }
        pos += 8 + len + (len & 1);
    }
    panic!("{}: data が無い", path.display());
}

fn write_wav(path: &Path, samples: &[i16]) {
    let data_len = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + samples.len() * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // mono
    b.extend_from_slice(&SAMPLE_RATE.to_le_bytes());
    b.extend_from_slice(&(SAMPLE_RATE * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&s.to_le_bytes());
    }
    fs::write(path, b).unwrap();
}

fn build_scenario(sc: &Value, tmp: &Path) -> PathBuf {
    let name = sc["name"].as_str().unwrap();
    let tracks = sc["tracks"].as_array().unwrap();
    let mut spec = Vec::new();
    for (ti, track) in tracks.iter().enumerate() {
        for (ui, u) in track.as_array().unwrap().iter().enumerate() {
            let out = tmp.join(format!("{name}_{ti}_{ui}.wav"));
            spec.push(json!({"out": out.to_string_lossy(), "voice": u["voice"], "rate": u["rate"], "text": u["text"]}));
        }
    }
    let spec_path = tmp.join(format!("{name}_spec.json"));
    fs::write(&spec_path, serde_json::to_string(&spec).unwrap()).unwrap();
    let ps1 = rust_dir().join("../scripts/speech_samples.ps1");
    let st = Command::new("pwsh")
        .args(["-NoProfile", "-File"])
        .arg(&ps1)
        .arg(&spec_path)
        .status()
        .unwrap();
    assert!(st.success(), "音声合成に失敗");

    let sr = f64::from(SAMPLE_RATE);
    let mut track_paths = Vec::new();
    for (ti, track) in tracks.iter().enumerate() {
        let mut all: Vec<i16> = Vec::new();
        for (ui, u) in track.as_array().unwrap().iter().enumerate() {
            all.resize(all.len() + round_int(u["gap"].as_f64().unwrap() * sr) as usize, 0);
            all.extend(read_wav(&tmp.join(format!("{name}_{ti}_{ui}.wav"))));
        }
        all.resize(all.len() + round_int(sc["tail"].as_f64().unwrap() * sr) as usize, 0);
        let p = tmp.join(format!("{name}_track{ti}.wav"));
        write_wav(&p, &all);
        track_paths.push(p);
    }
    if track_paths.len() == 1 {
        return track_paths.pop().unwrap();
    }
    let out = tmp.join(format!("{name}.mka"));
    let ffmpeg = rust_dir().join(".tools/ffmpeg/bin/ffmpeg.exe");
    let mut cmd = Command::new(ffmpeg);
    cmd.args(["-v", "error", "-y"]);
    for p in &track_paths {
        cmd.arg("-i").arg(p);
    }
    for i in 0..track_paths.len() {
        cmd.args(["-map", &i.to_string()]);
    }
    cmd.args(["-c:a", "pcm_s16le", "-fflags", "+bitexact"]).arg(&out);
    assert!(cmd.status().unwrap().success(), "ffmpeg に失敗");
    out
}

fn fnv1a(samples: &[f32]) -> String {
    let mut h: u64 = 0xCBF2_9CE4_8422_2325;
    for s in samples {
        for b in s.to_le_bytes() {
            h = (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
        }
    }
    format!("{h:016x}")
}

// ── 比べる道具 ─────────────────────────────────────────────────────────────

fn ranges_of(v: &Value) -> Vec<(f64, f64)> {
    v.as_array().unwrap().iter().map(|p| (p[0].as_f64().unwrap(), p[1].as_f64().unwrap())).collect()
}

fn turns_of(v: &Value) -> Vec<Turn> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|t| (t[0].as_f64().unwrap(), t[1].as_f64().unwrap(), t[2].as_i64().unwrap()))
        .collect()
}

fn f32s_from_hex(s: &str) -> Vec<f32> {
    (0..s.len())
        .step_by(8)
        .map(|i| {
            let b: Vec<u8> = (0..4)
                .map(|j| u8::from_str_radix(&s[i + 2 * j..i + 2 * j + 2], 16).unwrap())
                .collect();
            f32::from_le_bytes(b.try_into().unwrap())
        })
        .collect()
}

/// 10ms ごとの「声がある」の一致率（どちらかが声の所のうち、両方が声の所の割合）。
fn speech_agreement(a: &[(f64, f64)], b: &[(f64, f64)], total: f64) -> f64 {
    let n = (total * 100.0).ceil() as usize;
    let mask = |r: &[(f64, f64)]| {
        let mut m = vec![false; n];
        for &(s, e) in r {
            for x in m
                .iter_mut()
                .take(((e * 100.0).round() as usize).min(n))
                .skip((s * 100.0).round() as usize)
            {
                *x = true;
            }
        }
        m
    };
    let (ma, mb) = (mask(a), mask(b));
    let union = ma.iter().zip(&mb).filter(|(x, y)| **x || **y).count();
    let both = ma.iter().zip(&mb).filter(|(x, y)| **x && **y).count();
    if union == 0 { 1.0 } else { both as f64 / union as f64 }
}

/// 10ms ごとの話者ラベル（重なりは、先に始まった区間）。
fn label_grid(turns: &[Turn], n: usize) -> Vec<Option<i64>> {
    let mut g = vec![None; n];
    for &(s, e, k) in turns {
        let (s, e) = (((s * 100.0).round() as usize).min(n), ((e * 100.0).round() as usize).min(n));
        for x in &mut g[s..e.max(s)] {
            x.get_or_insert(k);
        }
    }
    g
}

/// 話者の一致率（時間の重み）。ラベルの番号の付け方は違ってよいので、Rust のラベルを Python のラベルへ
/// 対応させる付け方のうち、いちばん一致するもので数える（人数は 4 人以下なので、全部を試す）。
/// 分母は、どちらかに話者が付いている 10ms。
fn speaker_agreement(py: &[Turn], rs: &[Turn], total: f64) -> f64 {
    let n = (total * 100.0).ceil() as usize;
    let (gp, gr) = (label_grid(py, n), label_grid(rs, n));
    let mut lp: Vec<i64> = gp.iter().flatten().copied().collect();
    lp.sort_unstable();
    lp.dedup();
    let mut lr: Vec<i64> = gr.iter().flatten().copied().collect();
    lr.sort_unstable();
    lr.dedup();
    let union = gp.iter().zip(&gr).filter(|(a, b)| a.is_some() || b.is_some()).count();
    if union == 0 {
        return 1.0;
    }
    let mut best = 0;
    // Rust のラベルそれぞれに、Python のラベル（または「対応なし」）を割り当てる。
    let choices = lp.len() + 1;
    let total_maps = choices.pow(lr.len() as u32);
    for code in 0..total_maps {
        let mut map = Vec::with_capacity(lr.len());
        let mut c = code;
        for _ in &lr {
            map.push(c % choices);
            c /= choices;
        }
        let used: Vec<usize> = map.iter().copied().filter(|&m| m < lp.len()).collect();
        let mut uniq = used.clone();
        uniq.sort_unstable();
        uniq.dedup();
        if uniq.len() != used.len() {
            continue;
        }
        let hit = gp
            .iter()
            .zip(&gr)
            .filter(|(a, b)| match (a, b) {
                (Some(p), Some(r)) => {
                    let i = lr.iter().position(|x| x == r).unwrap();
                    map[i] < lp.len() && lp[map[i]] == *p
                }
                _ => false,
            })
            .count();
        best = best.max(hit);
    }
    best as f64 / union as f64
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(x, y)| f64::from(*x) * f64::from(*y)).sum();
    let na: f64 = a.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    let nb: f64 = b.iter().map(|x| f64::from(*x).powi(2)).sum::<f64>().sqrt();
    dot / (na * nb)
}

/// 区間の端のずれ（秒）。数が同じときだけ、順に対応させて最大を返す。
fn edge_offsets(a: &[(f64, f64)], b: &[(f64, f64)]) -> Option<(f64, f64)> {
    if a.len() != b.len() {
        return None;
    }
    let ds = a.iter().zip(b).map(|(x, y)| (x.0 - y.0).abs()).fold(0.0, f64::max);
    let de = a.iter().zip(b).map(|(x, y)| (x.1 - y.1).abs()).fold(0.0, f64::max);
    Some((ds, de))
}

fn chunk_boundaries(c: &[Chunk]) -> Vec<(i64, bool)> {
    c.iter().map(|c| (c.end, c.is_cut())).collect()
}

#[test]
#[ignore = "pwsh の音声合成・ffmpeg・モデルの取得が要る"]
fn models_match_python() {
    let tmp = rust_dir().join("target/diarize-models-test");
    let _ = fs::remove_dir_all(&tmp);
    fs::create_dir_all(&tmp).unwrap();
    let model_dir = rust_dir().join("target/snipsync-test-models");
    let mut log = |m: &str| println!("{m}");
    let (seg, emb) =
        ensure_models_in(&model_dir, &Sources::default(), &Hashes::default(), &mut log).unwrap();
    let vad_model =
        ensure_vad_model_in(&model_dir, &Sources::default(), &Hashes::default(), &mut log).unwrap();
    println!("sherpa-onnx {}（Python: {}）", snipsync_diarize::sherpa_version(), DATA["python"]);

    for sc in DATA["scenarios"].as_array().unwrap() {
        let name = sc["name"].as_str().unwrap();
        let py = &sc["python"];
        let path = build_scenario(sc, &tmp);
        let samples =
            snipsync_media::decode::decode_mix(&path, SAMPLE_RATE, &AtomicBool::new(false))
                .unwrap();
        assert_eq!(samples.len() as u64, sc["samples_len"].as_u64().unwrap(), "{name}: 長さ");
        assert_eq!(
            fnv1a(&samples),
            sc["samples_fnv"].as_str().unwrap(),
            "{name}: 音声が Python 版と違う"
        );
        let total = samples.len() as f64 / SR as f64;

        // 声の検出
        let t0 = std::time::Instant::now();
        let speech = detect_speech(&samples, &vad_model, &VadOptions::default()).unwrap();
        let t_vad = t0.elapsed().as_secs_f64();
        let py_speech = ranges_of(&py["speech"]);
        let vad_agree = speech_agreement(&py_speech, &speech, total);
        let vad_edges = edge_offsets(&py_speech, &speech);

        // chunks（fps 30、margin 0.2、min_cut 0.2、無音はカット）
        let chunks = speech_to_chunks(&speech, total, 30.0, 0.2, 0.2, None);
        let py_chunks: Vec<Chunk> = py["chunks"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| {
                Chunk::new(c[0].as_i64().unwrap(), c[1].as_i64().unwrap(), c[2].as_f64().unwrap())
            })
            .collect();
        let (cb, pb) = (chunk_boundaries(&chunks), chunk_boundaries(&py_chunks));
        let chunk_frames = if cb.len() == pb.len() && cb.iter().zip(&pb).all(|(a, b)| a.1 == b.1) {
            Some(cb.iter().zip(&pb).map(|(a, b)| (a.0 - b.0).abs()).max().unwrap_or(0))
        } else {
            None
        };

        // 話者分離（自動・人数指定）
        let t1 = std::time::Instant::now();
        let turns_auto =
            diarize_with(&seg, &emb, &samples, -1, AUTO_THRESHOLD, &mut |_| false).unwrap();
        let t_dia = t1.elapsed().as_secs_f64();
        let speakers = sc["speakers"].as_i64().unwrap() as i32;
        let turns_n =
            diarize_with(&seg, &emb, &samples, speakers, AUTO_THRESHOLD, &mut |_| false).unwrap();
        let py_auto = turns_of(&py["turns_auto"]);
        let py_n = turns_of(&py["turns_n"]);
        let count = |t: &[Turn]| {
            let mut l: Vec<i64> = t.iter().map(|x| x.2).collect();
            l.sort_unstable();
            l.dedup();
            l.len()
        };
        let agree_auto = speaker_agreement(&py_auto, &turns_auto, total);
        let agree_n = speaker_agreement(&py_n, &turns_n, total);
        let turn_edges = edge_offsets(
            &py_auto.iter().map(|t| (t.0, t.1)).collect::<Vec<_>>(),
            &turns_auto.iter().map(|t| (t.0, t.1)).collect::<Vec<_>>(),
        );

        // 声の特徴: Python と同じ区間（Python の turns_auto）で求め、ラベルごとにコサイン類似度で比べる
        let mut embedder = SherpaEmbedder::new(&emb).unwrap();
        let vecs = label_embeddings_with(&samples, &py_auto, &mut embedder);
        let py_vecs: Vec<(i64, Vec<f32>)> = py["embeddings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p[0].as_i64().unwrap(), f32s_from_hex(p[1].as_str().unwrap())))
            .collect();
        assert_eq!(
            vecs.iter().map(|v| v.0).collect::<Vec<_>>(),
            py_vecs.iter().map(|v| v.0).collect::<Vec<_>>(),
            "{name}: 特徴を求めたラベル"
        );
        let min_cos =
            vecs.iter().zip(&py_vecs).map(|(a, b)| cosine(&a.1, &b.1)).fold(1.0, f64::min);
        // 寄せ: Python と同じ区間と、Rust で求めた特徴
        let merged =
            merge_similar_small_labels(&py_auto, &vecs, EMBED_MIN_SECONDS, EMBED_MIN_SIMILARITY);
        let merged_same = merged == turns_of(&py["merged"]);

        println!(
            "{name}: {total:.1} 秒 | 声 Py {} 区間・Rust {} 区間、端のずれ {vad_edges:?} 秒、一致率 {:.4}、VAD {t_vad:.2} 秒 \
             | chunks 境目のずれ {chunk_frames:?} フレーム \
             | 話者 Py {}人・Rust {}人、一致率（自動）{:.4}、（{speakers} 人指定）{:.4}、区間の端 {turn_edges:?} 秒、\
             話者分離 {t_dia:.2} 秒 | 特徴のコサイン最小 {min_cos:.6} | 寄せの結果が同じ {merged_same}",
            py_speech.len(),
            speech.len(),
            vad_agree,
            count(&py_auto),
            count(&turns_auto),
            agree_auto,
            agree_n,
        );

        let (ds, de) = vad_edges.unwrap_or_else(|| panic!("{name}: 声の区間の数が違う"));
        assert!(ds <= VAD_START_TOL && de <= VAD_END_TOL, "{name}: 声の区間の端 {ds} / {de}");
        assert!(vad_agree >= VAD_AGREE_MIN, "{name}: 声の一致率 {vad_agree}");
        let frames =
            chunk_frames.unwrap_or_else(|| panic!("{name}: chunks の並び（残す・切る）が違う"));
        assert!(frames <= CHUNK_FRAME_TOL, "{name}: chunks の境目 {frames}");

        assert!(agree_n >= SPEAKER_AGREE_MIN, "{name}: 人数指定の話者の一致率 {agree_n}");
        if KNOWN_AUTO_DIFF.contains(&name) {
            assert!(
                count(&turns_auto) < count(&py_auto),
                "{name}: 既知の違いが無くなった（KNOWN_AUTO_DIFF を見直す）"
            );
        } else {
            assert_eq!(count(&turns_auto), count(&py_auto), "{name}: 自動推定の人数");
            assert!(agree_auto >= SPEAKER_AGREE_MIN, "{name}: 話者の一致率 {agree_auto}");
            let (ts, te) = turn_edges.unwrap_or_else(|| panic!("{name}: 話者の区間の数が違う"));
            assert!(
                ts <= TURN_EDGE_TOL && te <= TURN_EDGE_TOL,
                "{name}: 話者の区間の端 {ts} / {te}"
            );
        }
        assert!(min_cos >= EMBED_COS_MIN, "{name}: 声の特徴 {min_cos}");
        assert!(merged_same, "{name}: 寄せの結果");
    }
}
