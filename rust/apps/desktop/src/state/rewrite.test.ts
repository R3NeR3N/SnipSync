// 字幕を保存したあとの、タイムラインの書き直し（Python 版 gui/saver.py の SaveService._rewrite）。
// 書き直しは背景の仕事: 一言とログを出し、終わったら成否を出す。書き直しの間は、処理を始めない・閉じるときに聞く。
import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let rewriteReply: () => Promise<unknown> = async () => ({ ok: true, detail: "clip_snipsynced.fcpxml", sessionError: null });

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push({ cmd, args });
    if (cmd === "review_rewrite") return rewriteReply();
    if (cmd === "start_run" || cmd === "message_box") return null;
    if (cmd === "ask") return false;
    const { handleReview } = await import("../backend/mockReview");
    return handleReview(cmd, args);
  },
}));

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => undefined }));

const { appStore, initialState } = await import("./app");
const review = await import("./review");
const { startRun, runStore, runGuards } = await import("./run");
const { jobsStore } = await import("./jobs");
const { confirmBusy } = await import("./close");
const { sampleReviewInput } = await import("../backend/sampleReview");

const REGIONS: [number, number, "keep" | "cut" | "speed"][] = [
  [0, 6, "keep"],
  [6, 7.2, "cut"],
  [7.2, 30, "keep"],
];
const ID = "c:\\v\\clip.mp4";
const PATH = "C:\\v\\clip.mp4";

async function setup(): Promise<void> {
  appStore.update(() => ({
    ...initialState,
    files: [{ id: ID, path: PATH, name: "clip.mp4", status: "idle", info: null, wave: { kind: "empty" }, cues: [] }],
    currentId: ID,
    chosen: [ID],
  }));
  await review.adoptResult(ID, sampleReviewInput(PATH, REGIONS));
  calls.length = 0;
}

/** 手動のカットを足して保存する（タイムラインの書き直しが要る）。 */
async function saveWithManualCut(): Promise<void> {
  await review.op({ op: "set_manual", edits: [[1, 2, "cut", 8]] });
  expect(await review.save()).toBe(true);
}

const logs = () => appStore.get().log.lines.map((l) => [l.tag, l.text]);

beforeEach(async () => {
  review.resetReviewForTest();
  runGuards.length = 0;
  runStore.update((r) => ({ ...r, running: false, stopping: false }));
  rewriteReply = async () => ({ ok: true, detail: "clip_snipsynced.fcpxml", sessionError: null });
  await setup();
});

describe("保存のあとの書き直し", () => {
  it("書き直しが要るなら、保存のあとに review_rewrite を呼び、終わったら名前を出す", async () => {
    await saveWithManualCut();
    await review.rewritesSettled();
    const order = calls.map((c) => c.cmd).filter((c) => c === "review_save" || c === "review_rewrite");
    expect(order).toEqual(["review_save", "review_rewrite"]);
    expect(calls.find((c) => c.cmd === "review_rewrite")?.args).toEqual({ id: ID, lang: "ja" });
    expect(logs()).toContainEqual(["info", "手動のカット・倍速に合わせて、タイムラインを書き直しています…"]);
    expect(logs()).toContainEqual(["success", "タイムライン「clip_snipsynced.fcpxml」を書き直しました。"]);
    expect(review.reviewUi.get().flash).toBe("タイムライン「clip_snipsynced.fcpxml」を書き直しました。");
    expect(logs().some(([, t]) => t?.includes("この版ではまだ行いません"))).toBe(false);
  });

  it("書き直しの間は「書き直しています」の一言を出し、数を数える", async () => {
    let release!: () => void;
    rewriteReply = () => new Promise((r) => (release = () => r({ ok: true, detail: "x.fcpxml", sessionError: null })));
    await saveWithManualCut();
    expect(review.reviewUi.get().flash).toBe("字幕を保存しました。タイムラインを書き直しています…");
    expect(jobsStore.get().rewriting).toBe(1);
    release();
    await review.rewritesSettled();
    expect(jobsStore.get().rewriting).toBe(0);
  });

  it("失敗したら、理由を出す（字幕は保存済み）", async () => {
    rewriteReply = async () => ({ ok: false, detail: "元の動画が見つかりません。", sessionError: null });
    await saveWithManualCut();
    await review.rewritesSettled();
    const text = "タイムラインを書き直せませんでした（字幕は保存済み。もう一度「保存」を押すと、書き直します）: 元の動画が見つかりません。";
    expect(logs()).toContainEqual(["error", text]);
    expect(review.reviewUi.get().flash).toBe(text);
  });

  it("コマンドが失敗しても、数は戻し、理由を出す", async () => {
    rewriteReply = async () => {
      throw new Error("boom");
    };
    await saveWithManualCut();
    await review.rewritesSettled();
    expect(jobsStore.get().rewriting).toBe(0);
    expect(logs().some(([tag, t]) => tag === "error" && t?.includes("boom"))).toBe(true);
  });

  it("書き直しが要らない保存では、呼ばない", async () => {
    expect(await review.save()).toBe(true);
    await review.rewritesSettled();
    expect(calls.map((c) => c.cmd)).not.toContain("review_rewrite");
  });
});

describe("書き直しの間（Python 版 jobs.busy）", () => {
  it("処理を始めない（busy_running）", async () => {
    let release!: () => void;
    rewriteReply = () => new Promise((r) => (release = () => r({ ok: true, detail: "x", sessionError: null })));
    await saveWithManualCut();
    await startRun();
    expect(calls.map((c) => c.cmd)).not.toContain("start_run");
    const box = calls.find((c) => c.cmd === "message_box");
    expect(box?.args.text).toBe("処理中です。終わるまで、使えないボタンがあります（止めるときは「停止」）");
    release();
    await review.rewritesSettled();
  });

  it("閉じるときに「止めて閉じますか」と聞く（Python 版 confirm_busy）", async () => {
    expect(await confirmBusy()).toBe(true);
    expect(calls.map((c) => c.cmd)).not.toContain("ask");
    let release!: () => void;
    rewriteReply = () => new Promise((r) => (release = () => r({ ok: true, detail: "x", sessionError: null })));
    await saveWithManualCut();
    expect(await confirmBusy()).toBe(false); // 偽物の ask は「キャンセル」
    expect(calls.map((c) => c.cmd)).toContain("ask");
    release();
    await review.rewritesSettled();
  });
});
