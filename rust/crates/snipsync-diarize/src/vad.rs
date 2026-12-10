//! 声のある区間の検出と、そこから v1 chunks を組み立てる処理（Python 版 `core/vad.py`）。
//!
//! Python 版は faster-whisper 1.2.1 の Silero VAD（`get_speech_timestamps`・同梱の `silero_vad_v6.onnx`）を使う。
//! Rust 版は sherpa-onnx の `VoiceActivityDetector` に、公式の Silero VAD v6.0 の ONNX（faster-whisper の同梱版と
//! 確率がちょうど同じ。2026-12-10 実測）を当て、次の 3 点で faster-whisper と同じ区間にそろえる。
//! 1. 先頭に 64 サンプルの無音を足して流す。sherpa-onnx の窓 k（576 サンプル）は、faster-whisper の窓 i = k
//!    （前の 64 サンプルの文脈＋512 サンプル）と同じ範囲になる。末尾は faster-whisper と同じく 512 の倍数まで無音で埋める。
//! 2. sherpa-onnx が返す区間の端を、faster-whisper の区間の端（余白を足す前）へ戻す（[`raw_from_sherpa`]）。
//!    どちらも「閾値を超えた窓で始まり、neg_threshold を下回ってから min_silence 続いたら、下回った窓で終わる」。
//!    違うのは、端の位置の取り方（定数のずれ）と、始まりの条件だけ。
//! 3. 余白（speech_pad）の足し方は、faster-whisper のものを移した（[`pad_speeches`]）。
//!
//! 残る違い（どちらも sherpa-onnx の C API が窓ごとの確率を返さないため、後から直せない）:
//! - sherpa-onnx は、閾値を超えた窓が 2 つ続いて初めて声とみなす（faster-whisper は 1 つで始める）。
//!   1 窓（32ms）だけ閾値を超える一瞬の音は、Rust 版では声にならない。
//! - 区間の終わりが、faster-whisper より 32ms × n だけ後ろになることがある。どちらも、無音が始まってから
//!   min_silence が過ぎたあとの、最初の neg_threshold 以下の窓で終わりと決める。faster-whisper は無音が始まった
//!   窓を終わりにするが、sherpa-onnx は「決めた窓 − min_silence」を終わりにする。決める直前の窓の確率が
//!   neg_threshold と閾値の間（息・雑音）だと、決めるのがその窓の数 n だけ遅れ、終わりも n 窓遅れる。
//!   作った確率の列では、3901 区間のうち 271 区間で 1〜3 窓遅れた（`tests/golden.rs`）。
//!
//! 実音声で比べた結果は `tests/models.rs`。

use std::fmt;
use std::fs;
use std::io;
use std::path::Path;

use snipsync_core::session::pyjson::{Value, dumps, float_repr};
use snipsync_core::{CUT_SPEED, Chunk, pyround::round_int};

/// サンプリング周波数。VAD・話者分離とも 16kHz mono。
pub const SAMPLE_RATE: u32 = 16000;
/// Silero VAD の窓（faster-whisper の `window_size_samples`）。
const WINDOW: i64 = 512;
/// Silero VAD v5 以降の文脈（前の窓の末尾）。sherpa-onnx は窓を WINDOW + CONTEXT で受け取る。
const CONTEXT: i64 = 64;

/// faster-whisper の `VadOptions` のうち、SnipSync が使うもの（ほかは faster-whisper の既定のまま:
/// neg_threshold = max(threshold - 0.15, 0.01)、min_speech_duration_ms = 0、max_speech_duration_s = 無限）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VadOptions {
    pub threshold: f32,
    pub min_silence_ms: u32,
    pub speech_pad_ms: u32,
}

impl Default for VadOptions {
    /// Python 版 `detect_speech` の既定（threshold=0.5, min_silence_ms=300, speech_pad_ms=100）。
    fn default() -> Self {
        Self { threshold: 0.5, min_silence_ms: 300, speech_pad_ms: 100 }
    }
}

