// 本物の窓（cargo tauri dev）で、(1) 未保存の字幕の確認（保存する・保存しない・キャンセル）と、(2) 保存のあとの
// タイムラインの書き直しを確かめる。マウスやキーボードの代わりに、窓の中の要素を押す・デバッグの口を呼ぶ。
// 使い方:
//   1) 設定の置き場を試験用のフォルダーにして起こす（本物の presets.json・モデルの置き場を使わない）:
//        APPDATA=<試験用> WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 cargo tauri dev
//      <試験用>/SnipSync/bin に auto-editor-31.7.2.exe を置いておくと、取得を省ける（文字起こしは tiny を取得する）。
//   2) node scripts/real-guards.mjs <話している音声か動画> <出力フォルダー>
// 出力: <repo>/local/evidence/real-guards-<時刻>/（summary.json と png）
import { existsSync, mkdirSync, readFileSync, statSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../../../..");
if (process.argv.length < 4) throw new Error("入力と出力フォルダーのパスを渡してください");
const [input, outDir] = process.argv.slice(2, 4).map((p) => resolve(p));
mkdirSync(outDir, { recursive: true });
const out = join(repo, "local", "evidence", `real-guards-${new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19)}`);
mkdirSync(out, { recursive: true });

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${process.env.CDP_PORT ?? "9333"}`);
const page = browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().startsWith("http://localhost:1420"));
if (!page) throw new Error("SnipSync のページが見つかりません");
await page.reload();
await page.waitForFunction(() => window.__snipsyncDebug?.store != null, null, { timeout: 30000 });
const summary = { input, outDir, consoleErrors: [], steps: {} };
page.on("console", (m) => {
  if (m.type() === "error") summary.consoleErrors.push(m.text());
});
page.on("pageerror", (e) => summary.consoleErrors.push(`pageerror: ${e.message}`));

let n = 0;
const shot = async (name) => {
  await page.waitForTimeout(250);
  await page.screenshot({ path: join(out, `${String(++n).padStart(2, "0")}-${name}.png`) });
};
const wait = (fn, arg, ms = 600000) => page.waitForFunction(fn, arg, { timeout: ms, polling: 200 });
const running = () => page.evaluate(() => window.__snipsyncDebug.run.get().running);
const doc = () =>
  page.evaluate((p) => {
    const f = window.__snipsyncDebug.store.get().files.find((x) => x.path === p);
    return f && { status: f.status, unsaved: f.review?.unsaved, dest: f.review?.dest, cues: f.review?.cues.length, timeline: f.run?.timelinePath };
  }, input);
const logTail = (k = 8) => page.evaluate((k) => window.__snipsyncDebug.store.get().log.lines.slice(-k).map((l) => `${l.tag}: ${l.text}`), k);
const modal = () =>
  page.evaluate(() => {
    const m = document.querySelector(".modal");
    return m && { text: m.textContent, buttons: [...m.querySelectorAll("button")].map((b) => b.textContent) };
  });
const press = (name) => page.locator(".modal").getByRole("button", { name, exact: true }).click();
const startButton = page.locator(".toolbar .btn-primary");
const runToEnd = async () => {
  await wait(() => window.__snipsyncDebug.run.get().running);
  await wait(() => !window.__snipsyncDebug.run.get().running);
};
const mtime = (p) => (p && existsSync(p) ? statSync(p).mtimeMs : null);

// 0. 設定（日本語・tiny・字幕は確認してから保存・Resolve・マーカーあり・出力先は渡されたフォルダー）
await page.evaluate((o) => {
  const d = window.__snipsyncDebug.store;
  d.update((s) => ({
    ...s,
    lang: "ja",
    settings: { ...s.settings, srt: true, model: "tiny", review: true, language: "ja", gpu: false, diarize: false,
      export: "resolve", markers: true, run_folder: false, output_dir: o },
  }));
}, outDir);

// 1. 処理する → 字幕は保存前の確認（未保存）
await page.evaluate((p) => window.__snipsyncDebug.open([p]), input);
await page.locator(".file-row").first().click();
await wait((p) => window.__snipsyncDebug.store.get().files.find((f) => f.path === p)?.preview != null, input, 180000);
await startButton.click();
await runToEnd();
summary.steps.firstRun = { doc: await doc(), log: await logTail(4) };
await shot("first-run");

// 2. 字幕を 1 行直す（未保存）→ 処理を始める → 確かめる窓 → キャンセル → 始まらない
await page.locator(".cue-row").first().click();
await page.locator(".cue-editor").fill("本物の窓で直した字幕です");
await page.evaluate(() => window.__snipsyncDebug.review.settled());
await startButton.click();
await page.locator(".modal").waitFor();
summary.steps.confirm = await modal();
await shot("unsaved-confirm");
await press("キャンセル");
await page.waitForTimeout(1500);
summary.steps.cancel = { running: await running(), doc: await doc(), modal: await modal() };
await shot("after-cancel");

// 3. もう一度始める → 「保存する」→ 字幕を書いてから処理が始まる
const srt = join(outDir, "talk.srt");
const srtBefore = mtime(srt);
await startButton.click();
await page.locator(".modal").waitFor();
await press("保存する");
await wait(() => window.__snipsyncDebug.run.get().running);
summary.steps.save = {
  srtExisted: srtBefore != null,
  srtWritten: mtime(srt) != null,
  srtHasEdit: existsSync(srt) && readFileSync(srt, "utf8").includes("本物の窓で直した字幕です"),
  session: existsSync(join(outDir, "talk.snipsync.json")),
  log: await logTail(6),
};
await shot("save-then-run");
await wait(() => !window.__snipsyncDebug.run.get().running);
summary.steps.secondRun = { doc: await doc() };

// 4. 手動のカットを足して保存 → タイムラインの書き直し（背景）→ 終わったら、ログと出力ファイル
const timeline = (await doc()).timeline;
const edl = timeline?.replace(/_snipsynced\.fcpxml$/, "_markers.edl");
const before = { timeline: mtime(timeline), edl: mtime(edl) };
await page.evaluate(async () => {
  const d = window.__snipsyncDebug;
  d.wave.setSelection([4, 7]);
  await d.review.addManual("cut");
});
await page.evaluate(() => window.__snipsyncDebug.review.save());
const during = await page.evaluate(() => ({
  rewriting: window.__snipsyncDebug.jobs.get().rewriting,
  state: document.querySelector(".statusbar .state-label")?.textContent,
  startDisabled: document.querySelector(".toolbar .btn-primary")?.disabled,
}));
await shot("rewriting");
const t0 = Date.now();
await wait(() => window.__snipsyncDebug.jobs.get().rewriting === 0, null, 300000);
const session = JSON.parse(readFileSync(join(outDir, "talk.snipsync.json"), "utf8"));
summary.steps.rewrite = {
  during,
  ms: Date.now() - t0,
  timeline,
  before,
  after: { timeline: mtime(timeline), edl: mtime(edl) },
  sessionExportPending: session.timeline?.export_pending ?? null,
  sessionManual: session.settings?.manual,
  log: await logTail(8),
};
await shot("rewritten");

summary.consoleErrors = summary.consoleErrors.filter((t) => !t.includes("favicon"));
writeFileSync(join(out, "summary.json"), JSON.stringify(summary, null, 2));
console.log(JSON.stringify({ out, ...summary }, null, 2));
await browser.close();
