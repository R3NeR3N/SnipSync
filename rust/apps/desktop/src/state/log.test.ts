import { describe, expect, it } from "vitest";
import { appendLog, clearLog, emptyLog, LOG_LIMIT, logText } from "./log";

describe("ログ", () => {
  it("上限は 5,000 行で、古い行から捨てる", () => {
    let log = emptyLog;
    for (let i = 0; i < LOG_LIMIT + 1200; i++) log = appendLog(log, `行 ${i}`);
    expect(LOG_LIMIT).toBe(5000);
    expect(log.lines).toHaveLength(5000);
    expect(log.lines[0]?.text).toBe("行 1200");
    expect(log.lines.at(-1)?.text).toBe(`行 ${LOG_LIMIT + 1199}`);
  });

  it("警告・エラーを数える（上限で捨てた行の分も数えたまま。クリアで 0）", () => {
    let log = emptyLog;
    log = appendLog(log, "a", "warn", 2);
    log = appendLog(log, "b", "error", 2);
    log = appendLog(log, "c", "info", 2);
    expect(log.lines.map((l) => l.text)).toEqual(["b", "c"]);
    expect(log.problems).toBe(2);
    log = clearLog(log);
    expect(log.problems).toBe(0);
    expect(log.lines).toHaveLength(0);
  });

  it("行の id は捨てても重ならない（React の key に使う）", () => {
    let log = emptyLog;
    for (let i = 0; i < 5; i++) log = appendLog(log, String(i), "", 3);
    const ids = log.lines.map((l) => l.id);
    expect(new Set(ids).size).toBe(3);
    expect(logText(log)).toBe("2\n3\n4");
  });
});
