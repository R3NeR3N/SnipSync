// 偽物のバックエンドの、設定の保存・一括処理・カットの確認・フォルダーと確認の窓（mock.ts から呼ぶ）。
// 一括処理は、Rust の run.rs と同じ順番・同じ形の出来事（run:*）を、時間をかけて送る（画面の確認用）。
import { emit } from "@tauri-apps/api/event";
import { t, type Lang } from "../i18n";
import type { Settings } from "../state/app";
import { peaksOf, sampleCues, synth } from "./mock";
import { PEAK_BINS } from "./commands";
import {
  RUN_EVENTS,
  type ChunkDto,
  type CutPreview,
  type Layout,
  type Presets,
  type RunFileEvent,
  type RunProgressEvent,
  type RunRequest,
  type RunResult,
} from "./run-commands";

/** mockRun が扱わないコマンド。 */
export const NOT_MOCKED = Symbol("not-mocked");

const FPS = 30;
const MODEL_BYTES = 487_600_000;
/** 1 段階の間（ミリ秒）。scripts/evidence.mjs は、進み具合の途中を撮る。 */
const STEP_MS = 160;

const store: { lastUsed: Record<string, unknown>; presets: Presets; layout: Layout } = {
  lastUsed: {},
  presets: { インタビュー: { diarize: true, speakers: "2", silence: "speed", speed: 4, export: "premiere" } },
  layout: { lang: null, window: null, filesWidth: null, settingsWidth: null, workRatio: null, logHeight: null },
};

const run = { running: false, stop: false };
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

/** 見本の区間（話している区間の前後に margin を残し、間を、カットまたは倍速にする）。 */
function regionsFor(path: string, margin: number, silentSpeed: number | null): CutPreview["regions"] {
  const sy = synth(path);
  const out: CutPreview["regions"] = [];
  let t = 0;
  for (let i = 0; i <= sy.talks.length; i++) {
    const next = sy.talks[i];
    const gapStart = i === 0 ? 0 : (sy.talks[i - 1] as [number, number])[1] + margin;
    const gapEnd = next ? next[0] - margin : sy.duration;
    if (gapEnd - gapStart > 0.2) {
      if (gapStart > t) out.push([t, gapStart, "keep"]);
      out.push([gapStart, gapEnd, silentSpeed ? "speed" : "cut"]);
      t = gapEnd;
    }
  }
  if (t < sy.duration) out.push([t, sy.duration, "keep"]);
  return out;
}

function chunksOf(regions: CutPreview["regions"], silentSpeed: number | null): ChunkDto[] {
  return regions
    .filter(([, , k]) => k !== "cut")
    .map(([a, b, k]) => [Math.round(a * FPS), Math.round(b * FPS), k === "speed" ? (silentSpeed ?? 1) : 1] as ChunkDto);
}

function preview(args: Record<string, unknown>): CutPreview {
  const req = args.request as { path: string; margin: number; silentSpeed: number | null };
  const sy = synth(req.path);
  const regions = regionsFor(req.path, req.margin, req.silentSpeed);
  const result = regions.reduce((acc, [a, b, k]) => acc + (k === "keep" ? b - a : k === "speed" ? (b - a) / (req.silentSpeed ?? 1) : 0), 0);
  return {
    peaks: peaksOf(sy, 0, sy.duration, PEAK_BINS),
    regions,
    duration: sy.duration,
    stats: {
      original: sy.duration,
      result,
      cuts: regions.filter(([, , k]) => k !== "keep").length,
      savedPct: (1 - result / sy.duration) * 100,
    },
    chunks: chunksOf(regions, req.silentSpeed),
    tb: FPS,
  };
}

function resultFor(path: string, s: Settings, outDir: string): RunResult {
  const stem = (path.split(/[\\/]/).pop() ?? path).replace(/\.[^.]+$/, "");
  const silentSpeed = s.silence === "speed" ? s.speed : null;
  const pending = s.srt && s.review;
  const cues = s.srt ? sampleCues(path) : [];
  return {
    stem,
    timelinePath: s.export === "media" ? null : `${outDir}\\${stem}.xml`,
    srtPath: s.srt && !pending ? `${outDir}\\${stem}.srt` : null,
    extraPaths: [],
    pendingPaths: pending ? { srt: `${outDir}\\${stem}.srt`, txt: null, md: null } : null,
    markersAdded: 0,
    markerEdlPath: null,
    markerCuts: [],
    speakerMarkersPending: false,
    chunks: chunksOf(regionsFor(path, s.margin, silentSpeed), silentSpeed),
    chunksTb: FPS,
    baseChunks: [],
    cues,
    baseCues: [],
  };
}