/// VAD の失敗。
#[derive(Debug)]
pub enum VadError {
    /// sherpa-onnx が VAD を作れなかった（モデルが読めない・形が違う）。
    Create(String),
}

impl fmt::Display for VadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Create(path) => write!(f, "声の検出（Silero VAD）を用意できません: {path}"),
        }
    }
}

impl std::error::Error for VadError {}

/// Silero VAD で発話区間 [(開始秒, 終了秒)] を返す（Python 版 `detect_speech`）。samples は 16kHz mono。
/// model は Silero VAD v6.0 の ONNX（[`crate::models::ensure_vad_model`]）。
pub fn detect_speech(
    samples: &[f32],
    model: &Path,
    opts: &VadOptions,
) -> Result<Vec<(f64, f64)>, VadError> {
    let speeches = speech_timestamps(samples, model, opts)?;
    let sr = f64::from(SAMPLE_RATE);
    Ok(speeches.iter().map(|&(s, e)| (s as f64 / sr, e as f64 / sr)).collect())
}

/// faster-whisper の `get_speech_timestamps` と同じ、サンプル単位の区間（余白を足したあと）。
pub fn speech_timestamps(
    samples: &[f32],
    model: &Path,
    opts: &VadOptions,
) -> Result<Vec<(i64, i64)>, VadError> {
    let audio_len = samples.len() as i64;
    // faster-whisper は末尾を 512 の倍数まで埋める（ちょうど倍数でも 512 足す）。先頭の 64 は、上の 1.。
    let padded_len = audio_len + WINDOW - audio_len % WINDOW;
    let fed_len = CONTEXT + padded_len;
    let seconds = fed_len as f32 / SAMPLE_RATE as f32 + 1.0;
    let min_silence = min_silence_samples(opts.min_silence_ms);

    let config = sherpa_onnx::VadModelConfig {
        silero_vad: sherpa_onnx::SileroVadModelConfig {
            model: Some(model.to_string_lossy().into_owned()),
            threshold: c_api_value(opts.threshold),
            min_silence_duration: c_api_value(opts.min_silence_ms as f32 / 1000.0),
            min_speech_duration: c_api_value(0.0),
            window_size: WINDOW as i32,
            // faster-whisper は区間の長さに上限が無い。sherpa-onnx は、上限を超えると閾値を 0.9 に上げるので、
            // 音声全体より長くして、効かないようにする。
            max_speech_duration: seconds,
        },
        sample_rate: SAMPLE_RATE as i32,
        num_threads: 1, // faster-whisper も 1 スレッド
        provider: Some("cpu".into()),
        ..Default::default()
    };
    // バッファーは区間の全体を持てる大きさにする（足りないと、sherpa-onnx は古いサンプルを捨てる）。
    let vad = sherpa_onnx::VoiceActivityDetector::create(&config, seconds)
        .ok_or_else(|| VadError::Create(model.display().to_string()))?;

    let mut fed = Vec::with_capacity(fed_len as usize);
    fed.resize(CONTEXT as usize, 0.0);
    fed.extend_from_slice(samples);
    fed.resize(fed_len as usize, 0.0);
    // 1 回に 512 ずつ渡す。sherpa-onnx は 1 回の呼び出しの中の窓を「どれかが声なら声」とまとめるので、
    // 1 回に 1 窓だけにして、窓ごとの判定をそのまま区間にする。
    let mut segments = Vec::new();
    for block in fed.chunks(WINDOW as usize) {
        vad.accept_waveform(block);
        drain(&vad, &mut segments);
    }
    vad.flush();
    drain(&vad, &mut segments);

    let raw = raw_from_sherpa(&segments, audio_len, fed_len, min_silence);
    Ok(pad_speeches(raw, audio_len, opts.speech_pad_ms))
}

