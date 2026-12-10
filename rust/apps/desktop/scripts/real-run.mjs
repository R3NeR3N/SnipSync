// 本物の窓（cargo tauri dev）で、カットの確認・一括処理・停止を外から確かめる。マウスやキーボードは使わない。
// 使い方:
//   1) 設定の置き場を試験用のフォルダーにして起こす（本物の presets.json を書き換えない）:
//        APPDATA=<試験用> WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 cargo tauri dev
//      <試験用>/SnipSync/bin に auto-editor-31.7.2.exe を置いておくと、取得を省ける。
//   2) node scripts/real-run.mjs <短い動画> <長い動画（停止の確認用。数分以上）>
// 出力: <repo>/local/evidence/real-run-<時刻>/（summary.json と png）
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../../../..");
if (process.argv.length < 4) throw new Error("短い動画と長い動画のパスを渡してください");
// 窓の側はパスを「\」区切りで持つので、比べられるように揃える。
const [short, long] = process.argv.slice(2, 4).map((p) => resolve(p));
const out = join(repo, "local", "evidence", `real-run-${new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19)}`);
mkdirSync(out, { recursive: true });

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${process.env.CDP_PORT ?? "9333"}`);
const page = browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().startsWith("http://localhost:1420"));
if (!page) throw new Error("SnipSync のページが見つかりません");
// 前の実行で開いたファイルを残さないよう、読み込み直してから始める。
await page.reload();
await page.waitForFunction(() => window.__snipsyncDebug?.store != null, null, { timeout: 30000 });
const summary = { short, long, consoleErrors: [], steps: {} };
page.on("console", (m) => {
  if (m.type() === "error") summary.consoleErrors.push(m.text());
});
page.on("pageerror", (e) => summary.consoleErrors.push(`pageerror: ${e.message}`));

const shot = (name) => page.screenshot({ path: join(out, `${name}.png`) });
const wait = (fn, arg, ms = 600000) => page.waitForFunction(fn, arg, { timeout: ms, polling: 200 });
const fileOf = (path) => page.evaluate((p) => window.__snipsyncDebug.store.get().files.find((f) => f.path === p), path);
const aeRunning = () => {
  const outText = execFileSync("tasklist", ["/FI", "IMAGENAME eq auto-editor-31.7.2.exe", "/NH"], { encoding: "utf8" });
  return outText.includes("auto-editor");
};
const setSettings = (patch) =>
  page.evaluate((p) => window.__snipsyncDebug.store.update((s) => ({ ...s, settings: { ...s.settings, ...p } })), patch);
/** いま見ているファイルを替える（一覧で押したのと同じ: そのファイルだけを選ぶ）。 */
const choose = (path) => page.locator(".file-row", { hasText: path.split(/[\\/]/).pop() }).click();
const startAndWait = async () => {
  await page.locator(".toolbar .btn-primary").click();
  await wait(() => window.__snipsyncDebug.run.get().running);
};

summary.steps.start = await page.evaluate(() => ({
  settings: window.__snipsyncDebug.store.get().settings,
  lang: window.__snipsyncDebug.store.get().lang,
  log: window.__snipsyncDebug.store.get().log.lines.map((l) => l.text),
}));

// 1. 短い動画を開く → 本物の auto-editor でカットの確認（波形に区間が重なる・短縮の結果が出る）
await page.evaluate((p) => window.__snipsyncDebug.open([p]), short);
await choose(short);
const t0 = Date.now();
await wait((p) => window.__snipsyncDebug.store.get().files.find((f) => f.path === p)?.preview != null, short, 180000);
summary.steps.preview = { ms: Date.now() - t0, ...(await fileOf(short)).preview, peaks: undefined };
await page.waitForTimeout(300);
await shot("01-preview");

// 2. 字幕なしで処理 → タイムライン（XML）ができる
await setSettings({ srt: false, export: "resolve", run_folder: true });
await startAndWait();
await wait(() => !window.__snipsyncDebug.run.get().running);
const noSubs = await fileOf(short);
summary.steps.runNoSubs = {
  status: noSubs.status,
  timelinePath: noSubs.run?.timelinePath,
  timelineExists: !!noSubs.run?.timelinePath && existsSync(noSubs.run.timelinePath),
  chunks: noSubs.run?.chunks.length,
  outDir: await page.evaluate(() => window.__snipsyncDebug.run.get().lastOutDir),
};
await shot("02-run-no-subs");

// 3. 字幕あり（tiny・CPU）で処理 → モデルの取得の進み具合 → 字幕が表に入る（保存前の確認 = 要確認）
await setSettings({ srt: true, model: "tiny", review: true, language: "ja" });
await startAndWait();
const progressSeen = new Set();
const t1 = Date.now();
while (await page.evaluate(() => window.__snipsyncDebug.run.get().running)) {
  const d = await page.evaluate(() => window.__snipsyncDebug.store.get().detail);
  if (d.text) {
    const kind = d.text.includes("MB") ? "model" : d.text.includes("読み込") ? "load" : d.text.includes("文字起こし") ? "transcribe" : "other";
    if (!progressSeen.has(kind)) {
      progressSeen.add(kind);
      await shot(`03-progress-${kind}`);
    }
  }
  if (Date.now() - t1 > 900000) throw new Error("字幕ありの処理が終わりません");
  await page.waitForTimeout(150);
}
const withSubs = await fileOf(short);
summary.steps.runWithSubs = {
  ms: Date.now() - t1,
  progressSeen: [...progressSeen],
  status: withSubs.status,
  cues: withSubs.cues.slice(0, 6).map((c) => `${c.start.toFixed(2)}-${c.end.toFixed(2)} (${c.sourceStart.toFixed(2)}) ${c.text}`),
  cueCount: withSubs.cues.length,
  pendingPaths: withSubs.run?.pendingPaths,
  timelinePath: withSubs.run?.timelinePath,
  timelineExists: !!withSubs.run?.timelinePath && existsSync(withSubs.run.timelinePath),
};
await page.waitForTimeout(300);
await shot("04-run-with-subs");

// 4. 長い動画で、auto-editor の途中で停止 → auto-editor のプロセスが残らない
await page.evaluate((p) => window.__snipsyncDebug.open([p]), long);
await choose(long);
await wait((p) => window.__snipsyncDebug.store.get().files.find((f) => f.path === p)?.preview != null, long, 300000);
// auto-editor は解析の結果を覚えていて、2 回目の解析は一瞬で終わる（3 時間の音声でも初回 2 秒ほど）。
// 止める間を取れるよう、時間のかかる「メディアの書き出し」（映像を作り直す）の途中で止める。
await setSettings({ srt: false, export: "media" });
const before = aeRunning();
await startAndWait();
const t2 = Date.now();
const isRunning = () => page.evaluate(() => window.__snipsyncDebug.run.get().running);
// auto-editor が見えたらすぐ押す。長い動画でも字幕なしでは数秒で終わるので、待ち時間を挟まない。
let seenDuring = false;
while (!seenDuring && (await isRunning()) && Date.now() - t2 < 60000) seenDuring = aeRunning();
if (!(await isRunning())) throw new Error("停止を押す前に処理が終わりました。もっと長い動画を渡してください");
await page.locator(".toolbar .btn-danger").click();
await shot("05-stopping");
await wait(() => !window.__snipsyncDebug.run.get().running, null, 120000);
const t3 = Date.now();
let leftover = aeRunning();
while (leftover && Date.now() - t3 < 5000) {
  await page.waitForTimeout(250);
  leftover = aeRunning();
}
summary.steps.stop = {
  aeBefore: before,
  aeSeenWhileRunning: seenDuring,
  stopAfterMs: Date.now() - t2,
  aeLeftAfterStop: leftover,
  status: (await fileOf(long)).status,
  log: await page.evaluate(() => window.__snipsyncDebug.store.get().log.lines.slice(-5).map((l) => `${l.tag}: ${l.text}`)),
};
await shot("06-stopped");

summary.steps.outDirFiles = summary.steps.runNoSubs.outDir ? readdirSync(summary.steps.runNoSubs.outDir) : [];
writeFileSync(join(out, "summary.json"), JSON.stringify(summary, null, 2));
console.log(JSON.stringify({ out, ...summary }, null, 2));
await browser.close();
