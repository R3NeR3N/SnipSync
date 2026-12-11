// 設定の保存・一括処理・カットの確認・フォルダーと確認の窓の、Rust 側のコマンド（src-tauri/src/prefs.rs・run.rs・preview.rs・system.rs）の呼び口。
// 名前・引数・戻り値は、Rust 側と 1 対 1 で対応する。処理の進み具合は、出来事（run:*）で届く（src/state/run.ts が受ける）。
import { invoke } from "@tauri-apps/api/core";
import type { Settings } from "../state/app";
import type { Caps } from "../state/settings";

/** 窓の配置（物理ピクセル。Rust の WindowGeometry）。画面の側は読むだけ。 */
export interface WindowGeometry {
  x: number;
  y: number;
  width: number;
  height: number;
  maximized: boolean;
}

/** window.json の中身（Rust の Layout）。無い項目は null。 */
export interface Layout {
  lang: string | null;
  window: WindowGeometry | null;
  filesWidth: number | null;
  settingsWidth: number | null;
  workRatio: [number, number] | null;
  logHeight: number | null;
}

export type Presets = Record<string, Record<string, unknown>>;

/** 起動したときに読む、保存した設定（Rust の Prefs）。 */
export interface Prefs {
  lastUsed: Record<string, unknown>;
  presets: Presets;
  layout: Layout;
}

/** 処理するファイル。id は画面の FileDoc の id（出来事で、どのファイルかを返す）。 */
export interface RunFile {
  id: string;
  path: string;
}

/** 処理を始めた時刻（「日時_モデル名」のフォルダー名に使う。地方時）。 */
export interface Clock {
  year: number;
  month: number;
  day: number;
  hour: number;
  minute: number;
  second: number;
}

export interface RunRequest {
  files: RunFile[];
  settings: Settings;
  lang: string;
  now: Clock;
}

/** 字幕 1 件（Rust の CueDto。画面の Cue と同じ形）。 */
export interface CueDto {
  start: number;
  end: number;
  sourceStart: number;
  sourceEnd: number;
  text: string;
  speaker: number | null;
}

export type ChunkDto = [start: number, end: number, speed: number];

/** 1 ファイルの処理の結果（Rust の ResultDto。Python 版 PipelineResult から、画面が使うもの）。 */
export interface RunResult {
  stem: string;
  timelinePath: string | null;
  srtPath: string | null;
  extraPaths: string[];
  /** 保存前の確認（既定）: まだ書いていない字幕ファイルの置き場。 */
  pendingPaths: { srt: string; txt: string | null; md: string | null } | null;
  markersAdded: number;
  markerEdlPath: string | null;
  markerCuts: { time: number; name: string; color: string | null }[];
  speakerMarkersPending: boolean;
  /** 書き出したタイムラインの区間（フレーム）と、その時間の単位（fps）。 */
  chunks: ChunkDto[];
  chunksTb: number;
  /** 手動のカット・倍速を重ねる前の区間（重ねていなければ空）。 */
  baseChunks: ChunkDto[];
  cues: CueDto[];
  baseCues: CueDto[];
}

/** カットの確認の頼み（Rust の PreviewRequest）。 */
export interface PreviewRequest {
  path: string;
  margin: number;
  threshold: number;
  cutMode: Settings["cut_mode"];
  silentSpeed: number | null;
}

/** カットの確認の結果（Rust の PreviewDto。Python 版 CutPreview）。 */
export interface CutPreview {
  peaks: number[];
  regions: [number, number, "keep" | "cut" | "speed"][];
  duration: number;
  stats: { original: number; result: number; cuts: number; savedPct: number };
  chunks: ChunkDto[];
  /** chunks の時間の単位（fps。Python 版 CutPreview.fps）。再生（state/playback.ts）が FileDoc.preview の chunks・tb を読む。 */
  tb: number;
}

/** 新しい計算に置き換わって、止めたときの失敗の文言（Rust の preview::STOPPED）。 */
export const PREVIEW_STOPPED = "stopped";

export const runCommands = {
  loadPrefs: () => invoke<Prefs>("load_prefs"),
  /** 保存して、保存後のプリセットの全部を返す。 */
  savePreset: (name: string, settings: Settings) => invoke<Presets>("save_preset", { name, settings }),
  deletePreset: (name: string) => invoke<Presets>("delete_preset_named", { name }),
  saveLastUsed: (settings: Settings) => invoke<void>("save_last_used", { settings }),
  /** 窓の配置（window）は Rust の側が持つので、送らない（送っても使わない）。 */
  saveLayout: (layout: Omit<Layout, "window">) => invoke<void>("save_layout", { layout: { ...layout, window: null } }),
  runCaps: () => invoke<Caps>("run_caps"),
  /** 始められなければ、理由の文言のキーで失敗する（busy_running・warn_no_file・err_not_found）。 */
  startRun: (request: RunRequest) => invoke<void>("start_run", { request }),
  /** 受け付けたら true。 */
  stopRun: () => invoke<boolean>("stop_run"),
  computePreview: (request: PreviewRequest) => invoke<CutPreview>("compute_cut_preview", { request }),
  openModelFolder: (model: string) => invoke<void>("open_model_folder", { model }),
  openGpuFolder: () => invoke<void>("open_gpu_folder"),
  openFolder: (path: string) => invoke<void>("open_folder", { path }),
  /** 取り消したら null。 */
  pickFolder: (title: string) => invoke<string | null>("pick_folder", { title }),
  messageBox: (title: string, text: string, error: boolean) => invoke<void>("message_box", { title, text, error }),
  /** 2 択。yes を押したら true。 */
  ask: (title: string, text: string, yes: string, no: string) => invoke<boolean>("ask", { title, text, yes, no }),
};

// ── 処理の出来事（Rust の run.rs が emit する。名前と形は 1 対 1） ──

export interface RunLogEvent {
  text: string;
  tag: string;
}

/** kind: model = AI モデルの取得（バイト）/ load = 読み込み / transcribe = 文字起こし（秒）/ tool = auto-editor の取得 / end = 段階の終わり。 */
export interface RunProgressEvent {
  kind: "model" | "load" | "transcribe" | "tool" | "end";
  done: number | null;
  total: number | null;
  text: string | null;
}

export interface RunStateEvent {
  index: number;
  total: number;
}

export interface RunFileEvent {
  id: string;
  /** queued: auto-editor の途中で止めた（まだ処理していない扱い。Python 版は failed）。 */
  status: "processing" | "queued" | "failed" | "idle" | "review" | "saved";
  result: RunResult | null;
  outDir: string | null;
}

export interface RunDoneEvent {
  finished: number;
  total: number;
  error: string | null;
}

export const RUN_EVENTS = {
  log: "run:log",
  progress: "run:progress",
  state: "run:state",
  file: "run:file",
  done: "run:done",
} as const;
