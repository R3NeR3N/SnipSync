// 設定の値の決まり（Python 版 gui/settings.py の SettingsModel._normalize・apply_dict と、settings_panel.py の sync の無効化）。
// 画面に依存しない。プリセット・前回の設定・画面の操作から入る値は、すべて normalize を通す（使えない値は、いまの値のまま）。
import { t, type Lang } from "../i18n";
import { tx } from "../i18n/extra";
import ja from "../i18n/ja.json";
import { toFixedHalfEven } from "../util/py";
import type { Settings } from "./app";

export const EXPORT_KEYS = ["resolve", "premiere", "final-cut-pro", "media"] as const;
/** 録音の言語（Whisper の言語コード）。"auto" は、自動で判定する。 */
export const LANGUAGES = ["auto", "ja", "en", "zh", "ko"] as const;
/** 話者の人数。人数が分かっているときは、指定するのがいちばん正確。 */
export const SPEAKER_COUNTS = ["auto", ...Array.from({ length: 19 }, (_, i) => String(i + 2))] as const;
/** 波形（カットの結果）に効く設定。 */
export const CUT_KEYS: readonly (keyof Settings)[] = ["margin", "threshold", "cut_mode", "silence", "speed"];
/** 選べるモデル（Python 版は I18N["ja"]["model_options"] のキー）。 */
const MODEL_KEYS = Object.keys(ja.model_options);

/** 使えるか（Rust の run_caps）。whisper = 字幕を作れる / cuda = GPU が使える / sherpa = 話者分離が使える。 */
export interface Caps {
  whisper: boolean;
  cuda: boolean;
  sherpa: boolean;
  /** 言語が決まっているモデル（英語専用・kotoba）。言語を選べない。 */
  languageFixedModels: readonly string[];
}

export const DEFAULT_CAPS: Caps = { whisper: true, cuda: false, sherpa: true, languageFixedModels: [] };

/**
 * 「GPU を使う」の欄の補足と説明（Python 版 settings_panel.py の gpu_cap_<状態>・tip_gpu）。
 * Rust 版の GPU は whisper.cpp の Vulkan で、Python 版の文言（CUDA・NVIDIA の部品）は合わないので、Rust 版の文言を出す。
 * CPU 版（caps.cuda が false）の補足は、Python 版の「GPU が見つかりません」のまま。
 */
export function gpuTexts(lang: Lang, caps: Caps): { caption: string; tip: string } {
  return {
    caption: caps.cuda ? tx(lang, "x_gpu_cap_vulkan") : t(lang, "gpu_cap_none"),
    tip: tx(lang, "x_tip_gpu"),
  };
}

/** Python の float(value)。数にできなければ null。 */
function pyFloat(value: unknown): number | null {
  if (typeof value === "number") return Number.isNaN(value) ? null : value;
  if (typeof value === "boolean") return value ? 1 : 0;
  if (typeof value === "string" && value.trim() !== "") {
    const v = Number(value.trim().replace(/_/g, ""));
    return Number.isNaN(v) ? null : v;
  }
  return null;
}

/** Python の int(value)。文字列は整数の形だけ（"20.5" は int にできない）。 */
function pyInt(value: unknown): number | null {
  if (typeof value === "number") return Number.isFinite(value) ? Math.trunc(value) : null;
  if (typeof value === "boolean") return value ? 1 : 0;
  if (typeof value === "string" && /^\s*[+-]?\d[\d_]*\s*$/.test(value)) return Number.parseInt(value.replace(/_/g, ""), 10);
  return null;
}

function clamp(value: unknown, lo: number, hi: number, fallback: number): number {
  const v = pyFloat(value);
  return v === null ? fallback : Math.max(lo, Math.min(hi, v));
}

const oneOf = <T extends string>(keys: readonly T[], value: unknown, fallback: T): T =>
  keys.includes(value as T) ? (value as T) : fallback;

