import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import golden from "../test/golden";
import { CUE_BAND, DRAG_PX, FOOT, GAINS, MIN_VIEW, RULER } from "../waveform/model";
import { blend } from "./color";

const css = readFileSync(new URL("./tokens.css", import.meta.url), "utf8");
const fontsCss = readFileSync(new URL("./fonts.css", import.meta.url), "utf8");

/** tokens.css の :root の変数（--名前: 値;）。 */
const vars = new Map([...css.matchAll(/--([\w-]+):\s*([^;]+);/g)].map((m) => [m[1] ?? "", (m[2] ?? "").trim()]));
const th = golden.theme;

describe("デザイントークン（正解データ = Python 版 gui/theme.py の値）", () => {
  const colors = ["BENCH", "PANEL", "WELL", "EDGE", "RAISED", "CHALK", "DUST", "PENCIL", "PENCIL_HOVER", "PENCIL_INK",
    "CUT", "SPEED", "KEEP", "OK", "WARN", "SELECT"] as const;
  it.each(colors)("%s", (name) => {
    expect(vars.get(name.toLowerCase().replace(/_/g, "-"))).toBe(th[name]);
  });

  it.each(["R_PANEL", "R_CONTROL", "R_STRIP", "S1", "S2", "S3", "S4", "S6", "SIZE_WORDMARK", "SIZE_TITLE", "SIZE_BODY",
    "SIZE_CAPTION", "SIZE_MONO"] as const)("%s（px）", (name) => {
    expect(vars.get(name.toLowerCase().replace(/_/g, "-"))).toBe(`${th[name]}px`);
  });

  it("話者の色と、行の地に重ねる濃さ", () => {
    th.SPEAKERS.forEach((c, i) => expect(vars.get(`speaker-${i + 1}`)).toBe(c));
    expect(Number(vars.get("speaker-tint"))).toBe(th.SPEAKER_TINT);
  });

  it("重ねた色（Python 版の blend の結果）", () => {
    const b = th.blends;
    expect(vars.get("cut-wave")).toBe(b.cut_wave);
    expect(vars.get("keep-bar")).toBe(b.keep_bar);
    expect(vars.get("file-selected")).toBe(b.file_selected);
    expect(vars.get("danger-hover")).toBe(b.danger_hover);
    expect(vars.get("row-selected")).toBe(b.row_selected);
    b.cue_fill.forEach((c, i) => expect(vars.get(`cue-fill-${i + 1}`)).toBe(c));
    b.cue_fill_selected.forEach((c, i) => expect(vars.get(`cue-fill-selected-${i + 1}`)).toBe(c));
    b.speaker_tint.forEach((c, i) => expect(vars.get(`speaker-row-${i + 1}`)).toBe(c));
  });

  it("書体: UI・時刻・ファイル名とログの順の先頭が、Python 版と同じ名前", () => {
    const names = (v: string | undefined) => (v ?? "").split(",").map((s) => s.trim().replace(/^"|"$/g, ""));
    expect(names(vars.get("font-ui")).slice(0, 2)).toEqual(th.UI_NAMES);
    expect(names(vars.get("font-mono")).slice(0, 2)).toEqual(th.MONO_NAMES);
    expect(names(vars.get("font-literal")).slice(0, 2)).toEqual(th.LITERAL_NAMES);
  });

  it("同梱のフォントのファイルは、Python 版と同じもの", () => {
    for (const f of th.FONT_FILES) expect(fontsCss).toContain(`@assets/fonts/${f}`);
  });

  it("波形の大きさの定数", () => {
    expect({ RULER, FOOT, CUE_BAND, DRAG_PX, MIN_VIEW, GAINS: [...GAINS] }).toEqual(th.waveform);
  });
});

describe("色の重ね（blend）が Python 版と同じ丸め", () => {
  it("tokens.css の重ねた色を、計算で作り直せる", () => {
    expect(blend(th.CUT, th.WELL, 0.7)).toBe(th.blends.cut_wave);
    expect(blend(th.KEEP, th.WELL, 0.45)).toBe(th.blends.keep_bar);
    expect(blend(th.PENCIL, th.PANEL, 0.22)).toBe(th.blends.file_selected);
    expect(blend(th.CUT, th.PANEL, 0.18)).toBe(th.blends.danger_hover);
    expect(blend(th.PENCIL, th.WELL, 0.28)).toBe(th.blends.row_selected);
    expect(blend(th.PENCIL, th.WELL, 0.42)).toBe(th.SELECT);
    th.SPEAKERS.forEach((c, i) => {
      expect(blend(c, th.WELL, 0.28)).toBe(th.blends.cue_fill[i]);
      expect(blend(c, th.WELL, 0.55)).toBe(th.blends.cue_fill_selected[i]);
      expect(blend(c, th.WELL, th.SPEAKER_TINT)).toBe(th.blends.speaker_tint[i]);
    });
  });
});
