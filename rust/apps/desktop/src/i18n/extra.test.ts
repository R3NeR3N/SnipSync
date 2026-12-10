import { describe, expect, it } from "vitest";
import { STRINGS } from ".";
import { EXTRA, tx } from "./extra";

describe("Rust 版で足した文言", () => {
  it("ja と en で、キーが同じ", () => {
    expect(Object.keys(EXTRA.en).sort()).toEqual(Object.keys(EXTRA.ja).sort());
  });

  it("Python 版の文言のキーと重ならない", () => {
    for (const k of Object.keys(EXTRA.ja)) expect(STRINGS.ja[k]).toBeUndefined();
  });

  it("書式に引数を当てはめる", () => {
    expect(tx("ja", "x_hits", 3)).toBe("3 件");
    expect(tx("en", "x_replaced", 2)).toContain("2 subtitles");
  });
});