/// sherpa-onnx の C API（Rust 版が通る入口）は、0 を「指定なし」とみなして既定値に置き換える
/// （c-api.cc の `SHERPA_ONNX_OR`。min_speech_duration 0 → 0.25 秒、min_silence_duration 0 → 0.5 秒、閾値 0 → 0.5）。
/// Python 版の sherpa-onnx は置き換えない。0 の代わりに、サンプル数にすると 0 になる最小の正の数を渡す
/// （C++ は `int32_t = 16000 * 秒` で切り捨てる。閾値は確率との比較にしか使わない）。
fn c_api_value(x: f32) -> f32 {
    if x == 0.0 { f32::MIN_POSITIVE } else { x }
}

fn drain(vad: &sherpa_onnx::VoiceActivityDetector, out: &mut Vec<(i64, i64)>) {
    while let Some(seg) = vad.front() {
        out.push((seg.start(), seg.start() + i64::from(seg.n())));
        vad.pop();
    }
}

/// sherpa-onnx が使う、min_silence のサンプル数（`int(sample_rate * float(秒))`。C++ と同じく f32 で計算して切り捨て）。
pub fn min_silence_samples(min_silence_ms: u32) -> i64 {
    (SAMPLE_RATE as f32 * (min_silence_ms as f32 / 1000.0)) as i64
}

/// sherpa-onnx の区間 [(開始, 終了)]（先頭に 64 を足した位置）を、faster-whisper の余白を足す前の区間へ戻す。
///
/// - 開始: sherpa-onnx は 2 つ目の高い窓 k で声と決め、開始を `512(k+1) - 2×576` に置く。faster-whisper の開始は
///   1 つ目の高い窓の頭 `512(k-1)`（元の位置）。差は 128。
///   sherpa-onnx は開始を、まだ捨てていないサンプルの頭より前に置かない。詰められるのは 2 つの場合だけ:
///   音声の頭（k = 1。開始は 0）と、前の区間が終わった直後の窓で声が始まったとき（min_silence が 128 サンプル
///   未満のときだけ起きる。開始は前の区間の終わり。faster-whisper の開始は、それに min_silence を足した位置）。
/// - 終了: どちらも、neg_threshold を下回った窓 k で数え始め、窓 k + m（512m ≧ min_silence となる最小の m）で
///   終わりと決める。faster-whisper の終了は `512k`、sherpa-onnx は `512(k+m+1) - min_silence`（先頭の 64 込み）。
/// - 音声の終わりまで続いた区間（flush で閉じたもの）は、faster-whisper と同じく音声の長さで終わる。
pub fn raw_from_sherpa(
    segments: &[(i64, i64)],
    audio_len: i64,
    fed_len: i64,
    min_silence: i64,
) -> Vec<(i64, i64)> {
    let m = (min_silence + WINDOW - 1) / WINDOW;
    let end_shift = WINDOW * (m + 1) - min_silence;
    let start_shift = 2 * (WINDOW + CONTEXT) - 2 * WINDOW;
    let mut prev_end: Option<i64> = None;
    segments
        .iter()
        .map(|&(s, e)| {
            let start = match prev_end {
                None if s == 0 => 0,
                Some(pe) if s == pe => s + min_silence,
                _ => s + start_shift,
            };
            prev_end = Some(e);
            let end = if e >= fed_len { audio_len } else { e - end_shift };
            (start, end)
        })
        .collect()
}

