//! 拡大したときの、細かい波形（Python 版 `gui/preview.py` の `PreviewController.detail`）。

/// samples（`sample_rate` の mono）の start..end 秒を、横 bins 本に分け、各本の最大絶対値を返す。
/// 区間が空・bins が 0 なら None（Python 版と同じ）。
///
/// - 区間のサンプルが bins より少ないとき: `np.linspace(0, n - 1, bins).astype(int)` の位置の値（同じ値が並ぶ）。
/// - それ以外: 先頭から `n / bins * bins` 個を bins 個ずつに分けた最大値（余りは捨てる）。
pub fn detail_peaks(
    samples: &[f32],
    sample_rate: u32,
    start: f64,
    end: f64,
    bins: usize,
) -> Option<Vec<f32>> {
    let sr = f64::from(sample_rate);
    let a = slice_index(start * sr, samples.len());
    let b = slice_index(end * sr, samples.len());
    let seg = if a < b { &samples[a..b] } else { &[][..] };
    let n = seg.len();
    if n == 0 || bins == 0 {
        return None;
    }
    if n < bins {
        return Some(linspace_index(n - 1, bins).map(|i| seg[i].abs()).collect());
    }
    let per = n / bins;
    Some(seg[..per * bins].chunks_exact(per).map(max_abs).collect())
}

/// Python の `int(x)`（0 に向かって切り捨て）を、スライスの添字にしたもの（負は 0、長さを超えたら長さ）。
fn slice_index(x: f64, len: usize) -> usize {
    if x <= 0.0 { 0 } else { (x.trunc() as usize).min(len) }
}

/// `np.linspace(0, last, num).astype(int)`。i 番目は `i * (last / (num - 1))` を切り捨てた値、最後は last。
fn linspace_index(last: usize, num: usize) -> impl Iterator<Item = usize> {
    let step = if num > 1 { last as f64 / (num - 1) as f64 } else { 0.0 };
    (0..num).map(move |i| if num > 1 && i == num - 1 { last } else { (i as f64 * step) as usize })
}

/// 最大絶対値。numpy の `max` と同じく、NaN があれば NaN。
fn max_abs(seg: &[f32]) -> f32 {
    let mut m = f32::NEG_INFINITY;
    for &x in seg {
        let a = x.abs();
        if a.is_nan() {
            return f32::NAN;
        }
        m = m.max(a);
    }
    m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_range_or_zero_bins_gives_none() {
        let s = [0.5_f32; 100];
        assert_eq!(detail_peaks(&s, 10, 5.0, 5.0, 4), None);
        assert_eq!(detail_peaks(&s, 10, 0.0, 1.0, 0), None);
        assert_eq!(detail_peaks(&s, 10, 20.0, 30.0, 4), None); // 長さの外
    }

    #[test]
    fn fewer_samples_than_bins_repeats_values() {
        let s = [0.1_f32, -0.2, 0.3];
        // linspace(0, 2, 5) = [0, 0.5, 1, 1.5, 2] → [0, 0, 1, 1, 2]
        assert_eq!(detail_peaks(&s, 1, 0.0, 3.0, 5), Some(vec![0.1, 0.1, 0.2, 0.2, 0.3]));
    }

    #[test]
    fn groups_drop_the_remainder() {
        let s = [0.1_f32, -0.9, 0.2, 0.3, 0.8];
        // n = 5, bins = 2 → 2 個ずつ、最後の 1 個は捨てる
        assert_eq!(detail_peaks(&s, 1, 0.0, 5.0, 2), Some(vec![0.9, 0.3]));
    }
}
