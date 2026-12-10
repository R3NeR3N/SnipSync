// 字幕の確認・編集・保存の操作（Python 版 gui/review_panel.py の操作の部分と、gui/saver.py・gui/history.py）。
// 字幕の中身は Rust（src-tauri/src/review.rs）が持ち、ここは、選んでいる行・画面の小さな状態と、コマンドを呼ぶ順番を持つ。
//
// 編集のコマンドは、届いた順に当てるため、1 本の列（serial）で順に送る（打つたびに送る set_text が、追い越されない）。
// 処理の結果は、処理の担当が adoptResult(fileId, ReviewInput) で入れる。
import {
  reviewCommands as rc,
  type EditOp,
  type ManualRow,
  type OpOutcome,
  type ReviewInput,
  type ReviewView,
  type SaveOutcome,
} from "../backend/review";
import { t, type Arg, type TextKey } from "../i18n";
import { tx, type ExtraKey } from "../i18n/extra";
import { wave } from "../waveform/shared";
import { addPaths, setSetting } from "./actions";
import { appStore, baseName, currentDoc, fileId, type AppState, type Cue, type FileDoc, type Settings } from "./app";
import { jobsStore } from "./jobs";
import { appendLog, type LogTag } from "./log";
import { playback } from "./playback";
import { createStore, useStore } from "./store";
import { toFixedHalfEven } from "../util/py";

const set = appStore.update;

// ── 字幕の欄の、画面の中だけの状態 ─────────────────────────────────────────────────────

/** 確かめる窓のボタン 1 つ。 */
export interface Choice {
  value: string;
  label: string;
  kind?: "primary";
}

export interface ConfirmRequest {
  title: string;
  text: string;
  /** ボタン（左から順）。無ければ「いいえ」「はい」（value は "no"・"yes"）。 */
  choices?: Choice[];
  /** 窓を閉じた（Escape）・ほかの窓に替わったときの答え。 */
  cancel: string;
  resolve: (value: string) => void;
}

export interface FindState {
  open: boolean;
  find: string;
  replace: string;
  matchCase: boolean;
  inSelection: boolean;
}

export interface ReviewUi {
  /** 字幕の欄の右下に、しばらく出す一言（Python 版 flash）。 */
  flash: string;
  /** 「削除したら、映像・音声もカットする」。 */
  cutWithDelete: boolean;
  /** その余白（秒。文字のまま持つ）。 */
  cutMargin: string;
  /** 確かめる窓（Python 版 QMessageBox.question）。 */
  confirm: ConfirmRequest | null;
  /** 「書き出しの確認」の本文。 */
  preview: string;
  find: FindState;
  /** 文字の欄へフォーカスを移す依頼（tick が変わるたびに 1 回）。 */
  focusText: { at: "start" | "end" | number; tick: number } | null;
  /** 「手動の編集 N 件…」の一覧を開いている。 */
  manualListOpen: boolean;
}

const initialUi: ReviewUi = {
  flash: "",
  cutWithDelete: false,
  cutMargin: "0.1",
  confirm: null,
  preview: "",
  find: { open: false, find: "", replace: "", matchCase: false, inSelection: false },
  focusText: null,
  manualListOpen: false,
};

export const reviewUi = createStore<ReviewUi>(initialUi);

export function useReviewUi<S>(selector: (s: ReviewUi) => S): S {
  return useStore(reviewUi, selector);
}

function ui(patch: Partial<ReviewUi> | ((s: ReviewUi) => Partial<ReviewUi>)): void {
  reviewUi.update((s) => ({ ...s, ...(typeof patch === "function" ? patch(s) : patch) }));
}

/** 文言（Python 版の文言のキーか、Rust 版で足したキー）。 */
function text(key: TextKey | ExtraKey, ...args: Arg[]): string {
  const lang = appStore.get().lang;
  return key.startsWith("x_") ? tx(lang, key as ExtraKey, ...args) : t(lang, key, ...args);
}

