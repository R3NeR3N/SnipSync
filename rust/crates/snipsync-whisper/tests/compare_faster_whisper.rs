//! whisper.cpp（Rust 版）と faster-whisper（Python 版）の文字起こしを、同じ音声・同じ大きさのモデル（base）で比べる。
//!
//! 音声は Windows の音声合成（System.Speech、`scripts/make_asr_samples.ps1`）で作った日本語・英語の短い朗読
//! （`rust/golden/asr/*.wav`。文の間に 0.7〜1.5 秒の間を入れてある）。faster-whisper の結果は
//! `scripts/golden_whisper.py --asr rust/golden/asr base` が書いた `*_faster_base.json`。音声合成の語の時刻
//! （`*_tts.json`、SpeakProgress の AudioPosition）も、3 つ目の目安として比べる。
//!
//! エンジンが違う（whisper.cpp と CTranslate2、モデルの数値の形式も f16 と int8）ので、ちょうど一致は求めない。
//! 許容幅は、2026-12-10 にこの PC で測った値に、余裕を足して決めた（値と理由は各定数のコメント）。
//!
//! モデルが要るので、ふつうの `cargo test` では走らせない:
//! `SNIPSYNC_MODELS_DIR=<置き場> cargo test -p snipsync-whisper --test compare_faster_whisper -- --ignored --nocapture`
//! （置き場の ggml/ に ggml-base.bin。無ければ `models::tests::real_download` で取れる）。
//! SNIPSYNC_ASR_OUT を渡すと、Rust 版の結果をそのフォルダーに JSON で書く（調べる用）。
//! Vulkan 版（`rust/tools/cargo-vulkan.ps1 test … --features vulkan`）は `--test-threads=1` を付ける。2 つのエンジンが
//! 同時に GPU で計算すると、ggml の Vulkan が不正なメモリアクセス（0xC0000005）で落ちる（2026-12-11 に、直す前のコードでも
//! 再現。アプリは文字起こしを 1 本ずつ順に行うので起きない）。

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use snipsync_whisper::models::{get_spec, model_path_in, models_dir};
use snipsync_whisper::options::{LanguageSettings, host_cpu_threads, transcribe_kwargs};
use snipsync_whisper::transcriber::{Seg, Stop, Transcriber};
use snipsync_whisper::whisper_cpp::{WhisperCpp, WordTiming};
use unicode_normalization::UnicodeNormalization;

// 実測はすべて 2026-12-10、この PC（CPU のみ）、base、語の時刻は DTW。
/// 文字の誤り率（faster-whisper の文を正解とする）の上限。
/// 実測: 日本語 0.009（whisper.cpp が「こんにちは」を「こんにちわ」、「話者」を「話し者」と聞く）・英語 0.000。
/// 両エンジンとも「無音」を「文」と聞く。ビーム探索の細かな差で 1〜2 語揺れても落ちないよう、日本語 0.10・英語 0.05 にする。
const MAX_CER_JA: f64 = 0.10;
const MAX_CER_EN: f64 = 0.05;
/// 語の始まり・終わりの時刻の差（秒）の中央値の上限。字幕は語の時刻から作るので、ここが字幕のずれになる。
/// 実測: 始まり・終わりとも 日本語 0.02・英語 0.02（DTW の刻みが 0.02 秒なので、1 刻み）。
/// 1 フレーム（30fps で 0.033 秒）より大きく離れると見えるので、2 フレーム強の 0.08 秒を上限にする。
const MAX_MEDIAN_WORD_DIFF: f64 = 0.08;
/// 語の時刻の差の 90 パーセンタイルの上限。実測: 日本語 0.04・英語 0.12〜0.14。
/// 英語は文の頭の語がずれる（下の行の差の理由）。0.3 秒を上限にする。
const MAX_P90_WORD_DIFF: f64 = 0.3;
/// 行（字幕のもと）の始まり・終わりの差の最大の上限（秒）。実測: 日本語 0.06・英語 0.46。
/// 英語の 0.46 は "Finally" の行の始まりで、faster-whisper 19.98・whisper.cpp 20.44・音声合成 20.31 と、
/// faster-whisper の側が早い。行の分け方も違う（whisper.cpp は最初の 2 文を 1 行にまとめた）。0.8 秒を上限にする。
const MAX_SEGMENT_DIFF: f64 = 0.8;
/// 音声合成の語の始まり（3 つ目の目安）との差の中央値の上限。実測: Rust 日本語 0.035・英語 0.050、
/// Python（faster-whisper）日本語 0.045・英語 0.065。Python 版より悪くならないことを、0.1 秒で見る。
const MAX_TTS_MEDIAN: f64 = 0.1;

