// 画面の証拠（Python 版 scripts/evidence.py にあたるもの）。
//
//   npm run evidence            （rust/apps/desktop で）
//
// Vite の dev サーバーを起こし、Tauri の外（偽物のバックエンド。src/backend/mock.ts）で画面を開いて、
// 主な状態のスクリーンショットを日本語・英語の両方で撮る。ブラウザーは、入っている Microsoft Edge（WebView2 と同じ Chromium 系）。
// 出力: <リポジトリ>/local/evidence/desktop-<日時>/（.gitignore 済み）。summary.json に、ショートカットと 60fps の計測の結果を書く。
import { mkdirSync, writeFileSync } from "node:fs";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { createServer } from "vite";

const here = dirname(fileURLToPath(import.meta.url));
const app = resolve(here, "..");
const repo = resolve(app, "../../..");
const stamp = new Date().toISOString().replace(/[:.]/g, "-").slice(0, 19);
const out = join(repo, "local", "evidence", `desktop-${stamp}`);
mkdirSync(out, { recursive: true });

const server = await createServer({ root: app, configFile: join(app, "vite.config.ts"), server: { port: 1430, strictPort: false } });
await server.listen();
const url = server.resolvedUrls?.local[0];
if (!url) throw new Error("dev サーバーの URL が分かりません");

const browser = await chromium.launch({ channel: "msedge", headless: true });
const summary = { url, shots: [], consoleErrors: [], shortcuts: {}, fps: {} };

async function openPage(lang) {
  const page = await browser.newPage({ viewport: { width: 1360, height: 940 }, deviceScaleFactor: 1 });
  page.on("console", (m) => {
    if (m.type() === "error") summary.consoleErrors.push(`[${lang}] ${m.text()}`);
  });
  page.on("pageerror", (e) => summary.consoleErrors.push(`[${lang}] ${e.message}`));
  await page.goto(url);
  await page.waitForFunction(() => "__snipsyncDebug" in window);
  await page.evaluate(() => document.fonts.ready);
  if (lang === "en") await page.getByRole("radio", { name: "English" }).click();
  return page;
}

async function shot(page, lang, name) {
  await page.waitForTimeout(150); // requestAnimationFrame の描き直しを待つ
  const file = join(out, `${lang}-${name}.png`);
  await page.screenshot({ path: file });
  summary.shots.push(file);
}

const canvasBox = async (page) => (await page.locator("canvas.wave-canvas").boundingBox()) ?? { x: 0, y: 0, width: 0, height: 0 };