let flashTimer: ReturnType<typeof setTimeout> | null = null;

/** 字幕の欄に一言出す（6 秒で消える）。 */
export function flash(message: string): void {
  ui({ flash: message });
  if (flashTimer) clearTimeout(flashTimer);
  flashTimer = setTimeout(() => ui({ flash: "" }), 6000);
}

function logText(line: string, tag: LogTag = ""): void {
  set((s) => ({ ...s, log: appendLog(s.log, line, tag) }));
}

export function setCutWithDelete(on: boolean): void {
  ui({ cutWithDelete: on });
}

export function setCutMargin(value: string): void {
  ui({ cutMargin: value });
}

export function setFind(patch: Partial<FindState>): void {
  ui((s) => ({ find: { ...s.find, ...patch } }));
}

function openConfirm(req: ConfirmRequest): void {
  const prev = reviewUi.get().confirm;
  prev?.resolve(prev.cancel); // 前の窓が残っていれば、閉じたのと同じ
  ui({ confirm: req });
}

/** 確かめる窓を出し、答え（はい = true）を待つ。 */
export function ask(title: string, body: string): Promise<boolean> {
  return new Promise((resolve) => openConfirm({ title, text: body, cancel: "no", resolve: (v) => resolve(v === "yes") }));
}

/** ボタンを並べた窓（Python 版 QMessageBox.addButton）を出し、押したボタンの value を待つ。閉じたら cancel。 */
export function choose(title: string, body: string, choices: Choice[], cancel: string): Promise<string> {
  return new Promise((resolve) => openConfirm({ title, text: body, choices, cancel, resolve }));
}

/** 確かめる窓のボタンを押した（窓の部品が呼ぶ）。 */
export function answerChoice(value: string): void {
  const c = reviewUi.get().confirm;
  ui({ confirm: null });
  c?.resolve(value);
}

/** 「はい」「いいえ」。いいえ・Escape は、閉じたのと同じ答え。 */
export function answerConfirm(yes: boolean): void {
  const c = reviewUi.get().confirm;
  if (c) answerChoice(yes ? "yes" : c.cancel);
}

function requestFocus(at: "start" | "end" | number): void {
  ui((s) => ({ focusText: { at, tick: (s.focusText?.tick ?? 0) + 1 } }));
}

// ── コマンドを順に送る ───────────────────────────────────────────────────────────────

let chain: Promise<unknown> = Promise.resolve();

/** 前のコマンドが終わってから送る（失敗しても、列は止めない）。 */
function serial<T>(fn: () => Promise<T>): Promise<T> {
  const p = chain.then(fn, fn);
  chain = p.catch(() => undefined);
  return p;
}

/** いまのコマンドが全部終わるまで待つ（テスト・確認用）。 */
export function settled(): Promise<void> {
  return chain.then(() => undefined);
}

function toCues(view: ReviewView): Cue[] {
  return view.cues.map((c) => ({
    start: c.start,
    end: c.end,
    sourceStart: c.sourceStart,
    sourceEnd: c.sourceEnd,
    text: c.text,
    speaker: c.speaker,
  }));
}

/** Rust から返った字幕の中身を、ファイルの状態へ入れる（表・波形の字幕の帯・区間）。 */
function applyView(id: string, view: ReviewView, status?: FileDoc["status"]): void {
  set((s) => {
    const files = s.files.map((f) => {
      if (f.id !== id) return f;
      let next: FileDoc = { ...f, review: view, cues: toCues(view), manual: view.manual };
      if (status) next.status = status;
      else if (view.unsaved && f.status === "saved") next.status = "review";
      // 区間（手動のカット・倍速を重ねたあと）を、波形の削除・倍速の帯にする
      if (view.regions.length && next.wave.kind === "ready" && !f.preview) {
        next = { ...next, wave: { kind: "ready", data: { ...next.wave.data, regions: view.regions } } };
      }
      return next;
    });
    const n = view.cues.length;
    if (s.currentId !== id) return { ...s, files };
    const sels = s.selectedCues.filter((i) => i < n);
    return { ...s, files, ...selection(sels) };
  });
}

