// 本物の窓（cargo tauri dev）を外から確かめる。マウスやキーボードは使わない。
// 使い方:
//   1) WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 cargo tauri dev
//   2) node scripts/real-window.mjs <動画の絶対パス>
// WebView2 の中のページにつなぎ、偽物ではない Tauri の上で、ファイルを開いて波形が出るまでを撮る。
// 出力: <repo>/local/evidence/real-<時刻>/（summary.json と png）
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../../../..");
const media = process.argv[2];
if (!media) throw new Error("動画の絶対パスを渡してください");
const port = process.env.CDP_PORT ?? "9333";
const out = join(repo, "local", "evidence", `real-${new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19)}`);
mkdirSync(out, { recursive: true });

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
const page = browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().startsWith("http://localhost:1420"));
if (!page) throw new Error("SnipSync のページが見つかりません");

const consoleErrors = [];
page.on("console", (m) => {
  if (m.type() === "error" || m.type() === "warning") consoleErrors.push(`${m.type()}: ${m.text()}`);
});
page.on("pageerror", (e) => consoleErrors.push(`pageerror: ${e.message}`));

const summary = { media, url: page.url() };
// 9333 番を開くのは WebView2（cargo tauri dev の窓）だけなので、つながった時点で本物の窓。
summary.tauriInternals = await page.evaluate(() => "__TAURI_INTERNALS__" in window);
summary.userAgent = await page.evaluate(() => navigator.userAgent);
summary.title = await page.title();
summary.viewport = await page.evaluate(() => ({ w: innerWidth, h: innerHeight, dpr: devicePixelRatio }));
await page.screenshot({ path: join(out, "01-start.png") });

const t0 = Date.now();
await page.evaluate((p) => window.__snipsyncDebug.open([p]), media);
await page.waitForFunction(
  () => {
    const f = window.__snipsyncDebug.store.get().files.at(-1);
    return f && (f.wave.kind === "ready" || f.wave.kind === "error");
  },
  null,
  { timeout: 60000 },
);
summary.openMs = Date.now() - t0;
summary.file = await page.evaluate(() => {
  const f = window.__snipsyncDebug.store.get().files.at(-1);
  const w = f.wave;
  return {
    name: f.name,
    info: f.info,
    wave: w.kind === "ready" ? { kind: w.kind, duration: w.data.duration, bins: w.data.peaks?.length ?? null } : w,
  };
});
await page.waitForTimeout(500);
await page.screenshot({ path: join(out, "02-waveform.png") });

// 拡大して、細かい波形（waveform_detail）も本物のコマンドで取り寄せる。
const canvas = page.locator("canvas").first();
const box = await canvas.boundingBox();
if (box) {
  await page.mouse.move(box.x + box.width * 0.4, box.y + box.height / 2);
  for (let i = 0; i < 6; i++) {
    await page.mouse.wheel(0, -120);
    await page.waitForTimeout(80);
  }
  await page.waitForTimeout(1200);
  await page.screenshot({ path: join(out, "03-zoomed.png") });
}

summary.fps = await page.evaluate(() => window.__snipsyncDebug.measure(3000, 5, 1));
summary.consoleErrors = consoleErrors;
writeFileSync(join(out, "summary.json"), JSON.stringify(summary, null, 2));
console.log(JSON.stringify({ out, ...summary }, null, 2));
await browser.close();
