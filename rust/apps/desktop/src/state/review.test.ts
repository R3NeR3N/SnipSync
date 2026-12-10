// 字幕の欄の操作が、どのコマンドを、どの順に送るか（中身の正しさは Rust の正解データのテスト golden_review.rs が見る）。
import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let delay: (cmd: string, args: Record<string, unknown>) => number = () => 0;

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push({ cmd, args });
    const { handleReview } = await import("../backend/mockReview");
    const ms = delay(cmd, args);
    if (ms) await new Promise((r) => setTimeout(r, ms));
    return handleReview(cmd, args);
  },
}));

const { appStore, initialState } = await import("./app");
const review = await import("./review");
const { sampleReviewInput } = await import("../backend/sampleReview");

const REGIONS: [number, number, "keep" | "cut" | "speed"][] = [
  [0, 6, "keep"],
  [6, 7.2, "cut"],
  [7.2, 11.2, "keep"],
  [11.2, 13.7, "speed"],
  [13.7, 18.7, "keep"],
  [18.7, 19.5, "cut"],
  [19.5, 30, "keep"],
];

let n = 0;

async function setup(): Promise<string> {
  const path = `C:\\v\\clip${++n}.mp4`;
  const id = `id${n}`;
  appStore.update(() => ({
    ...initialState,
    files: [{ id, path, name: `clip${n}.mp4`, status: "idle", info: null, wave: { kind: "empty" }, cues: [] }],
    currentId: id,
    chosen: [id],
  }));
  expect(await review.adoptResult(id, sampleReviewInput(path, REGIONS))).toBe(true);
  calls.length = 0;
  return id;
}

function ops(): Record<string, unknown>[] {
  return calls.filter((c) => c.cmd === "review_op").map((c) => c.args.op as Record<string, unknown>);
}

beforeEach(() => {
  review.resetReviewForTest();
  calls.length = 0;
  delay = () => 0;
});

