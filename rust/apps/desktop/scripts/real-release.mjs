// 製品版（rust/tools/build-release.ps1 が作った SnipSync.exe）を外から確かめる。マウスやキーボードは使わない。
// 製品版には確認用の入口（window.__snipsyncDebug）が無いので、画面と同じ Tauri の invoke で処理（start_run）を頼み、
// 出来事（run:*）を受け取る。確かめるのは Rust の側（同梱の FFmpeg の DLL・auto-editor・文字起こし）が配布物の中で動くか。
// 使い方:
//   1) 試験用の置き場で起こす（本物の presets.json・モデルの置き場・WebView2 のデータを使わない）:
//        $env:APPDATA = '<試験用>\appdata'; $env:WEBVIEW2_USER_DATA_FOLDER = '<試験用>\webview2'
//        $env:WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS = '--remote-debugging-port=9334'; & '<配布物>\SnipSync.exe'
//   2) node scripts/real-release.mjs <動画> [モデル（既定 base）]
// 出力: 標準出力に JSON。画面の png は <repo>/local/evidence/real-release-<時刻>/。
import { existsSync, mkdirSync, readdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../../../..");
if (process.argv.length < 3) throw new Error("動画のパスを渡してください");
const media = resolve(process.argv[2]);
const model = process.argv[3] ?? "base";
const out = join(repo, "local", "evidence", `real-release-${new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19)}`);
mkdirSync(out, { recursive: true });

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${process.env.CDP_PORT ?? "9334"}`);
// 製品版の画面は http://tauri.localhost から読む（開発の起動は http://localhost:1420）。
const page = browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().startsWith("http://tauri.localhost"));
if (!page) throw new Error("製品版の SnipSync のページが見つかりません");
const consoleErrors = [];
page.on("console", (m) => m.type() === "error" && consoleErrors.push(m.text()));
page.on("pageerror", (e) => consoleErrors.push(`pageerror: ${e.message}`));
await page.waitForFunction(() => document.querySelector(".toolbar") != null, null, { timeout: 30000 });
await page.screenshot({ path: join(out, "01-started.png") });

/** 1 回の処理。画面の既定の設定（src/state/app.ts の DEFAULT_SETTINGS）から、書き出しの形式などを替える。 */
const runOnce = (exportKey) =>
  page.evaluate(
    async ({ path, model, exportKey }) => {
      const T = window.__TAURI_INTERNALS__;
      const logs = [];
      const files = [];
      const progress = new Set();
      let finish;
      const done = new Promise((r) => (finish = r));
      const listen = (event, fn) =>
        T.invoke("plugin:event|listen", { event, target: { kind: "Any" }, handler: T.transformCallback((e) => fn(e.payload)) });
      await listen("run:log", (p) => logs.push(`${p.tag}: ${p.text}`));
      await listen("run:progress", (p) => progress.add(p.kind));
      await listen("run:file", (p) => files.push({ status: p.status, outDir: p.outDir, result: p.result ? Object.keys(p.result) : null }));
      await listen("run:done", (p) => finish(p));
      const settings = {
        margin: 0.2, threshold: 4.0, speed: 8.0, cut_mode: "threshold", silence: "cut", export: exportKey, srt: true,
        model, language: "ja", multilingual: false, gpu: true, snap_srt: true, line_chars: 20, diarize: false,
        speakers: "auto", hotwords: "", txt: false, md: false, review: false, markers: true, punctuate: true,
        reading: true, run_folder: true, speaker_labels: true, output_dir: "",
      };
      const d = new Date();
      const now = { year: d.getFullYear(), month: d.getMonth() + 1, day: d.getDate(), hour: d.getHours(), minute: d.getMinutes(), second: d.getSeconds() };
      const caps = await T.invoke("run_caps");
      const t0 = performance.now();
      await T.invoke("start_run", { request: { files: [{ id: `release-${exportKey}`, path }], settings, lang: "ja", now } });
      const result = await done;
      return { exportKey, caps, done: result, ms: Math.round(performance.now() - t0), progress: [...progress], files, logs };
    },
    { path: media, model, exportKey },
  );

const runs = [];
for (const exportKey of ["premiere", "resolve"]) {
  const r = await runOnce(exportKey);
  const outDir = r.files.find((f) => f.outDir)?.outDir;
  r.outFiles = outDir && existsSync(outDir) ? readdirSync(outDir) : [];
  const srt = r.outFiles.find((n) => n.endsWith(".srt"));
  r.srtHead = srt ? readFileSync(join(outDir, srt), "utf8").split(/\r?\n/).slice(0, 12) : null;
  const timeline = r.outFiles.find((n) => n.endsWith(".xml") || n.endsWith(".fcpxml"));
  r.timelineHead = timeline ? readFileSync(join(outDir, timeline), "utf8").slice(0, 200) : null;
  r.outDir = outDir;
  runs.push(r);
  await page.screenshot({ path: join(out, `02-done-${exportKey}.png`) });
}

const summary = { media, model, out, consoleErrors, runs };
writeFileSync(join(out, "summary.json"), JSON.stringify(summary, null, 2));
console.log(JSON.stringify(summary, null, 2));
await browser.close();
