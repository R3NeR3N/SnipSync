// 手で打った時刻を秒にする（Python 版 core/manualcuts.py の parse_time）。

const DECIMAL = /^\s*[+-]?(\d+(\.\d*)?|\.\d+)([eE][+-]?\d+)?\s*$/;

/** 「90」「90.5」「1:30」「1:30.25」「0:01:30.250」などを秒にする。読めなければ null。全角も受け付ける。分・秒は 60 未満。 */
export function parseTime(text: string): number | null {
  const s = text.normalize("NFKC").trim().replace(/：/g, ":");
  if (!s) return null;
  const parts = s.split(":");
  if (parts.length > 3) return null;
  const nums: number[] = [];
  for (const p of parts) {
    if (!p.trim()) nums.push(0);
    else if (DECIMAL.test(p)) nums.push(Number(p));
    else return null;
  }
  if (nums.some((n) => n < 0 || !Number.isFinite(n)) || nums.slice(1).some((n) => n >= 60)) return null;
  return nums.reduce((sec, n) => sec * 60 + n, 0);
}
