// 設定の保存（Python 版 presets.py と、settings_panel.py のプリセットの行・main_window.py の exit_now）と、窓の中の配置。
//   - 起動したら、前回の設定（last_used）・プリセット・画面の言語・仕切りの位置を読む（initPrefs）。
//   - プリセットの適用・保存・削除。閉じるときに、前回の設定を保存する（saveOnClose）。
//   - 言語・仕切り・ログの高さは、変わったら少し待って window.json へ保存する（Python 版には無い。ハンドオフ §2.4 の 3）。
import { runCommands, type Layout, type Presets } from "../backend/run-commands";
import { LANGS, type Lang } from "../i18n";
import { tx } from "../i18n/extra";
import { log, logLine } from "./actions";
import { appStore, type Settings } from "./app";
import { applyDict, DEFAULT_CAPS, type Caps } from "./settings";
import { createStore, useStore } from "./store";

/** 仕切りの位置（App.tsx の境目）。既定は Python 版 main_window.py の大きさ。 */
export interface Splits {
  filesW: number;
  settingsW: number;
  /** 作業（波形）と字幕の欄の高さの比。 */
  workFr: [number, number];
}

export const DEFAULT_SPLITS: Splits = { filesW: 240, settingsW: 400, workFr: [340, 430] };

export interface PrefsState {
  presets: Presets;
  /** プリセットの欄で選んでいる名前（"" = なし）。 */
  preset: string;
  caps: Caps;
  splits: Splits;
}

export const prefsStore = createStore<PrefsState>({ presets: {}, preset: "", caps: DEFAULT_CAPS, splits: DEFAULT_SPLITS });

export function usePrefs<S>(selector: (s: PrefsState) => S): S {
  return useStore(prefsStore, selector);
}

const LAYOUT_DELAY = 500;
let layoutTimer: ReturnType<typeof setTimeout> | null = null;
let loaded = false;

function errorText(e: unknown): string {
  return e instanceof Error ? e.message : String(e);
}

const num = (v: number | null | undefined, lo: number): number | null =>
  typeof v === "number" && Number.isFinite(v) && v >= lo ? v : null;

/** 起動したときに 1 回: 保存した設定を読み、画面へ入れる（Python 版 app.py の create の apply_dict(last_used)）。 */
export async function initPrefs(): Promise<void> {
  let caps = DEFAULT_CAPS;
  try {
    caps = await runCommands.runCaps();
    const prefs = await runCommands.loadPrefs();
    const layout = prefs.layout;
    const splits: Splits = {
      filesW: num(layout.filesWidth, 1) ?? DEFAULT_SPLITS.filesW,
      settingsW: num(layout.settingsWidth, 1) ?? DEFAULT_SPLITS.settingsW,
      workFr:
        layout.workRatio && layout.workRatio.every((x) => Number.isFinite(x) && x > 0) ? layout.workRatio : DEFAULT_SPLITS.workFr,
    };
    prefsStore.update((s) => ({ ...s, presets: prefs.presets ?? {}, caps, splits }));
    const lang = LANGS[layout.lang as Lang] ? (layout.lang as Lang) : null;
    const logHeight = num(layout.logHeight, 0);
    appStore.update((s) => ({
      ...s,
      settings: applyDict(s.settings, prefs.lastUsed, caps),
      lang: lang ?? s.lang,
      logHeight: logHeight ?? s.logHeight,
    }));
  } catch (e) {
    prefsStore.update((s) => ({ ...s, caps }));
    console.error("[SnipSync] 保存した設定を読めませんでした:", e);
  }
  loaded = true;
  watchLayout();
}

/** 起動のログ（Python 版 app.py: GPU の有無・文字起こしが使えるか）。歓迎の行のあとに出す。 */
export function logStartup(): void {
  const { caps } = prefsStore.get();
  // Rust 版の GPU は whisper.cpp の Vulkan。PC に使える GPU があるかは、文字起こしのときに分かる（無ければ CPU に落ち、ログに出る）
  if (caps.cuda) logLine(tx(appStore.get().lang, "x_log_gpu_vulkan"), "muted");
  else log("log_gpu_none", "muted");
  if (!caps.whisper) log("log_whisper_unavailable", "warn");
}

