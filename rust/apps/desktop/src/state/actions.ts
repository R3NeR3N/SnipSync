// 状態を変える操作。部品は、ここの関数だけを呼ぶ。Rust のコマンドは backend/commands.ts を通す。
import { commands, isMedia } from "../backend/commands";
import { isSubtitleFile } from "../backend/review";
import { t, type Lang, type TextKey } from "../i18n";
import { appendLog, clearLog, type LogTag } from "./log";
import {
  appStore,
  baseName,
  fileId,
  LOG_HEIGHT_SHOW,
  type Cue,
  type FileDoc,
  type ViewOptions,
  type WaveData,
  type ReviewTab,
  type Settings,
  type SettingsTab,
  type WaveState,
} from "./app";

const set = appStore.update;

export function setLang(lang: Lang): void {
  set((s) => (s.lang === lang ? s : { ...s, lang }));
}

/** ログに 1 行足す（文言のキーで渡す。言語はその時点のもの）。 */
export function log(key: TextKey, tag: LogTag = "", ...args: (string | number)[]): void {
  set((s) => ({ ...s, log: appendLog(s.log, t(s.lang, key, ...args), tag) }));
}

/** ログに、訳し終えた文をそのまま 1 行足す（Rust の処理から届いた行・失敗の文言）。 */
export function logLine(text: string, tag: LogTag = ""): void {
  set((s) => ({ ...s, log: appendLog(s.log, text, tag) }));
}

export function clearLogLines(): void {
  set((s) => ({ ...s, log: clearLog(s.log) }));
}

/** 「ログ」「ログを隠す」のボタン。隠しているなら 160px で出し、出しているなら隠す。 */
export function toggleLog(): void {
  set((s) => ({ ...s, logHeight: s.logHeight > 0 ? 0 : LOG_HEIGHT_SHOW }));
}

/** 境目のドラッグで、ログの欄の高さを変える（0 で隠れる）。 */
export function setLogHeight(px: number): void {
  set((s) => (s.logHeight === px ? s : { ...s, logHeight: Math.max(0, Math.round(px)) }));
}

export function setView(patch: Partial<ViewOptions>): void {
  set((s) => ({ ...s, view: { ...s.view, ...patch } }));
}

export function setSettingsTab(tab: SettingsTab): void {
  set((s) => ({ ...s, settingsTab: tab }));
}

export function setReviewTab(tab: ReviewTab): void {
  set((s) => ({ ...s, reviewTab: tab }));
}

export function setTextFormat(fmt: "srt" | "txt" | "md"): void {
  set((s) => ({ ...s, textFormat: fmt }));
}

export function setSetting<K extends keyof Settings>(key: K, value: Settings[K]): void {
  set((s) => ({ ...s, settings: { ...s.settings, [key]: value } }));
}

export function selectCue(index: number | null): void {
  set((s) => ({ ...s, selectedCue: index, selectedCues: index === null ? [] : [index] }));
}

function patchFile(id: string, patch: Partial<FileDoc>): void {
  set((s) => ({ ...s, files: s.files.map((f) => (f.id === id ? { ...f, ...patch } : f)) }));
}

/**
 * 一覧で選ぶ。how: "only" = そのファイルだけ / "toggle" = Ctrl で足す・外す / "range" = Shift で、いま見ているものから範囲。
 * 押したファイルが、いま見るファイルになる。
 */
export function chooseFile(id: string, how: "only" | "toggle" | "range" = "only"): void {
  set((s) => {
    const ids = s.files.map((f) => f.id);
    let chosen: string[];
    if (how === "toggle") {
      chosen = s.chosen.includes(id) ? s.chosen.filter((c) => c !== id) : [...s.chosen, id];
      if (!chosen.length) chosen = [id]; // 最後の 1 つは外さない（いま見ているファイルは、選んだまま）
    } else if (how === "range" && s.currentId) {
      const [a, b] = [ids.indexOf(s.currentId), ids.indexOf(id)].sort((x, y) => x - y) as [number, number];
      chosen = ids.slice(a, b + 1);
    } else {
      chosen = [id];
    }
    return { ...s, currentId: id, chosen: ids.filter((i) => chosen.includes(i)), selectedCue: null, selectedCues: [] };
  });
}

export function chooseAll(): void {
  set((s) => ({ ...s, chosen: s.files.map((f) => f.id) }));
}