async function work(req: RunRequest): Promise<void> {
  const lang = req.lang as Lang;
  const tr = (key: string, ...a: (string | number)[]) => t(lang, key, ...a);
  const log = (text: string, tag = "") => emit(RUN_EVENTS.log, { text, tag });
  const progress = (p: RunProgressEvent) => emit(RUN_EVENTS.progress, p);
  const total = req.files.length;
  let finished = 0;
  const n = req.now;
  const folder = `${n.year}${String(n.month).padStart(2, "0")}${String(n.day).padStart(2, "0")}_${String(n.hour).padStart(2, "0")}${String(n.minute).padStart(2, "0")}_${req.settings.model}`;
  for (const [i, file] of req.files.entries()) {
    if (run.stop) break;
    await emit(RUN_EVENTS.state, { index: i + 1, total });
    await emit(RUN_EVENTS.file, { id: file.id, status: "processing", result: null, outDir: null } satisfies RunFileEvent);
    const base = file.path.replace(/[\\/][^\\/]*$/, "");
    const outDir = req.settings.run_folder ? `${base}\\${folder}` : base;
    if (req.settings.run_folder) await log(tr("log_outdir", outDir), "muted");
    const name = file.path.split(/[\\/]/).pop() ?? file.path;
    await log(total > 1 ? tr("log_batch_item", i + 1, total, name) : tr("log_input", name), "info");
    await sleep(STEP_MS); // auto-editor でカットする
    if (run.stop) {
      // auto-editor の途中で止めた: 「待機」（run.rs の status_after）
      await emit(RUN_EVENTS.file, { id: file.id, status: "queued", result: null, outDir: null } satisfies RunFileEvent);
      break;
    }
    if (req.settings.srt) {
      if (i === 0) {
        for (let k = 0; k <= 6 && !run.stop; k++) {
          await progress({ kind: "model", done: (MODEL_BYTES * k) / 6, total: MODEL_BYTES, text: null });
          await sleep(STEP_MS);
        }
        await progress({ kind: "end", done: null, total: null, text: null });
        await progress({ kind: "load", done: 0, total: 0, text: null });
        await sleep(STEP_MS);
        await progress({ kind: "end", done: null, total: null, text: null });
      }
      const dur = synth(file.path).duration;
      for (let k = 0; k <= 10 && !run.stop; k++) {
        await progress({ kind: "transcribe", done: (dur * k) / 10, total: dur, text: null });
        await sleep(STEP_MS);
      }
      await progress({ kind: "end", done: null, total: null, text: null });
    }
    if (run.stop) {
      await emit(RUN_EVENTS.file, { id: file.id, status: "idle", result: null, outDir: null } satisfies RunFileEvent);
      break;
    }
    const result = resultFor(file.path, req.settings, outDir);
    const status = result.pendingPaths && result.cues.length ? "review" : "saved";
    await emit(RUN_EVENTS.file, { id: file.id, status, result, outDir } satisfies RunFileEvent);
    finished += 1;
  }
  run.running = false;
  await progress({ kind: "end", done: null, total: null, text: null });
  await emit(RUN_EVENTS.done, { finished, total, error: null });
}

/** 偽物のコマンド。扱わないものは NOT_MOCKED。 */
export function mockRun(cmd: string, args: Record<string, unknown>): unknown {
  switch (cmd) {
    case "load_prefs":
      return structuredClone(store);
    case "save_preset":
      store.presets = { ...store.presets, [String(args.name)]: args.settings as Record<string, unknown> };
      return structuredClone(store.presets);
    case "delete_preset_named": {
      const { [String(args.name)]: _gone, ...rest } = store.presets;
      store.presets = rest;
      return structuredClone(store.presets);
    }
    case "save_last_used":
      store.lastUsed = args.settings as Record<string, unknown>;
      return null;
    case "save_layout":
      store.layout = { ...(args.layout as Layout), window: null };
      return null;
    case "run_caps":
      // 配布物は Vulkan 版（GPU の欄を押せる）
      return { whisper: true, cuda: true, sherpa: true, languageFixedModels: ["distil-en", "kotoba-ja"] };
    case "start_run": {
      const req = args.request as RunRequest;
      if (run.running) return Promise.reject("busy_running");
      if (!req.files.length) return Promise.reject("warn_no_file");
      run.running = true;
      run.stop = false;
      void emit(RUN_EVENTS.log, { text: "", tag: "" });
      void emit(RUN_EVENTS.log, { text: t(req.lang as Lang, "log_start"), tag: "info" });
      void work(req);
      return null;
    }
    case "stop_run": {
      const ok = run.running && !run.stop;
      run.stop = true;
      return ok;
    }
    case "compute_cut_preview":
      return sleep(STEP_MS * 3).then(() => preview(args));
    case "pick_folder":
      return "C:\\Users\\demo\\Videos\\SnipSync";
    case "message_box":
      console.info("[SnipSync] 確認の窓:", args.title, args.text);
      return null;
    case "ask":
      return true;
    case "open_model_folder":
    case "open_gpu_folder":
    case "open_folder":
      console.info("[SnipSync] フォルダーを開く:", cmd, args);
      return null;
    default:
      return NOT_MOCKED;
  }
}
