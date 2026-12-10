//! 話者分離（誰がいつ話したか。Python 版 `core/diarize.py` の `diarize` 以降）。
//!
//! sherpa-onnx の `OfflineSpeakerDiarization`（pyannote segmentation-3.0 で区切り、3D-Speaker CAM++ の声の特徴で
//! まとめる）を、Python 版と同じモデル・同じ設定で使う。採用理由は Python 版の先頭のコメントのとおり
//! （PyTorch 不要・モデルはトークン無しで取れる・日本語で CAM++ が過剰に分けない）。

use std::collections::HashMap;
use std::fmt;
use std::path::Path;

use crate::models::{self, ModelError};
use crate::vad::SAMPLE_RATE;

/// 人数を指定しないときの、クラスタリングの閾値。小さいほど話者が増え、大きいほど減る（実測は Python 版のコメント）。
pub const AUTO_THRESHOLD: f32 = 0.8;
/// 発話の合計がこれに満たないラベルは、声の近い大きなラベルへ寄せる候補。
pub const EMBED_MIN_SECONDS: f64 = 30.0;
/// 寄せるのに必要な、声の特徴の近さ（コサイン類似度）。
pub const EMBED_MIN_SIMILARITY: f64 = 0.6;
/// ラベルの声の特徴を求めるのに使う、発話の長さの上限（長い発言から先に使う）。
pub const EMBED_MAX_SECONDS: f64 = 40.0;
/// 短すぎる区間は、声の特徴が不安定なので使わない。
pub const EMBED_TURN_MIN: f64 = 0.8;
pub const EMBED_TURN_MAX: f64 = 10.0;

/// 話者の区間（開始秒, 終了秒, 話者 ID）。
pub type Turn = (f64, f64, i64);

/// 話者分離の失敗。
#[derive(Debug)]
pub enum DiarizeError {
    /// モデルを用意できない。
    Model(ModelError),
    /// sherpa-onnx が設定を受け付けない（モデルファイルが壊れている、など）。
    Config,
    /// 想定外のサンプリング周波数。
    SampleRate(i32),
    /// 処理に失敗した（sherpa-onnx が結果を返さない）。
    Process,
}

impl fmt::Display for DiarizeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Model(e) => write!(f, "{e}"),
            Self::Config => {
                write!(f, "話者分離の設定が不正です（モデルファイルを確認してください）")
            }
            Self::SampleRate(sr) => write!(f, "想定外のサンプルレート: {sr}"),
            Self::Process => write!(f, "話者分離に失敗しました"),
        }
    }
}

impl std::error::Error for DiarizeError {}

impl From<ModelError> for DiarizeError {
    fn from(e: ModelError) -> Self {
        Self::Model(e)
    }
}

/// 話者分離に使うスレッド数（Python 版 `worker_threads`）。コアの半分（最大 8）。
///
/// Python 版は `os.cpu_count()`（PC の論理コア数）を使う。Rust 版は `available_parallelism`（このプロセスが
/// 使ってよい数。ふつうは論理コア数と同じ）を使う。
pub fn worker_threads() -> usize {
    worker_threads_for(std::thread::available_parallelism().ok().map(|n| n.get()))
}

/// [`worker_threads`] の計算。cpus は論理コア数（分からなければ None で、2 とみなす）。
pub fn worker_threads_for(cpus: Option<usize>) -> usize {
    let cpus = match cpus {
        Some(n) if n > 0 => n,
        _ => 2,
    };
    (cpus / 2).clamp(1, 8)
}

fn threads_i32() -> i32 {
    worker_threads() as i32
}