function selection(sels: readonly number[]): Pick<AppState, "selectedCues" | "selectedCue"> {
  const sorted = [...new Set(sels)].sort((a, b) => a - b);
  return { selectedCues: sorted, selectedCue: sorted.length === 1 ? (sorted[0] as number) : null };
}

function current(): { id: string; doc: FileDoc; view: ReviewView } | null {
  const doc = currentDoc(appStore.get());
  if (!doc?.review) return null;
  return { id: doc.id, doc, view: doc.review };
}

/** 字幕の欄の操作を 1 つ送り、結果を入れる。字幕が無い・失敗したら null。 */
export async function op(o: EditOp, id?: string): Promise<OpOutcome | null> {
  const target = id ?? current()?.id;
  if (!target) return null;
  try {
    const res = await serial(() => rc.op(target, o));
    applyView(target, res.view);
    return res.outcome;
  } catch (e) {
    console.error("[SnipSync] review_op:", o.op, e);
    flash(String(e));
    return null;
  }
}

// ── 受け口 ───────────────────────────────────────────────────────────────────────────

/**
 * 処理の結果から、字幕の確認を始める（処理の担当が、ファイルの処理が終わったら呼ぶ）。
 * 字幕が無ければ、字幕の欄は空のまま（false）。
 */
export async function adoptResult(id: string, input: ReviewInput): Promise<boolean> {
  const view = await serial(() => rc.load(id, input));
  if (!view) return false;
  applyView(id, view, "review");
  if (appStore.get().currentId === id) set((s) => ({ ...s, ...selection(view.cues.length ? [0] : []) }));
  return true;
}

/** 編集の続き（.snipsync.json）か .srt を開く（Python 版 MainWindow.open_subtitle_path）。 */
export async function openSubtitle(path: string): Promise<boolean> {
  let target = path;
  try {
    if (!path.toLowerCase().endsWith(".snipsync.json")) {
      const sibling = await rc.sibling(path);
      if (sibling && (await ask(text("ed_session_ask_title"), text("ed_session_ask")))) target = sibling;
    }
    const tmp = `open:${fileId(target)}`;
    const opened = await serial(() => rc.open(tmp, target));
    applySettings(opened.settings);
    // 元の動画があれば、その欄で。無ければ、字幕のファイルの欄を作る
    const owner = opened.sourceExists ? opened.source : path;
    const id = fileId(owner);
    if (opened.sourceExists) await addPaths([owner]);
    else if (!appStore.get().files.some((f) => f.id === id)) {
      set((s) => ({
        ...s,
        files: [...s.files, { id, path: owner, name: baseName(owner), status: "idle", info: null, wave: { kind: "empty" }, cues: [] }],
      }));
    }
    await serial(() => rc.rekey(tmp, id));
    set((s) => ({ ...s, currentId: id, chosen: [id] }));
    applyView(id, opened.view, "saved");
    set((s) => ({ ...s, ...selection(opened.view.cues.length ? [0] : []) }));
    flash(opened.session ? text("ed_session_opened") : text("ed_saved", baseName(path)));
    return true;
  } catch (e) {
    flash(text("ed_open_failed", String(e)));
    logText(text("ed_open_failed", String(e)), "error");
    return false;
  }
}

/** 「字幕を開く…」の窓。 */
export async function pickSubtitle(): Promise<void> {
  const path = await rc.pickOpen();
  if (path) await openSubtitle(path);
}

