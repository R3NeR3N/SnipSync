// 偽物のバックエンド（Tauri の外、つまり Vite の dev サーバーをブラウザーで開いたときだけ使う）。
// invoke を @tauri-apps/api/mocks の mockIPC で差し替え、Rust のコマンドと同じ形の値を、合成した音声から返す。
// 画面の確認（scripts/evidence.mjs のスクリーンショット・60fps の計測）に使う。製品の動作には入らない（main.tsx が、Tauri の外のときだけ読み込む）。
import { mockIPC, mockWindows } from "@tauri-apps/api/mocks";
import type { Cue } from "../state/app";
import type { Region } from "../waveform/model";
import { PEAK_BINS, type MediaInfo, type Peaks } from "./commands";
import { mockRun, NOT_MOCKED } from "./mock-run";
import { mockUpdate } from "./mock-update";
import { handleReview } from "./mockReview";

/** 「開く…」で選んだことにするファイル。 */
export const SAMPLE_PATHS = [
  "C:\\Users\\demo\\Videos\\interview_2026-12-01.mp4",
  "C:\\Users\\demo\\Videos\\podcast_ep12.m4a",
];

const SAMPLE_DURATION = 754.3; // 12:34

interface Synth {
  duration: number;
  talks: [number, number][];
}

function hash(s: string): number {
  let h = 2166136261;
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 16777619);
  return h >>> 0 || 1;
}

function rng(seed: number): () => number {
  let s = seed;
  return () => {
    s ^= s << 13;
    s >>>= 0;
    s ^= s >>> 17;
    s ^= s << 5;
    s >>>= 0;
    return s / 4294967296;
  };
}

const cache = new Map<string, Synth>();

/** 合成した録音: 話している区間（2〜9 秒）と、間（0.3〜2.5 秒）が交互に続く。 */
export function synth(path: string): Synth {
  const hit = cache.get(path);
  if (hit) return hit;
  const r = rng(hash(path));
  const duration = SAMPLE_DURATION;
  const talks: [number, number][] = [];
  let t = 0.8;
  while (t < duration - 1) {
    const len = 2 + r() * 7;
    talks.push([t, Math.min(duration - 0.2, t + len)]);
    t += len + 0.3 + r() * 2.2;
  }
  const out = { duration, talks };
  cache.set(path, out);
  return out;
}

function talking(sy: Synth, t: number): boolean {
  // 区間は時刻の順なので、二分探索
  let lo = 0;
  let hi = sy.talks.length - 1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    const [s, e] = sy.talks[mid] as [number, number];
    if (t < s) hi = mid - 1;
    else if (t > e) lo = mid + 1;
    else return true;
  }
  return false;
}

function amp(sy: Synth, t: number): number {
  if (!talking(sy, t)) return 0.015 + 0.01 * Math.abs(Math.sin(t * 13));
  return (0.3 + 0.55 * Math.abs(Math.sin(t * 2.1) * Math.sin(t * 0.37 + 1))) * (0.65 + 0.35 * Math.abs(Math.sin(t * 31)));
}

/** [a, b) を bins 本に分け、それぞれの中の最大（Rust の compute_peaks・detail_peaks と同じ意味）。 */
export function peaksOf(sy: Synth, a: number, b: number, bins: number): number[] {
  const out: number[] = [];
  const span = (b - a) / bins;
  for (let i = 0; i < bins; i++) {
    let m = 0;
    for (let k = 0; k < 8; k++) m = Math.max(m, amp(sy, a + span * (i + k / 8)));
    out.push(m);
  }
  return out;
}

export function mediaInfo(path: string): MediaInfo {
  const name = path.split(/[\\/]/).pop() ?? path;
  const video = !/\.(m4a|mp3|wav|flac|aac|ogg|opus|wma)$/i.test(path);
  return {
    path,
    name,
    duration: synth(path).duration,
    fps: video ? 29.97 : null,
    width: video ? 1920 : null,
    height: video ? 1080 : null,
    audioStreams: 1,
  };
}