describe("字幕の欄の操作", () => {
  it("処理の結果を受け取ると、字幕が入り、最初の行を選ぶ", async () => {
    await setup();
    const s = appStore.get();
    expect(s.files[0]?.review?.cues.length).toBeGreaterThan(2);
    expect(s.selectedCues).toEqual([0]);
    expect(s.selectedCue).toBe(0);
    expect(s.files[0]?.status).toBe("review");
  });

  it("打つたびに set_text を送り、選びが変わったら end_typing で区切る", async () => {
    await setup();
    review.typeText("あ");
    review.typeText("あい");
    review.clickRow(1);
    review.typeText("う");
    await review.settled();
    expect(ops()).toEqual([
      { op: "set_text", index: 0, text: "あ" },
      { op: "set_text", index: 0, text: "あい" },
      { op: "end_typing" },
      { op: "set_text", index: 1, text: "う" },
    ]);
    expect(appStore.get().files[0]?.review?.cues[0]?.text).toBe("あい");
  });

  it("返事の遅いコマンドがあっても、送った順に当てる", async () => {
    await setup();
    const started: string[] = [];
    delay = (cmd, args) => {
      if (cmd !== "review_op") return 0;
      const text = String((args.op as { text?: string }).text);
      started.push(text);
      return text === "1" ? 30 : 0; // 最初だけ遅い
    };
    review.typeText("1");
    review.typeText("12");
    review.typeText("123");
    await review.settled();
    await new Promise((r) => setTimeout(r, 60)); // 遅い返事が、届き終わるまで
    expect(started).toEqual(["1", "12", "123"]);
    expect(appStore.get().files[0]?.review?.cues[0]?.text).toBe("123");
  });

  it("Shift・Ctrl で複数選び、Ctrl+J は merge_runs、1 件なら merge_next", async () => {
    await setup();
    review.clickRow(0);
    review.clickRow(1, { shift: true });
    expect(appStore.get().selectedCues).toEqual([0, 1]);
    expect(appStore.get().selectedCue).toBeNull();
    await review.merge();
    review.clickRow(0);
    await review.merge();
    await review.settled();
    const sent = ops().filter((o) => o.op !== "end_typing");
    expect(sent).toEqual([
      { op: "merge_runs", indices: [0, 1] },
      { op: "merge_next", index: 0 },
    ]);
  });

  it("Ctrl で離れた行を足す・外す", async () => {
    await setup();
    review.clickRow(0);
    review.clickRow(2, { ctrl: true });
    expect(appStore.get().selectedCues).toEqual([0, 2]);
    review.clickRow(0, { ctrl: true });
    expect(appStore.get().selectedCues).toEqual([2]);
  });

  it("Ctrl+D: カットのスイッチがオフなら delete_many、オンなら delete_cut（余白は 0〜2 秒に収める）", async () => {
    await setup();
    review.selectRows([0, 1]);
    await review.deleteSelected();
    review.setCutWithDelete(true);
    review.setCutMargin("5");
    review.selectRows([0]);
    await review.deleteSelected();
    review.setCutMargin("abc");
    review.selectRows([0]);
    await review.deleteSelected();
    const sent = ops().filter((o) => o.op !== "end_typing");
    expect(sent).toEqual([
      { op: "delete_many", indices: [0, 1] },
      { op: "delete_cut", indices: [0], margin: 2 },
      { op: "delete_cut", indices: [0], margin: 0.1 },
    ]);
  });

  it("分ける: 文字の欄のカーソル位置で split を送り、あとの方を選ぶ", async () => {
    await setup();
    review.editorHooks.cursor = () => 3;
    await review.split();
    review.editorHooks.cursor = () => null;
    expect(ops()).toEqual([{ op: "split", index: 0, offset: 3 }]);
    expect(appStore.get().selectedCues).toEqual([1]);
  });

  it("元に戻す・やり直す", async () => {
    await setup();
    review.typeText("x");
    await review.undo();
    expect(appStore.get().files[0]?.review?.canRedo).toBe(true);
    await review.redo();
    await review.settled();
    expect(ops().map((o) => o.op)).toEqual(["set_text", "undo", "redo"]);
    expect(appStore.get().files[0]?.review?.cues[0]?.text).toBe("x");
  });

  it("話者: 選んでいる字幕すべてに set_speakers、Ctrl+0 はなし", async () => {
    await setup();
    review.selectRows([0, 2]);
    review.setSpeakerKey(2);
    review.setSpeakerKey(0);
    await review.settled();
    const sent = ops().filter((o) => o.op !== "end_typing");
    expect(sent).toEqual([
      { op: "set_speakers", indices: [0, 2], speaker: 1 },
      { op: "set_speakers", indices: [0, 2], speaker: null },
    ]);
  });

  it("検索・置換: 選んだ字幕だけのときは、その番号を送る", async () => {
    await setup();
    const first = appStore.get().files[0]?.review?.cues[0]?.text ?? "";
    const word = [...first].slice(0, 2).join("");
    review.setFind({ find: word, replace: "◇", matchCase: true });
    expect(review.findHits()).toContain(0);
    await review.replaceAll();
    review.selectRows([1]);
    review.setFind({ inSelection: true });
    await review.replaceAll();
    const sent = ops().filter((o) => o.op === "replace");
    expect(sent).toEqual([
      { op: "replace", find: word, replace: "◇", match_case: true, indices: null },
      { op: "replace", find: word, replace: "◇", match_case: true, indices: [1] },
    ]);
    expect(appStore.get().files[0]?.review?.cues[0]?.text.startsWith("◇")).toBe(true);
  });

  it("保存: 宛先があれば確かめずに書く", async () => {
    await setup();
    review.typeText("保存する");
    expect(await review.save()).toBe(true);
    const saves = calls.filter((c) => c.cmd === "review_save");
    expect(saves).toHaveLength(1);
    expect(appStore.get().files[0]?.status).toBe("saved");
    expect(appStore.get().files[0]?.review?.unsaved).toBe(false);
  });

  it("保存: カットの印があれば、確かめる窓を出し、「いいえ」なら書かない", async () => {
    await setup();
    review.setCutWithDelete(true);
    review.selectRows([1]);
    await review.deleteSelected();
    const saving = review.save();
    await vi.waitFor(() => expect(review.reviewUi.get().confirm).not.toBeNull());
    review.answerConfirm(false);
    expect(await saving).toBe(false);
    const saves = calls.filter((c) => c.cmd === "review_save").map((c) => (c.args.req as { confirmCuts: boolean }).confirmCuts);
    expect(saves).toEqual([false]);
  });
});
