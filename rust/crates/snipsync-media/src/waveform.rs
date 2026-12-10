//! 波形プレビュー用の計算（Python 版 `core/waveform.py`）。描画は画面の側。
//!
//! 「どこが切られるか」は auto-editor の v1 JSON（chunks）をそのまま使う。

use snipsync_core::gapfill::py_sum;
use snipsync_core::{CUT_SPEED, Chunk};

/// samples を bins 個に分け、各区間の最大絶対値（0..1）を返す。
pub fn compute_peaks(samples: &[f32], bins: usize) -> Vec<f32> {
    let n = samples.len();
    if n == 0 || bins == 0 {
        return Vec::new();
    }
    let edges = linspace_edges(n, bins.min(n));
    edges.windows(2).map(|w| peak(&samples[w[0]..w[1]])).collect()
}

/// `np.linspace(0, n, bins + 1, dtype=np.int64)`。i 番目は `floor(i * (n / bins))`、最後は n。
pub fn linspace_edges(n: usize, bins: usize) -> Vec<usize> {
    let step = n as f64 / bins as f64;
    let mut edges: Vec<usize> = (0..=bins).map(|i| (i as f64 * step).floor() as usize).collect();
    edges[bins] = n;
    edges
}

/// 最大絶対値。numpy の `max` と同じく、NaN があれば NaN。
fn peak(seg: &[f32]) -> f32 {
    let mut m = f32::NEG_INFINITY;
    for &x in seg {
        let a = x.abs();
        if a.is_nan() {
            return f32::NAN;
        }
        if a > m {
            m = a;
        }
    }
    if seg.is_empty() { 0.0 } else { m }
}

/// 区間の種類。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RegionKind {
    Keep,
    Cut,
    Speed,
}

impl RegionKind {
    /// Python 版の文字列（'keep' / 'cut' / 'speed'）。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Cut => "cut",
            Self::Speed => "speed",
        }
    }
}

/// v1 chunks → [(開始秒, 終了秒, 種類)]。
pub fn chunk_regions(chunks: &[Chunk], fps: f64) -> Vec<(f64, f64, RegionKind)> {
    chunks
        .iter()
        .map(|c| {
            let kind = if c.speed >= CUT_SPEED {
                RegionKind::Cut
            } else if c.speed == 1.0 {
                RegionKind::Keep
            } else {
                RegionKind::Speed
            };
            (c.start as f64 / fps, c.end as f64 / fps, kind)
        })
        .collect()
}

/// 元の長さ・結果の長さ・カット数・削減率。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewStats {
    pub original: f64,
    pub result: f64,
    pub cuts: usize,
    pub saved_pct: f64,
}

/// 倍速化した区間は短縮後の長さで数える。足し算は Python の `sum()` と同じ。
pub fn preview_stats(chunks: &[Chunk], fps: f64) -> PreviewStats {
    let original = py_sum(chunks.iter().map(|c| (c.end - c.start) as f64 / fps));
    let result = py_sum(chunks.iter().filter(|c| c.speed < CUT_SPEED).map(|c| {
        let sp = if c.speed > 0.0 { c.speed } else { 1.0 };
        (c.end - c.start) as f64 / fps / sp
    }));
    let cuts = chunks.iter().filter(|c| c.speed >= CUT_SPEED).count();
    let saved_pct = if original > 0.0 { (1.0 - result / original) * 100.0 } else { 0.0 };
    PreviewStats { original, result, cuts, saved_pct }
}
