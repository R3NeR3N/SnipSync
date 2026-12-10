// 起動のログと「GPU を使う」の欄の文言（Python 版 app.py の log_gpu_<状態>・settings_panel.py の gpu_cap_<状態>）。
// Rust 版の GPU は whisper.cpp の Vulkan で、Python 版の文言（CUDA・NVIDIA の部品）は合わないので、Vulkan 版は
// Rust 版で足した文言（i18n/extra.ts）を出す。CPU 版（GPU なし）は Python 版の「GPU が見つかりません」のまま。
import { beforeEach, describe, expect, it } from "vitest";
import { t } from "../i18n";
import { tx } from "../i18n/extra";
import { clearLogLines } from "./actions";
import { appStore } from "./app";
import { logStartup, prefsStore } from "./prefs";
import { DEFAULT_CAPS, gpuTexts } from "./settings";

function lines(): string[] {
  return appStore.get().log.lines.map((l) => l.text);
}

describe("GPU の文言", () => {
  beforeEach(() => {
    clearLogLines();
    appStore.update((s) => ({ ...s, lang: "ja" }));
  });

  it("Vulkan 版: 起動のログは「GPU が見つかりません」ではなく、Vulkan で速くできること", () => {
    prefsStore.update((s) => ({ ...s, caps: { ...DEFAULT_CAPS, cuda: true } }));
    logStartup();
    expect(lines()).toEqual([tx("ja", "x_log_gpu_vulkan")]);
  });

  it("CPU 版: 起動のログは Python 版の「GPU が見つかりません」", () => {
    prefsStore.update((s) => ({ ...s, caps: { ...DEFAULT_CAPS, cuda: false } }));
    logStartup();
    expect(lines()).toEqual([t("ja", "log_gpu_none")]);
  });

  it("欄の補足と説明に、CUDA・NVIDIA の部品の話を出さない", () => {
    for (const lang of ["ja", "en"] as const) {
      for (const cuda of [true, false]) {
        const { caption, tip } = gpuTexts(lang, { ...DEFAULT_CAPS, cuda });
        expect(`${caption} ${tip}`).not.toMatch(/CUDA|NVIDIA|1\.4\s?GB/);
      }
      expect(gpuTexts(lang, { ...DEFAULT_CAPS, cuda: true }).caption).toBe(tx(lang, "x_gpu_cap_vulkan"));
      expect(gpuTexts(lang, { ...DEFAULT_CAPS, cuda: false }).caption).toBe(t(lang, "gpu_cap_none"));
    }
  });
});
