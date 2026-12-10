// 字幕の欄の「字幕」タブ（Python 版 review_panel.py の _build_edit_page・CueModel・CueDelegate・_load_detail）。
// 表（Shift・Ctrl で複数選択）・選んだ字幕の本文・話者・話者名・元に戻す/分ける/結合/削除・消すと同時にカット。
import { useEffect, useMemo, useRef, useState } from "react";
import type { ReviewView } from "../../backend/review";
import { useT } from "../../i18n/useT";
import { useApp } from "../../state/app";
import { usePlayback } from "../../state/playback";
import {
  clickRow,
  cutMargin,
  deleteSelected,
  editorHooks,
  merge,
  renameSharedSpeaker,
  revert,
  setCutMargin,
  setCutWithDelete,
  setSpeakerOfSelection,
  sharedSpeaker,
  split,
  typeText,
  useReviewUi,
} from "../../state/review";
import { toFixedHalfEven } from "../../util/py";
import { hms } from "../../waveform/fmt";
import { Button, Switch } from "../controls";

const SPEAKER_COLORS = 4;
/** 話者の選択欄に、少なくとも出す数（Python 版 MAX_SPEAKERS）。 */
const MAX_SPEAKERS = 4;

function speakerColor(speaker: number): string {
  return `var(--speaker-${(speaker % SPEAKER_COLORS) + 1})`;
}

/** 文字の欄の、UTF-16 の位置を、文字数（Python の str の位置）にする。 */
function codePoints(text: string, utf16: number): number {
  return [...text.slice(0, utf16)].length;
}

function utf16At(text: string, points: number): number {
  return [...text].slice(0, points).join("").length;
}

/** 元の動画の時刻 t に、声が出ている字幕の行（無ければ -1。Python 版 row_at_source）。 */
function rowAtSource(view: ReviewView, t: number): number {
  let lo = 0;
  let hi = view.cues.length - 1;
  let found = -1;
  while (lo <= hi) {
    const mid = (lo + hi) >> 1;
    if ((view.cues[mid]?.sourceStart ?? 0) <= t) {
      found = mid;
      lo = mid + 1;
    } else hi = mid - 1;
  }
  return found >= 0 && t < (view.cues[found]?.sourceEnd ?? 0) ? found : -1;
}

