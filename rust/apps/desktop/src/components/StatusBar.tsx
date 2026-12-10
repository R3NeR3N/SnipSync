// 下の状態の帯（Python 版 main_window.py の _status_bar・_update_state・_on_detail）:
//   状態・段階の説明・進み具合・出力フォルダを開く・ログの表示切替。
import { useT } from "../i18n/useT";
import { toggleLog } from "../state/actions";
import { currentDoc, useApp } from "../state/app";
import { useJobs } from "../state/jobs";
import { usePreview } from "../state/preview";
import { openOutDir, useRun } from "../state/run";
import { Button } from "./controls";

export function StatusBar() {
  const tr = useT();
  const detail = useApp((s) => s.detail);
  const loading = useApp((s) => currentDoc(s)?.wave.kind === "busy");
  const previewBusy = usePreview((p) => p.busy);
  const running = useRun((r) => r.running);
  const rewriting = useJobs((j) => j.rewriting > 0);
  const stopping = useRun((r) => r.stopping);
  const index = useRun((r) => r.index);
  const total = useRun((r) => r.total);
  const outDir = useRun((r) => r.lastOutDir);
  const shown = useApp((s) => s.logHeight > 0);
  const problems = useApp((s) => s.log.problems);
  let state: string;
  if (running) state = stopping ? tr("state_stopping") : tr("state_running", Math.max(index, 1), total);
  else if (rewriting) state = tr("state_rewriting");
  else if (previewBusy || loading) state = tr("busy_preview");
  else state = tr("state_idle");
  // 割合が無い段階は、処理中なら「動いている」帯、そうでなければ空の帯（Python 版 _set_progress_idle_or_busy）
  const frac = detail.frac >= 0 ? detail.frac : running || rewriting ? -1 : 0;
  let logLabel = tr(shown ? "log_hide" : "log_show");
  if (problems && !shown) logLabel += ` (${problems})`; // 隠しているとき、警告・エラーが出たら、件数を出す
  return (
    <footer className="statusbar">
      <span className="dust state-label">{state}</span>
      <span className="caption detail-label">{detail.text}</span>
      <div className="progress" role="progressbar" aria-valuemin={0} aria-valuemax={1} aria-valuenow={frac >= 0 ? frac : undefined}>
        <div className={`progress-chunk ${frac < 0 ? "indeterminate" : ""}`} style={{ width: frac >= 0 ? `${frac * 100}%` : undefined }} />
      </div>
      <Button kind="ghost" title={tr("tip_open_out")} disabled={!outDir} onClick={openOutDir}>
        {tr("btn_open_out_dir")}
      </Button>
      <Button kind="ghost" onClick={toggleLog}>
        {logLabel}
      </Button>
    </footer>
  );
}
