// 更新の確認の窓の、文言の決まり（Python 版 gui/update_logic.py の mb・Findings.has_news、dialogs.py の UpdateDialog の見出し）。
// mb は、Python 版から書き出した正解データ（rust/golden/updater.json の mb。scripts/golden_updater.py が作る）と全件照合する。
import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";
import type { UpdateView } from "../backend/update-commands";
import { appHead, hasNews, mb, modelsLine, notesOf } from "./updates";

const golden = JSON.parse(readFileSync(new URL("../../../../golden/updater.json", import.meta.url), "utf8")) as {
  mb: { n: number; out: string }[];
};

const base: UpdateView = {
  current: "0.3.0",
  release: null,
  appError: "",
  models: [],
  modelsChecked: 0,
  modelsFailed: 0,
};
const release = { version: "0.4.0", notes: { ja: "日本語の説明", en: "English notes" }, size: 134548719, canInstall: true };

describe("mb", () => {
  it("Python 版の mb と全件同じ（3 桁ごとのカンマ・ちょうど真ん中は偶数の側）", () => {
    expect(golden.mb.length).toBeGreaterThan(10);
    for (const { n, out } of golden.mb) expect(mb(n), String(n)).toBe(out);
  });
});

describe("hasNews", () => {
  it("本体の新しい版か、モデルの更新があれば true", () => {
    expect(hasNews(base)).toBe(false);
    expect(hasNews({ ...base, release })).toBe(true);
    expect(hasNews({ ...base, models: [{ key: "small", size: 1 }] })).toBe(true);
  });
});

describe("appHead", () => {
  it("新しい版が無ければ、最新か、確認できなかった理由", () => {
    expect(appHead(base, "ja")).toBe("最新の版です（v0.3.0）。");
    expect(appHead({ ...base, appError: "通信できません" }, "en")).toBe("Could not check for a new version: 通信できません");
  });
  it("新しい版は、大きさが分かれば MB を添える", () => {
    expect(appHead({ ...base, release }, "ja")).toBe("新しい版 v0.4.0 があります（いまは v0.3.0。ダウンロードは約 135 MB）。");
    expect(appHead({ ...base, release: { ...release, size: 0 } }, "en")).toBe("Version 0.4.0 is available (you have 0.3.0).");
  });
});

describe("notesOf", () => {
  it("いまの言語の説明文（英語以外は日本語の側）", () => {
    expect(notesOf(release, "en")).toBe("English notes");
    expect(notesOf(release, "ja")).toBe("日本語の説明");
  });
});

describe("modelsLine", () => {
  it("更新が無いときの一文（確認できなかったもの → 全部最新 → 取得済みが無い の順）", () => {
    expect(modelsLine({ ...base, modelsFailed: 1, modelsChecked: 2 }, "ja")).toBe(
      "確認できなかったモデルがあります。通信を確かめて、もう一度「今すぐ確認」を押してください。",
    );
    expect(modelsLine({ ...base, modelsChecked: 2 }, "en")).toBe("All the models you have downloaded are up to date.");
    expect(modelsLine(base, "en")).toBe("There are no downloaded models to check.");
  });
});
