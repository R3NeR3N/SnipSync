import { describe, expect, it } from "vitest";
import golden from "../test/golden";
import { pyRound, toFixedHalfEven } from "./py";

describe("Python と同じ丸め（正解データ = Python の実際の結果）", () => {
  it.each(golden.fmt.format_f as [number, number, string][])("format(%s, '.%sf') = %s", (x, d, want) => {
    expect(toFixedHalfEven(x, d)).toBe(want);
  });
  it.each(golden.fmt.round as [number, number][])("round(%s) = %s", (x, want) => {
    expect(pyRound(x)).toBe(want);
  });
});