fn asr_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../golden/asr")
}

fn read_wav16(path: &Path) -> Vec<f32> {
    let bytes = std::fs::read(path).unwrap();
    assert_eq!(&bytes[..4], b"RIFF");
    let mut pos = 12;
    let (mut channels, mut rate, mut bits) = (0u16, 0u32, 0u16);
    while pos + 8 <= bytes.len() {
        let id = &bytes[pos..pos + 4];
        let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
        let body = &bytes[pos + 8..(pos + 8 + len).min(bytes.len())];
        if id == b"fmt " {
            channels = u16::from_le_bytes([body[2], body[3]]);
            rate = u32::from_le_bytes(body[4..8].try_into().unwrap());
            bits = u16::from_le_bytes([body[14], body[15]]);
        } else if id == b"data" {
            assert_eq!((channels, rate, bits), (1, 16000, 16), "{}", path.display());
            return body
                .as_chunks::<2>()
                .0
                .iter()
                .map(|&c| f32::from(i16::from_le_bytes(c)) / 32768.0)
                .collect();
        }
        pos += 8 + len + (len & 1);
    }
    panic!("data が無い: {}", path.display());
}

/// 正規化した 1 文字と、その文字を含む語・行の時刻。
#[derive(Clone, Debug)]
struct Ch {
    c: char,
    word: (f64, f64),
    word_first: bool,
    word_last: bool,
    seg: (f64, f64),
    seg_first: bool,
    seg_last: bool,
}

fn norm_chars(text: &str) -> Vec<char> {
    text.nfkc().flat_map(char::to_lowercase).filter(|c| c.is_alphanumeric()).collect()
}

/// 語 1 つ: (始まり, 終わり, 文字)。
type W = (f64, f64, String);
/// 行 1 つ: (始まり, 終わり, 語)。
type Line = (f64, f64, Vec<W>);

fn chars_of(segs: &[Line]) -> Vec<Ch> {
    let mut out = Vec::new();
    for (s0, s1, words) in segs {
        let seg_start = out.len();
        for (w0, w1, w) in words {
            let cs = norm_chars(w);
            for (i, &c) in cs.iter().enumerate() {
                out.push(Ch {
                    c,
                    word: (*w0, *w1),
                    word_first: i == 0,
                    word_last: i + 1 == cs.len(),
                    seg: (*s0, *s1),
                    seg_first: false,
                    seg_last: false,
                });
            }
        }
        if out.len() > seg_start {
            out[seg_start].seg_first = true;
            let last = out.len() - 1;
            out[last].seg_last = true;
        }
    }
    out
}

/// 編集距離と、一致した文字の組（位置）。
fn align(a: &[char], b: &[char]) -> (usize, Vec<(usize, usize)>) {
    let (n, m) = (a.len(), b.len());
    let mut d = vec![vec![0usize; m + 1]; n + 1];
    for (i, row) in d.iter_mut().enumerate() {
        row[0] = i;
    }
    for (j, cell) in d[0].iter_mut().enumerate() {
        *cell = j;
    }
    for i in 1..=n {
        for j in 1..=m {
            let sub = d[i - 1][j - 1] + usize::from(a[i - 1] != b[j - 1]);
            d[i][j] = sub.min(d[i - 1][j] + 1).min(d[i][j - 1] + 1);
        }
    }
    let (mut i, mut j, mut pairs) = (n, m, Vec::new());
    while i > 0 && j > 0 {
        if a[i - 1] == b[j - 1] && d[i][j] == d[i - 1][j - 1] {
            pairs.push((i - 1, j - 1));
            i -= 1;
            j -= 1;
        } else if d[i][j] == d[i - 1][j - 1] + 1 {
            i -= 1;
            j -= 1;
        } else if d[i][j] == d[i - 1][j] + 1 {
            i -= 1;
        } else {
            j -= 1;
        }
    }
    pairs.reverse();
    (d[n][m], pairs)
}

fn pct(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    let mut v = v.to_vec();
    v.sort_by(f64::total_cmp);
    v[((v.len() - 1) as f64 * p).round() as usize]
}

#[derive(Debug, Default)]
struct Diffs {
    cer: f64,
    starts: Vec<f64>,
    ends: Vec<f64>,
    seg_starts: Vec<f64>,
    seg_ends: Vec<f64>,
    /// (差, 語の文字) 差の大きいものを調べる用
    worst: Vec<(f64, String)>,
}