/// faster-whisper の `get_speech_timestamps` の最後の段（区間の前後に speech_pad_ms の余白を足す。
/// 次の区間との隙間が余白 2 つぶんより狭ければ、隙間を半分ずつ分ける）。
pub fn pad_speeches(
    mut speeches: Vec<(i64, i64)>,
    audio_len: i64,
    speech_pad_ms: u32,
) -> Vec<(i64, i64)> {
    // speech_pad_samples = sampling_rate * speech_pad_ms / 1000（Python では小数）
    let pad = f64::from(SAMPLE_RATE) * f64::from(speech_pad_ms) / 1000.0;
    let n = speeches.len();
    for i in 0..n {
        if i == 0 {
            speeches[0].0 = (0.0_f64).max(speeches[0].0 as f64 - pad) as i64;
        }
        if i != n - 1 {
            let silence = speeches[i + 1].0 - speeches[i].1;
            if (silence as f64) < 2.0 * pad {
                speeches[i].1 += silence.div_euclid(2);
                speeches[i + 1].0 = 0.max(speeches[i + 1].0 - silence.div_euclid(2));
            } else {
                speeches[i].1 = (audio_len as f64).min(speeches[i].1 as f64 + pad) as i64;
                speeches[i + 1].0 = (0.0_f64).max(speeches[i + 1].0 as f64 - pad) as i64;
            }
        } else {
            speeches[i].1 = (audio_len as f64).min(speeches[i].1 as f64 + pad) as i64;
        }
    }
    speeches
}

/// 発話区間 → v1 chunks（全体を隙間なく覆う）。Python 版 `speech_to_chunks`。
///
/// - 各発話区間の前後に margin 秒の余白を足す（auto-editor の --margin と同じ意味）。
/// - min_cut 秒より短い隙間は切らない（細切れの不自然なカットを避ける）。
/// - 隙間は silent_speed があればその倍速、無ければカット（[`CUT_SPEED`]）。0 も「無し」。
///
/// 戻り値が空なら「発話が見つからなかった」。
pub fn speech_to_chunks(
    ranges: &[(f64, f64)],
    total_sec: f64,
    fps: f64,
    margin: f64,
    min_cut: f64,
    silent_speed: Option<f64>,
) -> Vec<Chunk> {
    if ranges.is_empty() || total_sec <= 0.0 || fps <= 0.0 {
        return Vec::new();
    }
    let mut sorted = ranges.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).expect("区間に NaN は来ない"));
    let padded: Vec<(f64, f64)> =
        sorted.iter().map(|&(s, e)| ((s - margin).max(0.0), total_sec.min(e + margin))).collect();
    let mut merged = vec![padded[0]];
    for &(s, e) in &padded[1..] {
        let last = merged.last_mut().expect("1 つはある");
        if s - last.1 < min_cut {
            last.1 = py_max(last.1, e);
        } else {
            merged.push((s, e));
        }
    }

    let total_frames = (total_sec * fps) as i64;
    let gap_speed = match silent_speed {
        Some(v) if v != 0.0 => v,
        _ => CUT_SPEED,
    };
    let mut chunks: Vec<Chunk> = Vec::new();
    let mut cursor = 0_i64;
    let push = |chunks: &mut Vec<Chunk>, a: i64, b: i64, speed: f64| {
        if b <= a {
            return;
        }
        match chunks.last_mut() {
            Some(last) if last.speed == speed && last.end == a => last.end = b,
            _ => chunks.push(Chunk::new(a, b, speed)),
        }
    };
    for &(s, e) in &merged {
        let fs = cursor.max(round_int(s * fps)).min(total_frames);
        let fe = fs.max(round_int(e * fps)).min(total_frames);
        push(&mut chunks, cursor, fs, gap_speed);
        push(&mut chunks, fs, fe, 1.0);
        cursor = fe;
    }
    push(&mut chunks, cursor, total_frames, gap_speed);
    if !chunks.iter().any(|c| c.speed < CUT_SPEED) {
        return Vec::new();
    }
    chunks
}

/// Python の `max(a, b)`（等しいか比べられなければ a）。
fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

/// auto-editor が入力として読める v1 JSON の中身（Python 版 `write_v1` の `json.dumps(…, ensure_ascii=False,
/// indent=1)` と同じ文字列）。source は呼び出し側で絶対パスにしておく（[`write_v1`] は `std::path::absolute`）。
pub fn v1_json(source: &str, chunks: &[Chunk]) -> String {
    let mut out = String::from("{\n \"version\": \"1\",\n \"source\": ");
    out.push_str(&dumps(&Value::Str(source.to_string())));
    out.push_str(",\n \"chunks\": ");
    if chunks.is_empty() {
        out.push_str("[]");
    } else {
        out.push_str("[\n");
        for (n, c) in chunks.iter().enumerate() {
            if n > 0 {
                out.push_str(",\n");
            }
            out.push_str(&format!(
                "  [\n   {},\n   {},\n   {}\n  ]",
                c.start,
                c.end,
                float_repr(c.speed)
            ));
        }
        out.push_str("\n ]");
    }
    out.push_str("\n}");
    out
}