for (const lang of ["ja", "en"]) {
  const page = await openPage(lang);
  await shot(page, lang, "01-empty");

  // ファイルを開く（偽物の「開く…」は見本 2 件を返す）→ 区間と字幕を入れる
  await page.evaluate(() => window.__snipsyncDebug.loadSample());
  await page.locator(".work-panel .legend").waitFor(); // カットの確認（偽物は約 0.5 秒）の結果: 凡例と短縮の結果
  await page.locator(".cue-row").nth(2).click();
  await shot(page, lang, "02-loaded");

  // 字幕の表の複数選択（Shift）と、本文を直した行（黄色）
  await page.locator(".cue-editor").fill(lang === "ja" ? "ここを直しました" : "Edited this line");
  await page.locator(".cue-row").nth(4).click({ modifiers: ["Shift"] });
  await shot(page, lang, "02b-multi-select");
  summary[`${lang}-multiSelect`] = await page.evaluate(() => window.__snipsyncDebug.store.get().selectedCues);

  // 波形の拡大（ホイール）・選択（ドラッグ）・マウスの位置
  const box = await canvasBox(page);
  const cx = box.x + box.width * 0.3;
  const cy = box.y + box.height * 0.45;
  await page.mouse.move(cx, cy);
  for (let i = 0; i < 6; i++) await page.mouse.wheel(0, -100);
  await page.waitForTimeout(300); // 細かい波形の取り寄せ
  await page.mouse.move(cx + 120, cy);
  await page.mouse.down();
  await page.mouse.move(cx + 260, cy, { steps: 8 });
  await page.mouse.up();
  await page.mouse.move(cx + 400, cy);
  await shot(page, lang, "03-zoomed-selection");

  // 選んだ区間を「削除する」（手動のカット）→ 一覧を開く
  await page.locator(".manual-bar .btn").first().click();
  await page.waitForTimeout(200);
  await page.locator(".manual-bar .btn").last().click();
  await shot(page, lang, "03b-manual-cut-list");
  summary[`${lang}-manual`] = await page.evaluate(() => window.__snipsyncDebug.store.get().files[0].review.manual);
  await page.keyboard.press("Escape");

  // 字幕の欄のタブ
  const tabs = page.locator(".review-panel .seg").first().getByRole("radio");
  await tabs.nth(1).click();
  await page.locator(".spk-row").first().click();
  await shot(page, lang, "04-review-speakers");
  await tabs.nth(2).click();
  await page.waitForTimeout(200); // 書き出しの確認の作り直し（80ms 待ってから）
  await shot(page, lang, "05-review-text");
  await tabs.nth(0).click();

  // 検索・置換（Python 版に無い機能）
  await page.getByRole("button", { name: lang === "ja" ? "検索" : "Find", exact: true }).click();
  await page.locator(".find-entry").first().fill(lang === "ja" ? "字幕" : "line");
  await page.locator(".find-entry").nth(1).fill(lang === "ja" ? "テロップ" : "row");
  await shot(page, lang, "05b-find");
  await page.getByRole("button", { name: lang === "ja" ? "すべて置換" : "Replace all" }).click();
  await shot(page, lang, "05c-replaced");
  await page.getByRole("button", { name: lang === "ja" ? "閉じる" : "Close", exact: true }).click();

  // 再生（偽物の再生。位置が進み、字幕の表に ▶ が付く）
  await page.evaluate(() => window.__snipsyncDebug.playback.toggle());
  await page.waitForTimeout(1200);
  await shot(page, lang, "05d-playing");
  summary[`${lang}-playback`] = await page.evaluate(() => ({ ...window.__snipsyncDebug.playbackStore.get() }));
  await page.evaluate(() => window.__snipsyncDebug.playback.pause());

  // 削除と一緒にカット → 保存で確かめる窓 →「はい」で保存
  await page.locator(".cue-row").nth(1).click();
  await page.locator(".cue-detail .switch").first().click();
  await page.locator(".cue-detail .btn-danger").click();
  await page.locator(".review-panel .btn-primary").last().click();
  await page.locator(".modal").waitFor();
  await shot(page, lang, "05e-confirm-cut");
  await page.getByRole("button", { name: lang === "ja" ? "はい" : "Yes", exact: true }).click();
  await page.waitForTimeout(200);
  await shot(page, lang, "05f-saved"); // 保存のあとのタイムラインの書き直し（下の帯に「書き直しています」）
  summary[`${lang}-rewritingAfterSave`] = await page.evaluate(() => window.__snipsyncDebug.jobs.get().rewriting);

  // 設定の欄のタブ
  const stabs = page.locator(".settings-panel > .seg").getByRole("radio");
  await stabs.nth(1).click();
  await shot(page, lang, "06-settings-subs");
  // 「部品の保存先」（Python 版の CUDA の部品の置き場）は、Rust 版の画面に出さない
  const partsFolder = await page.getByRole("button", { name: lang === "ja" ? "部品の保存先" : "Parts folder", exact: true }).count();
  if (partsFolder) summary.consoleErrors.push(`[${lang}] [check] the "parts folder" button is still shown (${partsFolder})`);
  await stabs.nth(2).click();
  await shot(page, lang, "07-settings-export");
  await stabs.nth(0).click();

  // 字幕をオフにすると、字幕の項目が押せなくなる（Python 版 settings_panel.py の sync）
  await stabs.nth(1).click();
  await page.locator(".settings-page .switch").first().click();
  await shot(page, lang, "09-settings-srt-off");
  await page.locator(".settings-page .switch").first().click();
  await stabs.nth(0).click();

  // プリセットを保存する（名前を聞く窓 → 一覧とログ）
  await page.locator(".settings-panel > .row .btn").first().click();
  await page.locator(".dialog input").fill(lang === "ja" ? "会議用" : "Meeting");
  await shot(page, lang, "10-preset-dialog");
  await page.locator(".dialog input").press("Enter");
  await shot(page, lang, "11-preset-saved");

  // 波形に効く設定を変える → 「設定が変わりました」の札 → 700ms 後に計算し直す
  const dbg = (fn) => page.waitForFunction(fn, null, { timeout: 20000 });
  await page.locator(".settings-page .seg").nth(1).getByRole("radio").nth(1).click(); // 無音を倍速に
  await shot(page, lang, "12-preview-stale");
  await dbg(() => !window.__snipsyncDebug.preview.get().busy && !window.__snipsyncDebug.preview.get().stale);
  await shot(page, lang, "13-preview-updated");

  // ログを隠す（ボタンの文言が「ログ」に替わる）
  await page.locator(".statusbar .btn").last().click();
  await shot(page, lang, "08-log-hidden");
  await page.locator(".statusbar .btn").last().click();

  if (lang === "ja") {
    // ショートカット: 窓のどこでも効くもの・字幕の欄だけのもの・入力欄に任せるもの
    const last = () => page.evaluate(() => ({ ...window.__snipsyncDebug.lastShortcut }));
    const reset = () => page.evaluate(() => Object.assign(window.__snipsyncDebug.lastShortcut, { action: null, scope: null }));
    const check = async (name, focus, key) => {
      await reset();
      await focus();
      await page.keyboard.press(key);
      summary.shortcuts[name] = await last();
    };
    await check("Space（波形の上）", () => page.mouse.click(box.x + 5, box.y + 5), "Space");
    await check("Ctrl+J（字幕の表）", () => page.locator(".cue-table").focus(), "Control+KeyJ");
    await check("Ctrl+J（設定の欄。字幕の欄の外）", () => page.locator(".settings-panel select.preset").focus(), "Control+KeyJ");
    await check("Space（字幕の本文の入力欄）", () => page.locator(".cue-editor").focus(), "Space");
    await check("Ctrl+S（字幕の本文の入力欄）", () => page.locator(".cue-editor").focus(), "Control+KeyS");
    await check("Alt+Down（字幕の表）", () => page.locator(".cue-table").focus(), "Alt+ArrowDown");
    summary.shortcuts["Alt+Down のあとで選んでいる行"] = await page.evaluate(() => window.__snipsyncDebug.store.get().selectedCue);
    await check("F5（再読み込みを止める）", () => page.locator(".cue-table").focus(), "F5");
    summary.shortcuts["F5 のあと、ファイルが残っている"] = await page.evaluate(() => window.__snipsyncDebug.store.get().files.length);

    // 60fps: 再生を真似て、20 秒に拡大した波形を 3 秒間追いかけさせる
    summary.fps.zoomed20s = await page.evaluate(() => window.__snipsyncDebug.measure(3000, 20));
    summary.fps.zoomed5s_rate4 = await page.evaluate(() => window.__snipsyncDebug.measure(3000, 5, 4));
  }

  // 一括処理: 2 件を選んで開始 → モデルの取得 → 文字起こし → 完了 → もう一度始めて停止
  // （処理を始めると、そのファイルの字幕は作り直すので消える。Python 版と同じ。ショートカットの確認より後ろに置く）
  const s = "window.__snipsyncDebug.store.get()";
  const r = "window.__snipsyncDebug.run.get()";
  await dbg(() => window.__snipsyncDebug.jobs.get().rewriting === 0); // 書き直しの間は、処理を始めない
  // 未保存の字幕を残したまま始める → 保存する・保存しない・キャンセルを聞く窓 → キャンセルで止まる
  await page.locator(".file-row").first().click();
  await page.locator(".cue-row").first().click();
  await page.locator(".cue-editor").fill(lang === "ja" ? "未保存の直し" : "Unsaved edit");
  await page.locator(".toolbar .btn-primary").click();
  await page.locator(".modal").waitFor();
  await shot(page, lang, "13b-unsaved-confirm");
  await page.locator(".modal").getByRole("button", { name: lang === "ja" ? "キャンセル" : "Cancel", exact: true }).click();
  await page.waitForTimeout(200);
  summary[`${lang}-unsavedCancel`] = await page.evaluate(() => ({
    running: window.__snipsyncDebug.run.get().running,
    unsaved: window.__snipsyncDebug.store.get().files[0].review?.unsaved,
  }));
  await page.locator(".file-row").nth(1).click({ modifiers: ["Control"] });
  await page.locator(".toolbar .btn-primary").click();
  // 2 回目は「保存する」: 保存してから始める
  await page.locator(".modal").waitFor();
  await page.locator(".modal").getByRole("button", { name: lang === "ja" ? "保存する" : "Save", exact: true }).click();
  // 手動のカットがあるので、保存のあとに書き直しが始まり、その間は始めない（Python 版も busy_running で断る）
  await dbg(() => window.__snipsyncDebug.store.get().files[0].review?.unsaved === false);
  await shot(page, lang, "13c-unsaved-saved");
  summary[`${lang}-unsavedSave`] = await page.evaluate(() => ({
    running: window.__snipsyncDebug.run.get().running,
    rewriting: window.__snipsyncDebug.jobs.get().rewriting,
  }));
  await dbg(() => window.__snipsyncDebug.jobs.get().rewriting === 0);
  await page.locator(".toolbar .btn-primary").click();
  await dbg(`${s}.detail.text.includes("MB") && ${s}.detail.frac > 0.4`);
  await shot(page, lang, "14-run-model");
  await dbg(`${r}.index === 2 && ${s}.detail.frac > 0.3`);
  await shot(page, lang, "15-run-transcribe");
  await dbg(`!${r}.running`);
  await shot(page, lang, "16-run-done");
  await page.locator(".toolbar .btn-primary").click();
  // 処理の結果の字幕は、まだ保存していない → 確認の窓 →「保存しない」で、そのまま始める
  await page.locator(".modal").waitFor();
  await page.locator(".modal").getByRole("button", { name: lang === "ja" ? "保存しない" : "Don't save", exact: true }).click();
  await dbg(`${r}.running && ${s}.detail.frac > 0.2`);
  await page.locator(".toolbar .btn-danger").click();
  await shot(page, lang, "17-run-stopping");
  await dbg(`!${r}.running`);
  await shot(page, lang, "18-run-stopped");
  summary.run = summary.run ?? {};
  summary.run[lang] = await page.evaluate(() => ({
    statuses: window.__snipsyncDebug.store.get().files.map((f) => f.status),
    cues: window.__snipsyncDebug.store.get().files.map((f) => f.cues.length),
    lastOutDir: window.__snipsyncDebug.run.get().lastOutDir,
    log: window.__snipsyncDebug.store.get().log.lines.slice(-6).map((l) => `${l.tag}: ${l.text}`),
  }));

  // auto-editor の途中（カットの段階）で止める → そのファイルは「待機」（Python 版は「失敗」。Rust 版だけ変えた）
  await page.locator(".toolbar .btn-primary").click();
  await dbg(`${r}.running || document.querySelector(".modal")`);
  if (await page.locator(".modal").count()) {
    await page.locator(".modal").getByRole("button", { name: lang === "ja" ? "保存しない" : "Don't save", exact: true }).click();
  }
  await dbg(`${r}.running && window.__snipsyncDebug.store.get().files[0].status === "processing"`);
  await page.locator(".toolbar .btn-danger").click();
  await dbg(`!${r}.running`);
  await shot(page, lang, "18b-run-stopped-in-cut");
  summary.run[`${lang}-stoppedInCut`] = await page.evaluate(() => window.__snipsyncDebug.store.get().files.map((f) => f.status));

  // 更新の確認（Python 版 UpdateDialog）: 「更新」→ 本体の新しい版とモデル 1 件 →「更新して再起動」で取得の途中 → 停止
  const upd = page.locator(".update-modal");
  await page.locator(".toolbar").getByRole("button", { name: lang === "ja" ? "更新" : "Updates", exact: true }).click();
  await upd.locator("[data-section='models'] .btn").first().waitFor();
  await shot(page, lang, "19-update-available");
  await upd.getByRole("button", { name: lang === "ja" ? "更新して再起動" : "Update and restart", exact: true }).click();
  await upd.locator(".update-progress").waitFor();
  await page.waitForTimeout(1500);
  await shot(page, lang, "20-update-downloading");
  await upd.locator(".btn-danger").click();
  await upd.locator(".btn-danger").waitFor({ state: "detached" });
  await shot(page, lang, "21-update-stopped");
  summary.update = summary.update ?? {};
  summary.update[lang] = await upd.locator(".update-status").innerText();
  await page.keyboard.press("Escape");
  await upd.waitFor({ state: "detached" });
  // 持ち運び版（インストーラーで入れていない）: 「ダウンロードのページを開く」と、その理由の一文
  await page.evaluate(() => {
    window.__snipsyncPortable = true;
  });
  await page.locator(".toolbar").getByRole("button", { name: lang === "ja" ? "更新" : "Updates", exact: true }).click();
  await upd.getByRole("button", { name: lang === "ja" ? "ダウンロードのページを開く" : "Open the download page", exact: true }).waitFor();
  await shot(page, lang, "22-update-portable");
  summary.update[`${lang}-portable`] = await upd.locator("[data-section='app'] .caption").innerText();
  await page.evaluate(() => {
    window.__snipsyncPortable = false;
  });
  await page.keyboard.press("Escape");
  await upd.waitFor({ state: "detached" });
  await page.close();
}

await browser.close();
await server.close();
writeFileSync(join(out, "summary.json"), JSON.stringify(summary, null, 2));
console.log(JSON.stringify({ out, shots: summary.shots.length, consoleErrors: summary.consoleErrors, shortcuts: summary.shortcuts, fps: summary.fps, run: summary.run, update: summary.update }, null, 2));
