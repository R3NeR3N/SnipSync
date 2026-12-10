// 字幕の確認・編集と、再生のコマンド（src-tauri/src/review_cmd.rs・player.rs）の呼び口と型。名前と形は Rust 側と 1 対 1。
import { invoke } from "@tauri-apps/api/core";

/** 区間 1 つ: [開始フレーム, 終了フレーム, 速度]（auto-editor の chunks の行。カットは速度 99999）。 */
export type ChunkRow = readonly [number, number, number];
/** 手動の区間 1 つ: [開始秒, 終了秒, "cut" | "speed", 倍率]（元の動画の秒）。 */
export type ManualRow = readonly [number, number, "cut" | "speed", number];

/** 字幕 1 件（受け口に渡す形。時刻は編集後の秒）。 */
export interface CueIn {
  start: number;
  end: number;
  text: string;
  speaker: number | null;
}

/**
 * 処理の結果から字幕の確認を始めるときの入力（Rust の ReviewInput）。snipsync-pipeline の PipelineResult の項目を camelCase にし、
 * 処理の設定のうち要るもの（元の動画・題・書き出しの形式・マーカー・手動の区間）を足したもの。
 * 処理を動かす担当は、結果が出たら `adoptResult(fileId, input)`（state/review.ts）を呼ぶ。
 */
export interface ReviewInput {
  /** 元の動画のパス。 */
  source: string;
  /** 字幕の題（出力ファイル名の幹）。 */
  title: string;
  ok?: boolean;
  stopped?: boolean;
  cues: CueIn[];
  /** 手動の区間を重ねる前の字幕（PipelineResult.base_cues）。 */
  baseCues?: CueIn[];
  chunks?: ChunkRow[];
  chunksTb?: number;
  baseChunks?: ChunkRow[];
  timelinePath?: string | null;
  srtPath?: string | null;
  extraPaths?: string[];
  /** まだ書いていない字幕の宛先（確認してから保存するとき）。 */
  pendingPaths?: { srt: string; txt?: string | null; md?: string | null } | null;
  export: "resolve" | "premiere" | "final-cut-pro" | "media";
  markers?: boolean;
  /** 処理の設定（セッションに残す。margin・threshold・cut_mode・silence・speed・line_chars など）。 */
  settings?: Record<string, unknown>;
  /** 処理のときの手動のカット・倍速。 */
  manual?: ManualRow[];
}

/** 字幕の欄の操作（Rust の EditOp。名前と引数は Python 版の正解データの操作と同じ）。 */
export type EditOp =
  | { op: "set_text"; index: number; text: string }
  | { op: "end_typing" }
  | { op: "set_speaker"; index: number; speaker: number | null }
  | { op: "set_speakers"; indices: number[]; speaker: number | null }
  | { op: "rename_speaker"; speaker: number; name: string }
  | { op: "revert"; index: number }
  | { op: "split"; index: number; offset: number }
  | { op: "merge_next"; index: number }
  | { op: "merge_runs"; indices: number[] }
  | { op: "delete_many"; indices: number[]; ranges?: [number, number][] }
  | { op: "delete_cut"; indices: number[]; margin: number }
  | { op: "merge_speakers"; sources: number[]; target: number }
  | { op: "renumber_speakers" }
  | { op: "reassign"; mapping: [number, number | null][] }
  | { op: "apply_plan"; kind: "small" | "sandwiched"; value: number }
  | { op: "replace"; find: string; replace: string; match_case?: boolean; indices?: number[] | null }
  | { op: "undo" }
  | { op: "redo" }
  | { op: "set_manual"; edits: ManualRow[] };

export interface OpOutcome {
  ok: boolean;
  history: "subs" | "manual" | null;
  reason: string | null;
  retimed: boolean;
  dropped: number;
  replaced: number;
}

export interface CueView {
  start: number;
  end: number;
  sourceStart: number;
  sourceEnd: number;
  text: string;
  speaker: number | null;
  changed: boolean;
}

export interface StatView {
  speaker: number;
  seconds: number;
  cues: number;
  longest: number;
}

/** 字幕の欄が描くのに要るもの全部（Rust の ReviewView）。 */
export interface ReviewView {
  cues: CueView[];
  names: [number, string][];
  speakers: number[];
  stats: StatView[];
  canUndo: boolean;
  canRedo: boolean;
  unsaved: boolean;
  pending: boolean;
  cuts: [number, number][];
  canCut: boolean;
  manual: ManualRow[];
  chunks: ChunkRow[];
  tb: number;
  regions: [number, number, "keep" | "cut" | "speed"][];
  dest: string[];
  stem: string;
  source: string;
}

