import { describe, expect, it } from "vitest";
import golden from "../test/golden";
import { fmtTime, fmtTimeStep, formatPrecise, hms, niceStepFine } from "./fmt";

const f = golden.fmt;
// JSON の配列は [数, 文字列] の形だが、型は (number | string)[] になるので、ここで形を決める
const pairs = (xs: (number | string)[][]) => xs as [number, string][];
const triples = <T>(xs: (number | string)[][]) => xs as [number, number, T][];

describe("時刻の書式（正解データ = Python 版の出力）", () => {
  it.each(pairs(f.fmt_time))("fmt_time(%s) = %s", (s, want) => expect(fmtTime(s)).toBe(want));
  it.each(triples<string>(f.fmt_time_step))("fmt_time_step(%s, %s) = %s", (s, step, want) =>
    expect(fmtTimeStep(s, step)).toBe(want),
  );
  it.each(triples<number>(f.nice_step_fine))("nice_step_fine(%s, %s) = %s", (span, w, want) =>
    expect(niceStepFine(span, w)).toBe(want),
  );
  it.each(pairs(f.hms))("hms(%s) = %s", (s, want) => expect(hms(s)).toBe(want));
  it.each(pairs(f.format_precise))("format_precise(%s) = %s", (s, want) => expect(formatPrecise(s)).toBe(want));
});
