//! Python の丸めを、そのまま再現する。Python の `round()` は偶数丸め（0.5 は偶数の側へ）で、Rust の `f64::round`
//! （0 から遠い側へ）とは違う。フレームの位置や、保存する秒がずれないように、Python 版から移す処理はここを通す。

/// Python の `round(x)`（整数へ。0.5 は偶数の側）。
pub fn round_int(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Python の `round(x, ndigits)`。2 進数の値そのものを、10 進の ndigits 桁へ正しく丸める（`round(2.675, 2) == 2.67`）。
pub fn round_to(x: f64, ndigits: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.ndigits$}").parse().unwrap_or(x)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn halves_go_to_the_even_side_like_python() {
        assert_eq!([0.5, 1.5, 2.5, -0.5, -1.5].map(round_int), [0, 2, 2, 0, -2]);
    }

    #[test]
    fn decimal_rounding_uses_the_exact_binary_value_like_python() {
        assert_eq!(round_to(2.675, 2), 2.67); // 2.675 は 2 進数で 2.67499999…
        assert_eq!(round_to(0.125, 2), 0.12); // ちょうど半分は、偶数の側
        assert_eq!(round_to(0.375, 2), 0.38);
        assert_eq!(round_to(1.0005, 3), 1.0);
    }
}
