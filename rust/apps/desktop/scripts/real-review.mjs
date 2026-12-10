// 本物の窓（cargo tauri dev）で、字幕の確認・編集・保存と、編集後の音の再生を確かめる。マウスやキーボードは使わない
// （再生のキーは、キーを押したときと同じ動作を、窓の中から呼ぶ）。
// 使い方:
//   1) WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9333 cargo tauri dev
//   2) node scripts/real-review.mjs <動画の絶対パス> <保存先フォルダーの絶対パス>
// 動画に、偽物の処理の結果（決まった型の区間と、区間ごとの字幕。src/backend/sampleReview.ts）を入れ、
// 再生・一時停止・倍速・字幕の編集・保存を、本物の Rust のコマンドで行う。音が聞こえたかは、ここでは確かめられない。
// 出力: <repo>/local/evidence/real-review-<時刻>/（summary.json と png）
import { existsSync, mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";

const here = dirname(fileURLToPath(import.meta.url));
const repo = resolve(here, "../../../..");
const [media, outDir] = process.argv.slice(2);
if (!media || !outDir) throw new Error("動画と保存先フォルダーの絶対パスを渡してください");
mkdirSync(outDir, { recursive: true });
const port = process.env.CDP_PORT ?? "9333";
const out = join(repo, "local", "evidence", `real-review-${new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19)}`);
mkdirSync(out, { recursive: true });

const browser = await chromium.connectOverCDP(`http://127.0.0.1:${port}`);
// 別の窓（ほかの作業コピーの cargo tauri dev）と同時に動かすときは、PAGE_URL で自分のページを選ぶ
const pageUrl = process.env.PAGE_URL ?? "http://localhost:1420";
const page = browser.contexts().flatMap((c) => c.pages()).find((p) => p.url().startsWith(pageUrl));
if (!page) throw new Error("SnipSync のページが見つかりません");

const consoleErrors = [];
page.on("console", (m) => {
  if (m.type() === "error" || m.type() === "warning") consoleErrors.push(`${m.type()}: ${m.text()}`);
});
page.on("pageerror", (e) => consoleErrors.push(`pageerror: ${e.message}`));

const summary = { media, outDir, url: page.url() };
summary.tauriInternals = await page.evaluate(() => "__TAURI_INTERNALS__" in window);
let n = 0;
const shot = async (name) => {
  await page.waitForTimeout(200);
  await page.screenshot({ path: join(out, `${String(++n).padStart(2, "0")}-${name}.png`) });
};
const pb = () => page.evaluate(() => ({ ...window.__snipsyncDebug.playbackStore.get() }));
const doc = () =>
  page.evaluate(() => {
    const s = window.__snipsyncDebug.store.get();
    const f = s.files.find((x) => x.id === s.currentId);
    const r = f?.review;
    return r
      ? {
          status: f.status,
          cues: r.cues.length,
          first: r.cues.slice(0, 3).map((c) => c.text),
          unsaved: r.unsaved,
          canUndo: r.canUndo,
          canRedo: r.canRedo,
          dest: r.dest,
          chunks: r.chunks.length,
          tb: r.tb,
        }
      : null;
  });
/** ms のあいだ、再生の状態を 100ms ごとに読む。 */
const sample = async (ms) => {
  const rows = [];
  const t0 = Date.now();
  while (Date.now() - t0 < ms) {
    const s = await pb();
    rows.push({ t: Date.now() - t0, playing: s.playing, rate: s.rate, position: +s.position.toFixed(3), source: +s.sourcePosition.toFixed(3) });
    await page.waitForTimeout(100);
  }
  return rows;
};

// 1) 動画を開き、偽物の処理の結果を入れる（字幕・区間は Rust の review_load へ）
const t0 = Date.now();
await page.evaluate(([p, o]) => window.__snipsyncDebug.loadReview(p, o), [media, outDir]);
summary.loadMs = Date.now() - t0;
summary.loaded = await doc();
await shot("loaded");

// 2) 再生（音を組み立てて、出力のストリームを開く）→ 位置が進むか
await page.evaluate(() => window.__snipsyncDebug.playback.toggle());
await page.waitForFunction(() => window.__snipsyncDebug.playbackStore.get().playing, null, { timeout: 60000 });
summary.playStart = await pb();
summary.play1x = await sample(1500);
await shot("playing");

// 3) 倍速（L で 1 段ずつ。2 回押すと 1.5 倍）
await page.evaluate(() => window.__snipsyncDebug.playback.faster());
await page.evaluate(() => window.__snipsyncDebug.playback.faster());
await page.waitForFunction(() => !window.__snipsyncDebug.playbackStore.get().loading, null, { timeout: 60000 });
summary.playFaster = await sample(1500);
await shot("faster");

// 4) 一時停止（K）→ 位置が止まるか
await page.evaluate(() => window.__snipsyncDebug.playback.pause());
summary.paused = await sample(600);
await shot("paused");

// 5) 次のカット（↓）・字幕の時刻から再生
await page.evaluate(() => window.__snipsyncDebug.playback.nextCut());
summary.afterNextCut = await pb();
await page.evaluate(() => window.__snipsyncDebug.review.playCue(2));
await page.waitForTimeout(800);
summary.afterPlayCue = await pb();
await page.evaluate(() => window.__snipsyncDebug.playback.pause());

// 6) 字幕の編集（表の 2 行目を選び、本文を直す・分ける・元に戻す・やり直す）
await page.locator(".cue-row").nth(1).click();
await page.locator(".cue-editor").fill("本物の窓で直した字幕です");
await page.evaluate(() => window.__snipsyncDebug.review.settled());
summary.edited = await doc();
await page.locator(".cue-editor").evaluate((el) => el.setSelectionRange(4, 4));
await page.evaluate(() => window.__snipsyncDebug.review.split());
summary.split = await doc();
await page.evaluate(() => window.__snipsyncDebug.review.undo());
summary.undone = await doc();
await page.evaluate(() => window.__snipsyncDebug.review.redo());
summary.redone = await doc();
await shot("edited");

// 7) 保存（宛先は保存先フォルダー。.srt と .snipsync.json）
const saved = await page.evaluate(() => window.__snipsyncDebug.review.save());
summary.saveResult = saved;
summary.afterSave = await doc();
await shot("saved");
const stem = media.split(/[\\/]/).pop().replace(/\.[^.]+$/, "");
const srt = join(outDir, `${stem}.srt`);
const session = join(outDir, `${stem}.snipsync.json`);
summary.files = {
  srt: existsSync(srt) ? readFileSync(srt, "utf8").split(/\r?\n/).slice(0, 8) : null,
  srtCrlf: existsSync(srt) ? readFileSync(srt, "utf8").includes("\r\n") : null,
  session: existsSync(session) ? Object.keys(JSON.parse(readFileSync(session, "utf8"))) : null,
};

summary.consoleErrors = consoleErrors;
writeFileSync(join(out, "summary.json"), JSON.stringify(summary, null, 2));
console.log(JSON.stringify({ out, ...summary }, null, 2));
await browser.close();
