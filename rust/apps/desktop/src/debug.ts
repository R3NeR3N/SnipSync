// 確認用の入口 window.__snipsyncDebug（開発中の起動と、偽物のモードだけで入れる。製品の起動には入れない）。
// scripts/evidence.mjs が、見本のデータを入れる・60fps を測る、に使う。
import { sampleCues, sampleRegions, SAMPLE_PATHS } from "./backend/mock";
import { patternRegions, sampleReviewInput } from "./backend/sampleReview";
import { perf } from "./perf";
import { lastShortcut } from "./shortcuts/dispatch";
import { addPaths, setCues, setRegions } from "./state/actions";
import { appStore, fileId } from "./state/app";
import { jobsStore } from "./state/jobs";
import { playback, playbackStore } from "./state/playback";
import { previewStore } from "./state/preview";
import * as review from "./state/review";
import { runStore } from "./state/run";
import { wave } from "./waveform/shared";

function pct(xs: number[], p: number): number {
  if (!xs.length) return 0;
  const s = [...xs].sort((a, b) => a - b);
  return s[Math.min(s.length - 1, Math.floor((p / 100) * s.length))] ?? 0;
}

async function until(cond: () => boolean, ms = 10000): Promise<void> {
  const t0 = performance.now();
  while (!cond()) {
    if (performance.now() - t0 > ms) throw new Error("待ちきれませんでした");
    await new Promise((r) => setTimeout(r, 20));
  }
}

const api = {
  store: appStore,
  /** 一括処理・カットの確認の状態（src/state/run.ts・preview.ts）。 */
  run: runStore,
  jobs: jobsStore,
  preview: previewStore,
  wave,
  perf,
  lastShortcut,
  /** ファイルを開く（「開く…」の窓を通さずに。本物の起動を外から確かめるときに使う）。 */
  open: addPaths,

  /** 字幕の欄・再生の操作（確認の手順から呼ぶ）。 */
  review,
  playback,
  playbackStore,

  /** 見本のファイルを開き、波形を読み終えたら、見本の区間と字幕を入れる（偽物のモード用）。 */
  async loadSample(paths: readonly string[] = SAMPLE_PATHS): Promise<void> {
    await addPaths(paths);
    for (const path of paths) {
      const id = fileId(path);
      await until(() => appStore.get().files.find((f) => f.id === id)?.wave.kind === "ready");
      setRegions(id, sampleRegions(path));
      setCues(id, sampleCues(path));
      await review.adoptResult(id, sampleReviewInput(path, sampleRegions(path)));
    }
  },

  /**
   * 本物の動画を開き、偽物の処理の結果（決まった型の区間と、区間ごとの字幕）を入れる（本物の窓の確認用）。
   * outDir を渡すと、保存の宛先をそこにする。
   */
  async loadReview(path: string, outDir?: string): Promise<void> {
    await addPaths([path]);
    const id = fileId(path);
    await until(() => appStore.get().files.find((f) => f.id === id)?.wave.kind === "ready", 60000);
    const doc = appStore.get().files.find((f) => f.id === id);
    if (doc?.wave.kind !== "ready") throw new Error("波形がありません");
    const tb = doc.info?.fps && doc.info.fps > 0 ? doc.info.fps : 30;
    const regions = patternRegions(doc.wave.data.duration);
    setRegions(id, regions);
    await review.adoptResult(id, sampleReviewInput(path, regions, { tb, ...(outDir ? { outDir } : {}) }));
  },

  /**
   * 再生を真似て、ms ミリ秒のあいだ毎フレーム再生位置を進め、zoomSeconds 秒に拡大した波形に追いかけさせる。
   * フレームの間隔と、描画にかかった時間を返す（60fps なら、間隔の平均が約 16.7ms）。
   */
  async measure(ms = 3000, zoomSeconds = 20, rate = 1): Promise<Record<string, number>> {
    if (!wave.hasData) throw new Error("波形がありません");
    wave.zoomAll();
    wave.zoomTime(zoomSeconds / wave.duration, 0);
    wave.resumeFollow();
    perf.reset();
    const intervals: number[] = [];
    let pos = 0;
    await new Promise<void>((done) => {
      const start = performance.now();
      let last = start;
      const step = (now: number) => {
        intervals.push(now - last);
        pos += ((now - last) / 1000) * rate;
        last = now;
        wave.setPlayhead(pos);
        wave.follow(pos);
        if (now - start < ms) requestAnimationFrame(step);
        else done();
      };
      requestAnimationFrame(step);
    });
    intervals.shift();
    const total = intervals.reduce((a, b) => a + b, 0);
    const paint = perf.paintMs;
    return {
      frames: intervals.length,
      fps: total > 0 ? (intervals.length * 1000) / total : 0,
      intervalAvgMs: total / Math.max(1, intervals.length),
      intervalP95Ms: pct(intervals, 95),
      intervalMaxMs: Math.max(0, ...intervals),
      paintAvgMs: paint.reduce((a, b) => a + b, 0) / Math.max(1, paint.length),
      paintP95Ms: pct(paint, 95),
      paintMaxMs: Math.max(0, ...paint),
      basePaints: perf.basePaints,
      overlayPaints: perf.overlayPaints,
      playheadEnd: pos,
    };
  },
};

export type DebugApi = typeof api;

export function installDebug(): void {
  (window as unknown as { __snipsyncDebug: DebugApi }).__snipsyncDebug = api;
}