fn compare(reference: &[Ch], hyp: &[Ch]) -> Diffs {
    let a: Vec<char> = reference.iter().map(|c| c.c).collect();
    let b: Vec<char> = hyp.iter().map(|c| c.c).collect();
    let (dist, pairs) = align(&a, &b);
    let mut out = Diffs { cer: dist as f64 / a.len().max(1) as f64, ..Diffs::default() };
    for (i, j) in pairs {
        let (r, h) = (&reference[i], &hyp[j]);
        if r.word_first && h.word_first {
            let d = h.word.0 - r.word.0;
            out.starts.push(d.abs());
            out.worst.push((d, format!("始 {}", r.c)));
        }
        if r.word_last && h.word_last {
            let d = h.word.1 - r.word.1;
            out.ends.push(d.abs());
            out.worst.push((d, format!("終 {}", r.c)));
        }
        if r.seg_first && h.seg_first {
            out.seg_starts.push((h.seg.0 - r.seg.0).abs());
        }
        if r.seg_last && h.seg_last {
            out.seg_ends.push((h.seg.1 - r.seg.1).abs());
        }
    }
    out.worst.sort_by(|x, y| y.0.abs().total_cmp(&x.0.abs()));
    out.worst.truncate(5);
    out
}

fn faster(name: &str) -> (Value, Vec<Line>) {
    let path = asr_dir().join(format!("{name}_faster_base.json"));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let segs = v["segments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            let words = s["words"]
                .as_array()
                .unwrap()
                .iter()
                .map(|w| {
                    (
                        w["start"].as_f64().unwrap(),
                        w["end"].as_f64().unwrap(),
                        w["word"].as_str().unwrap().into(),
                    )
                })
                .collect();
            (s["start"].as_f64().unwrap(), s["end"].as_f64().unwrap(), words)
        })
        .collect();
    (v, segs)
}

/// 音声合成の語の時刻（始まりだけ）。終わりは次の語の始まりとし、比べるのは始まりだけ。
fn tts(name: &str) -> Vec<Ch> {
    let path = asr_dir().join(format!("{name}_tts.json"));
    let v: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let words: Vec<W> = v
        .as_array()
        .unwrap()
        .iter()
        .map(|e| {
            let t = e["ms"].as_f64().unwrap() / 1000.0;
            (t, t, e["text"].as_str().unwrap().to_string())
        })
        .collect();
    chars_of(&[(0.0, 0.0, words)])
}

fn ours(segs: &[Seg]) -> Vec<Line> {
    segs.iter()
        .map(|s| {
            (s.start, s.end, s.words.iter().map(|w| (w.start, w.end, w.word.clone())).collect())
        })
        .collect()
}

fn summary(label: &str, d: &Diffs) -> String {
    format!(
        "{label}: CER {:.3} | 語の始まり 中央 {:.3} p90 {:.3} 最大 {:.3} (n={}) | 終わり 中央 {:.3} p90 {:.3} 最大 {:.3} (n={}) | 行 始 最大 {:.3} 終 最大 {:.3} | 大きい差 {:?}",
        d.cer,
        pct(&d.starts, 0.5),
        pct(&d.starts, 0.9),
        pct(&d.starts, 1.0),
        d.starts.len(),
        pct(&d.ends, 0.5),
        pct(&d.ends, 0.9),
        pct(&d.ends, 1.0),
        d.ends.len(),
        pct(&d.seg_starts, 1.0),
        pct(&d.seg_ends, 1.0),
        d.worst
    )
}

