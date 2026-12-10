// 更新の確認の窓の状態と操作（Python 版 gui/dialogs.py の UpdateDialog・open_updates と、main_window.py の auto_check_updates）。
// 通信・取得・入れ替えは Rust 側（backend/update-commands.ts）。ここは、窓に出す文と、ボタンの順番の決まり。
import { listen } from "@tauri-apps/api/event";
import { runCommands } from "../backend/run-commands";
import { UPDATE_PROGRESS, updateCommands, type ReleaseView, type UpdateProgress, type UpdateView } from "../backend/update-commands";
import { t, type Lang, type TextKey } from "../i18n";
import { toFixedHalfEven } from "../util/py";
import { appStore } from "./app";
import { confirmUnsaved } from "./guards";
import { jobsStore } from "./jobs";
import { saveOnClose } from "./prefs";
import { runStore } from "./run";
import { createStore, useStore } from "./store";

/** 窓の下の一文（言語を切り替えても追えるよう、キーと引数で持つ）。 */
export interface Status {
  key: TextKey;
  args: (string | number)[];
}

export interface UpdatesState {
  open: boolean;
  /** 最後の確認の結果。確認の前は null。 */
  view: UpdateView | null;
  /** 起動時に確認する。 */
  auto: boolean;
  /** 確認・取得の途中（ボタンを押せない。窓を閉じない）。 */
  busy: boolean;
  /** 取得の途中（「停止」を出す）。 */
  transfer: boolean;
  stopping: boolean;
  status: Status | null;
  /** 進み具合（0〜1）。帯を出さないときは -1。 */
  frac: number;
}

const initial: UpdatesState = { open: false, view: null, auto: true, busy: false, transfer: false, stopping: false, status: null, frac: -1 };

export const updatesStore = createStore<UpdatesState>(initial);

export function useUpdates<S>(selector: (s: UpdatesState) => S): S {
  return useStore(updatesStore, selector);
}

/** Python 版 `mb`: `f"{n / 1_000_000:,.0f}"`（3 桁ごとのカンマ。ちょうど真ん中は偶数の側）。 */
export function mb(n: number): string {
  const s = toFixedHalfEven(n / 1_000_000, 0);
  const sign = s.startsWith("-") ? "-" : "";
  return sign + s.slice(sign.length).replace(/\B(?=(\d{3})+$)/g, ",");
}

/** 知らせることがあるか（Python 版 `Findings.has_news`）。 */
export function hasNews(v: UpdateView): boolean {
  return v.release !== null || v.models.length > 0;
}

/** 本体の欄の見出し（Python 版 `_render_app`）。 */
export function appHead(v: UpdateView, lang: Lang): string {
  const r = v.release;
  if (!r) return v.appError ? t(lang, "upd_app_error", v.appError) : t(lang, "upd_uptodate", v.current);
  return r.size ? t(lang, "upd_available_sized", r.version, v.current, mb(r.size)) : t(lang, "upd_available", r.version, v.current);
}

/** いまの言語の説明文（Python 版 `notes_for(r.notes, lang)`。英語以外は日本語の側）。 */
export function notesOf(r: ReleaseView, lang: Lang): string {
  return lang === "en" ? r.notes.en : r.notes.ja;
}

/** モデルの欄で、更新が無いときの一文（Python 版 `_render_models`）。 */
export function modelsLine(v: UpdateView, lang: Lang): string {
  const key = v.modelsFailed ? "upd_models_partial" : v.modelsChecked ? "upd_models_latest" : "upd_models_none";
  return t(lang, key);
}

const patch = (p: Partial<UpdatesState>) => updatesStore.update((s) => ({ ...s, ...p }));
const say = (key: TextKey, ...args: (string | number)[]): Status => ({ key, args });

/** 確認の窓を開く。結果を渡せばそれを見せ、渡さなければ開いてすぐ確認する（Python 版 `open_updates`）。開いていれば何もしない。 */
export async function openUpdates(found?: UpdateView): Promise<void> {
  if (updatesStore.get().open) return;
  patch({ open: true, status: null, frac: -1, view: found ?? updatesStore.get().view });
  try {
    patch({ auto: await updateCommands.autoEnabled() });
  } catch {
    // 読めなければ既定（オン）のまま
  }
  if (!found) await checkNow();
}

/** 閉じる。取得の途中は閉じない（止めるなら「停止」）。 */
export function closeUpdates(): void {
  if (updatesStore.get().busy) return;
  patch({ open: false });
}

export async function setAutoCheck(on: boolean): Promise<void> {
  patch({ auto: on });
  await updateCommands.setAuto(on);
}

