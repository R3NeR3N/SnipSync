// 中央上の作業の欄（Python 版 gui/work_panel.py の WorkPanel）:
//   見出し（ファイル名・短縮の結果・凡例・切れる場所を確認）/ 波形 / 拡大の欄 / 再生の欄 / 手動区間の欄
import { useRef } from "react";
import { useT } from "../i18n/useT";
import { currentDoc, useApp } from "../state/app";
import { usePreview, runPreview } from "../state/preview";
import { fmtTime, fmtTimeStep } from "../waveform/fmt";
import { GAINS, MIN_VIEW } from "../waveform/model";
import { useWaveView, wave } from "../waveform/shared";
import { Button } from "./controls";
import { ManualBar } from "./review/ManualBar";
import { Transport } from "./review/Transport";
import { Waveform } from "./Waveform";

/** 拡大したときの、表示範囲のスクロールバー（Qt の QScrollBar。値は全体を 0〜1 にしたもの）。 */
function ViewScroll(props: { first: number; last: number; enabled: boolean; onChange: (first: number) => void }) {
  const trackRef = useRef<HTMLDivElement>(null);
  const drag = useRef<{ x: number; first: number } | null>(null);
  const width = Math.max(0, props.last - props.first);
  return (
    <div className={`vscroll ${props.enabled ? "" : "disabled"}`} ref={trackRef}>
      {props.enabled ? (
        <div
          className="vscroll-thumb"
          style={{ left: `${props.first * 100}%`, width: `${width * 100}%` }}
          onPointerDown={(e) => {
            e.currentTarget.setPointerCapture(e.pointerId);
            drag.current = { x: e.clientX, first: props.first };
          }}
          onPointerMove={(e) => {
            const d = drag.current;
            const w = trackRef.current?.clientWidth ?? 0;
            if (d && w > 0) props.onChange(Math.min(1 - width, Math.max(0, d.first + (e.clientX - d.x) / w)));
          }}
          onPointerUp={() => {
            drag.current = null;
          }}
        />
      ) : null}
    </div>
  );
}

function Legend() {
  const tr = useT();
  return (
    <span className="legend">
      <span className="dust">
        <span style={{ color: "var(--keep)" }}>■</span> {tr("legend_keep")}
      </span>
      <span className="dust">
        <span style={{ color: "var(--cut)" }}>■</span> {tr("legend_cut")}
      </span>
      <span className="dust">
        <span style={{ color: "var(--speed)" }}>■</span> {tr("legend_speed")}
      </span>
    </span>
  );
}

export function WorkPanel() {
  const tr = useT();
  const doc = useApp(currentDoc);
  useWaveView();
  const hasData = doc?.wave.kind === "ready";
  const previewBusy = usePreview((p) => p.busy);
  const busy = doc?.wave.kind === "busy" || previewBusy;
  // Python 版は、確認が終わるまで波形を出さない。こちらは波形を先に出すので、凡例・数字・ボタンの文言は「確認の結果があるか」で決める
  const hasPreview = hasData && !!doc.preview;
  const stats = hasPreview ? doc.preview?.stats : undefined;
  const [first, last] = wave.viewFraction();
  const [a, b] = wave.view();
  const zoomInfo = [
    wave.zoomed ? `${fmtTimeStep(a, 0.1)}–${fmtTimeStep(b, 0.1)}` : "",
    wave.gain !== 1 ? tr("zoom_gain", String(wave.gain)) : "",
  ]
    .filter(Boolean)
    .join("  ");
  return (
    <section className="well work-panel">
      <div className="row gap12">
        <span className="title doc-name" title={doc?.name} style={doc ? undefined : { color: "var(--dust)" }}>
          {doc ? doc.name : tr("file_none")}
        </span>
        {stats ? (
          <>
            <span className="title mono">{`${fmtTime(stats.original)} → ${fmtTime(stats.result)}`}</span>
            <span className="caption stats-text">{tr("stats_line", stats.savedPct, stats.cuts)}</span>
          </>
        ) : null}
        <span className="stretch" />
        <span className="warn">{busy ? tr("busy_preview") : ""}</span>
        {hasPreview ? <Legend /> : null}
        <Button title={tr("tip_preview")} disabled={!doc || previewBusy} onClick={runPreview}>
          {tr(hasPreview ? "btn_preview_again" : "btn_preview")}
        </Button>
      </div>
      <Waveform />
      <div className="row gap4">
        <span className="dust">{tr("zoom_time")}</span>
        <Button kind="ghost" narrow title={tr("tip_zoom_out")} disabled={!wave.zoomed} onClick={() => wave.zoomTime(1.5)}>
          −
        </Button>
        <Button
          kind="ghost"
          narrow
          title={tr("tip_zoom_in")}
          disabled={!hasData || b - a <= MIN_VIEW * 1.01}
          onClick={() => wave.zoomTime(1 / 1.5)}
        >
          +
        </Button>
        <Button kind="ghost" title={tr("tip_zoom_all")} disabled={!wave.zoomed} onClick={() => wave.zoomAll()}>
          {tr("zoom_all")}
        </Button>
        <span className="gap12" />
        <span className="dust">{tr("zoom_amp")}</span>
        <Button kind="ghost" narrow title={tr("tip_amp_down")} disabled={!hasData || wave.gain <= GAINS[0]} onClick={() => wave.zoomGain(-1)}>
          −
        </Button>
        <Button
          kind="ghost"
          narrow
          title={tr("tip_amp_up")}
          disabled={!hasData || wave.gain >= GAINS[GAINS.length - 1]!}
          onClick={() => wave.zoomGain(1)}
        >
          +
        </Button>
        <Button kind="ghost" title={tr("tip_amp_reset")} disabled={wave.gain === 1} onClick={() => wave.resetGain()}>
          {tr("zoom_amp_reset")}
        </Button>
        <ViewScroll first={first} last={last} enabled={wave.zoomed} onChange={(f) => wave.setViewFraction(f)} />
        <span className="caption nowrap">{zoomInfo}</span>
      </div>
      <Transport />
      <ManualBar />
    </section>
  );
}
