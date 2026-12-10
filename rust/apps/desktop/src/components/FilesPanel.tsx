// 左のファイル一覧（Python 版 gui/side_panels.py の FilesPanel と FileDelegate）。
// 1 行 44px: 番号・ファイル名・状態（● 字幕あり など）。Ctrl で足す・外す、Shift で範囲を選ぶ。
import type { CSSProperties } from "react";
import { useT } from "../i18n/useT";
import { chooseAll, chooseFile, openMedia, removeChosen } from "../state/actions";
import { useApp, type FileStatus } from "../state/app";
import { Button } from "./controls";

/** 状態の色（Python 版 STATUS_COLOR。無いものは DUST）。 */
const STATUS_VAR: Partial<Record<FileStatus, string>> = {
  processing: "var(--pencil)",
  review: "var(--speed)",
  saved: "var(--ok)",
  failed: "var(--cut)",
  idle: "var(--dust)",
};

export function FilesPanel(props: { style?: CSSProperties }) {
  const tr = useT();
  const files = useApp((s) => s.files);
  const chosen = useApp((s) => s.chosen);
  return (
    <aside className="sidebar files-panel" style={props.style}>
      <div className="title">{tr("files_title")}</div>
      <div className="row gap4">
        <Button kind="ghost" title={tr("tip_files_select_all")} onClick={chooseAll} disabled={!files.length}>
          {tr("files_select_all")}
        </Button>
        <Button kind="ghost" title={tr("tip_clear")} onClick={removeChosen} disabled={!files.length}>
          {tr("files_remove")}
        </Button>
      </div>
      <div className="file-list" role="listbox" aria-multiselectable="true" tabIndex={0}>
        {files.map((f, i) => {
          const status = tr(`status_${f.status}`);
          return (
            <div
              key={f.id}
              role="option"
              aria-selected={chosen.includes(f.id)}
              className={`file-row ${chosen.includes(f.id) ? "selected" : ""}`}
              title={f.path}
              onClick={(e) => chooseFile(f.id, e.shiftKey ? "range" : e.ctrlKey ? "toggle" : "only")}
            >
              <span className="file-no">{i + 1}</span>
              <span className="file-name literal">{f.name}</span>
              {status ? (
                <span className="file-status" style={{ color: STATUS_VAR[f.status] ?? "var(--dust)" }}>
                  ● {status}
                </span>
              ) : null}
            </div>
          );
        })}
      </div>
      <div className="caption files-hint" role="button" tabIndex={-1} onClick={() => void openMedia()}>
        {tr("files_hint")}
      </div>
    </aside>
  );
}
