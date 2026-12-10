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
    // 保存のあとのタイムラインの書き直しは、まだつないでいない
    x_rewrite_pending:
      "タイムラインの書き直しは、この版ではまだ行いません。書き直しが要ることは、編集の続き（.snipsync.json）に残しました。",
    // 再生
    x_play_failed: "再生できませんでした: {}",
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
    x_rewrite_pending:
      "This version does not rewrite the timeline yet. The edit session (.snipsync.json) records that a rewrite is needed.",
    x_play_failed: "Could not play: {}",
  },
} as const satisfies Record<Lang, Record<string, string>>;

export type ExtraKey = keyof (typeof EXTRA)["ja"];

/** Rust 版で足した文言。 */
export function tx(lang: Lang, key: ExtraKey, ...args: Arg[]): string {
  const s: string = EXTRA[lang][key] ?? EXTRA.ja[key];
  return args.length ? format(s, args) : s;
}