/** セッションの設定を、設定の欄へ戻す（Python 版 settings.apply_dict。知っている項目だけ、同じ型のときだけ）。 */
function applySettings(values: Record<string, unknown>): void {
  const now = appStore.get().settings;
  for (const [k, v] of Object.entries(values)) {
    if (!(k in now)) continue;
    const key = k as keyof Settings;
    if (typeof now[key] === typeof v) setSetting(key, v as never);
  }
}

// ── 選ぶ ─────────────────────────────────────────────────────────────────────────────

let anchor: number | null = null;

/** 字幕の行を選ぶ。選びが変わったら、文字入力のまとまりを区切る（Python 版 _on_select の end_typing）。 */
export function selectRows(rows: readonly number[]): void {
  const s = appStore.get();
  const next = selection(rows);
  if (next.selectedCues.join() === s.selectedCues.join()) return;
  set((st) => ({ ...st, ...next }));
  if (current()) void op({ op: "end_typing" });
}

/** 表の行を押した（Shift で範囲、Ctrl で足す・外す）。時刻の欄を、何も押さずに押したら、そこから再生する。 */
export function clickRow(i: number, mods: { shift?: boolean; ctrl?: boolean; time?: boolean } = {}): void {
  const sels = appStore.get().selectedCues;
  if (mods.shift && anchor !== null) {
    const [a, b] = [anchor, i].sort((x, y) => x - y) as [number, number];
    selectRows(Array.from({ length: b - a + 1 }, (_, k) => a + k));
    return;
  }
  anchor = i;
  if (mods.ctrl) {
    selectRows(sels.includes(i) ? sels.filter((x) => x !== i) : [...sels, i]);
    return;
  }
  selectRows([i]);
  if (mods.time) playCue(i);
}

export function selectAllRows(): void {
  const n = current()?.view.cues.length ?? 0;
  if (n) selectRows(Array.from({ length: n }, (_, k) => k));
}

/** Alt+↑↓・↑↓（表の中）: 前後の字幕へ。 */
export function moveRow(delta: number): void {
  const n = current()?.view.cues.length ?? 0;
  if (!n) return;
  const sels = appStore.get().selectedCues;
  const base = sels.length ? (sels[0] as number) : -1;
  const i = Math.min(Math.max(base + delta, 0), n - 1);
  anchor = i;
  selectRows([i]);
  requestFocus("end");
}

/** 件数が変わった（分割・結合・削除・元に戻す）。select 番目を選ぶ（Python 版 _reload）。 */
function reload(select: number | null): void {
  const n = current()?.view.cues.length ?? 0;
  const i = n ? Math.min(Math.max(select ?? 0, 0), n - 1) : null;
  anchor = i;
  set((s) => ({ ...s, ...selection(i === null ? [] : [i]) }));
}

function sels(): number[] {
  return [...appStore.get().selectedCues];
}

function single(): number | null {
  return appStore.get().selectedCue;
}

// ── 編集 ─────────────────────────────────────────────────────────────────────────────

/** 文字の欄で打った（打つたびに送る。元に戻すは、打ち続けた分を 1 回にまとめる）。 */
export function typeText(value: string): void {
  const i = single();
  if (i === null || !current()) return;
  void op({ op: "set_text", index: i, text: value });
}

/** 話者の選択欄（選んでいる字幕すべて）。 */
export function setSpeakerOfSelection(speaker: number | null): Promise<OpOutcome | null> {
  const picked = sels();
  if (!picked.length) return Promise.resolve(null);
  return op({ op: "set_speakers", indices: picked, speaker });
}

/** Ctrl+1〜9 で話者 N、Ctrl+0 でなし。 */
export function setSpeakerKey(n: number): void {
  void setSpeakerOfSelection(n === 0 ? null : n - 1);
}

/** 選んでいる字幕の話者が全部同じならその番号。 */
export function sharedSpeaker(s: AppState = appStore.get()): number | null {
  const view = currentDoc(s)?.review;
  if (!view || !s.selectedCues.length) return null;
  const found = new Set(s.selectedCues.map((i) => view.cues[i]?.speaker ?? null));
  return found.size === 1 ? ([...found][0] ?? null) : null;
}