export async function checkNow(): Promise<void> {
  if (updatesStore.get().busy) return;
  patch({ busy: true, status: say("upd_checking") });
  try {
    const view = await updateCommands.check(true);
    patch({ busy: false, status: null, view: view ?? updatesStore.get().view });
  } catch (e) {
    patch({ busy: false, status: say("upd_app_error", String(e)) });
  }
}

/** 見つかった本体の版を通知しない（Python 版 `_skip_app`）。 */
export async function skipApp(): Promise<void> {
  await updateCommands.skipVersion();
  closeUpdates();
}

export async function skipModel(key: string): Promise<void> {
  await updateCommands.skipModel(key);
  updatesStore.update((s) => (s.view ? { ...s, view: { ...s.view, models: s.view.models.filter((m) => m.key !== key) } } : s));
}

/** 処理・書き直しの途中は、更新しない（Python 版 `_blocked`）。 */
function blocked(): boolean {
  if (runStore.get().running || jobsStore.get().rewriting > 0) {
    patch({ status: say("upd_busy_running") });
    return true;
  }
  return false;
}

function startTransfer(size: number): void {
  patch({ busy: true, transfer: true, stopping: false, frac: -1, status: say("upd_downloading", "0", size ? mb(size) : "?") });
}

function endTransfer(status: Status | null): void {
  patch({ busy: false, transfer: false, stopping: false, frac: -1, status });
}

function failure(r: { cancelled: boolean; error: string }): Status {
  return r.cancelled ? say("upd_stopped") : say("upd_failed", r.error);
}

/** 「更新して再起動」（Python 版 `_install`・`_installed`）。取得と照合 → 未保存の字幕の確認 → 設定の保存 → 入れ替えて再起動。 */
export async function installUpdate(): Promise<void> {
  const release = updatesStore.get().view?.release;
  if (!release || blocked()) return;
  startTransfer(release.size);
  try {
    const r = await updateCommands.download();
    if (!r.ok) {
      endTransfer(failure(r));
      return;
    }
    patch({ transfer: false, frac: -1 });
    if (!(await confirmUnsaved())) {
      await updateCommands.discard();
      endTransfer(say("upd_stopped"));
      return;
    }
    patch({ status: say("upd_installing") });
    // 取得の間に始めた処理は止める（Python 版 `exit_now`。閉じるときと同じ）
    if (runStore.get().running) await runCommands.stopRun();
    await saveOnClose();
    await updateCommands.install(); // 成功したら、この窓は閉じる
  } catch (e) {
    endTransfer(say("upd_failed", String(e)));
  }
}

/** モデルを取り直す（Python 版 `_update_model`・`_model_done`）。 */
export async function updateModel(key: string): Promise<void> {
  const m = updatesStore.get().view?.models.find((x) => x.key === key);
  if (!m || blocked()) return;
  startTransfer(m.size);
  try {
    const r = await updateCommands.model(key);
    if (!r.ok) {
      endTransfer(failure(r));
      return;
    }
    updatesStore.update((s) =>
      s.view
        ? { ...s, view: { ...s.view, models: s.view.models.filter((x) => x.key !== key), modelsChecked: Math.max(1, s.view.modelsChecked) } }
        : s,
    );
    endTransfer(say("upd_model_done", key));
  } catch (e) {
    endTransfer(say("upd_failed", String(e)));
  }
}

export async function stopTransfer(): Promise<void> {
  patch({ stopping: true });
  await updateCommands.stop();
}

/** 取得の進み具合（Python 版 `_progress`）。 */
export function onProgress(p: UpdateProgress): void {
  if (!updatesStore.get().transfer) return;
  if (p.done === null) {
    patch({ frac: -1 });
    return;
  }
  const total = p.total ?? 0;
  patch({
    frac: total ? Math.min(1, p.done / total) : 0,
    status: say("upd_downloading", mb(p.done), total ? mb(total) : "?"),
  });
}

/** 起動時の自動確認（Python 版 `auto_check_updates`）。新しい版があるときだけ窓を開く。通信できなくても何も出さない。 */
export async function autoCheckUpdates(): Promise<void> {
  try {
    const found = await updateCommands.check(false);
    if (found && hasNews(found) && !runStore.get().running && !updatesStore.get().open) await openUpdates(found);
  } catch {
    // 自動の確認は、失敗しても知らせない
  }
}

/** 起動したときに 1 回: 進み具合の出来事を受け、2.5 秒後に自動で確認する（Python 版 app.py の QTimer.singleShot(2500)）。 */
export async function installUpdates(): Promise<void> {
  await listen<UpdateProgress>(UPDATE_PROGRESS, (e) => onProgress(e.payload));
  setTimeout(() => void autoCheckUpdates(), 2500);
}

/** 窓の下の一文を、いまの言語で。 */
export function statusText(s: Status | null, lang: Lang = appStore.get().lang): string {
  return s ? t(lang, s.key, ...s.args) : "";
}