/// v1 JSON を書く（Python 版 `write_v1`）。source は絶対パスにする。Python の `Path.resolve()` と違い、
/// シンボリックリンクはたどらない（`\\?\` の付いたパスを auto-editor に渡さないため）。
pub fn write_v1(path: &Path, source: &Path, chunks: &[Chunk]) -> io::Result<()> {
    let source = std::path::absolute(source)?;
    fs::write(path, v1_json(&source.to_string_lossy(), chunks))
}

/// v1 JSON の chunks（Python 版 `read_v1_chunks`）。読めなければ空。
///
/// Python 版は、要素の型を見ずに先頭の 3 つを返す。Rust 版は、整数・整数・数でない要素があれば、
/// 読めなかったとして空を返す（区間として使えないため）。
pub fn read_v1_chunks(path: &Path) -> Vec<Chunk> {
    let Ok(text) = fs::read_to_string(path) else { return Vec::new() };
    parse_v1_chunks(&text).unwrap_or_default()
}

fn parse_v1_chunks(text: &str) -> Option<Vec<Chunk>> {
    let data = snipsync_core::session::pyjson::loads(text).ok()?;
    let Value::Dict(d) = data else { return None };
    let Some(list) = d.get("chunks") else { return Some(Vec::new()) };
    let Value::List(items) = list else { return None };
    items
        .iter()
        .map(|c| {
            let Value::List(v) = c else { return None };
            let int = |x: &Value| match x {
                Value::Int(i) => i.as_str().parse::<i64>().ok(),
                _ => None,
            };
            let num = |x: &Value| match x {
                Value::Int(i) => i.to_f64(),
                Value::Float(f) => Some(*f),
                _ => None,
            };
            Some(Chunk::new(int(v.first()?)?, int(v.get(1)?)?, num(v.get(2)?)?))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sherpa_edges_map_back_to_faster_whisper_edges() {
        // 2026-12-10 の試作（同じモデル・同じ音声）で、sherpa-onnx の区間と faster-whisper の区間（余白なし）が
        // この対応で、すべて一致した値の一部。
        let fed = 64 + 357_888;
        let got = raw_from_sherpa(
            &[(14208, 25920), (32128, 67904), (329_600, 357_696)],
            357_500,
            fed,
            4800,
        );
        assert_eq!(got, [(14336, 25088), (32256, 67072), (329_728, 356_864)]);
        // 頭で 0 に詰められた区間と、終わりまで続いた区間
        assert_eq!(
            raw_from_sherpa(&[(0, 9000), (20000, fed)], 357_500, fed, 4800),
            [(0, 8168), (20128, 357_500)]
        );
    }

    #[test]
    fn min_silence_samples_truncate_like_cpp() {
        assert_eq!(min_silence_samples(300), 4800);
        assert_eq!(min_silence_samples(0), 0);
    }

    #[test]
    fn v1_round_trip() {
        let chunks = [Chunk::new(0, 10, CUT_SPEED), Chunk::new(10, 25, 1.0)];
        let text = v1_json("C:\\a\\\"b\".mp4", &chunks);
        assert_eq!(parse_v1_chunks(&text).unwrap(), chunks);
        assert_eq!(parse_v1_chunks("{\"chunks\": [[0, 1.5, 1]]}"), None);
        assert_eq!(parse_v1_chunks("[]"), None);
        assert_eq!(parse_v1_chunks("{}"), Some(Vec::new()));
    }
}