/** 話者名の欄の確定（その話者のすべての字幕の表示と、書き出しの名前が変わる）。 */
export function renameSharedSpeaker(name: string): void {
  const spk = sharedSpeaker();
  if (spk !== null) void op({ op: "rename_speaker", speaker: spk, name });
}

/** Ctrl+R: この字幕を取り込んだときの状態へ。 */
export async function revert(): Promise<void> {
  const i = single();
  if (i === null) return;
  if ((await op({ op: "revert", index: i }))?.ok) reload(i);
}

/** 文字の欄のカーソル位置（文字数。文字の欄の部品が差し替える）。 */
export const editorHooks = { cursor: (): number | null => null };

/** Ctrl+\: 文字の欄のカーソル位置で 2 件に分け、あとの方を選ぶ。offset が無ければ、文字の欄のカーソル位置。 */
export async function split(offset: number | null = editorHooks.cursor()): Promise<void> {
  const i = single();
  if (i === null || offset === null) return;
  if ((await op({ op: "split", index: i, offset }))?.ok) {
    reload(i + 1);
    requestFocus("start");
  }
}

/** Ctrl+J: 1 件なら次の字幕と結合、複数なら続いている字幕を続きごとに 1 件に。 */
export async function merge(): Promise<void> {
  const view = current()?.view;
  if (!view) return;
  const picked = sels();
  if (picked.length > 1) {
    const out = await op({ op: "merge_runs", indices: picked });
    if (out?.ok) reload(picked[0] as number);
    else if (out) flash(text("ed_merge_apart"));
    return;
  }
  const i = single();
  if (i === null) return;
  const joint = [...(view.cues[i]?.text ?? "")].length;
  if ((await op({ op: "merge_next", index: i }))?.ok) {
    reload(i);
    requestFocus(joint);
  }
}

/** 余白の欄の値（0〜2 秒。読めなければ 0.1）。 */
export function cutMargin(): number {
  const v = Number(reviewUi.get().cutMargin.trim());
  return Number.isFinite(v) && reviewUi.get().cutMargin.trim() !== "" ? Math.min(Math.max(v, 0), 2) : 0.1;
}

/** Ctrl+D・Delete: 選んでいる字幕を消す。「映像・音声もカットする」がオンなら、その区間に、カットの印も付ける。 */
export async function deleteSelected(): Promise<void> {
  const view = current()?.view;
  const picked = sels();
  if (!view || !picked.length) return;
  const cut = view.canCut && reviewUi.get().cutWithDelete;
  const o: EditOp = cut
    ? { op: "delete_cut", indices: picked, margin: cutMargin() }
    : { op: "delete_many", indices: picked };
  if ((await op(o))?.ok) {
    reload(picked[0] as number);
    requestFocus("start");
  }
}

let warned = new Map<string, string>();

function afterManual(out: OpOutcome | null): void {
  if (!out) return;
  const doc = current();
  if (out.reason && doc) {
    if (warned.get(doc.id) !== out.reason) {
      warned.set(doc.id, out.reason);
      flash(text(out.reason as TextKey));
    }
    return;
  }
  if (out.retimed) {
    const base = text("ed_retimed");
    flash(base + (out.dropped ? ` ${text("ed_retimed_dropped", out.dropped)}` : ""));
  }
}

/** Ctrl+Z: 直前の操作を取り消す（字幕の編集も、手動のカット・倍速も、新しいほうから）。 */
export async function undo(): Promise<void> {
  await history("undo");
}

/** Ctrl+Shift+Z・Ctrl+Y: やり直す。 */
export async function redo(): Promise<void> {
  await history("redo");
}

async function history(kind: "undo" | "redo"): Promise<void> {
  const before = sels();
  const out = await op({ op: kind });
  if (!out?.history) return;
  if (out.history === "subs") {
    reload(before[0] ?? null);
  } else {
    wave.setSelection(null);
    logText(text("log_manual_changed", current()?.view.manual.length ?? 0), "muted");
    afterManual(out);
  }
}

