// ログ。行の数に上限を設け（古い行から捨てる）、警告・エラーの数を数える（ログを隠しているとき、ボタンに出す）。

/** 種類で色を変える（Python 版 side_panels.LogPanel と同じ 5 種類。無印は本文の色）。 */
export type LogTag = "info" | "success" | "error" | "warn" | "muted" | "";

export interface LogLine {
  id: number;
  text: string;
  tag: LogTag;
}

export interface LogState {
  lines: readonly LogLine[];
  /** 最後にクリアしてからの、警告・エラーの数（上限で捨てた行の分も数えたまま）。 */
  problems: number;
  nextId: number;
}

/** 画面に残す行の上限（ハンドオフ §2.4 の 4）。 */
export const LOG_LIMIT = 5000;

export const emptyLog: LogState = { lines: [], problems: 0, nextId: 1 };

export function appendLog(log: LogState, text: string, tag: LogTag = "", limit = LOG_LIMIT): LogState {
  const line: LogLine = { id: log.nextId, text, tag };
  const lines = log.lines.length >= limit ? [...log.lines.slice(log.lines.length - limit + 1), line] : [...log.lines, line];
  const problems = log.problems + (tag === "error" || tag === "warn" ? 1 : 0);
  return { lines, problems, nextId: log.nextId + 1 };
}

export function clearLog(log: LogState): LogState {
  return { lines: [], problems: 0, nextId: log.nextId };
}

/** 書き出し・コピー用の文字列（行の並びのまま）。 */
export function logText(log: LogState): string {
  return log.lines.map((l) => l.text).join("\n");
}
