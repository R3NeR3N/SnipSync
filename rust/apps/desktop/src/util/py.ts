// Python と同じ結果になる、数の丸め。Python 版の画面と同じ文字列を出すために使う。

/** 2 進数でちょうど真ん中か（x.5）。x を 2 倍するのは誤差が出ない（2 の累乗）ので、そのまま比べてよい。 */
function isTie(x: number): boolean {
  return Number.isFinite(x) && !Number.isInteger(x) && Number.isInteger(x * 2);
}

/** Python の round(x)（ちょうど真ん中は偶数の側へ）。 */
export function pyRound(x: number): number {
  if (isTie(x)) {
    const down = Math.floor(x);
    return down % 2 === 0 ? down : down + 1;
  }
  return Math.round(x);
}

/**
 * Python の `format(x, ".Nf")`。JS の toFixed も、2 進数の値そのものを正確に丸める（Python と同じ）が、
 * ちょうど真ん中（2.5・0.125 など）を Python は偶数の側へ、toFixed は 0 から遠い側へ丸める。そこだけ直す。
 *
 * 「ちょうど真ん中か」は、x に 10^N を掛けて調べてはいけない（2.675 × 100 が誤差で 267.5 になり、真ん中と誤る）。
 * toFixed で、2 進数の値の正確な 10 進の桁を出して調べる（倍精度の小数部は、この範囲の値なら 100 桁に収まる）。
 */
export function toFixedHalfEven(x: number, digits: number): string {
  const plain = x.toFixed(digits);
  if (!Number.isFinite(x)) return plain;
  const exact = Math.abs(x).toFixed(Math.min(100, digits + 80));
  const frac = exact.split(".")[1] ?? "";
  const tie = frac[digits] === "5" && /^0*$/.test(frac.slice(digits + 1));
  if (!tie) return plain;
  // ちょうど真ん中: 切り捨てた値の最後の桁が偶数なら切り捨て、奇数なら toFixed（0 から遠い側）のまま
  const kept = exact.slice(0, exact.length - frac.length + digits - (digits === 0 ? 1 : 0));
  const last = Number(kept.replace(".", "").at(-1));
  if (last % 2 !== 0) return plain;
  return `${x < 0 ? "-" : ""}${kept}`;
}
