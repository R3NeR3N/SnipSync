// 色の計算（Python 版 gui/theme.py の blend）。
import { pyRound } from "../util/py";

/** bg の上に、fg を、alpha の濃さで重ねた色（#rrggbb）。 */
export function blend(fg: string, bg: string, alpha: number): string {
  const ch = (c: string, i: number) => Number.parseInt(c.slice(1 + i * 2, 3 + i * 2), 16);
  let out = "#";
  for (let i = 0; i < 3; i++) {
    const v = pyRound(ch(fg, i) * alpha + ch(bg, i) * (1 - alpha));
    out += v.toString(16).padStart(2, "0");
  }
  return out;
}
