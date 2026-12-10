// 一括処理（Python 版 gui/runner.py の RunController の、画面のスレッドの側と、main_window.py の _on_start・_update_state）。
// 処理そのものは Rust（src-tauri/src/run.rs）が別のスレッドで行い、ログ・進み具合・ファイルごとの結果を、出来事（run:*）で送ってくる。
import { listen } from "@tauri-apps/api/event";
import {
  RUN_EVENTS,
  runCommands,
  type CueDto,
  type RunDoneEvent,
  type RunFileEvent,
  type RunLogEvent,
  type RunProgressEvent,
  type RunResult,
  type RunStateEvent,
} from "../backend/run-commands";
import { t, type TextKey } from "../i18n";
import { fmtTime } from "../waveform/fmt";
import { log, logLine, setDetail } from "./actions";
import { appStore, type Cue, type FileDoc, type FileStatus } from "./app";
import type { LogTag } from "./log";
import { createStore, useStore } from "./store";

export interface RunState {
  running: boolean;
  /** 停止を頼んだ（終わるまで「停止しています…」）。 */
  stopping: boolean;
  /** 何件目か（1 から）と、全部の件数。 */
  index: number;
  total: number;
  /** 最後に書き出したフォルダー（「出力フォルダを開く」）。 */
  lastOutDir: string | null;
}

export const runStore = createStore<RunState>({ running: false, stopping: false, index: 0, total: 0, lastOutDir: null });

export function useRun<S>(selector: (s: RunState) => S): S {
  return useStore(runStore, selector);
}

/**
 * 処理を始める前の確認（Python 版 _on_start の confirm_unsaved）。どれかが false を返したら始めない。
 * 字幕の保存をつなぐ担当が、未保存の字幕の確認を足す。
 */
export const runGuards: ((docs: readonly FileDoc[]) => Promise<boolean>)[] = [];

const LOG_TAGS: readonly LogTag[] = ["info", "success", "error", "warn", "muted", ""];
const tr = (key: TextKey | string, ...args: (string | number)[]) => t(appStore.get().lang, key, ...args);

/** 処理するファイル（Python 版 selected_docs: 選んでいるもの。無ければ、いま見ているもの）。一覧の上から順。 */
function targetDocs(): FileDoc[] {
  const s = appStore.get();
  const chosen = s.files.filter((f) => s.chosen.includes(f.id));
  if (chosen.length) return chosen;
  const cur = s.files.find((f) => f.id === s.currentId);
  return cur ? [cur] : [];
}

function patchFiles(fn: (f: FileDoc) => FileDoc): void {
  appStore.update((s) => {
    let changed = false;
    const files = s.files.map((f) => {
      const g = fn(f);
      if (g !== f) changed = true;
      return g;
    });
    return changed ? { ...s, files } : s;
  });
}

function now() {
  const d = new Date();
  return {
    year: d.getFullYear(),
    month: d.getMonth() + 1,
    day: d.getDate(),
    hour: d.getHours(),
    minute: d.getMinutes(),
    second: d.getSeconds(),
  };
}

/** 「処理を開始」（Python 版 _on_start と RunController.start）。 */
export async function startRun(): Promise<void> {
  const docs = targetDocs();
  let why: string | null = runStore.get().running ? "busy_running" : docs.length ? null : "warn_no_file";
  if (!why) {
    for (const guard of runGuards) if (!(await guard(docs))) return; // 処理を始めると、そのファイルの字幕は、作り直される
  }
  if (!why) {
    const ids = new Set(docs.map((d) => d.id));
    // 先に「待機中」にする（Rust の「処理中」の知らせが、あとから上書きされないように）。始められなければ戻す
    const before = new Map(docs.map((d) => [d.id, d]));
    patchFiles((f) => (ids.has(f.id) ? { ...f, status: "queued", cues: [], run: null } : f));
    runStore.update((r) => ({ ...r, running: true, stopping: false, index: 0, total: docs.length }));
    try {
      const s = appStore.get();
      await runCommands.startRun({ files: docs.map((d) => ({ id: d.id, path: d.path })), settings: s.settings, lang: s.lang, now: now() });
      return;
    } catch (e) {
      why = String(e);
      patchFiles((f) => {
        const b = before.get(f.id);
        return b ? { ...f, status: b.status, cues: b.cues, run: b.run } : f;
      });
      runStore.update((r) => ({ ...r, running: false, total: 0 }));
    }
  }
  const error = why === "err_not_found";
  const text = why.startsWith("busy_") || why.startsWith("warn_") || why.startsWith("err_") ? tr(why) : why;
  await runCommands.messageBox(tr(error ? "err_title" : "warn_title"), text, error);
}

