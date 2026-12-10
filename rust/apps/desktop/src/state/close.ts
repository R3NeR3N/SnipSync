// 窓を閉じるとき（Python 版 main_window.py の closeEvent・confirm_busy・exit_now）。
//   1. 処理中・タイムラインの書き直し中なら「止めて閉じますか」と聞く（キャンセルなら閉じない）
//   2. ほかの確認（closeGuards。未保存の字幕の確認は state/guards.ts が足す）
//   3. 処理を止め、前回の設定と配置を保存して閉じる。auto-editor の子プロセスは、窓が消えたときに Rust が止める（lib.rs）。
// 閉じるのを止めて、あとで閉じ直すため、権限に core:window:allow-destroy が要る（capabilities/default.json）。
import { getCurrentWindow } from "@tauri-apps/api/window";
import { runCommands } from "../backend/run-commands";
import { t, type TextKey } from "../i18n";
import { appStore } from "./app";
import { jobsStore } from "./jobs";
import { saveOnClose } from "./prefs";
import { runStore } from "./run";

/** 閉じる前の確認。どれかが false を返したら閉じない。 */
export const closeGuards: (() => Promise<boolean>)[] = [];

const tr = (key: TextKey) => t(appStore.get().lang, key);

/** 処理中・書き直し中なら、止めて閉じてよいか聞く（Python 版 confirm_busy の run.running・jobs.busy）。 */
export async function confirmBusy(): Promise<boolean> {
  if (!runStore.get().running && jobsStore.get().rewriting === 0) return true;
  return runCommands.ask(tr("close_busy_title"), tr("close_busy_ask"), tr("close_busy_stop"), tr("rv_confirm_cancel"));
}

export async function installClose(): Promise<void> {
  await getCurrentWindow().onCloseRequested(async (event) => {
    if (!(await confirmBusy())) {
      event.preventDefault();
      return;
    }
    for (const guard of closeGuards) {
      if (!(await guard())) {
        event.preventDefault();
        return;
      }
    }
    if (runStore.get().running) await runCommands.stopRun();
    await saveOnClose();
  });
}
