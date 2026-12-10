// 偽物の「処理の結果」（ReviewInput）。処理の担当が本物をつなぐまで、字幕の欄・再生を確かめるのに使う
// （偽物のモードの見本と、本物の窓で、テスト動画に偽物の字幕を入れるとき。debug.ts の loadReview）。
import type { ChunkRow, CueIn, ReviewInput } from "./review";

/** カットの速度（auto-editor の 99999）。 */
export const CUT_SPEED = 99999;

/** 区間の [開始秒, 終了秒, 種類] から、chunks（フレーム）を作る。倍速は speed 倍。 */
export function chunksFromRegions(regions: readonly (readonly [number, number, string])[], tb: number, speed = 8): ChunkRow[] {
  const out: ChunkRow[] = [];
  for (const [a, b, kind] of regions) {
    const s = Math.round(a * tb);
    const e = Math.round(b * tb);
    if (e <= s) continue;
    out.push([s, e, kind === "cut" ? CUT_SPEED : kind === "speed" ? speed : 1]);
  }
  return out;
}

/** 元の動画の秒 → 編集後の秒（chunks の上で）。 */
export function sourceToEdited(chunks: readonly ChunkRow[], tb: number, t: number): number {
  let acc = 0;
  for (const [s, e, sp] of chunks) {
    const a = s / tb;
    const b = e / tb;
    const rate = sp >= CUT_SPEED ? Infinity : sp;
    if (t <= a) break;
    acc += (Math.min(t, b) - a) / rate;
  }
  return acc;
}

/** 編集後の秒 → 元の動画の秒。 */
export function editedToSource(chunks: readonly ChunkRow[], tb: number, t: number): number {
  let acc = 0;
  let last = 0;
  for (const [s, e, sp] of chunks) {
    const a = s / tb;
    const b = e / tb;
    last = b;
    if (sp >= CUT_SPEED) continue;
    const len = (b - a) / sp;
    if (t <= acc + len) return a + (t - acc) * sp;
    acc += len;
  }
  return last;
}

const TEXTS = [
  "今日はよろしくお願いします。",
  "まず、このプロジェクトを始めたきっかけから聞かせてください。",
  "最初は、編集の時間を半分にしたい、というだけの話でした。",
  "無音を切るだけでも、かなり変わりますよね。",
  "そうなんです。ただ、字幕のずれが残るのが悩みでした。",
  "そこで、カットと字幕を同じ時間軸で持つことにしました。",
  "なるほど。話者が分かれるのも便利です。",
  "ええ、インタビューだと特に効きます。",
];

/** 区間の「残す」部分ごとに、字幕を 1〜2 件作る（話者は 0・1 を交互に、ときどき 2）。 */
export function cuesFromChunks(chunks: readonly ChunkRow[], tb: number): CueIn[] {
  const cues: CueIn[] = [];
  for (const [s, e, sp] of chunks) {
    if (sp !== 1) continue;
    const a = s / tb + 0.1;
    const b = e / tb - 0.1;
    if (b - a < 0.6) continue;
    const parts = b - a > 5 ? 2 : 1;
    const step = (b - a) / parts;
    for (let k = 0; k < parts; k++) {
      const i = cues.length;
      const sa = a + step * k;
      const sb = a + step * (k + 1) - (parts > 1 ? 0.15 : 0);
      cues.push({
        start: round3(sourceToEdited(chunks, tb, sa)),
        end: round3(sourceToEdited(chunks, tb, sb)),
        text: TEXTS[i % TEXTS.length] ?? "",
        speaker: i % 7 === 6 ? 2 : i % 2,
      });
    }
  }
  return cues;
}

function round3(x: number): number {
  return Math.round(x * 1000) / 1000;
}

/** 長さ duration 秒の動画に、決まった形の区間（残す 6 秒・カット 1.2 秒・残す 4 秒・倍速 2.5 秒 …）を当てる。 */
export function patternRegions(duration: number): [number, number, "keep" | "cut" | "speed"][] {
  const steps: [number, "keep" | "cut" | "speed"][] = [
    [6, "keep"],
    [1.2, "cut"],
    [4, "keep"],
    [2.5, "speed"],
    [5, "keep"],
    [0.8, "cut"],
  ];
  const out: [number, number, "keep" | "cut" | "speed"][] = [];
  let t = 0;
  for (let i = 0; t < duration; i++) {
    const [len, kind] = steps[i % steps.length] as [number, "keep" | "cut" | "speed"];
    const end = Math.min(duration, t + len);
    out.push([t, end, kind]);
    t = end;
  }
  return out;
}

function dirOf(path: string): string {
  const i = Math.max(path.lastIndexOf("\\"), path.lastIndexOf("/"));
  return i >= 0 ? path.slice(0, i) : ".";
}

function stemOf(path: string): string {
  const name = path.split(/[\\/]/).pop() ?? path;
  const dot = name.lastIndexOf(".");
  return dot > 0 ? name.slice(0, dot) : name;
}

/** 偽物の処理の結果。outDir を渡すと、字幕・タイムラインの宛先をそこにする（無ければ動画と同じフォルダー）。 */
export function sampleReviewInput(
  path: string,
  regions: readonly (readonly [number, number, string])[],
  opts: { tb?: number; outDir?: string; speed?: number } = {},
): ReviewInput {
  const tb = opts.tb ?? 30;
  const chunks = chunksFromRegions(regions, tb, opts.speed ?? 8);
  const dir = opts.outDir ?? dirOf(path);
  const stem = stemOf(path);
  const sep = dir.includes("/") && !dir.includes("\\") ? "/" : "\\";
  return {
    source: path,
    title: stem,
    cues: cuesFromChunks(chunks, tb),
    chunks,
    chunksTb: tb,
    baseChunks: chunks,
    timelinePath: `${dir}${sep}${stem}.fcpxml`,
    pendingPaths: { srt: `${dir}${sep}${stem}.srt` },
    export: "resolve",
    settings: { margin: 0.2, threshold: 4.0, speed: opts.speed ?? 8, line_chars: 20 },
    manual: [],
  };
}
