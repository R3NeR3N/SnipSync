// 未保存の字幕の確認（Python 版 main_window.py の confirm_unsaved）が、処理の開始（_on_start）と、窓を閉じるとき
// （closeEvent）に挟まるか。保存・保存しない・キャンセルの 3 択と、その結果。
import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: { cmd: string; args: Record<string, unknown> }[] = [];

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push({ cmd, args });
    if (cmd === "start_run" || cmd === "message_box") return null;
    const { handleReview } = await import("../backend/mockReview");
    return handleReview(cmd, args);
  },
}));

vi.mock("@tauri-apps/api/event", () => ({ listen: async () => () => undefined }));

const { appStore, initialState } = await import("./app");
const review = await import("./review");
const { startRun, runStore, runGuards } = await import("./run");
const { closeGuards } = await import("./close");
const { installGuards } = await import("./guards");
const { sampleReviewInput } = await import("../backend/sampleReview");

const REGIONS: [number, number, "keep" | "cut" | "speed"][] = [
  [0, 6, "keep"],
  [6, 7.2, "cut"],
  [7.2, 30, "keep"],
];

const A = { id: "a", path: "C:\\v\\a.mp4" };
const B = { id: "b", path: "C:\\v\\b.mp4" };

async function setup(): Promise<void> {
  appStore.update(() => ({
    ...initialState,
    files: [A, B].map((f) => ({ ...f, name: f.path.slice(5), status: "idle" as const, info: null, wave: { kind: "empty" as const }, cues: [] })),
    currentId: A.id,
    chosen: [A.id],
  }));
  for (const f of [A, B]) {
    await review.adoptResult(f.id, sampleReviewInput(f.path, REGIONS));
    await review.save(f.id); // 処理の直後の字幕は、まだ一度も保存していない（未保存）。ここでは保存済みから始める
  }
  calls.length = 0;
}

/** f の字幕を 1 か所直して、未保存にする。 */
async function edit(f: { id: string }): Promise<void> {
  await review.op({ op: "set_text", index: 0, text: "直した" }, f.id);
  expect(appStore.get().files.find((x) => x.id === f.id)?.review?.unsaved).toBe(true);
}

/** 確認の窓が出るまで待つ。 */
async function dialog() {
  await vi.waitFor(() => expect(review.reviewUi.get().confirm).not.toBeNull());
  return review.reviewUi.get().confirm!;
}

const cmds = () => calls.map((c) => c.cmd);

beforeEach(async () => {
  review.resetReviewForTest();
  runStore.update((r) => ({ ...r, running: false, stopping: false }));
  runGuards.length = 0;
  closeGuards.length = 0;
  installGuards();
  await setup();
});

describe("処理を始める前（Python 版 _on_start の confirm_unsaved）", () => {
  it("未保存の字幕があると、Python 版の文言の 3 択で聞く", async () => {
    await edit(A);
    const started = startRun();
    const c = await dialog();
    expect(c.title).toBe("字幕を保存していません");
    expect(c.text).toBe("保存していない字幕があります。保存してから続けますか。");
    expect(c.choices?.map((x) => x.label)).toEqual(["保存する", "保存しない", "キャンセル"]);
    review.answerChoice("cancel");
    await started;
  });

  it("キャンセル: 処理を始めず、字幕も保存しない", async () => {
    await edit(A);
    const started = startRun();
    await dialog();
    review.answerChoice("cancel");
    await started;
    expect(cmds()).not.toContain("start_run");
    expect(cmds()).not.toContain("review_save");
    expect(runStore.get().running).toBe(false);
    expect(appStore.get().files[0]?.review?.unsaved).toBe(true);
  });

  it("保存する: 未保存の字幕を保存してから、処理を始める", async () => {
    await edit(A);
    const started = startRun();
    await dialog();
    review.answerChoice("save");
    await started;
    const order = cmds().filter((c) => c === "review_save" || c === "start_run");
    expect(order).toEqual(["review_save", "start_run"]);
    expect(calls.find((c) => c.cmd === "review_save")?.args.id).toBe(A.id);
  });

  it("保存しない: 保存せずに処理を始める", async () => {
    await edit(A);
    const started = startRun();
    await dialog();
    review.answerChoice("discard");
    await started;
    expect(cmds()).not.toContain("review_save");
    expect(cmds()).toContain("start_run");
  });

  it("処理するファイルの字幕だけを見る（ほかのファイルが未保存でも、聞かない）", async () => {
    await edit(B);
    await startRun();
    expect(review.reviewUi.get().confirm).toBeNull();
    expect(cmds()).toContain("start_run");
  });

  it("保存しても未保存が残る（保存先が無い）なら、始めない", async () => {
    await edit(A);
    // 保存先の無い字幕（「名前を付けて保存」が要る）は、すべて保存では保存しない（Python 版 save_all）
    await review.adoptResult(A.id, { ...sampleReviewInput(A.path, REGIONS), pendingPaths: null, srtPath: null });
    await edit(A);
    const started = startRun();
    await dialog();
    review.answerChoice("save");
    await started;
    expect(cmds()).not.toContain("start_run");
  });
});

describe("窓を閉じるとき（Python 版 closeEvent の confirm_unsaved）", () => {
  const close = async () => {
    for (const g of closeGuards) if (!(await g())) return false;
    return true;
  };

  it("未保存が無ければ、聞かずに閉じてよい", async () => {
    expect(await close()).toBe(true);
    expect(review.reviewUi.get().confirm).toBeNull();
  });

  it("一覧のどのファイルの字幕でも聞く。キャンセルなら閉じない", async () => {
    await edit(B);
    const closing = close();
    await dialog();
    review.answerChoice("cancel");
    expect(await closing).toBe(false);
  });

  it("保存するなら、保存して閉じる。保存しないなら、そのまま閉じる", async () => {
    await edit(B);
    let closing = close();
    await dialog();
    review.answerChoice("save");
    expect(await closing).toBe(true);
    expect(calls.find((c) => c.cmd === "review_save")?.args.id).toBe(B.id);
    await edit(A);
    calls.length = 0;
    closing = close();
    await dialog();
    review.answerChoice("discard");
    expect(await closing).toBe(true);
    expect(cmds()).not.toContain("review_save");
  });

  it("Escape（窓の外）は、キャンセルと同じ", async () => {
    await edit(A);
    const closing = close();
    await dialog();
    review.answerConfirm(false);
    expect(await closing).toBe(false);
  });
});
