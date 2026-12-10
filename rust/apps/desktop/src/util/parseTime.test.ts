import { describe, expect, it } from "vitest";
import { parseTime } from "./parseTime";

describe("parseTime（Python 版 parse_time と同じ）", () => {
  it.each([
    ["90", 90],
    ["90.5", 90.5],
    ["1:30", 90],
    ["1:30.25", 90.25],
    ["0:01:30.250", 90.25],
    ["１：３０", 90],
    [" 2: ", 120],
    [":30", 30],
  ])("%s → %s", (text, sec) => {
    expect(parseTime(text)).toBeCloseTo(sec, 9);
  });

  it.each(["", "abc", "1:60", "1:2:3:4", "-5", "1:-1", "inf", "0x10", "1:30:60"])("%s は読めない", (text) => {
    expect(parseTime(text)).toBeNull();
  });
});
