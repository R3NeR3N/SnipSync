// 下の状態の帯（Python 版 main_window.py の _status_bar）: 状態・段階の説明・進み具合・出力フォルダを開く・ログの表示切替。
import { useT } from "../i18n/useT";
import { toggleLog } from "../state/actions";
import { currentDoc, useApp } from "../state/app";
import { Button } from "./controls";

export function StatusBar() {
  const tr = useT();
  const detail = useApp((s) => s.detail);
  const busy = useApp((s) => currentDoc(s)?.wave.kind === "busy");
  const shown = useApp((s) => s.logHeight > 0);
  const problems = useApp((s) => s.log.problems);
  // 処理の流れをつないだら state_running・state_stopping などに替える（Python 版 _update_state）
  const state = busy ? tr("busy_preview") : tr("state_idle");
  let logLabel = tr(shown ? "log_hide" : "log_show");
  if (problems && !shown) logLabel += ` (${problems})`; // 隠しているとき、警告・エラーが出たら、件数を出す
  return (
    <footer className="statusbar">
      <span className="dust state-label">{state}</span>
      <span className="caption detail-label">{detail.text}</span>
      <div
        className="progress"
        role="progressbar"
        aria-valuemin={0}
        aria-valuemax={1}
        aria-valuenow={detail.frac >= 0 ? detail.frac : undefined}
      >
        <div
          className={`progress-chunk ${detail.frac < 0 ? "indeterminate" : ""}`}
          style={{ width: detail.frac >= 0 ? `${detail.frac * 100}%` : undefined }}
        />
      </div>
      <Button kind="ghost" title={tr("tip_open_out")} onClick={() => console.info("[SnipSync] 出力フォルダを開くのは、まだ中身がありません")}>
        {tr("btn_open_out_dir")}
      </Button>
      <Button kind="ghost" onClick={toggleLog}>
        {logLabel}
      </Button>
    </footer>
  );
}