// ── 検索・置換（Python 版に無い） ─────────────────────────────────────────────────────

function matches(hay: string, needle: string, matchCase: boolean): boolean {
  if (!needle) return false;
  return matchCase ? hay.includes(needle) : hay.toLowerCase().includes(needle.toLowerCase());
}

/** 探す言葉を含む字幕の番号。 */
export function findHits(s: AppState = appStore.get(), f: FindState = reviewUi.get().find): number[] {
  const view = currentDoc(s)?.review;
  if (!view || !f.find) return [];
  const scope = f.inSelection ? new Set(s.selectedCues) : null;
  return view.cues.flatMap((c, i) => ((!scope || scope.has(i)) && matches(c.text, f.find, f.matchCase) ? [i] : []));
}

/** 「次へ」: いま選んでいる字幕の次の、当たった字幕を選ぶ。 */
export function findNext(): void {
  const hits = findHits();
  if (!hits.length) {
    flash(text("x_no_hits"));
    return;
  }
  const from = appStore.get().selectedCues[0] ?? -1;
  const next = hits.find((i) => i > from) ?? (hits[0] as number);
  anchor = next;
  selectRows([next]);
}

/** 「すべて置換」（元に戻すは 1 回分）。 */
export async function replaceAll(): Promise<number> {
  const f = reviewUi.get().find;
  if (!f.find || !current()) return 0;
  const out = await op({
    op: "replace",
    find: f.find,
    replace: f.replace,
    match_case: f.matchCase,
    indices: f.inSelection ? sels() : null,
  });
  const n = out?.replaced ?? 0;
  flash(n ? text("x_replaced", n) : text("x_no_hits"));
  return n;
}

// ── 再生 ─────────────────────────────────────────────────────────────────────────────

/** 字幕の頭から再生する（字幕のタイムラインで、元の動画の時刻にしてから移る）。 */
export function playCue(i: number): void {
  const view = current()?.view;
  const cue = view?.cues[i];
  if (!view || !cue) return;
  if (!playback.ready) {
    flash(text("ed_play_not_ready"));
    return;
  }
  if (view.chunks.length) void playback.playFromSource(cue.sourceStart);
  else void playback.playFromEdited(cue.start);
}

// ── 話者のタブ ───────────────────────────────────────────────────────────────────────

export async function speakerRename(speaker: number, name: string): Promise<void> {
  await op({ op: "rename_speaker", speaker, name });
}

export async function speakerMerge(sources: number[], target: number | null): Promise<void> {
  const view = current()?.view;
  if (!view) return;
  if (!sources.length) {
    flash(text("ed_spk_pick"));
    return;
  }
  if (target === null) return;
  const before = view.speakers.length;
  if ((await op({ op: "merge_speakers", sources, target }))?.ok) {
    flash(text("ed_spk_merged", before, current()?.view.speakers.length ?? 0));
  }
}

/** 話者を寄せる（計画を見せて、よければ当てる）。 */
export async function speakerPlan(kind: "small" | "sandwiched", value: number): Promise<void> {
  const cur = current();
  if (!cur) return;
  const plan = await serial(() => rc.speakerPlan(cur.id, kind, value));
  if (!plan.mapping.length) {
    flash(text("ed_spk_nothing"));
    return;
  }
  if (!(await ask(text("ed_spk_confirm_title"), text("ed_spk_confirm", plan.before, plan.after, plan.mapping.length)))) return;
  if ((await op({ op: "apply_plan", kind, value }))?.ok) flash(text("ed_spk_merged", plan.before, plan.after));
}

export async function speakerRenumber(): Promise<void> {
  if ((await op({ op: "renumber_speakers" }))?.ok) flash(text("ed_spk_renumbered"));
}

