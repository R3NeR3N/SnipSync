// 下のログ（Python 版 gui/side_panels.py の LogPanel）。種類で色を変える。最後の行を見ているときだけ、新しい行へ送る。
// 行は state/log.ts で 5,000 行まで（古い行から捨てる）。
import { useLayoutEffect, useRef } from "react";
import { useT } from "../i18n/useT";
import { clearLogLines } from "../state/actions";
import { useApp } from "../state/app";
import { Button } from "./controls";

export function LogPanel(props: { height: number }) {
  const tr = useT();
  const lines = useApp((s) => s.log.lines);
  const boxRef = useRef<HTMLDivElement>(null);
  const atEnd = useRef(true);
  useLayoutEffect(() => {
    const box = boxRef.current;
    if (box && atEnd.current) box.scrollTop = box.scrollHeight;
  }, [lines, props.height]);
  return (
    <section className="log-panel" style={{ height: props.height, display: props.height > 0 ? undefined : "none" }}>
      <div className="row">
        <span className="dust stretch">{tr("log_header")}</span>
        <Button kind="ghost" onClick={() => console.info("[SnipSync] ログの保存は、まだ中身がありません")}>
          {tr("btn_log_save")}
        </Button>
        <Button kind="ghost" title={tr("tip_log_clear")} onClick={clearLogLines}>
          {tr("btn_log_clear")}
        </Button>
      </div>
      <div
        className="log"
        ref={boxRef}
        tabIndex={0}
        onScroll={(e) => {
          const b = e.currentTarget;
          atEnd.current = b.scrollTop >= b.scrollHeight - b.clientHeight - 4;
        }}
      >
        {lines.map((l) => (
          <div key={l.id} className={`log-line ${l.tag ? `log-${l.tag}` : ""}`}>
            {l.text}
          </div>
        ))}
      </div>
    </section>
  );
}
