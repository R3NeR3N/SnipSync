// Rust 版で足した文言（Python 版 i18n.py に無いもの）。ja.json・en.json は Python 版の正解データと完全に同じに保つ
// （i18n.test.ts）ので、足す文言はここに置く。キーは ja・en の両方に置く（extra.test.ts が確かめる）。
import { format, type Arg, type Lang } from ".";

export const EXTRA = {
  ja: {
    // 確認の窓のボタン（Python 版は Qt の QMessageBox の「はい」「いいえ」）
    x_yes: "はい",
    x_no: "いいえ",
    // 字幕の検索・置換（Python 版に無い機能）
    x_find: "検索",
    x_find_placeholder: "探す言葉",
    x_replace_placeholder: "置き換える言葉",
    x_match_case: "大文字・小文字を区別",
    x_in_selection: "選んだ字幕だけ",
    x_hits: "{} 件",
    x_no_hits: "見つかりません",
    x_find_next: "次へ",
    x_replace_all: "すべて置換",
    x_replaced: "{} 件の字幕を置き換えました（「元に戻す」1 回で、まとめて戻せます）。",
    x_find_close: "閉じる",
    // 再生
    x_play_failed: "再生できませんでした: {}",
    // 更新の確認: この場で更新できないとき（Rust 版はインストーラーで入れた版だけを更新する。Python 版 upd_manual_note の理由と違う）
    x_upd_manual_note:
      "この画面からは更新できません（持ち運び版や開発中の起動で動いている、または取得したファイルを照合する値が無い）。ページからインストーラーを取得してください。",
    // GPU（Rust 版は whisper.cpp の Vulkan。Python 版の文言は CUDA・NVIDIA の部品の話なので、合わない）
    x_gpu_cap_vulkan: "GPU（Vulkan）で文字起こしを速くします。使える GPU が無ければ、CPU で実行します。",
    x_tip_gpu: "GPU（Vulkan）で、文字起こしを速くします。使える GPU が見つからなければ、CPU で実行し、ログに理由を出します。",
    x_log_gpu_vulkan: "GPU: Vulkan 版（GPU があれば、文字起こしを速くできます）",
  },
  en: {
    x_yes: "Yes",
    x_no: "No",
    x_find: "Find",
    x_find_placeholder: "Find",
    x_replace_placeholder: "Replace with",
    x_match_case: "Match case",
    x_in_selection: "Selected subtitles only",
    x_hits: "{} found",
    x_no_hits: "No matches",
    x_find_next: "Next",
    x_replace_all: "Replace all",
    x_replaced: "Replaced in {} subtitles (one Undo reverts them all).",
    x_find_close: "Close",
    x_play_failed: "Could not play: {}",
    x_upd_manual_note:
      "SnipSync can't update itself from here (it's the portable version or a development build, or the release has no value to check the file against). Please download the installer from the page.",
    x_gpu_cap_vulkan: "Speeds up transcription on the GPU (Vulkan). Without a usable GPU, the CPU is used.",
    x_tip_gpu: "Speeds up transcription on the GPU (Vulkan). If no usable GPU is found, the CPU runs instead and the log says why.",
    x_log_gpu_vulkan: "GPU: Vulkan build (transcription can run faster on a GPU, if there is one)",
  },
} as const satisfies Record<Lang, Record<string, string>>;

export type ExtraKey = keyof (typeof EXTRA)["ja"];

/** Rust 版で足した文言。 */
export function tx(lang: Lang, key: ExtraKey, ...args: Arg[]): string {
  const s: string = EXTRA[lang][key] ?? EXTRA.ja[key];
  return args.length ? format(s, args) : s;
}