/** 1 つの値を、使える値に直す（Python 版 _normalize）。cur はいまの値（使えない値のときに残す）。 */
export function normalize<K extends keyof Settings>(name: K, value: unknown, cur: Settings, caps: Caps): Settings[K] {
  const out = ((): unknown => {
    switch (name) {
      case "margin":
        return clamp(value, 0, 2, cur.margin);
      case "threshold":
        return clamp(value, 0, 50, cur.threshold);
      case "speed":
        return clamp(value, 1.1, 100, cur.speed);
      case "line_chars": {
        const v = pyInt(value);
        return v === null ? cur.line_chars : Math.max(0, Math.min(60, v));
      }
      case "export":
        return oneOf(EXPORT_KEYS, value, cur.export);
      case "cut_mode":
        return oneOf(["threshold", "vad"] as const, value, cur.cut_mode);
      case "silence":
        return oneOf(["cut", "speed"] as const, value, cur.silence);
      case "model":
        return oneOf(MODEL_KEYS, value, cur.model); // 古いプリセットの未対応モデル名は無視する
      case "speakers":
        return oneOf(SPEAKER_COUNTS, value, cur.speakers);
      case "language":
        return oneOf(LANGUAGES, value, cur.language);
      case "srt":
        return Boolean(value) && caps.whisper;
      case "gpu":
        return Boolean(value) && caps.cuda;
      case "diarize":
        return Boolean(value) && caps.sherpa;
      case "hotwords":
      case "output_dir":
        return String(value);
      default:
        return typeof cur[name] === "boolean" ? Boolean(value) : value;
    }
  })();
  return out as Settings[K];
}

/** まとめて設定する（Python 版 apply_dict。知らないキーは無視する）。変わらなければ、同じ物を返す。 */
export function applyDict(cur: Settings, data: Record<string, unknown> | null | undefined, caps: Caps): Settings {
  let next = cur;
  for (const [k, v] of Object.entries(data ?? {})) {
    if (!(k in cur)) continue;
    const name = k as keyof Settings;
    const nv = normalize(name, v, next, caps);
    if (nv !== next[name]) next = { ...next, [name]: nv };
  }
  return next;
}

/** 変わった名前に、波形に効く設定があるか（Python 版 cut_changed）。 */
export function cutChanged(a: Settings, b: Settings): boolean {
  return CUT_KEYS.some((k) => a[k] !== b[k]);
}

/** 組み合わせで使えない項目（Python 版 settings_panel.py の sync の後半）。true = 押せる。 */
export function enabledFields(s: Settings, caps: Caps) {
  const srtOn = s.srt && caps.whisper;
  const fixed = caps.languageFixedModels.includes(s.model); // 言語が決まっているモデル（kotoba・英語専用）では、言語を選べない
  return {
    srt: caps.whisper,
    language: srtOn && !s.multilingual && !fixed,
    multilingual: srtOn && !fixed,
    /** モデル・カットごとに区切る・用語辞書・1行の文字数・保存前に確認・.txt・.md・句読点・読みやすく */
    subs: srtOn,
    gpu: srtOn && caps.cuda,
    diarize: srtOn && caps.sherpa,
    speakers: srtOn && s.diarize && caps.sherpa,
    markers: s.export !== "media",
    threshold: s.cut_mode !== "vad",
    speed: s.silence === "speed",
  };
}

/** Python の f"{x:g}"（倍速の欄の表示）。6 桁の有効数字で、余分な 0 を付けない。 */
export function formatG(x: number): string {
  if (!Number.isFinite(x)) return String(x);
  if (x === 0) return "0";
  const strip = (s: string) => (s.includes(".") ? s.replace(/0+$/, "").replace(/\.$/, "") : s);
  // 指数は、6 桁に丸めたあとの値で決める（999999.5 は 1e+06）
  const [m, e] = x.toExponential(5).split("e") as [string, string];
  const exp = Number(e);
  if (exp < -4 || exp >= 6) return `${strip(m)}e${exp < 0 ? "-" : "+"}${String(Math.abs(exp)).padStart(2, "0")}`;
  return strip(toFixedHalfEven(x, 5 - exp));
}
