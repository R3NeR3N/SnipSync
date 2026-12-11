// 一括処理を止めたあとの、ファイルの状態。auto-editor の途中で止めたファイルは「待機」（まだ処理していない扱い）。
// Python 版は「失敗」と出すが、Rust 版だけ変えた（オーナーの決定 2026-12-11）。
import { beforeEach, describe, expect, it, vi } from "vitest";

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
const handlers = new Map<string, (e: { payload: unknown }) => void>();

vi.mock("@tauri-apps/api/core", () => ({
  invoke: async (cmd: string, args: Record<string, unknown> = {}) => {
    calls.push({ cmd, args });
    return undefined;
  },
}));

vi.mock("@tauri-apps/api/event", () => ({
  listen: async (name: string, fn: (e: { payload: unknown }) => void) => {
    handlers.set(name, fn);
    return () => handlers.delete(name);
  },
}));

const { appStore, initialState } = await import("./app");
const { installRunEvents, runStore, startRun } = await import("./run");
const { t } = await import("../i18n");
type FileDoc = import("./app").FileDoc;

function fire(name: string, payload: unknown): void {
  const fn = handlers.get(name);
  if (!fn) throw new Error(`no listener for ${name}`);
  fn({ payload });
}

const doc = (id: string): FileDoc => ({
  id,
  path: `C:\\v\\${id}.mp4`,
  name: `${id}.mp4`,
  status: "idle",
  info: null,
  wave: { kind: "empty" },
  cues: [],
});

const statuses = () => appStore.get().files.map((f) => f.status);

beforeEach(async () => {
  calls.length = 0;
  runStore.update(() => ({ running: false, stopping: false, index: 0, total: 0, lastOutDir: null }));
  appStore.update(() => ({ ...initialState, files: [doc("a"), doc("b"), doc("c")], currentId: "a", chosen: ["a", "b", "c"] }));
  await installRunEvents();
});

describe("止めたあとの状態", () => {
  it("auto-editor の途中で止めたファイルは、処理が終わっても「待機」のまま。たどり着かなかったファイルは、元どおり（空）", async () => {
    await startRun();
    expect(statuses()).toEqual(["queued", "queued", "queued"]);
    fire("run:file", { id: "a", status: "processing", result: null, outDir: null });
    fire("run:file", { id: "a", status: "saved", result: null, outDir: null });
    fire("run:file", { id: "b", status: "processing", result: null, outDir: null });
    runStore.update((r) => ({ ...r, stopping: true }));
    fire("run:file", { id: "b", status: "queued", result: null, outDir: null }); // run.rs の status_after
    fire("run:done", { finished: 1, total: 3, error: null });

    expect(statuses()).toEqual(["saved", "queued", "idle"]);
    expect(t("ja", "status_queued")).toBe("待機");
    expect(t("en", "status_queued")).toBe("Waiting");
  });

  it("止めたファイルは、もう一度処理できる", async () => {
    await startRun();
    fire("run:file", { id: "a", status: "queued", result: null, outDir: null });
    fire("run:done", { finished: 0, total: 3, error: null });
    appStore.update((s) => ({ ...s, chosen: ["a"] }));

    calls.length = 0;
    await startRun();

    const started = calls.find((c) => c.cmd === "start_run");
    expect((started?.args.request as { files: { id: string }[] }).files.map((f) => f.id)).toEqual(["a"]);
    expect(runStore.get().running).toBe(true);
  });

  it("ほかのファイルを処理しても、前に止めたファイルは「待機」のまま", async () => {
    await startRun();
    fire("run:file", { id: "a", status: "queued", result: null, outDir: null });
    fire("run:done", { finished: 0, total: 3, error: null });
    appStore.update((s) => ({ ...s, chosen: ["b"] }));
    await startRun();
    fire("run:file", { id: "b", status: "saved", result: null, outDir: null });
    fire("run:done", { finished: 1, total: 1, error: null });

    expect(statuses()).toEqual(["queued", "saved", "idle"]);
  });
});
