// 画面の文言（日本語・英語）。中身は Python 版 src/snipsync/i18n.py の全キー（scripts/sync-i18n.mjs が写す）。
// 書式は Python の str.format と同じ形（{}・{0}・{:.1f}・{{ }}）。文言を足すときは、ja と en の両方に、同じキーで足す。
import pkg from "../../package.json";
import { toFixedHalfEven } from "../util/py";
import enRaw from "./en.json";
import jaRaw from "./ja.json";

export const APP_VERSION: string = pkg.version;

export type Lang = "ja" | "en";
/** 言語の切り替えに出す名前（Python 版 gui/translator.py の LANGS）。 */
export const LANGS: Record<Lang, string> = { ja: "日本語", en: "English" };

type Raw = typeof jaRaw;
export type Key = keyof Raw;
/** 値が選択肢の一覧（キー → 表示名）になっているキー（model_options など）。 */
export type OptionsKey = { [K in Key]: Raw[K] extends string ? never : K }[Key];
export type TextKey = Exclude<Key, OptionsKey>;
export type Strings = Record<string, string | Record<string, string>>;

/** title の {version} だけ、ここで埋める（版の正本は package.json）。 */
function resolve(raw: Strings): Strings {
  const out = { ...raw };
  out.title = String(raw.title).replace("{version}", APP_VERSION);
  return out;
}

const enChecked: Strings = enRaw satisfies Record<Key, unknown>;
export const STRINGS: Record<Lang, Strings> = { ja: resolve(jaRaw), en: resolve(enChecked) };

export type Arg = string | number;

/**
 * Python の `str.format` のうち、文言で使う形だけ: `{}`（順に）・`{0}`（番号）・`{:.Nf}`（小数 N 桁）・`{{` `}}`。
 * 数を `{}` に渡すと JS の文字列になる（Python の float の 2.0 は "2.0" だが、JS は "2"）。小数は `{:.Nf}` か、文字列にして渡す。
 */
export function format(template: string, args: readonly Arg[]): string {
  let auto = 0;
  return template.replace(/\{\{|\}\}|\{(\d*)(?::\.(\d+)f)?\}/g, (m, index: string | undefined, digits: string | undefined) => {
    if (m === "{{") return "{";
    if (m === "}}") return "}";
    const i = index ? Number(index) : auto++;
    if (i >= args.length) throw new RangeError(`文言の引数が足りない: ${template}`);
    const value = args[i] as Arg;
    return digits === undefined ? String(value) : toFixedHalfEven(Number(value), Number(digits));
  });
}

/** lang の文言。args があれば書式に当てはめる（Python 版の `t()` と同じく、無ければそのまま）。無いキーは、キーをそのまま返す。 */
export function t(lang: Lang, key: TextKey | string, ...args: Arg[]): string {
  const s = STRINGS[lang][key] ?? STRINGS.ja[key];
  if (typeof s !== "string") return key;
  return args.length ? format(s, args) : s;
}

/** 選択肢の一覧（キー → 表示名）。例: model_options。 */
export function options(lang: Lang, key: OptionsKey): Record<string, string> {
  const v = STRINGS[lang][key];
  return typeof v === "object" ? { ...v } : {};
}