/// 16kHz mono の音声から [(開始秒, 終了秒, 話者 ID)] を返す（開始順。Python 版 `diarize`）。
///
/// - num_speakers: 人数が分かっていれば指定（-1 は自動推定）。
/// - cluster_threshold: 自動推定時の閾値（[`AUTO_THRESHOLD`]）。
/// - on_log: モデルを取得するときの知らせ。
/// - progress: 進み具合（0〜1）を受け取り、true を返すと止める。止めたときは空の結果。
///
/// Python 版との違い:
/// - sherpa-onnx の Rust 版は、進み具合の関数の戻り値を捨てる（C の関数へ常に 0 を返す）ので、
///   処理の途中では止まらない。止める指示を覚えておき、終わったところで空の結果を返す。
/// - 人数の自動推定（num_speakers = -1）で、話者が少なく出ることがある。sherpa-onnx 2.0 で、人数を決める前に
///   「声が窓の 2 割（約 2 秒）に満たない埋め込み」を除く処理（min_active_ratio = 0.2）が入ったため
///   （Python 版が使う 1.13.8 には無い）。短い発話しか無い話者は、近い話者へ寄せられる。区間ごとに 0 にする
///   C API（`SherpaOnnxOfflineSpeakerDiarizationCreateOfflineStream` と `SherpaOnnxOfflineStreamSetOption`）は
///   あるが、Rust の crate が公開しておらず、使うには unsafe が要る。比べた結果は `tests/models.rs`。
pub fn diarize(
    samples: &[f32],
    num_speakers: i32,
    cluster_threshold: f32,
    on_log: &mut dyn FnMut(&str),
    progress: &mut dyn FnMut(f64) -> bool,
) -> Result<Vec<Turn>, DiarizeError> {
    let (seg, emb) = models::ensure_models(on_log)?;
    diarize_with(&seg, &emb, samples, num_speakers, cluster_threshold, progress)
}

/// [`diarize`] のモデルのパスを渡す形。
pub fn diarize_with(
    seg: &Path,
    emb: &Path,
    samples: &[f32],
    num_speakers: i32,
    cluster_threshold: f32,
    progress: &mut dyn FnMut(f64) -> bool,
) -> Result<Vec<Turn>, DiarizeError> {
    let threads = threads_i32();
    let config = sherpa_onnx::OfflineSpeakerDiarizationConfig {
        segmentation: sherpa_onnx::OfflineSpeakerSegmentationModelConfig {
            pyannote: sherpa_onnx::OfflineSpeakerSegmentationPyannoteModelConfig {
                model: Some(seg.to_string_lossy().into_owned()),
                ..Default::default()
            },
            num_threads: threads,
            ..Default::default()
        },
        embedding: sherpa_onnx::SpeakerEmbeddingExtractorConfig {
            model: Some(emb.to_string_lossy().into_owned()),
            num_threads: threads,
            ..Default::default()
        },
        clustering: sherpa_onnx::FastClusteringConfig {
            num_clusters: num_speakers,
            threshold: cluster_threshold,
            ..Default::default()
        },
        min_duration_on: 0.3,
        min_duration_off: 0.5,
    };
    let engine =
        sherpa_onnx::OfflineSpeakerDiarization::create(&config).ok_or(DiarizeError::Config)?;
    if engine.sample_rate() != SAMPLE_RATE as i32 {
        return Err(DiarizeError::SampleRate(engine.sample_rate()));
    }

    let mut stopped = false;
    let result = engine
        .process_with_callback(samples, |done, total| {
            if !stopped
                && progress(if total != 0 { f64::from(done) / f64::from(total) } else { 1.0 })
            {
                stopped = true;
            }
        })
        .ok_or(DiarizeError::Process)?;
    if stopped {
        return Ok(Vec::new());
    }
    Ok(result
        .sort_by_start_time()
        .iter()
        .map(|r| (f64::from(r.start), f64::from(r.end), i64::from(r.speaker)))
        .collect())
}

/// 区間の音声から、声の特徴（ベクトル）を求めるもの。用意できなければ None（短すぎる、など）。
pub trait Embedder {
    fn embed(&mut self, samples: &[f32]) -> Option<Vec<f32>>;
}