/** 設定の欄から 1 つ変える（Python 版 SettingsModel.set。使えない値は、いまの値のまま）。 */
export function changeSetting<K extends keyof Settings>(name: K, value: Settings[K] | string): void {
  const { caps } = prefsStore.get();
  appStore.update((s) => {
    const settings = applyDict(s.settings, { [name]: value }, caps);
    return settings === s.settings ? s : { ...s, settings };
  });
}

// ── プリセット ──

/** プリセットの欄で選んだ（Python 版 _on_preset_select）。 */
export function applyPreset(name: string): void {
  const { presets, caps } = prefsStore.get();
  prefsStore.update((s) => ({ ...s, preset: name }));
  const data = presets[name];
  if (!data) return;
  appStore.update((s) => {
    const settings = applyDict(s.settings, data, caps);
    return settings === s.settings ? s : { ...s, settings };
  });
}

/** 「保存」: 名前を付けて、いまの設定をプリセットにする（同じ名前は上書き）。 */
export async function savePreset(rawName: string): Promise<void> {
  const name = rawName.trim();
  if (!name) return;
  try {
    const presets = await runCommands.savePreset(name, appStore.get().settings);
    prefsStore.update((s) => ({ ...s, presets, preset: name }));
    log("log_preset_saved", "success", name);
  } catch (e) {
    logLine(errorText(e), "error");
  }
}

/** 「削除」: 選んでいるプリセットを消す。 */
export async function deletePreset(): Promise<void> {
  const { preset, presets } = prefsStore.get();
  if (!(preset in presets)) {
    prefsStore.update((s) => ({ ...s, preset: "" }));
    return;
  }
  try {
    const next = await runCommands.deletePreset(preset);
    prefsStore.update((s) => ({ ...s, presets: next, preset: "" }));
    log("log_preset_deleted", "muted", preset);
  } catch (e) {
    logLine(errorText(e), "error");
  }
}

// ── 仕切り・言語・ログの高さ ──

export function setSplits(patch: Partial<Splits>): void {
  prefsStore.update((s) => ({ ...s, splits: { ...s.splits, ...patch } }));
}

function layoutNow(): Omit<Layout, "window"> {
  const { lang, logHeight } = appStore.get();
  const { splits } = prefsStore.get();
  return {
    lang,
    filesWidth: Math.round(splits.filesW),
    settingsWidth: Math.round(splits.settingsW),
    workRatio: splits.workFr,
    logHeight: Math.round(logHeight),
  };
}

async function saveLayoutNow(): Promise<void> {
  if (layoutTimer) clearTimeout(layoutTimer);
  layoutTimer = null;
  try {
    await runCommands.saveLayout(layoutNow());
  } catch (e) {
    console.error("[SnipSync] 配置を保存できませんでした:", e);
  }
}

function watchLayout(): void {
  let last = JSON.stringify(layoutNow());
  const changed = () => {
    if (!loaded) return;
    const now = JSON.stringify(layoutNow());
    if (now === last) return;
    last = now;
    if (layoutTimer) clearTimeout(layoutTimer);
    layoutTimer = setTimeout(() => void saveLayoutNow(), LAYOUT_DELAY);
  };
  appStore.subscribe(changed);
  prefsStore.subscribe(changed);
}

/** 閉じる直前（Python 版 exit_now）: 前回の設定と、配置を保存する。失敗しても閉じる。 */
export async function saveOnClose(): Promise<void> {
  if (!loaded) return;
  try {
    await runCommands.saveLastUsed(appStore.get().settings);
  } catch (e) {
    console.error("[SnipSync] 前回の設定を保存できませんでした:", e);
  }
  await saveLayoutNow();
}