/** 「停止」（Python 版 RunController.stop）。 */
export async function stopRun(): Promise<void> {
  const r = runStore.get();
  if (!r.running || r.stopping) return;
  runStore.update((x) => ({ ...x, stopping: true }));
  log("log_stop_requested", "warn");
  setDetail(tr("stopping"), -1);
  await runCommands.stopRun();
}

// ── 出来事 ──

/** 処理の結果から、字幕の文書のはじめの字幕（Python 版 _start_point: 手動の区間を重ねる前のものがあれば、それ）。 */
export function startCues(result: RunResult): Cue[] {
  const cues: CueDto[] = result.baseCues.length && result.baseChunks.length ? result.baseCues : result.cues;
  return cues.map((c) => ({ ...c }));
}

function onFile(e: RunFileEvent): void {
  const status = e.status as FileStatus;
  const result = e.result;
  patchFiles((f) => {
    if (f.id !== e.id) return f;
    if (!result) return { ...f, status };
    return { ...f, status, run: result, cues: startCues(result) };
  });
  if (result && appStore.get().currentId === e.id) appStore.update((s) => ({ ...s, selectedCue: null }));
  if (e.outDir) runStore.update((r) => ({ ...r, lastOutDir: e.outDir }));
}

function onDone(e: RunDoneEvent): void {
  const stopped = runStore.get().stopping;
  runStore.update((r) => ({ ...r, running: false, stopping: false }));
  if (e.error) logLine(e.error, "error");
  patchFiles((f) => (f.status === "queued" || f.status === "processing" ? { ...f, status: "idle" } : f));
  if (e.finished && !stopped) {
    if (e.total > 1) log("log_batch_done", "success", e.finished);
    else log("log_done_all", "success");
  }
  dlSamples = [];
  setDetail("", -1);
}

/** 取得の速さを出すための、最近 4 秒の (時刻, バイト数)。 */
let dlSamples: [number, number][] = [];

/** 進み具合（Python 版 _on_progress）。 */
export function progressText(e: RunProgressEvent, at: number): { text: string; frac: number } {
  if (e.kind === "end" || e.done === null) {
    dlSamples = [];
    return { text: "", frac: -1 };
  }
  if (e.kind === "tool") return { text: e.text ?? "", frac: -1 };
  if (e.kind === "load") return { text: tr("model_loading"), frac: -1 };
  const done = e.done;
  const total = e.total ?? 0;
  if (e.kind === "transcribe") {
    const frac = total ? Math.min(1, done / total) : 0;
    return { text: tr("transcribe_progress", fmtTime(done), fmtTime(total), total ? (done / total) * 100 : 0), frac };
  }
  dlSamples = [...dlSamples, [at, done] as [number, number]].filter(([t0]) => at - t0 <= 4);
  const [t0, b0] = dlSamples[0] ?? [at, done];
  const speed = at - t0 > 0.5 ? (done - b0) / (at - t0) / 1e6 : 0;
  if (total) return { text: tr("model_progress", done / 1e6, total / 1e6, (done / total) * 100, speed), frac: Math.min(1, done / total) };
  return { text: tr("model_progress_wait"), frac: -1 };
}

let installed = false;

/** 処理の出来事を受ける（起動したときに 1 回）。 */
export async function installRunEvents(): Promise<void> {
  if (installed) return;
  installed = true;
  await listen<RunLogEvent>(RUN_EVENTS.log, (e) => {
    const tag = LOG_TAGS.includes(e.payload.tag as LogTag) ? (e.payload.tag as LogTag) : "";
    logLine(e.payload.text, tag);
  });
  await listen<RunProgressEvent>(RUN_EVENTS.progress, (e) => {
    const { text, frac } = progressText(e.payload, performance.now() / 1000);
    setDetail(text, frac);
  });
  await listen<RunStateEvent>(RUN_EVENTS.state, (e) => runStore.update((r) => ({ ...r, index: e.payload.index, total: e.payload.total })));
  await listen<RunFileEvent>(RUN_EVENTS.file, (e) => onFile(e.payload));
  await listen<RunDoneEvent>(RUN_EVENTS.done, (e) => onDone(e.payload));
}

/** 「出力フォルダを開く」。 */
export function openOutDir(): void {
  const dir = runStore.get().lastOutDir;
  if (dir) void runCommands.openFolder(dir);
}