/// sherpa-onnx の `SpeakerEmbeddingExtractor`（CAM++）。
pub struct SherpaEmbedder(sherpa_onnx::SpeakerEmbeddingExtractor);

impl SherpaEmbedder {
    pub fn new(emb: &Path) -> Result<Self, DiarizeError> {
        let config = sherpa_onnx::SpeakerEmbeddingExtractorConfig {
            model: Some(emb.to_string_lossy().into_owned()),
            num_threads: threads_i32(),
            ..Default::default()
        };
        sherpa_onnx::SpeakerEmbeddingExtractor::create(&config)
            .map(Self)
            .ok_or(DiarizeError::Config)
    }
}

impl Embedder for SherpaEmbedder {
    fn embed(&mut self, samples: &[f32]) -> Option<Vec<f32>> {
        let stream = self.0.create_stream()?;
        stream.accept_waveform(SAMPLE_RATE as i32, samples);
        stream.input_finished();
        if !self.0.is_ready(&stream) {
            return None;
        }
        self.0.compute(&stream)
    }
}

/// ラベルごとの「声の特徴」（長さ 1 に揃えた平均。Python 版 `label_embeddings`）。
/// 使える区間が無いラベルは入らない。並びは、ラベルが turns に初めて出た順。
pub fn label_embeddings(
    samples: &[f32],
    turns: &[Turn],
    on_log: &mut dyn FnMut(&str),
) -> Result<Vec<(i64, Vec<f32>)>, DiarizeError> {
    let (_seg, emb) = models::ensure_models(on_log)?;
    let mut embedder = SherpaEmbedder::new(&emb)?;
    Ok(label_embeddings_with(samples, turns, &mut embedder))
}

/// [`label_embeddings`] の計算（声の特徴を求めるものを渡す形）。長い区間から先に、合計 [`EMBED_MAX_SECONDS`] 秒まで使う。
pub fn label_embeddings_with(
    samples: &[f32],
    turns: &[Turn],
    embedder: &mut dyn Embedder,
) -> Vec<(i64, Vec<f32>)> {
    let mut spans: Vec<(i64, Vec<(f64, f64)>)> = Vec::new();
    for &(s, e, k) in turns {
        match spans.iter_mut().find(|(label, _)| *label == k) {
            Some((_, items)) => items.push((s, e)),
            None => spans.push((k, vec![(s, e)])),
        }
    }
    let sr = f64::from(SAMPLE_RATE);
    let mut out = Vec::new();
    for (k, mut items) in spans {
        // Python の sort(reverse=True) は安定（同じ長さなら元の順）
        items.sort_by(|a, b| {
            (b.1 - b.0).partial_cmp(&(a.1 - a.0)).unwrap_or(std::cmp::Ordering::Equal)
        });
        let mut vecs: Vec<Vec<f32>> = Vec::new();
        let mut used = 0.0;
        for (s, e) in items {
            if e - s < EMBED_TURN_MIN {
                continue;
            }
            let take = if EMBED_TURN_MAX < e - s { EMBED_TURN_MAX } else { e - s };
            let piece = py_slice(samples, (s * sr) as i64, ((s + take) * sr) as i64);
            if let Some(v) = embedder.embed(piece) {
                vecs.push(normalized(&v));
            }
            used += take;
            if used >= EMBED_MAX_SECONDS {
                break;
            }
        }
        if !vecs.is_empty() {
            out.push((k, normalized(&mean(&vecs))));
        }
    }
    out
}

/// Python の `samples[a:b]`（範囲の外は詰める。負の位置は後ろから数える）。
fn py_slice(samples: &[f32], a: i64, b: i64) -> &[f32] {
    let n = samples.len() as i64;
    let fix = |i: i64| if i < 0 { (n + i).max(0) } else { i.min(n) } as usize;
    let (a, b) = (fix(a), fix(b));
    if a < b { &samples[a..b] } else { &[] }
}