/** 選んでいるファイルを一覧から外す（ファイルそのものは消さない）。未保存の字幕の確認は、字幕をつないだときに足す（不具合 #12）。 */
export function removeChosen(): void {
  set((s) => {
    const gone = new Set(s.chosen.length ? s.chosen : s.currentId ? [s.currentId] : []);
    const files = s.files.filter((f) => !gone.has(f.id));
    const currentId = s.currentId && !gone.has(s.currentId) ? s.currentId : (files[0]?.id ?? null);
    return { ...s, files, currentId, chosen: currentId ? [currentId] : [], selectedCue: null, selectedCues: [] };
  });
}

/**
 * 「開く…」とドロップの共通の入口: 動画・音声を一覧に足す（いまの一覧は消さない。同じファイルは足さない）。
 * フォルダー・字幕（.srt）・編集セッションは、まだ扱わない（Python 版の文言に、それを知らせる文が無いので、開発者向けに console へ出す）。
 */
export async function addPaths(paths: readonly string[]): Promise<void> {
  const media = paths.filter(isMedia);
  const subtitles = paths.filter(isSubtitleFile); // 編集の続き（.snipsync.json）・字幕（.srt）は、字幕の欄で開く
  if (subtitles.length) void import("./review").then(async (m) => {
    for (const p of subtitles) await m.openSubtitle(p);
  });
  const others = paths.filter((p) => !isMedia(p) && !isSubtitleFile(p));
  if (others.length) console.info("[SnipSync] まだ扱わない種類:", others.map(baseName));
  const s0 = appStore.get();
  const known = new Set(s0.files.map((f) => f.id));
  const added: FileDoc[] = [];
  for (const path of media) {
    const id = fileId(path);
    if (known.has(id)) continue;
    known.add(id);
    added.push({ id, path, name: baseName(path), status: "idle", info: null, wave: { kind: "busy" }, cues: [] });
  }
  if (!added.length) return;
  set((s) => {
    const files = [...s.files, ...added];
    const currentId = s.currentId ?? added[0]?.id ?? null;
    return { ...s, files, currentId, chosen: s.chosen.length ? s.chosen : currentId ? [currentId] : [] };
  });
  log("log_files_added", "muted", appStore.get().files.length);
  for (const doc of added) void loadWave(doc);
}

/** ファイルの情報と、波形の全体を読む。 */
export async function loadWave(doc: FileDoc): Promise<void> {
  patchFile(doc.id, { wave: { kind: "busy" } });
  try {
    const info = await commands.probeMedia(doc.path);
    patchFile(doc.id, { info });
    const p = await commands.waveformPeaks(doc.path);
    const wave: WaveState = { kind: "ready", data: { peaks: Float32Array.from(p.peaks), duration: p.duration, regions: [] } };
    patchFile(doc.id, { wave });
  } catch (e) {
    const message = String(e);
    patchFile(doc.id, { wave: { kind: "error", message } });
    log("map_error", "error", message);
  }
}

/** 「開く…」: ファイルを選ぶ窓を開き、選んだものを足す。 */
export async function openMedia(): Promise<void> {
  const paths = await commands.pickMedia();
  if (paths.length) await addPaths(paths);
}

/** 状態欄の段階の説明と進み具合。 */
export function setDetail(text: string, frac: number): void {
  set((s) => ({ ...s, detail: { text, frac } }));
}

/**
 * 字幕を入れる（いまは偽物のモードの見本データだけが呼ぶ。文字起こし・編集セッションの読み込みをつなぐ担当が使う入口）。
 * status は、字幕ができたら "review"（字幕あり・未保存）にする。
 */
export function setCues(id: string, cues: readonly Cue[]): void {
  set((s) => ({
    ...s,
    files: s.files.map((f) => (f.id === id ? { ...f, cues, status: cues.length ? "review" : f.status } : f)),
    selectedCue: s.currentId === id ? null : s.selectedCue,
    selectedCues: s.currentId === id ? [] : s.selectedCues,
  }));
}

/** 削除・倍速の区間を入れる（auto-editor の結果をつなぐ担当が使う入口）。波形を読み終えていなければ何もしない。 */
export function setRegions(id: string, regions: WaveData["regions"]): void {
  set((s) => ({
    ...s,
    files: s.files.map((f) =>
      f.id === id && f.wave.kind === "ready" ? { ...f, wave: { kind: "ready", data: { ...f.wave.data, regions } } } : f,
    ),
  }));
}
