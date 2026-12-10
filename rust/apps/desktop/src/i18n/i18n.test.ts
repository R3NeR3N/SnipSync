import { describe, expect, it } from "vitest";
import golden from "../test/golden";
import { APP_VERSION, format, LANGS, options, STRINGS, t } from ".";

describe("文言（Python 版 i18n.py の全キー）", () => {
  for (const lang of Object.keys(LANGS) as (keyof typeof LANGS)[]) {
    it(`${lang}: キーの集合が正解データと同じ`, () => {
      expect(Object.keys(STRINGS[lang]).sort()).toEqual(Object.keys(golden.i18n[lang]).sort());
    });
    it(`${lang}: 文字列（選択肢の一覧も）が正解データと完全に一致する`, () => {
      expect(STRINGS[lang]).toEqual(golden.i18n[lang]);
    });
  }

  it("ja と en でキーの食い違いが無い", () => {
    expect(Object.keys(STRINGS.en).sort()).toEqual(Object.keys(STRINGS.ja).sort());
  });

  it("題の版は package.json の版", () => {
    expect(t("ja", "title")).toBe(`SnipSync v${APP_VERSION}`);
  });

  it("日英を切り替えると、同じキーで違う文言が出る", () => {
    expect(t("ja", "btn_open")).not.toBe(t("en", "btn_open"));
    expect(options("en", "export_options").resolve).toBe("DaVinci Resolve");
  });

  it("無いキーは、キーをそのまま返す", () => {
    expect(t("ja", "no_such_key")).toBe("no_such_key");
  });
});

describe("書式（Python の str.format と同じ結果）", () => {
  // 期待値は Python 3 で "...".format(...) を実際に評価したもの
  it.each([
    ["{:.0f}% / {}", [12.5, 3], "12% / 3"],
    ["{:.0f}", [13.5], "14"],
    ["{:.1f}", [0.25], "0.2"],
    ["{:.2f}", [2.675], "2.67"],
    ["{:.3f}", [1.0005], "1.000"],
    ["{{x}} {0} {0}", ["a"], "{x} a a"],
    ["{} {}", ["1.5", "b"], "1.5 b"],
    ["{}", [3], "3"],
  ] as const)("%s %j → %s", (tpl, args, want) => {
    expect(format(tpl, args)).toBe(want);
  });

  it("引数が足りなければ止める（黙って空にしない）", () => {
    expect(() => format("{} {}", ["a"])).toThrow(RangeError);
  });
});
