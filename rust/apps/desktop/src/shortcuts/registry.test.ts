import { describe, expect, it } from "vitest";
import golden from "../test/golden";
import { BINDINGS, findBinding, isBrowserKey, type FocusInfo, type KeyInput } from "./registry";

const QT_CONTEXT = { window: "window", review: "widget_with_children" } as const;
const QT_OWNER = { window: "MainWindow", review: "ReviewPanel" } as const;

function key(code: string, keyValue: string, mods: Partial<KeyInput> = {}): KeyInput {
  return { code, key: keyValue, ctrlKey: false, shiftKey: false, altKey: false, metaKey: false, ...mods };
}

const NOWHERE: FocusInfo = { inReview: false, editable: false, arrowOwner: false };
const REVIEW_TABLE: FocusInfo = { inReview: true, editable: false, arrowOwner: true };
const REVIEW_TEXT: FocusInfo = { inReview: true, editable: true, arrowOwner: true };

describe("ショートカットの一覧（正解データ = Python 版の窓に実際に登録されていたもの）", () => {
  it("キー・効く範囲・持ち主が、Python 版と全件同じ", () => {
    const ours = BINDINGS.map((b) => ({ keys: b.keys, context: QT_CONTEXT[b.scope], owner: QT_OWNER[b.scope] }));
    const sort = (xs: { keys: string; context: string; owner: string }[]) =>
      [...xs].sort((a, b) => `${a.context}${a.keys}`.localeCompare(`${b.context}${b.keys}`));
    expect(sort(ours)).toEqual(sort(golden.shortcuts));
    expect(ours).toHaveLength(37);
  });
});

describe("キーから動作を選ぶ", () => {
  it("窓のどこでも効く: Space = 再生・停止、Ctrl+O = 開く", () => {
    expect(findBinding(key("Space", " "), NOWHERE)?.action).toBe("playToggle");
    expect(findBinding(key("KeyO", "o", { ctrlKey: true }), NOWHERE)?.action).toBe("open");
    expect(findBinding(key("KeyZ", "Z", { ctrlKey: true, shiftKey: true }), NOWHERE)?.action).toBe("redo");
  });

  it("字幕の欄だけで効く: Ctrl+J は、字幕の欄の外では何もしない", () => {
    expect(findBinding(key("KeyJ", "j", { ctrlKey: true }), REVIEW_TABLE)?.action).toBe("merge");
    expect(findBinding(key("KeyJ", "j", { ctrlKey: true }), NOWHERE)).toBeNull();
  });

  it("字幕の欄の中では、字幕の欄のもの（Ctrl+A = 全行）が窓のものより先", () => {
    expect(findBinding(key("KeyA", "a", { ctrlKey: true }), REVIEW_TABLE)?.action).toBe("selectAllRows");
  });

  it("入力欄の中: 文字・Del・Ctrl+A/C/V/X は入力欄に任せ、Ctrl+S などは効く", () => {
    expect(findBinding(key("Space", " "), REVIEW_TEXT)).toBeNull();
    expect(findBinding(key("KeyJ", "j"), REVIEW_TEXT)).toBeNull();
    expect(findBinding(key("Delete", "Delete"), REVIEW_TEXT)).toBeNull();
    expect(findBinding(key("KeyA", "a", { ctrlKey: true }), REVIEW_TEXT)).toBeNull();
    expect(findBinding(key("KeyS", "s", { ctrlKey: true }), REVIEW_TEXT)?.action).toBe("save");
    expect(findBinding(key("F1", "F1"), REVIEW_TEXT)?.action).toBe("showKeys");
  });

  it("表・一覧の中の ↑↓ は、その部品の移動に使う（Alt+↑↓ は行の移動）", () => {
    expect(findBinding(key("ArrowUp", "ArrowUp"), REVIEW_TABLE)).toBeNull();
    expect(findBinding(key("ArrowUp", "ArrowUp"), NOWHERE)?.action).toBe("prevCut");
    expect(findBinding(key("ArrowDown", "ArrowDown", { altKey: true }), REVIEW_TABLE)?.action).toBe("nextRow");
  });

  it("日本語配列の ¥ キーでも、英語配列の \\ キーでも、Ctrl で「分ける」", () => {
    expect(findBinding(key("IntlYen", "¥", { ctrlKey: true }), REVIEW_TABLE)?.action).toBe("split");
    expect(findBinding(key("Backslash", "\\", { ctrlKey: true }), REVIEW_TABLE)?.action).toBe("split");
  });

  it("修飾キーが余分なら当たらない（Ctrl+Shift+J は Ctrl+J ではない）", () => {
    expect(findBinding(key("KeyJ", "J", { ctrlKey: true, shiftKey: true }), REVIEW_TABLE)).toBeNull();
  });

  it("テンキーの Enter は Ctrl+Enter、本体の Enter は Ctrl+Return", () => {
    expect(findBinding(key("NumpadEnter", "Enter", { ctrlKey: true }), NOWHERE)?.keys).toBe("Ctrl+Enter");
    expect(findBinding(key("Enter", "Enter", { ctrlKey: true }), NOWHERE)?.keys).toBe("Ctrl+Return");
  });

  it("ブラウザーとしてのキー（再読み込み・印刷・拡大）は止める", () => {
    expect(isBrowserKey(key("F5", "F5"))).toBe(true);
    expect(isBrowserKey(key("KeyP", "p", { ctrlKey: true }))).toBe(true);
    // 拡大は、英語配列の Ctrl+Shift+=（「+」）でも、日本語配列の Ctrl+;（「+」）でも止める
    expect(isBrowserKey(key("Equal", "+", { ctrlKey: true, shiftKey: true }))).toBe(true);
    expect(isBrowserKey(key("Semicolon", "+", { ctrlKey: true }))).toBe(true);
    expect(isBrowserKey(key("KeyQ", "q", { ctrlKey: true }))).toBe(false);
  });
});
