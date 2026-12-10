// 偽物のバックエンドの、更新の確認・取得（mock.ts から呼ぶ）。通信はしない。
// 手で開いた確認は、本体の新しい版と、モデル 1 件の更新を返す。起動時の自動確認は「確認しなかった」（null）を返す（画面の確認の邪魔をしない）。
// 取得は、Rust の updater_cmd.rs と同じ形の出来事（update:progress）を、時間をかけて送る。
import { emit } from "@tauri-apps/api/event";
import { NOT_MOCKED } from "./mock-run";
import { UPDATE_PROGRESS, type Transfer, type UpdateProgress, type UpdateView } from "./update-commands";

const APP_BYTES = 134_548_719;
const MODEL_BYTES = 487_600_000;
/** 1 回の進み具合の間（ミリ秒）。scripts/evidence.mjs は、取得の途中を撮る。 */
const STEP_MS = 150;
const STEPS = 40;

const state = { auto: true, stop: false, skipped: new Set<string>() };
const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function sampleView(): UpdateView {
  return {
    current: "0.3.0",
    release: {
      version: "0.4.0",
      notes: {
        ja: "新しい機能\n- 字幕の検索と置換\n- 波形の拡大を滑らかに\n\n直したこと\n- 長い動画で、保存に時間がかかる問題",
        en: "New\n- Find and replace in subtitles\n- Smoother waveform zoom\n\nFixed\n- Saving was slow for long videos",
      },
      size: APP_BYTES,
      // scripts/evidence.mjs が window.__snipsyncPortable を立てると、持ち運び版（この場で更新できない）として返す
      canInstall: !(globalThis as { __snipsyncPortable?: boolean }).__snipsyncPortable,
    },
    appError: "",
    models: state.skipped.has("small") ? [] : [{ key: "small", size: MODEL_BYTES }],
    modelsChecked: 1,
    modelsFailed: 0,
  };
}

async function transfer(total: number): Promise<Transfer> {
  state.stop = false;
  const send = (p: UpdateProgress) => emit(UPDATE_PROGRESS, p);
  for (let i = 1; i <= STEPS; i++) {
    await sleep(STEP_MS);
    if (state.stop) {
      await send({ done: null, total: null });
      return { ok: false, cancelled: true, error: "" };
    }
    await send({ done: Math.round((total * i) / STEPS), total });
  }
  await send({ done: null, total: null });
  return { ok: true, cancelled: false, error: "" };
}

/** 更新のコマンドなら、その値（Promise のこともある）。違えば NOT_MOCKED。 */
export function mockUpdate(cmd: string, args: Record<string, unknown>): unknown {
  switch (cmd) {
    case "update_auto_enabled":
      return state.auto;
    case "update_set_auto":
      state.auto = Boolean(args.on);
      return null;
    case "update_check":
      return args.manual ? sleep(400).then(sampleView) : null;
    case "update_skip_version":
      return null;
    case "update_skip_model":
      state.skipped.add(String(args.key));
      return null;
    case "update_download":
      return transfer(APP_BYTES);
    case "update_model":
      return transfer(MODEL_BYTES);
    case "update_stop":
      state.stop = true;
      return null;
    case "update_discard":
    case "update_open_page":
      return null;
    case "update_install":
      console.info("[SnipSync] 偽物のバックエンドでは、入れ替えと再起動をしません");
      return null;
    default:
      return NOT_MOCKED;
  }
}
