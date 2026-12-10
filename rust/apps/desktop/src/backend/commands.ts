// Rust 側のコマンド（src-tauri/src/commands.rs）の呼び口。名前・引数・戻り値は、Rust 側と 1 対 1 で対応する。
// 画面の部品は invoke を直接呼ばず、ここを通す（偽物に差し替えるとき・コマンドを足すときに、ここだけを見ればよい）。
import { invoke } from "@tauri-apps/api/core";
import type { ReviewCommandName } from "./review";

/** 開いたファイルの情報（Rust の MediaInfo）。読めなかった値は null。 */
export interface MediaInfo {
  path: string;
  name: string;
  duration: number | null;
  fps: number | null;
  width: number | null;
  height: number | null;
  audioStreams: number;
}

/** 波形の全体（Rust の Peaks）。duration は読み込んだ音声の長さ（秒）。 */
export interface Peaks {
  peaks: number[];
  duration: number;
  sampleRate: number;
}

/** 波形の全体の本数（Python 版 core/preview.py の PEAK_BINS）。 */
export const PEAK_BINS = 2400;

export const commands = {
  probeMedia: (path: string) => invoke<MediaInfo>("probe_media", { path }),
  waveformPeaks: (path: string, bins = PEAK_BINS) => invoke<Peaks>("waveform_peaks", { path, bins }),
  /** 拡大したときの細かい波形。音声をまだ読み込んでいなければ null。 */
  waveformDetail: (path: string, start: number, end: number, bins: number) =>
    invoke<number[] | null>("waveform_detail", { path, start, end, bins }),
  /** 「開く…」の窓。取り消したら空。 */
  pickMedia: () => invoke<string[]>("pick_media"),
};

export type Commands = typeof commands;
export type CommandName = "probe_media" | "waveform_peaks" | "waveform_detail" | "pick_media" | ReviewCommandName;

/** 動画・音声として受け付ける拡張子（Python 版 core/autoeditor.py の MEDIA_EXTS。Rust 側の MEDIA_EXTS と同じ）。 */
export const MEDIA_EXTS = [
  ".wav", ".mp3", ".m4a", ".flac", ".aac", ".ogg", ".opus", ".wma",
  ".mp4", ".mov", ".avi", ".mkv", ".webm", ".wmv", ".flv", ".m4v",
] as const;

export function isMedia(path: string): boolean {
  const lower = path.toLowerCase();
  return MEDIA_EXTS.some((e) => lower.endsWith(e));
}

/** Tauri の窓の中か（ブラウザーで開いた画面の確認用の起動では false）。 */
export function inTauri(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}
