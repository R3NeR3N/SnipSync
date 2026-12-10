// 再生の欄（Python 版 work_panel.py の _update_transport・_update_clock）: 前のカット・再生・次のカット・時計・速さ。
import type { ChunkRow } from "../../backend/review";
import { useT } from "../../i18n/useT";
import { HANDLERS } from "../../shortcuts/dispatch";
import { currentDoc, useApp } from "../../state/app";
import { playback, playSource, RATES, usePlayback } from "../../state/playback";
import { fmtTime } from "../../waveform/fmt";
import { Button } from "../controls";
import { useTx } from "./useTx";

/** 区間から、編集後の長さ（秒）。カット（速度 99999）は数えない。 */
function editedLength(chunks: readonly ChunkRow[], tb: number): number {
  return chunks.reduce((sum, [a, b, speed]) => (speed >= 99999 ? sum : sum + (b - a) / speed), 0) / tb;
}

export function Transport() {
  const tr = useT();
  const tx = useTx();
  const src = playSource(useApp(currentDoc));
  const pb = usePlayback((s) => s);
  const ready = src !== null && pb.available !== false && !pb.loading;
  const total = pb.loaded ? pb.duration : src ? editedLength(src.chunks, src.tb) : 0;
  let clock = "";
  if (src && (ready || pb.loaded)) {
    clock = `${fmtTime(pb.position)} / ${fmtTime(total)}`;
    if (pb.loaded) clock += `   ${tr("tr_source_time", fmtTime(pb.sourcePosition))}`;
  }
  return (
    <div className="row gap8">
      <Button title={tr("tip_prev")} disabled={!ready} onClick={HANDLERS.prevCut}>
        {tr("tr_prev")}
      </Button>
      <Button title={tr("tip_play")} disabled={!ready} onClick={HANDLERS.playToggle} className="btn-play">
        {pb.loading ? tr("tr_busy") : tr(pb.playing ? "tr_pause" : "tr_play")}
      </Button>
      <Button title={tr("tip_next")} disabled={!ready} onClick={HANDLERS.nextCut}>
        {tr("tr_next")}
      </Button>
      <span className="gap8" />
      <span className="mono clock" title={tr("tip_play_time")}>
        {clock}
      </span>
      {pb.available === false ? <span className="warn">{tr("tr_unavailable")}</span> : null}
      {pb.error ? (
        <span className="warn nowrap" title={pb.error}>
          {tx("x_play_failed", pb.error)}
        </span>
      ) : null}
      <span className="stretch" />
      <span className="dust">{tr("tr_speed")}</span>
      <select
        className="rate"
        title={tr("tip_speed")}
        disabled={!ready}
        value={String(pb.rate)}
        onChange={(e) => void playback.setRate(Number(e.currentTarget.value))}
      >
        {RATES.map((r) => (
          <option key={r} value={String(r)}>
            {r}×
          </option>
        ))}
      </select>
    </div>
  );
}