#[test]
#[ignore = "ggml-base.bin（約 148MB）が要る"]
fn whisper_cpp_agrees_with_faster_whisper_within_tolerance() {
    let dir = std::env::var_os("SNIPSYNC_MODELS_DIR").map_or_else(models_dir, PathBuf::from);
    let spec = get_spec("base");
    let model = model_path_in(&dir, spec);
    assert!(model.exists(), "{} が無い", model.display());
    let out_dir = std::env::var_os("SNIPSYNC_ASR_OUT").map(PathBuf::from);
    let threads = host_cpu_threads();
    let mut failures = Vec::new();
    // 設定の「GPU を使う」の off（CPU）と on（Vulkan 版なら GPU）。どちらも、頼んだ装置で計算し、同じ許容に入る。
    let mut dtw_results: Vec<(bool, &str, Vec<Seg>)> = Vec::new();
    for use_gpu in gpu_settings() {
        // トークンの時刻は表示するだけ（実測で語の始まりの中央値が 日本語 0.65・英語 0.28 秒ずれる。許容はかけない）
        for timing in [WordTiming::Dtw, WordTiming::TokenTimes] {
            let mut engine = WhisperCpp::load(&model, spec, threads, timing, use_gpu).unwrap();
            for name in ["ja", "en"] {
                let audio = read_wav16(&asr_dir().join(format!("{name}.wav")));
                let (reference, ref_segs) = faster(name);
                // Python 版の最初の文字起こしと同じ引数（言語は自動・句読点を補う・語の時刻あり）
                let settings = LanguageSettings {
                    language: "auto".into(),
                    multilingual: false,
                    punctuate: true,
                };
                let kwargs = transcribe_kwargs(&settings, spec, true, || {
                    engine.detect_language(&audio).ok().map(|(l, _)| l)
                });
                assert_eq!(
                    serde_json::to_value(kwargs.language.as_deref()).unwrap(),
                    reference["kwargs"]["language"],
                    "{name}: 判定した言語が Python 版と違う"
                );
                let started = std::time::Instant::now();
                let got = engine.transcribe(&audio, &kwargs, &Stop::never()).unwrap();
                let secs = started.elapsed().as_secs_f64();
                let dev = device_name(use_gpu);
                assert_eq!(
                    engine.ran_on_gpu(),
                    use_gpu,
                    "{name} {dev}: 頼んだ装置で計算していない（{:?}）",
                    engine.gpu_device()
                );
                let text: String = got.segments.iter().map(|s| s.text.as_str()).collect();
                let d = compare(&chars_of(&ref_segs), &chars_of(&ours(&got.segments)));
                let t_ours = compare(&tts(name), &chars_of(&ours(&got.segments)));
                let t_ref = compare(&tts(name), &chars_of(&ref_segs));
                println!("[{name} {timing:?} {dev}] {secs:.1} 秒 / 文: {text}");
                println!("  {}", summary("faster-whisper と比べて", &d));
                println!(
                    "  音声合成の語の始まりと比べて: Rust 中央 {:.3} p90 {:.3} / Python 中央 {:.3} p90 {:.3}",
                    pct(&t_ours.starts, 0.5),
                    pct(&t_ours.starts, 0.9),
                    pct(&t_ref.starts, 0.5),
                    pct(&t_ref.starts, 0.9)
                );
                if let Some(out) = &out_dir {
                    std::fs::create_dir_all(out).unwrap();
                    let segs: Vec<Value> = got
                    .segments
                    .iter()
                    .map(|s| json!({"start": s.start, "end": s.end, "text": s.text,
                        "words": s.words.iter().map(|w| json!({"start": w.start, "end": w.end, "word": w.word})).collect::<Vec<_>>()}))
                    .collect();
                    let path = out.join(format!("{name}_whispercpp_base_{timing:?}_{dev}.json"));
                    std::fs::write(
                        path,
                        serde_json::to_string_pretty(&json!({"segments": segs})).unwrap(),
                    )
                    .unwrap();
                }
                if timing == WordTiming::Dtw {
                    let max_cer = if name == "ja" { MAX_CER_JA } else { MAX_CER_EN };
                    let checks = [
                        ("CER", d.cer, max_cer),
                        ("語の始まりの中央値", pct(&d.starts, 0.5), MAX_MEDIAN_WORD_DIFF),
                        ("語の終わりの中央値", pct(&d.ends, 0.5), MAX_MEDIAN_WORD_DIFF),
                        ("語の始まりの p90", pct(&d.starts, 0.9), MAX_P90_WORD_DIFF),
                        ("語の終わりの p90", pct(&d.ends, 0.9), MAX_P90_WORD_DIFF),
                        ("行の始まりの最大", pct(&d.seg_starts, 1.0), MAX_SEGMENT_DIFF),
                        ("行の終わりの最大", pct(&d.seg_ends, 1.0), MAX_SEGMENT_DIFF),
                        ("音声合成との差の中央値", pct(&t_ours.starts, 0.5), MAX_TTS_MEDIAN),
                    ];
                    for (what, got, max) in checks {
                        if got > max {
                            failures.push(format!("{name} {dev}: {what} {got:.3} > {max}"));
                        }
                    }
                    if d.starts.len() < 8 {
                        failures.push(format!(
                            "{name} {dev}: 比べられた語が少ない（{}）",
                            d.starts.len()
                        ));
                    }
                    dtw_results.push((use_gpu, name, got.segments.clone()));
                }
            }
        }
    }
    // GPU と CPU の結果どうしも、faster-whisper と比べるときと同じ許容に入る（Vulkan 版だけ）
    for (gpu_name, gpu_segs) in dtw_results.iter().filter(|r| r.0).map(|r| (r.1, &r.2)) {
        let (_, _, cpu_segs) =
            dtw_results.iter().find(|r| !r.0 && r.1 == gpu_name).expect("CPU の結果");
        let d = compare(&chars_of(&ours(cpu_segs)), &chars_of(&ours(gpu_segs)));
        println!("[{gpu_name} GPU と CPU] {}", summary("CPU と比べて", &d));
        let max_cer = if gpu_name == "ja" { MAX_CER_JA } else { MAX_CER_EN };
        let checks = [
            ("CER", d.cer, max_cer),
            ("語の始まりの中央値", pct(&d.starts, 0.5), MAX_MEDIAN_WORD_DIFF),
            ("語の終わりの中央値", pct(&d.ends, 0.5), MAX_MEDIAN_WORD_DIFF),
            ("語の始まりの p90", pct(&d.starts, 0.9), MAX_P90_WORD_DIFF),
            ("語の終わりの p90", pct(&d.ends, 0.9), MAX_P90_WORD_DIFF),
            ("行の始まりの最大", pct(&d.seg_starts, 1.0), MAX_SEGMENT_DIFF),
            ("行の終わりの最大", pct(&d.seg_ends, 1.0), MAX_SEGMENT_DIFF),
        ];
        for (what, got, max) in checks {
            if got > max {
                failures.push(format!("{gpu_name} GPU と CPU: {what} {got:.3} > {max}"));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// 設定の「GPU を使う」の値のうち、このビルドで試すもの。CPU 版は off だけ（on でも欄が押せない）。
/// Vulkan 版は、Vulkan で使える GPU がある PC で走らせる前提。
fn gpu_settings() -> Vec<bool> {
    if snipsync_whisper::GPU_BUILD { vec![false, true] } else { vec![false] }
}

fn device_name(use_gpu: bool) -> &'static str {
    if use_gpu { "GPU" } else { "CPU" }
}

/// 同じエンジン（読み込んだモデル）で続けて文字にしても、前の文字起こしの文を持ち越さない。
/// faster-whisper は呼ぶたびに空から始める（Python 版はファイルごとに独立）。whisper.cpp は state の中に、前の窓の文
/// （見本にする文脈）を残すので、state を使い回すと、2 本目の頭に 1 本目の文が見本として付く（5B で、2 本目以降が
/// 「今日は今日は」で始まった）。2 本目が、読み込んだばかりのエンジンで 1 本だけ文字にした結果と同じかを見る。
#[test]
#[ignore = "ggml-base.bin（約 148MB）が要る"]
fn a_second_transcription_does_not_carry_over_the_first() {
    let dir = std::env::var_os("SNIPSYNC_MODELS_DIR").map_or_else(models_dir, PathBuf::from);
    let spec = get_spec("base");
    let model = model_path_in(&dir, spec);
    assert!(model.exists(), "{} が無い", model.display());
    let threads = host_cpu_threads();
    let settings =
        LanguageSettings { language: "auto".into(), multilingual: false, punctuate: true };
    let run = |engine: &mut WhisperCpp, name: &str| {
        let audio = read_wav16(&asr_dir().join(format!("{name}.wav")));
        let kwargs = transcribe_kwargs(&settings, spec, true, || {
            engine.detect_language(&audio).ok().map(|(l, _)| l)
        });
        let got = engine.transcribe(&audio, &kwargs, &Stop::never()).unwrap();
        got.segments
    };
    for (first, second) in [("ja", "ja"), ("ja", "en")] {
        let gpu = snipsync_whisper::GPU_BUILD;
        let mut fresh = WhisperCpp::load(&model, spec, threads, WordTiming::Dtw, gpu).unwrap();
        let alone = run(&mut fresh, second);
        let mut engine = WhisperCpp::load(&model, spec, threads, WordTiming::Dtw, gpu).unwrap();
        run(&mut engine, first);
        let after = run(&mut engine, second);
        let text = |segs: &[Seg]| segs.iter().map(|s| s.text.clone()).collect::<Vec<_>>();
        assert_eq!(text(&after), text(&alone), "{first} のあとの {second}: 文が違う");
        assert_eq!(after, alone, "{first} のあとの {second}: 時刻・語が違う");
        // 実際に使った装置の読み取り（Vulkan 版は、Vulkan で使える GPU がある PC で走らせる前提）
        assert_eq!(engine.ran_on_gpu(), cfg!(feature = "vulkan"), "{:?}", engine.gpu_device());
    }
}
