// 設定の値の決まりを、Python 版の結果（scripts/golden_settings.py が書き出す settings.golden.json）と比べる。
import { describe, expect, it } from "vitest";
import { DEFAULT_SETTINGS, type Settings } from "./app";
import golden from "./settings.golden.json";
import { applyDict, cutChanged, DEFAULT_CAPS, enabledFields, formatG, normalize } from "./settings";

describe("normalize（Python 版 SettingsModel._normalize）", () => {
  for (const c of golden.normalize) {
    it(`${c.name} = ${JSON.stringify(c.value)}（whisper=${c.caps.whisper}）`, () => {
      const caps = { ...DEFAULT_CAPS, ...c.caps };
      expect(normalize(c.name as keyof Settings, c.value, DEFAULT_SETTINGS, caps)).toEqual(c.result);
    });
  }
});

describe("formatG（Python の f\"{x:g}\"）", () => {
  for (const [x, want] of golden.formatG) {
    it(`${x}`, () => expect(formatG(x as number)).toBe(want));
  }
});

describe("applyDict", () => {
  it("知らないキーは無視し、変わらなければ同じ物を返す", () => {
    expect(applyDict(DEFAULT_SETTINGS, { nope: 1, margin: 0.2 }, DEFAULT_CAPS)).toBe(DEFAULT_SETTINGS);
  });
  it("前の値に対して順に直す（Python 版 set と同じ）", () => {
    const s = applyDict(DEFAULT_SETTINGS, { margin: 0.5, model: "old-model", speed: 0 }, DEFAULT_CAPS);
    expect([s.margin, s.model, s.speed]).toEqual([0.5, "small", 1.1]);
    expect(cutChanged(DEFAULT_SETTINGS, s)).toBe(true);
    expect(cutChanged(DEFAULT_SETTINGS, { ...DEFAULT_SETTINGS, txt: true })).toBe(false);
  });
});

describe("enabledFields（Python 版 settings_panel.py の sync）", () => {
  it("字幕をオフにすると、字幕の項目が押せない", () => {
    const e = enabledFields({ ...DEFAULT_SETTINGS, srt: false }, DEFAULT_CAPS);
    expect([e.subs, e.language, e.multilingual, e.diarize, e.speakers]).toEqual([false, false, false, false, false]);
  });
  it("言語が決まっているモデルでは、言語と混在を選べない", () => {
    const caps = { ...DEFAULT_CAPS, languageFixedModels: ["kotoba-ja"] };
    const e = enabledFields({ ...DEFAULT_SETTINGS, model: "kotoba-ja" }, caps);
    expect([e.language, e.multilingual]).toEqual([false, false]);
  });
  it("方式・無音の扱い・書き出し先で押せる項目が変わる", () => {
    const e = enabledFields({ ...DEFAULT_SETTINGS, cut_mode: "vad", silence: "speed", export: "media" }, DEFAULT_CAPS);
    expect([e.threshold, e.speed, e.markers, e.gpu]).toEqual([false, true, false, false]);
  });
});