/** 選んだ話者の、いちばん長い字幕を再生する（誰の声かを確かめる）。 */
export function speakerListen(speakers: readonly number[]): void {
  const view = current()?.view;
  const st = view?.stats.find((s) => speakers.includes(s.speaker));
  if (st) playCue(st.longest);
}

// ── 手動のカット・倍速 ───────────────────────────────────────────────────────────────

function manualOf(doc: FileDoc): ManualRow[] {
  return [...(doc.review?.manual ?? doc.manual ?? [])];
}

async function changeManual(doc: FileDoc, edits: ManualRow[]): Promise<void> {
  wave.setSelection(null);
  if (doc.review) {
    const out = await op({ op: "set_manual", edits }, doc.id);
    if (!out?.ok) return;
    afterManual(out);
  } else {
    // 字幕が無いとき: 区間だけ持つ（プレビューを作る担当が読む。元に戻すは字幕と一緒のときだけ）
    const sorted = [...edits].sort((a, b) => a[0] - b[0]);
    set((s) => ({ ...s, files: s.files.map((f) => (f.id === doc.id ? { ...f, manual: sorted } : f)) }));
  }
  const n = currentDoc(appStore.get())?.manual?.length ?? 0;
  logText(text("log_manual_changed", n), "muted");
}

/** 波形で選んだ区間を、削除・倍速にする（Python 版 add_manual。倍率は 1.1〜100）。 */
export async function addManual(action: "cut" | "speed"): Promise<void> {
  const doc = currentDoc(appStore.get());
  const sel = wave.selection;
  if (!doc || !sel) return;
  const speed = Math.max(1.1, Math.min(100, Number(appStore.get().settings.speed)));
  await changeManual(doc, [...manualOf(doc), [sel[0], sel[1], action, speed]]);
}

export async function removeManual(row: ManualRow): Promise<void> {
  const doc = currentDoc(appStore.get());
  if (!doc) return;
  await changeManual(
    doc,
    manualOf(doc).filter((e) => e.join() !== row.join()),
  );
}

export async function clearManual(): Promise<void> {
  const doc = currentDoc(appStore.get());
  if (doc) await changeManual(doc, []);
}

export function setManualListOpen(open: boolean): void {
  ui({ manualListOpen: open });
}

// ── 保存・コピー・書き出しの確認 ─────────────────────────────────────────────────────

function saveRequest(path: string | null, confirmCuts: boolean) {
  const s = appStore.get();
  return { path, confirmCuts, view: s.view, lineChars: s.settings.line_chars, lang: s.lang };
}

/** 保存（宛先が無ければ「名前を付けて保存」。カットの印があれば、先に確かめる）。Python 版 SaveService.save。 */
export async function save(id?: string, path: string | null = null): Promise<boolean> {
  const target = id ?? current()?.id;
  const doc = appStore.get().files.find((f) => f.id === target);
  if (!target || !doc?.review?.cues.length) return false;
  try {
    let out: SaveOutcome = await serial(() => rc.save(target, saveRequest(path, false)));
    if (out.kind === "needsPath") return saveAs(target);
    if (out.kind === "confirm") {
      const key = out.overwrite ? "ed_cut_confirm_overwrite" : "ed_cut_confirm_new";
      const yes = await ask(text("ed_cut_confirm_title"), text(key, out.count, toFixedHalfEven(out.saved, 1), out.name));
      if (!yes) return false;
      out = await serial(() => rc.save(target, saveRequest(path, true)));
    }
    if (out.kind !== "saved") return false;
    applyView(target, await serial(() => rc.view(target)), "saved");
    if (out.cutsApplied) logText(text("log_manual_changed", appStore.get().files.find((f) => f.id === target)?.manual?.length ?? 0), "muted");
    if (out.placement) logText(text("log_srt_place", out.placement[0], toFixedHalfEven(out.placement[1], 1)), "info");
    if (out.sessionError) logText(text("ed_session_failed", out.sessionError), "warn");
    const names = out.written.join(", ");
    flash(text("ed_saved", names));
    logText(text("log_review_saved", names), "success");
    if (out.needsRewrite) startRewrite(target);
    return true;
  } catch (e) {
    flash(String(e));
    logText(String(e), "error");
    return false;
  }
}

