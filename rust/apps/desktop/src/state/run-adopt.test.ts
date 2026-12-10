// 処理の結果（run:file の出来事）が、字幕の欄の受け口（review.adoptResult）へ渡り、字幕の表と再生の区間になるか。
import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
const handlers = new Map<string, (e: { payload: unknown }) => void>();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push({ cmd, args });
    const { handleReview } = await import("../backend/mockReview");
    return handleReview(cmd, args);
  },
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, fn: (e: { payload: unknown }) => void) => {
    handlers.set(name, fn);
    return () => handlers.delete(name);
  },
}));

const { appStore, initialState, DEFAULT_SETTINGS } = await import("./app");
const review = await import("./review");
const { installRunEvents, reviewInput } = await import("./run");
const { playSource } = await import("./playback");
type RunResult = import("../backend/run-commands").RunResult;

const cue = (start: number, end: number, text: string) => ({ start, end, sourceStart: start, sourceEnd: end, text, speaker: 0 });

const RESULT: RunResult = {
  stem: "clip",
  timelinePath: "C:\\out\\clip.fcpxml",
  srtPath: null,
  extraPaths: [],
  pendingPaths: { srt: "C:\\out\\clip.srt", txt: null, md: null },
  markersAdded: 0,
  markerEdlPath: null,
  markerCuts: [],
  speakerMarkersPending: false,
  chunks: [
    [0, 90, 1],
    [90, 120, 99999],
    [120, 300, 1],
  ],
  chunksTb: 30,
  baseChunks: [],
  cues: [cue(0.5, 2.5, "こんにちは"), cue(4, 6, "さようなら")],
  baseCues: [],
};

const PATH = "C:\\v\\clip.mp4";
const ID = "c:\\v\\clip.mp4";

function fire(name: string, payload: unknown): void {
  const fn = handlers.get(name);
  if (!fn) throw new Error(`no listener for ${name}`);
  fn({ payload });
}

beforeEach(async () => {
  calls.length = 0;
  review.resetReviewForTest();
  appStore.update(() => ({
    ...initialState,
    files: [{ id: ID, path: PATH, name: "clip.mp4", status: "processing", info: null, wave: { kind: "empty" }, cues: [] }],
    currentId: ID,
    chosen: [ID],
  }));
  await installRunEvents();
});

describe("処理の結果を字幕の欄へ渡す", () => {
  it("reviewInput: 結果の項目と、処理のときの設定（書き出しの形式・マーカー）を受け口の形にする", () => {
    const input = reviewInput(RESULT, PATH, { ...DEFAULT_SETTINGS, export: "premiere", markers: true });
    expect(input).toMatchObject({
      source: PATH,
      title: "clip",
      ok: true,
      stopped: false,
      chunks: RESULT.chunks,
      chunksTb: 30,
      timelinePath: RESULT.timelinePath,
      pendingPaths: RESULT.pendingPaths,
      export: "premiere",
      markers: true,
      manual: [],
    });
    expect(input.cues).toEqual([
      { start: 0.5, end: 2.5, text: "こんにちは", speaker: 0 },
      { start: 4, end: 6, text: "さようなら", speaker: 0 },
    ]);
  });

  it("保存前の確認（review）: 字幕の表に入り、未保存で、再生の区間は結果の区間", async () => {
    fire("run:file", { id: ID, status: "review", result: RESULT, outDir: "C:\\out" });
    await review.settled();
    await Promise.resolve();
    const doc = appStore.get().files[0]!;
    expect(calls.some((c) => c.cmd === "review_load" && c.args.id === ID)).toBe(true);
    expect(doc.review?.cues.map((c) => c.text)).toEqual(["こんにちは", "さようなら"]);
    expect(doc.review?.unsaved).toBe(true);
    expect(doc.status).toBe("review");
    expect(doc.run).toBe(RESULT);
    expect(appStore.get().selectedCues).toEqual([0]);
    expect(playSource(doc)).toMatchObject({ path: PATH, tb: 30, chunks: RESULT.chunks });
  });

  it("書き出し済み（saved）: 状態は「保存済み」のまま、字幕の表に入る", async () => {
    const saved = { ...RESULT, pendingPaths: null, srtPath: "C:\\out\\clip.srt" };
    fire("run:file", { id: ID, status: "saved", result: saved, outDir: "C:\\out" });
    await review.settled();
    await Promise.resolve();
    const doc = appStore.get().files[0]!;
    expect(doc.review?.cues).toHaveLength(2);
    expect(doc.review?.unsaved).toBe(false);
    expect(doc.status).toBe("saved");
  });

  it("字幕なしの処理: 字幕の欄は空のまま、状態は Rust の決めたもの", async () => {
    fire("run:file", { id: ID, status: "saved", result: { ...RESULT, cues: [], pendingPaths: null }, outDir: "C:\\out" });
    await review.settled();
    await Promise.resolve();
    const doc = appStore.get().files[0]!;
    expect(doc.review ?? null).toBeNull();
    expect(doc.status).toBe("saved");
  });
});