/** 見本の区間: 0.6 秒より長い間は削除、2 秒より長い間は倍速（凡例の 3 色が全部出るように）。前後 0.2 秒は残す。 */
export function sampleRegions(path: string): Region[] {
  const sy = synth(path);
  const out: Region[] = [];
  let t = 0;
  for (let i = 0; i <= sy.talks.length; i++) {
    const next = sy.talks[i];
    const gapStart = i === 0 ? 0 : (sy.talks[i - 1] as [number, number])[1] + 0.2;
    const gapEnd = next ? next[0] - 0.2 : sy.duration;
    if (gapEnd - gapStart > 0.6) {
      if (gapStart > t) out.push([t, gapStart, "keep"]);
      out.push([gapStart, gapEnd, gapEnd - gapStart > 2 ? "speed" : "cut"]);
      t = gapEnd;
    }
  }
  if (t < sy.duration) out.push([t, sy.duration, "keep"]);
  return out;
}

const SAMPLE_TEXTS = [
  "今日はよろしくお願いします。",
  "まず、このプロジェクトを始めたきっかけから聞かせてください。",
  "最初は、編集の時間を半分にしたい、というだけの話でした。",
  "無音を切るだけでも、かなり変わりますよね。",
  "そうなんです。ただ、字幕のずれが残るのが悩みでした。",
  "そこで、カットと字幕を同じ時間軸で持つことにしました。",
  "なるほど。話者が分かれるのも便利です。",
  "ええ、インタビューだと特に効きます。",
];

/** 見本の字幕: 話している区間ごとに 1 件。話者は 0・1 を交互に、ときどき 2。 */
export function sampleCues(path: string): Cue[] {
  const sy = synth(path);
  const regions = sampleRegions(path);
  const cutBefore = (t: number) =>
    regions.reduce((acc, [s, e, k]) => (k === "keep" || s >= t ? acc : acc + (Math.min(e, t) - s)), 0);
  return sy.talks.map(([s, e], i) => ({
    start: s - cutBefore(s),
    end: e - cutBefore(e),
    sourceStart: s,
    sourceEnd: e,
    text: SAMPLE_TEXTS[i % SAMPLE_TEXTS.length] ?? "",
    speaker: i % 7 === 6 ? 2 : i % 2,
  }));
}

export function installMock(): void {
  mockWindows("main");
  mockIPC((cmd, payload) => {
    const args = (payload ?? {}) as Record<string, unknown>;
    const path = String(args.path ?? "");
    switch (cmd) {
      case "probe_media":
        return mediaInfo(path);
      case "waveform_peaks": {
        const sy = synth(path);
        const bins = Number(args.bins ?? PEAK_BINS);
        const out: Peaks = { peaks: peaksOf(sy, 0, sy.duration, bins), duration: sy.duration, sampleRate: 16000 };
        return out;
      }
      case "waveform_detail": {
        const sy = synth(path);
        return peaksOf(sy, Number(args.start), Number(args.end), Number(args.bins));
      }
      case "pick_media":
        return SAMPLE_PATHS;
      case "plugin:window|set_title":
        document.title = String(args.value ?? "");
        return null;
      default: {
        const out = handleReview(cmd, args); // 字幕の確認・編集と再生（mockReview.ts）
        if (out !== undefined) return out;
        const value = mockRun(cmd, args); // 設定の保存・一括処理・カットの確認（mock-run.ts）
        if (value !== NOT_MOCKED) return value;
        const update = mockUpdate(cmd, args); // 更新の確認・取得（mock-update.ts）
        if (update !== NOT_MOCKED) return update;
        console.warn("[SnipSync] 偽物のバックエンドに無いコマンド:", cmd, args);
        return null;
      }
    }
  }, { shouldMockEvents: true });
  console.info("[SnipSync] 偽物のバックエンドで動いています（Tauri の外）");
}