/// v / (|v| + 1e-9)（numpy の float32 の計算。和は前から順に足す）。
fn normalized(v: &[f32]) -> Vec<f32> {
    let norm = v.iter().map(|x| x * x).sum::<f32>().sqrt() + 1e-9_f32;
    v.iter().map(|x| x / norm).collect()
}

/// 行ごとの平均（numpy の `mean(axis=0)` は float32 のまま、前の行から順に足して、行数で割る）。
fn mean(vecs: &[Vec<f32>]) -> Vec<f32> {
    let dim = vecs.iter().map(Vec::len).max().unwrap_or(0);
    let mut sum = vec![0.0_f32; dim];
    for v in vecs {
        for (acc, x) in sum.iter_mut().zip(v) {
            *acc += x;
        }
    }
    let n = vecs.len() as f32;
    sum.iter().map(|x| x / n).collect()
}

/// 発話の合計が min_seconds に満たないラベルを、声の特徴が min_similarity 以上近い、いちばん近い大きなラベルへ
/// 寄せる（Python 版 `merge_similar_small_labels`）。近いものが無いラベルは、そのまま（別の人かもしれないので、
/// 無理に寄せない）。
///
/// 近さは float32 の内積（numpy の `np.dot`）。Python 版は BLAS が足す順で計算するので、ちょうど閾値の上の値では、
/// 最後の桁の違いで結果が分かれることがある。
pub fn merge_similar_small_labels(
    turns: &[Turn],
    vectors: &[(i64, Vec<f32>)],
    min_seconds: f64,
    min_similarity: f64,
) -> Vec<Turn> {
    let vec_of: HashMap<i64, &Vec<f32>> = vectors.iter().map(|(k, v)| (*k, v)).collect();
    let mut total: Vec<(i64, f64)> = Vec::new();
    for &(s, e, k) in turns {
        match total.iter_mut().find(|(label, _)| *label == k) {
            Some((_, sum)) => *sum += e - s,
            None => total.push((k, e - s)),
        }
    }
    let big: Vec<i64> = total
        .iter()
        .filter(|(k, v)| *v >= min_seconds && vec_of.contains_key(k))
        .map(|(k, _)| *k)
        .collect();
    let mut mapping: HashMap<i64, i64> = HashMap::new();
    for &(k, v) in &total {
        let Some(vk) = vec_of.get(&k) else { continue };
        if v >= min_seconds || big.is_empty() {
            continue;
        }
        // Python の max(sims, key=…) は、いちばん大きいもののうち最初
        let mut best: Option<(i64, f64)> = None;
        for &b in &big {
            let sim = f64::from(dot(vk, vec_of[&b]));
            if best.is_none_or(|(_, top)| sim > top) {
                best = Some((b, sim));
            }
        }
        if let Some((b, sim)) = best
            && sim >= min_similarity
        {
            mapping.insert(k, b);
        }
    }
    turns.iter().map(|&(s, e, k)| (s, e, *mapping.get(&k).unwrap_or(&k))).collect()
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    a.iter().zip(b).map(|(x, y)| x * y).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn threads_are_half_the_cores_between_1_and_8() {
        let got: Vec<usize> =
            [None, Some(0), Some(1), Some(2), Some(3), Some(16), Some(17), Some(64)]
                .map(worker_threads_for)
                .into();
        assert_eq!(got, [1, 1, 1, 1, 1, 8, 8, 8]);
        assert_eq!(worker_threads_for(Some(12)), 6);
    }

    #[test]
    fn slices_like_python() {
        let s = [0.0, 1.0, 2.0, 3.0];
        assert_eq!(py_slice(&s, 1, 3), &[1.0, 2.0]);
        assert_eq!(py_slice(&s, 3, 99), &[3.0]);
        assert!(py_slice(&s, 5, 9).is_empty());
        assert_eq!(py_slice(&s, -1, 4), &[3.0]);
    }
}