let rewrites: Promise<void> = Promise.resolve();

/**
 * 保存のあと、タイムラインを書き直す（背景の仕事。Python 版 SaveService._rewrite）。頼んだ順に 1 つずつ。
 * 書き直しの中身（どの字幕・区間で、どこへ）は、保存したときに Rust の側が決めてある。
 */
function startRewrite(id: string): void {
  const lang = appStore.get().lang;
  flash(text("ed_reexport_running"));
  logText(text("log_retimed_rewrite"), "info");
  jobsStore.update((j) => ({ ...j, rewriting: j.rewriting + 1 }));
  rewrites = rewrites.then(async () => {
    try {
      const done = await rc.rewrite(id, lang);
      if (!done) return;
      if (done.sessionError) logText(text("ed_session_failed", done.sessionError), "warn");
      const message = text(done.ok ? "ed_reexport_done" : "ed_reexport_failed", done.detail);
      flash(message);
      logText(message, done.ok ? "success" : "error");
    } catch (e) {
      const message = text("ed_reexport_failed", String(e));
      flash(message);
      logText(message, "error");
    } finally {
      jobsStore.update((j) => ({ ...j, rewriting: j.rewriting - 1 }));
    }
  });
}

/** 頼んだ書き直しが全部終わるまで待つ（テスト・確認用）。 */
export function rewritesSettled(): Promise<void> {
  return rewrites;
}

/** 名前を付けて保存。 */
export async function saveAs(id?: string): Promise<boolean> {
  const target = id ?? current()?.id;
  const doc = appStore.get().files.find((f) => f.id === target);
  if (!target || !doc?.review?.cues.length) return false;
  const fmt = appStore.get().textFormat;
  const path = await rc.pickSave(`${doc.review.stem || "subtitles"}.${fmt}`);
  if (!path) return false;
  return save(target, path);
}

/** すべて保存（保存先があって、未保存のもの）。 */
export async function saveAll(): Promise<void> {
  for (const f of appStore.get().files) {
    if (f.review?.unsaved && f.review.dest.length) await save(f.id);
  }
}

/** 書き出す字幕の文字列（fmt: srt・txt・md）。 */
export async function render(fmt: string): Promise<string> {
  const cur = current();
  if (!cur) return "";
  const s = appStore.get();
  return serial(() => rc.render(cur.id, fmt, s.view, s.settings.line_chars, s.lang));
}

/** 「書き出しの確認」の本文を作り直す。 */
export async function refreshPreview(): Promise<void> {
  const cur = current();
  const s = appStore.get();
  if (!cur || s.reviewTab !== "text") return;
  try {
    ui({ preview: cur.view.cues.length ? await render(s.textFormat) : text("ed_empty") });
  } catch (e) {
    ui({ preview: String(e) });
  }
}

/** コピー（書き出しの確認のタブなら、その形式。ほかは .txt）。 */
export async function copy(): Promise<void> {
  const s = appStore.get();
  if (!current()) return;
  const body = await render(s.reviewTab === "text" ? s.textFormat : "txt");
  try {
    await navigator.clipboard.writeText(body);
    flash(text("ed_copied"));
  } catch (e) {
    flash(String(e));
  }
}

/** テスト用: 画面の状態を最初に戻す。 */
export function resetReviewForTest(): void {
  chain = Promise.resolve();
  rewrites = Promise.resolve();
  jobsStore.update(() => ({ rewriting: 0 }));
  anchor = null;
  warned = new Map();
  reviewUi.update(() => ({ ...initialUi }));
}