export interface OpResult {
  outcome: OpOutcome;
  view: ReviewView;
}

export interface ViewOpts {
  timestamps: boolean;
  reading: boolean;
  speakerNames: boolean;
}

export interface SpeakerPlan {
  before: number;
  after: number;
  mapping: [number, number | null][];
}

export interface SaveRequest {
  path?: string | null;
  confirmCuts?: boolean;
  view: ViewOpts;
  lineChars: number;
  lang: string;
}

export type SaveOutcome =
  | { kind: "needsPath"; suggested: string }
  | { kind: "confirm"; count: number; saved: number; name: string; overwrite: boolean }
  | {
      kind: "saved";
      written: string[];
      placement: [string, number] | null;
      needsRewrite: boolean;
      sessionError: string | null;
      cutsApplied: boolean;
    };

export interface Opened {
  source: string;
  sourceExists: boolean;
  session: boolean;
  settings: Record<string, unknown>;
  view: ReviewView;
}

/** 再生の状態（Rust の PlayerStatus）。 */
export interface PlayerStatus {
  available: boolean;
  loaded: boolean;
  playing: boolean;
  rate: number;
  position: number;
  sourcePosition: number;
  duration: number;
}

export type PlayerAction =
  | { action: "toggle" }
  | { action: "play" }
  | { action: "pause" }
  | { action: "next_cut" }
  | { action: "prev_cut" }
  | { action: "seek"; sec: number }
  | { action: "seek_source"; sec: number }
  | { action: "play_source"; sec: number }
  | { action: "play_edited"; sec: number };

export const reviewCommands = {
  load: (id: string, input: ReviewInput) => invoke<ReviewView | null>("review_load", { id, input }),
  op: (id: string, op: EditOp) => invoke<OpResult>("review_op", { id, op }),
  view: (id: string) => invoke<ReviewView>("review_view", { id }),
  render: (id: string, fmt: string, view: ViewOpts, lineChars: number, lang: string) =>
    invoke<string>("review_render", { id, fmt, view, lineChars, lang }),
  speakerPlan: (id: string, kind: "small" | "sandwiched", value: number) =>
    invoke<SpeakerPlan>("review_speaker_plan", { id, kind, value }),
  save: (id: string, req: SaveRequest) => invoke<SaveOutcome>("review_save", { id, req }),
  pickSave: (suggested: string) => invoke<string | null>("review_pick_save", { suggested }),
  pickOpen: () => invoke<string | null>("review_pick_open"),
  open: (id: string, path: string) => invoke<Opened>("review_open", { id, path }),
  close: (id: string) => invoke<void>("review_close", { id }),
  sibling: (path: string) => invoke<string | null>("review_sibling", { path }),
  rekey: (from: string, to: string) => invoke<void>("review_rekey", { from, to }),
  /** 保存のあとのタイムラインの書き直し（終わるまで待つ）。書き直す仕事が無ければ null。 */
  rewrite: (id: string, lang: string) => invoke<RewriteDone | null>("review_rewrite", { id, lang }),
};

/** タイムラインの書き直しの結果（Rust の RewriteDone。Python 版 rewrite_timeline の戻り値と、セッションの書き込み）。 */
export interface RewriteDone {
  ok: boolean;
  /** 成功: 書き直したタイムラインの名前。失敗: 理由。 */
  detail: string;
  /** 編集の続き（.snipsync.json）を書けなかった理由。 */
  sessionError: string | null;
}

export const playerCommands = {
  status: () => invoke<PlayerStatus>("player_status"),
  load: (path: string, chunks: readonly ChunkRow[], tb: number, rate: number) =>
    invoke<boolean>("player_load", { path, chunks, tb, rate }),
  unload: () => invoke<void>("player_unload"),
  act: (action: PlayerAction) => invoke<PlayerStatus>("player_act", { action }),
  setRate: (rate: number) => invoke<boolean>("player_set_rate", { rate }),
};

export type ReviewCommandName =
  | "review_load"
  | "review_op"
  | "review_view"
  | "review_render"
  | "review_speaker_plan"
  | "review_save"
  | "review_pick_save"
  | "review_pick_open"
  | "review_open"
  | "review_close"
  | "review_sibling"
  | "review_rekey"
  | "review_rewrite"
  | "player_status"
  | "player_load"
  | "player_unload"
  | "player_act"
  | "player_set_rate";

/** 編集の続き（.snipsync.json）・字幕（.srt）として開くファイルか。 */
export function isSubtitleFile(path: string): boolean {
  const lower = path.toLowerCase();
  return lower.endsWith(".snipsync.json") || lower.endsWith(".srt");
}
