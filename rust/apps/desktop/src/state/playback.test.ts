// 再生のキーの意味（Python 版 gui/playback.py と同じ）: L・J・K・Space と、速さの切り替えをまとめること。
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** 偽物の再生（Rust の player_* の代わり）。 */
const player = { playing: false, rate: 1, position: 0, loaded: false, rateDelay: 0 };
const calls: { cmd: string; args: Record<string, unknown> }[] = [];

function status() {
  return {
    available: true,
    loaded: player.loaded,
    playing: player.playing,
    rate: player.rate,
    position: player.position,
    sourcePosition: player.position,
    duration: 20,
  };
}

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push({ cmd, args });
    switch (cmd) {
      case "player_status":
        return status();
      case "player_load":
        player.loaded = true;
        player.rate = Number(args.rate);
        return true;
      case "player_unload":
        player.loaded = false;
        player.playing = false;
        return null;
      case "player_act": {
        const a = args.action as { action: string };
        if (a.action === "toggle") player.playing = !player.playing;
        if (a.action === "play_source") player.playing = true;
        if (a.action === "pause") player.playing = false;
        return status();
      }
      case "player_set_rate":
        if (player.rateDelay) await new Promise((r) => setTimeout(r, player.rateDelay));
        player.rate = Number(args.rate);
        return true;
      default: {
        const { handleReview } = await import("../backend/mockReview");
        return handleReview(cmd, args);
      }
    }
  },
}));

const { appStore, initialState } = await import("./app");
const { playback, playbackStore, resetPlaybackForTest } = await import("./playback");
const { previewStore } = await import("./preview");
const review = await import("./review");
const { sampleReviewInput } = await import("../backend/sampleReview");

const REGIONS: [number, number, "keep" | "cut" | "speed"][] = [
  [0, 6, "keep"],
  [6, 7.2, "cut"],
  [7.2, 20, "keep"],
];

let n = 0;

async function setup(): Promise<void> {
  const path = `C:\\v\\play${++n}.mp4`;
  const id = `p${n}`;
  appStore.update(() => ({
    ...initialState,
    files: [{ id, path, name: `play${n}.mp4`, status: "idle", info: null, wave: { kind: "empty" }, cues: [] }],
    currentId: id,
    chosen: [id],
  }));
  await review.adoptResult(id, sampleReviewInput(path, REGIONS));
  calls.length = 0;
}

function sent(): string[] {
  return calls
    .filter((c) => c.cmd !== "player_status")
    .map((c) =>
      c.cmd === "player_act"
        ? `act:${(c.args.action as { action: string }).action}`
        : c.cmd === "player_set_rate"
          ? `rate:${String(c.args.rate)}`
          : c.cmd,
    );
}

beforeEach(async () => {
  Object.assign(player, { playing: false, rate: 1, position: 0, loaded: false, rateDelay: 0 });
  resetPlaybackForTest();
  review.resetReviewForTest();
  previewStore.update(() => ({ busy: false, stale: false }));
  await setup();
});

afterEach(() => {
  // 位置の追いかけを止める
  player.playing = false;
  playbackStore.update((s) => ({ ...s, playing: false }));
});

describe("再生のキー", () => {
  it("区間があれば再生でき、Space で音を組み立ててから再生を始める", async () => {
    expect(playback.ready).toBe(true);
    await playback.toggle();
    expect(sent()).toEqual(["player_load", "act:toggle"]);
    expect(playbackStore.get().playing).toBe(true);
  });

  it("J は、止まっているときは何もしない", async () => {
    await playback.slower();
    expect(sent()).toEqual([]);
  });

  it("L は、止まっているときは 1 倍速にして再生を始める", async () => {
    await playback.setRate(2);
    expect(playbackStore.get().rate).toBe(2);
    await playback.faster();
    await vi.waitFor(() => expect(playbackStore.get().playing).toBe(true));
    expect(playbackStore.get().rate).toBe(1);
    expect(sent()).toEqual(["player_load", "act:toggle"]);
    expect(calls.find((c) => c.cmd === "player_load")?.args.rate).toBe(1);
  });

  it("L は再生中なら 1 段速く、J は 1 段遅く、K で止まる", async () => {
    await playback.toggle();
    calls.length = 0;
    await playback.faster();
    await playback.faster();
    await playback.slower();
    expect(sent()).toEqual(["rate:1.25", "rate:1.5", "rate:1.25"]);
    await playback.pause();
    expect(playbackStore.get().playing).toBe(false);
  });

  it("速さの変換中に続けて変えたら、途中の速さは飛ばし、最後の速さだけを当てる", async () => {
    await playback.toggle();
    calls.length = 0;
    player.rateDelay = 20;
    const first = playback.setRate(2);
    void playback.setRate(3);
    void playback.setRate(4);
    await first;
    expect(sent()).toEqual(["rate:2", "rate:4"]);
    expect(player.rate).toBe(4);
    expect(playbackStore.get().loading).toBe(false);
  });

  it("↑↓ は前後のカット点へ", async () => {
    await playback.nextCut();
    await playback.prevCut();
    expect(sent()).toEqual(["player_load", "act:next_cut", "act:prev_cut"]);
  });

  it("カットの確認が古い（設定を変えた直後）・計算中のときは、再生を始めない（Python 版 ready）", async () => {
    previewStore.update((p) => ({ ...p, stale: true }));
    expect(playback.ready).toBe(false);
    await playback.toggle();
    await playback.nextCut();
    expect(sent()).toEqual([]);
    previewStore.update((p) => ({ ...p, stale: false, busy: true }));
    expect(playback.ready).toBe(false);
    await playback.toggle();
    expect(sent()).toEqual([]);
    previewStore.update((p) => ({ ...p, busy: false }));
    expect(playback.ready).toBe(true);
    await playback.toggle();
    expect(sent()).toEqual(["player_load", "act:toggle"]);
  });

  it("再生中に設定が変わったら、古い設定の音を流し続けない（Python 版 _on_preview_state）", async () => {
    await playback.toggle();
    calls.length = 0;
    previewStore.update((p) => ({ ...p, stale: true }));
    await vi.waitFor(() => expect(sent()).toEqual(["act:pause"]));
    expect(playbackStore.get().playing).toBe(false);
    previewStore.update((p) => ({ ...p, stale: false }));
  });

  it("字幕の時刻を押すと、元の動画の時刻から再生する", async () => {
    review.clickRow(1, { time: true });
    await vi.waitFor(() => expect(sent()).toContain("act:play_source"));
    const act = calls.find((c) => c.cmd === "player_act")?.args.action as { sec: number };
    expect(act.sec).toBeCloseTo(appStore.get().files[0]?.review?.cues[1]?.sourceStart ?? -1, 9);
  });
});
