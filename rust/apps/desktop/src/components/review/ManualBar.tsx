// 手動区間の欄（Python 版 work_panel.py の手動のカット・倍速）と、その一覧（Python 版 dialogs.py の ManualListDialog）。
// 波形をドラッグするか、数値で区間を決めて、削除・倍速にする。
import { useEffect, useRef, useState } from "react";
import type { ManualRow } from "../../backend/review";
import { useT } from "../../i18n/useT";
import { appendLog } from "../../state/log";
import { appStore, currentDoc, useApp } from "../../state/app";
import { playback } from "../../state/playback";
import { addManual, clearManual, removeManual, setManualListOpen, useReviewUi } from "../../state/review";
import { parseTime } from "../../util/parseTime";
import { toFixedHalfEven } from "../../util/py";
import { fmtTime, formatPrecise } from "../../waveform/fmt";
import { useWaveView, wave } from "../../waveform/shared";
import { Button } from "../controls";

const EMPTY: readonly ManualRow[] = [];

/** Python の f"{x:g}"（倍率の表示。6 桁まで、余分な 0 を付けない）。 */
function g(x: number): string {
  return String(Number(x.toPrecision(6)));
}

/** 一覧（wrap の外を押すか Esc で閉じる。wrap は、開くボタンも含む枠）。 */
function ManualList(props: { rows: readonly ManualRow[]; wrap: React.RefObject<HTMLDivElement | null> }) {
  const tr = useT();
  useEffect(() => {
    const close = (e: PointerEvent) => {
      if (!props.wrap.current?.contains(e.target as Node)) setManualListOpen(false);
    };
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setManualListOpen(false);
    window.addEventListener("pointerdown", close);
    window.addEventListener("keydown", esc);
    return () => {
      window.removeEventListener("pointerdown", close);
      window.removeEventListener("keydown", esc);
    };
  }, [props.wrap]);
  const describe = ([s, e, action, speed]: ManualRow) => {
    const span = `${fmtTime(s)} – ${fmtTime(e)}`;
    const len = toFixedHalfEven(e - s, 1);
    return action === "cut" ? tr("man_row_cut", span, len) : tr("man_row_speed", g(speed), span, len);
  };
  return (
    <div className="manual-list well" role="dialog" aria-label={tr("man_title")}>
      <div className="title">{tr("man_title")}</div>
      <div className="caption">{tr("man_note")}</div>
      {props.rows.length ? (
        props.rows.map((r) => (
          <div className="row gap6" key={r.join()}>
            <span className="stretch">{describe(r)}</span>
            <Button kind="ghost" onClick={() => void playback.playFromSource(r[0])}>
              {tr("man_play")}
            </Button>
            <Button onClick={() => void removeManual(r)}>{tr("man_remove")}</Button>
          </div>
        ))
      ) : (
        <div className="caption">{tr("man_none")}</div>
      )}
      <div className="row gap6">
        <Button kind="danger" disabled={!props.rows.length} onClick={() => void clearManual()}>
          {tr("man_clear_all")}
        </Button>
        <span className="stretch" />
        <Button onClick={() => setManualListOpen(false)}>{tr("upd_close")}</Button>
      </div>
    </div>
  );
}

export function ManualBar() {
  const tr = useT();
  const speed = useApp((s) => s.settings.speed);
  const doc = useApp(currentDoc);
  const hasData = doc?.wave.kind === "ready";
  const rows = doc?.review?.manual ?? doc?.manual ?? EMPTY;
  const listOpen = useReviewUi((s) => s.manualListOpen);
  useWaveView();
  const sel = wave.selection;
  const [start, setStart] = useState("");
  const [end, setEnd] = useState("");
  const startRef = useRef<HTMLInputElement>(null);
  const wrapRef = useRef<HTMLDivElement>(null);
  const fill = (s: readonly [number, number] | null) => {
    setStart(s ? formatPrecise(s[0]) : "");
    setEnd(s ? formatPrecise(s[1]) : "");
  };
  // 波形で区間が変わったら、数値の欄を書き直す
  const selKey = sel ? `${sel[0]}|${sel[1]}` : "";
  useEffect(() => fill(wave.selection), [selKey]);

  /** 数値の欄の確定（Enter か、欄を出たとき）。読めない・順序が逆なら、直前の区間に戻す（Python 版 _commit_entries）。 */
  const commit = () => {
    const cur = wave.selection;
    if (!cur) return;
    const s = parseTime(start);
    const e = parseTime(end);
    const dur = wave.duration;
    if (s === null || e === null || e - s < 0.05 || s >= dur) {
      appStore.update((st) => ({ ...st, log: appendLog(st.log, tr("manual_bad_time"), "warn") }));
      fill(cur);
      return;
    }
    const next: [number, number] = [s, Math.min(e, dur)];
    if (next[0] !== cur[0] || next[1] !== cur[1]) {
      wave.setSelection(next);
      const [a, b] = wave.view();
      if (wave.zoomed && !(a <= next[0] && next[0] <= b && a <= next[1] && next[1] <= b)) wave.centerOn((next[0] + next[1]) / 2);
    }
    fill(next);
  };
  /** 再生位置（無ければ表示の開始）から 5 秒を選ぶ（Python 版 _numeric_start）。 */
  const numericStart = () => {
    const dur = wave.duration;
    if (!wave.hasData || dur <= 0) return;
    const pos = wave.playhead ?? wave.view()[0];
    const s = Math.min(Math.max(0, pos), Math.max(0, dur - 0.5));
    wave.setSelection([s, Math.min(dur, s + 5)]);
    setTimeout(() => startRef.current?.focus(), 0);
  };
  const entry = (value: string, set: (v: string) => void, ref?: React.Ref<HTMLInputElement>) => (
    <input
      ref={ref}
      className="time-entry"
      value={value}
      onChange={(e) => set(e.currentTarget.value)}
      onBlur={commit}
      onKeyDown={(e) => e.key === "Enter" && commit()}
    />
  );
  return (
    <div className="row gap6 manual-bar">
      {sel ? (
        <>
          <span className="dust">{tr("manual_from")}</span>
          {entry(start, setStart, startRef)}
          <span className="dust">{tr("manual_to")}</span>
          {entry(end, setEnd)}
          <span className="caption nowrap">{tr("manual_sel", toFixedHalfEven(sel[1] - sel[0], 3))}</span>
          <Button onClick={() => void addManual("cut")}>{tr("manual_cut")}</Button>
          <Button onClick={() => void addManual("speed")}>{tr("manual_speed", String(speed))}</Button>
          <Button kind="ghost" onClick={() => wave.setSelection(null)}>
            {tr("manual_unselect")}
          </Button>
        </>
      ) : (
        <>
          <span className="caption" title={tr("manual_hint")}>
            {tr("manual_hint")}
          </span>
          <Button kind="ghost" disabled={!hasData} onClick={numericStart}>
            {tr("manual_numeric")}
          </Button>
        </>
      )}
      <span className="stretch" />
      {rows.length > 0 ? (
        <div className="menu-wrap" ref={wrapRef}>
          <Button kind="ghost" title={tr("tip_manual_list")} onClick={() => setManualListOpen(!listOpen)}>
            {tr("manual_list", rows.length)}
          </Button>
          {listOpen ? <ManualList rows={rows} wrap={wrapRef} /> : null}
        </div>
      ) : null}
    </div>
  );
}