export function EditPage(props: { view: ReviewView }) {
  const tr = useT();
  const { view } = props;
  const sels = useApp((s) => s.selectedCues);
  const sel = useApp((s) => s.selectedCue);
  const shared = useApp(sharedSpeaker);
  const cutWithDelete = useReviewUi((s) => s.cutWithDelete);
  const margin = useReviewUi((s) => s.cutMargin);
  const focusReq = useReviewUi((s) => s.focusText);
  const playingSource = usePlayback((s) => (s.loaded ? s.sourcePosition : null));
  const playingRow = playingSource === null ? -1 : rowAtSource(view, playingSource);
  const isPlaying = usePlayback((s) => s.playing);
  const names = useMemo(() => new Map(view.names), [view.names]);
  const speakerName = (sp: number | null) => (sp === null ? "" : (names.get(sp) ?? tr("ed_speaker_n", sp + 1)));
  const cue = sel !== null ? view.cues[sel] : undefined;

  // 本文の欄: 打った文字は、そのまま送る（日本語入力の変換中は送らず、確定したときに送る）
  const textRef = useRef<HTMLTextAreaElement>(null);
  const composing = useRef(false);
  const [draft, setDraft] = useState("");
  useEffect(() => {
    const el = textRef.current;
    if (el && document.activeElement === el && composing.current) return;
    setDraft(cue?.text ?? "");
  }, [sel, cue?.text]);
  useEffect(() => {
    editorHooks.cursor = () => {
      const el = textRef.current;
      return el ? codePoints(el.value, el.selectionStart) : null;
    };
    return () => {
      editorHooks.cursor = () => null;
    };
  }, []);
  // 分ける・結合・削除のあとで、文字の欄へフォーカスを移す
  useEffect(() => {
    const el = textRef.current;
    if (!focusReq || !el) return;
    el.focus();
    const at = focusReq.at === "start" ? 0 : focusReq.at === "end" ? el.value.length : utf16At(el.value, focusReq.at);
    el.setSelectionRange(at, at);
  }, [focusReq]);

  // 再生中は、再生している行が見えるように、表を動かす
  const bodyRef = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!isPlaying || playingRow < 0) return;
    bodyRef.current?.querySelector(`[data-row="${playingRow}"]`)?.scrollIntoView({ block: "nearest" });
  }, [playingRow, isPlaying]);
  // 選んだ行が見えるように
  useEffect(() => {
    if (sels.length) bodyRef.current?.querySelector(`[data-row="${sels[0]}"]`)?.scrollIntoView({ block: "nearest" });
  }, [sels]);

  const n = sels.length;
  const mixed = n > 1 && new Set(sels.map((i) => view.cues[i]?.speaker ?? null)).size > 1;
  const top = Math.max(MAX_SPEAKERS, ...view.speakers.map((sp) => sp + 1));
  const [nameDraft, setNameDraft] = useState("");
  useEffect(() => setNameDraft(shared !== null ? (names.get(shared) ?? "") : ""), [shared, names]);
  const cutInfo = !view.canCut
    ? tr("ed_cut_unavailable")
    : view.cuts.length
      ? tr("ed_cut_pending", view.cuts.length, toFixedHalfEven(view.cuts.reduce((a, [x, y]) => a + y - x, 0), 1))
      : "";

  return (
    <div className="page">
      <div className="cue-table" role="grid" data-arrow-owner tabIndex={0} aria-multiselectable>
        <div className="cue-head" role="row">
          <span role="columnheader">{tr("ed_col_time")}</span>
          <span role="columnheader">{tr("ed_col_speaker")}</span>
          <span role="columnheader">{tr("ed_col_text")}</span>
        </div>
        <div className="cue-body" ref={bodyRef}>
          {view.cues.map((c, i) => {
            const selected = sels.includes(i);
            return (
              <div
                key={i}
                data-row={i}
                role="row"
                aria-selected={selected}
                className={`cue-row ${selected ? "selected" : ""} ${c.changed ? "changed" : ""} ${i === playingRow ? "playing" : ""}`}
                style={
                  c.speaker !== null
                    ? {
                        background: `var(--speaker-row-${(c.speaker % SPEAKER_COLORS) + 1})`,
                        borderLeftColor: selected ? undefined : speakerColor(c.speaker),
                      }
                    : undefined
                }
                onClick={(e) => {
                  const time = (e.target as HTMLElement).closest("[data-col]")?.getAttribute("data-col") === "time";
                  clickRow(i, { shift: e.shiftKey, ctrl: e.ctrlKey || e.metaKey, time });
                }}
              >
                <span className="mono" data-col="time" title={tr("ed_time_note")}>
                  {hms(c.start)}
                  {i === playingRow ? <span className="play-mark" aria-hidden="true">▶</span> : null}
                </span>
                <span style={c.speaker !== null && !c.changed ? { color: speakerColor(c.speaker) } : undefined}>
                  {speakerName(c.speaker)}
                </span>
                <span className="cue-text">{c.text.replace(/\n/g, " ")}</span>
              </div>
            );
          })}
        </div>
      </div>
      <div className="well cue-detail">
        <div className="row gap8">
          <span className="title">{n > 1 ? tr("ed_detail_multi", n) : tr("ed_detail")}</span>
          <span className="mono" title={tr("tip_ed_time")}>
            {cue ? `${hms(cue.start)} – ${hms(cue.end)}` : n > 1 ? tr("ed_multi_note") : tr("ed_detail_none")}
          </span>
          <span className="stretch" />
          <span className="caption">{tr("ed_time_note")}</span>
        </div>
        <textarea
          ref={textRef}
          className="cue-editor"
          title={tr("tip_ed_text")}
          value={draft}
          disabled={!cue}
          onChange={(e) => {
            const v = e.currentTarget.value;
            setDraft(v);
            if (!composing.current) typeText(v);
          }}
          onCompositionStart={() => {
            composing.current = true;
          }}
          onCompositionEnd={(e) => {
            composing.current = false;
            typeText(e.currentTarget.value);
          }}
        />
        <div className="row gap6 wrap">
          <span className="dust">{tr("ed_speaker")}</span>
          <select
            title={tr("tip_ed_speaker")}
            disabled={!n}
            value={mixed ? "mixed" : shared === null ? "" : String(shared)}
            onChange={(e) => {
              const v = e.currentTarget.value;
              if (v !== "mixed") void setSpeakerOfSelection(v === "" ? null : Number(v));
            }}
          >
            {mixed ? (
              <option value="mixed" disabled>
                {tr("ed_speaker_mixed")}
              </option>
            ) : null}
            <option value="">{tr("ed_speaker_none")}</option>
            {Array.from({ length: top }, (_, k) => (
              <option key={k} value={k}>
                {names.get(k) || tr("ed_speaker_n", k + 1)}
              </option>
            ))}
          </select>
          <span className="dust">{tr("ed_name")}</span>
          <input
            className="name-entry"
            title={tr("tip_ed_name")}
            disabled={shared === null}
            placeholder={shared !== null ? speakerName(shared) : tr("ed_name_placeholder")}
            value={nameDraft}
            onChange={(e) => setNameDraft(e.currentTarget.value)}
            onBlur={() => renameSharedSpeaker(nameDraft)}
            onKeyDown={(e) => e.key === "Enter" && renameSharedSpeaker(nameDraft)}
          />
          <Button title={tr("tip_ed_revert")} disabled={!cue || !cue.changed} onClick={() => void revert()}>
            {tr("ed_revert")}
          </Button>
          <Button title={tr("ed_split_hint")} disabled={!cue} onClick={() => void split()}>
            {tr("ed_split")}
          </Button>
          <Button
            title={tr("tip_ed_merge")}
            disabled={!(n > 1 || (sel !== null && sel < view.cues.length - 1))}
            onClick={() => void merge()}
          >
            {tr("ed_merge")}
          </Button>
          <span className="stretch" />
          <Button kind="danger" title={tr("tip_ed_delete")} disabled={!n} onClick={() => void deleteSelected()}>
            {tr("ed_delete")}
          </Button>
        </div>
        <div className="row gap6">
          <Switch
            checked={cutWithDelete}
            onChange={setCutWithDelete}
            disabled={!view.canCut}
            label={tr("ed_cut_with_delete")}
            title={tr("tip_ed_cut")}
          />
          <span className="dust">{tr("ed_cut_margin")}</span>
          <input
            className="margin-entry"
            disabled={!view.canCut}
            value={margin}
            onChange={(e) => setCutMargin(e.currentTarget.value)}
            onBlur={() => setCutMargin(String(cutMargin()))}
          />
          <span className="dust">{tr("ed_cut_margin_unit")}</span>
          <span className="caption stretch cut-info" title={cutInfo}>
            {cutInfo}
          </span>
        </div>
      </div>
    </div>
  );
}
