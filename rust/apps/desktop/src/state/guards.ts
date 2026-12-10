// 保存していない字幕の確認（Python 版 main_window.py の confirm_unsaved）。処理を始める前（runGuards。処理すると、
// そのファイルの字幕は作り直される）と、窓を閉じる前（closeGuards）に挟む。
//   保存する: すべて保存（保存先のあるもの）。それでも未保存が残れば（保存先が無い）、続けない
//   保存しない: そのまま続ける
//   キャンセル・Escape: 続けない
import { t } from "../i18n";
import { appStore, type FileDoc } from "./app";
import { closeGuards } from "./close";
import { choose, saveAll } from "./review";
import { runGuards } from "./run";

const hasUnsaved = (docs: readonly FileDoc[]) => docs.some((d) => d.review?.unsaved);

/** 保存していない字幕があれば、確かめる（続けてよければ true）。docs は調べるファイル（無ければ、一覧の全部）。 */
export async function confirmUnsaved(docs?: readonly FileDoc[]): Promise<boolean> {
  if (!hasUnsaved(docs ?? appStore.get().files)) return true;
  const lang = appStore.get().lang;
  const answer = await choose(
    t(lang, "rv_confirm_title"),
    t(lang, "rv_confirm_ask"),
    [
      { value: "save", label: t(lang, "rv_confirm_save"), kind: "primary" },
      { value: "discard", label: t(lang, "rv_confirm_discard") },
      { value: "cancel", label: t(lang, "rv_confirm_cancel") },
    ],
    "cancel",
  );
  if (answer === "save") {
    await saveAll();
    return !hasUnsaved(appStore.get().files);
  }
  return answer === "discard";
}

/** 処理の開始・窓を閉じる前の確認に、未保存の字幕の確認をつなぐ（起動したときに 1 回）。 */
export function installGuards(): void {
  runGuards.push((docs) => confirmUnsaved(docs));
  closeGuards.push(() => confirmUnsaved());
}
