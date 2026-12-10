// 画面全体の状態。窓は 1 つなので、状態の入れ物も 1 つ（appStore）。部品は useApp(selector) で必要な部分だけを読み、
// 変えるときは actions.ts の関数を呼ぶ（部品から appStore.update を直接呼ばない）。
//
// 処理の流れ（auto-editor・文字起こし）の状態は、snipsync-pipeline をつなぐときに、ここへ足す。
import type { MediaInfo } from "../backend/commands";
import type { ManualRow, ReviewView } from "../backend/review";
import type { CutPreview, RunResult } from "../backend/run-commands";
import type { Lang } from "../i18n";
import type { Region } from "../waveform/model";
import { emptyLog, type LogState } from "./log";
import { createStore, useStore } from "./store";

/** ファイルの状態（Python 版 gui/project.py。文言は status_<状態>）。 */
export type FileStatus = "idle" | "queued" | "processing" | "review" | "saved" | "failed";

/** 字幕 1 件。start・end は書き出し後の時刻（表に出す）、sourceStart・sourceEnd は元の動画の時刻（波形の帯）。 */
export interface Cue {
  start: number;
  end: number;
  sourceStart: number;
  sourceEnd: number;
  text: string;
  /** 話者の番号（0 から）。付いていなければ null。 */
  speaker: number | null;
}

export interface WaveData {
  peaks: Float32Array;
  duration: number;
  regions: readonly Region[];
}

export type WaveState =
  | { kind: "empty" }
  | { kind: "busy" }
  | { kind: "error"; message: string }
  | { kind: "ready"; data: WaveData };

export interface FileDoc {
  /** 正規化したパス（同じファイルを二重に足さない。Windows は大文字・小文字を区別しない）。 */
  id: string;
  path: string;
  name: string;
  status: FileStatus;
  info: MediaInfo | null;
  wave: WaveState;
  cues: readonly Cue[];
  /** 字幕の確認・編集の中身（Rust の ReviewView。state/review.ts が入れる）。字幕が無ければ無し。 */
  review?: ReviewView | null;
  /** 手動のカット・倍速（元の動画の秒）。字幕があれば review.manual と同じ。プレビューを作る担当が読む。 */
  manual?: readonly ManualRow[];
  /**
   * カットの確認の結果（カットマップ。src/state/preview.ts）と、そのときの設定（同じ設定なら計算し直さない）。
   * あれば再生はこの chunks・tb を使い、無ければ字幕の区間を使う（state/playback.ts）。
   */
  preview?: CutPreview | null;
  previewKey?: string;
  /** 最後の処理の結果（src/state/run.ts。タイムライン・字幕ファイルの置き場、区間、字幕）。 */
  run?: RunResult | null;
}

export type SettingsTab = "cut" | "subs" | "export";
export type ReviewTab = "edit" | "speakers" | "text";

/** 処理の設定（Python 版 gui/settings.py の Settings と同じ名前・既定値）。いまは画面の中だけで持つ（保存しない）。 */
export interface Settings {
  margin: number;
  threshold: number;
  speed: number;
  cut_mode: "threshold" | "vad";
  silence: "cut" | "speed";
  export: "resolve" | "premiere" | "final-cut-pro" | "media";
  srt: boolean;
  model: string;
  language: string;
  multilingual: boolean;
  gpu: boolean;
  snap_srt: boolean;
  line_chars: number;
  diarize: boolean;
  speakers: string;
  hotwords: string;
  txt: boolean;
  md: boolean;
  review: boolean;
  markers: boolean;
  punctuate: boolean;
  reading: boolean;
  run_folder: boolean;
  speaker_labels: boolean;
  output_dir: string;
}

export const DEFAULT_SETTINGS: Settings = {
  margin: 0.2,
  threshold: 4.0,
  speed: 8.0,
  cut_mode: "threshold",
  silence: "cut",
  export: "resolve",
  srt: true,
  model: "small",
  language: "auto",
  multilingual: false,
  gpu: false,
  snap_srt: true,
  line_chars: 20,
  diarize: false,
  speakers: "auto",
  hotwords: "",
  txt: false,
  md: false,
  review: true,
  markers: false,
  punctuate: true,
  reading: true,
  run_folder: true,
  speaker_labels: true,
  output_dir: "",
};

export interface ViewOptions {
  timestamps: boolean;
  reading: boolean;
  speakerNames: boolean;
}

/** ログの欄の、起動したときの高さと、「ログ」で出し直したときの高さ（Python 版 main_window.py の 120・160）。 */
export const LOG_HEIGHT_START = 120;
export const LOG_HEIGHT_SHOW = 160;

export interface AppState {
  lang: Lang;
  files: readonly FileDoc[];
  /** いま見ているファイル。 */
  currentId: string | null;
  /** 一覧で選んでいるファイル（「処理を開始」の対象）。 */
  chosen: readonly string[];
  log: LogState;
  /** ログの欄の高さ（px）。0 = 隠している（Python 版は QSplitter の大きさで持つ）。 */
  logHeight: number;
  settingsTab: SettingsTab;
  reviewTab: ReviewTab;
  textFormat: "srt" | "txt" | "md";
  /** 書き出す字幕の見せ方（Python 版 gui/document.py の ViewOptions。字幕の欄の下のスイッチ）。 */
  view: ViewOptions;
  settings: Settings;
  /** 字幕の表で選んでいる行（1 行だけ選んでいるとき。複数なら null）。 */
  selectedCue: number | null;
  /** 字幕の表で選んでいる行の全部（昇順。Shift・Ctrl で複数）。 */
  selectedCues: readonly number[];
  /** 状態欄の、段階の説明と進み具合（0〜1。負なら不確定）。 */
  detail: { text: string; frac: number };
}

export const initialState: AppState = {
  lang: "ja",
  files: [],
  currentId: null,
  chosen: [],
  log: emptyLog,
  logHeight: LOG_HEIGHT_START,
  settingsTab: "cut",
  reviewTab: "edit",
  textFormat: "srt",
  view: { timestamps: true, reading: true, speakerNames: true },
  settings: DEFAULT_SETTINGS,
  selectedCue: null,
  selectedCues: [],
  detail: { text: "", frac: 0 },
};

export const appStore = createStore<AppState>(initialState);

export function useApp<S>(selector: (s: AppState) => S): S {
  return useStore(appStore, selector);
}

export function currentDoc(s: AppState): FileDoc | null {
  return s.files.find((f) => f.id === s.currentId) ?? null;
}

/** パスを、同じファイルかどうかの判定に使う形にする（区切りを \ にそろえ、小文字にする）。 */
export function fileId(path: string): string {
  return path.replace(/\//g, "\\").toLowerCase();
}

export function baseName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}
