//! タイムラインの境界（Python 版 `core/subtitles.py` の `chunks_to_boundaries`）。

use crate::Chunk;
use crate::pyround::round_to;

/// 区間 → タイムラインの境界（秒）。先頭 0.0 と終端を含む。
///
/// 残る区間の長さ (end - start) / speed を小数のまま足していき、境界ごとに最も近いフレームへ丸める（.5 は切り上げ）。
/// 長さを丸めてから足すと、倍速の区間でずれが溜まる（PITFALLS 2026-10-03）。tb が 0・残る区間が無いときは空。
pub fn chunks_to_boundaries(chunks: &[Chunk], tb: f64) -> Vec<f64> {
    if chunks.is_empty() || tb == 0.0 {
        return Vec::new();
    }
    let mut out = vec![0.0];
    let mut acc = 0.0;
    for c in chunks.iter().filter(|c| !c.is_cut()) {
        let speed = if c.speed <= 0.0 { 1.0 } else { c.speed };
        acc += (c.end - c.start) as f64 / speed;
        out.push(round_to((acc + 0.5).trunc() / tb, 6));
    }
    if out.len() <= 1 {
        return Vec::new();
    }
    out.sort_by(f64::total_cmp);
    out.dedup();
    out
}
