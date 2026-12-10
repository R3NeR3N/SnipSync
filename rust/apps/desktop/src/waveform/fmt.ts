// 時刻の書式（Python 版 gui/fmt.py）。画面に依存しない。
import { pyRound, toFixedHalfEven } from "../util/py";

function pad2(n: number): string {
  return String(n).padStart(2, "0");
}

export function fmtTime(sec: number): string {
  const s0 = Math.max(0, Math.trunc(pyRound(sec)));
  const h = Math.floor(s0 / 3600);
  const m = Math.floor((s0 % 3600) / 60);
  const s = s0 % 60;
  return h ? `${h}:${pad2(m)}:${pad2(s)}` : `${m}:${pad2(s)}`;
}

/** 拡大しているときの、時間軸の目盛りの間隔（秒）。0.05 秒まで細かくできる。 */
export function niceStepFine(span: number, widthPx: number, minPx = 96): number {
  const perPx = span / Math.max(widthPx, 1);
  for (const step of [0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200]) {
    if (step / perPx >= minPx) return step;
  }
  return 7200;
}

/** 目盛りの間隔に合わせた時刻。1 秒より細かいときは、小数も出す。 */
export function fmtTimeStep(sec: number, step: number): string {
  if (step >= 1) return fmtTime(sec);
  const digits = step < 0.1 ? 2 : 1;
  const v = Math.max(0, sec);
  let m = Math.floor(v / 60);
  const s = v % 60;
  const h = Math.floor(m / 60);
  m = m % 60;
  // Python の f"{s:0{3 + digits}.{digits}f}"（幅 3 + digits、0 で埋める）
  const body = toFixedHalfEven(s, digits).padStart(3 + digits, "0");
  return h ? `${h}:${pad2(m)}:${body}` : `${m}:${body}`;
}

/** 字幕の表の時刻「HH:MM:SS」（Python 版 core/transcript.py の hms。秒は切り捨て）。 */
export function hms(seconds: number): string {
  const total = Math.trunc(seconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total - h * 3600) / 60);
  const s = total - h * 3600 - m * 60;
  return `${pad2(h)}:${pad2(m)}:${pad2(s)}`;
}

/** 秒を「H:MM:SS.mmm」にする（Python 版 core/manualcuts.py の format_precise。手動区間の数値の欄）。 */
export function formatPrecise(sec: number): string {
  const ms = pyRound(Math.max(0, sec) * 1000);
  const h = Math.floor(ms / 3_600_000);
  const m = Math.floor((ms % 3_600_000) / 60_000);
  const s = Math.floor((ms % 60_000) / 1000);
  return `${h}:${pad2(m)}:${pad2(s)}.${String(ms % 1000).padStart(3, "0")}`;
}
