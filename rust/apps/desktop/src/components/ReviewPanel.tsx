// 中央下の字幕の欄（Python 版 gui/review_panel.py の ReviewPanel）。
//   見出し: 字幕 / 話者 / テキスト のタブ・件数・未保存・状態・キー操作・整える
//   本文: 字幕が無ければ案内、あれば選んだタブのページ
//   下: 時刻・話者名・読みやすく のスイッチ … その他・保存
// data-scope="review" の中にフォーカスがあるときだけ、字幕の欄のショートカット（Ctrl+J など）が効く。
import { useEffect, useState } from "react";
import type { TextKey } from "../i18n";
import { useT } from "../i18n/useT";
import { HANDLERS } from "../shortcuts/dispatch";
import { selectCue, setReviewTab, setTextFormat, setView } from "../state/actions";
import { currentDoc, useApp, type Cue, type ReviewTab } from "../state/app";
import { hms } from "../waveform/fmt";
import { Button, MenuButton, Segmented, Switch } from "./controls";

const stub = (what: string) => () => console.info("[SnipSync] まだ中身がありません:", what);
const SPEAKER_COLORS = 4;

function speakerColor(speaker: number): string {
  return `var(--speaker-${(speaker % SPEAKER_COLORS) + 1})`;
}

function EditPage(props: { cues: readonly Cue[] }) {
  const tr = useT();
  const selected = useApp((s) => s.selectedCue);
  const cue = selected !== null ? props.cues[selected] : undefined;
  const [draft, setDraft] = useState("");
  useEffect(() => setDraft(cue?.text ?? ""), [cue]);
  const [cutWithDelete, setCutWithDelete] = useState(false);
  const speakerName = (c: Cue) => (c.speaker === null ? "" : tr("ed_speaker_n", c.speaker + 1));
  return (
    <div className="page">
      <div className="cue-table" role="grid" data-arrow-owner tabIndex={0}>
        <div className="cue-head" role="row">
          <span role="columnheader">{tr("ed_col_time")}</span>
          <span role="columnheader">{tr("ed_col_speaker")}</span>
          <span role="columnheader">{tr("ed_col_text")}</span>
        </div>
        <div className="cue-body">
          {props.cues.map((c, i) => (
            <div
              key={i}
              role="row"
              aria-selected={i === selected}
              className={`cue-row ${i === selected ? "selected" : ""}`}
              style={c.speaker !== null ? { background: `var(--speaker-row-${(c.speaker % SPEAKER_COLORS) + 1})` } : undefined}
              onClick={() => selectCue(i)}
            >
              <span className="mono" title={tr("ed_time_note")}>
                {hms(c.start)}
              </span>
              <span style={c.speaker !== null ? { color: speakerColor(c.speaker) } : undefined}>{speakerName(c)}</span>
              <span className="cue-text">{c.text.replace(/\n/g, " ")}</span>
            </div>
          ))}
        </div>
      </div>
      <div className="well cue-detail">
        <div className="row gap8">
          <span className="title">{tr("ed_detail")}</span>
          <span className="mono" title={tr("tip_ed_time")}>
            {cue ? `${hms(cue.start)} – ${hms(cue.end)}` : ""}
          </span>
          <span className="stretch" />
          <span className="caption">{tr("ed_time_note")}</span>
        </div>
        <textarea
          className="cue-editor"
          title={tr("tip_ed_text")}
          value={draft}
          disabled={!cue}
          onChange={(e) => setDraft(e.currentTarget.value)}
        />
        <div className="row gap6 wrap">
          <span className="dust">{tr("ed_speaker")}</span>
          <select title={tr("tip_ed_speaker")} disabled={!cue} value={cue?.speaker ?? ""} onChange={stub("speaker")}>
            <option value="" />
            {[0, 1, 2, 3].map((n) => (
              <option key={n} value={n}>
                {tr("ed_speaker_n", n + 1)}
              </option>
            ))}
          </select>
          <span className="dust">{tr("ed_name")}</span>
          <input className="name-entry" title={tr("tip_ed_name")} disabled={!cue} />
          <Button title={tr("tip_ed_revert")} disabled={!cue} onClick={HANDLERS.revert}>
            {tr("ed_revert")}
          </Button>
          <Button title={tr("ed_split_hint")} disabled={!cue} onClick={HANDLERS.split}>
            {tr("ed_split")}
          </Button>
          <Button title={tr("tip_ed_merge")} disabled={!cue} onClick={HANDLERS.merge}>
            {tr("ed_merge")}
          </Button>
          <span className="stretch" />
          <Button kind="danger" title={tr("tip_ed_delete")} disabled={!cue} onClick={HANDLERS.delete}>
            {tr("ed_delete")}
          </Button>
        </div>
        <div className="row gap6">
          <Switch checked={cutWithDelete} onChange={setCutWithDelete} label={tr("ed_cut_with_delete")} title={tr("tip_ed_cut")} />
          <span className="dust">{tr("ed_cut_margin")}</span>
          <input className="margin-entry" defaultValue="0.1" />
          <span className="dust">{tr("ed_cut_margin_unit")}</span>
        </div>
      </div>
    </div>
  );
}

function SpeakersPage(props: { cues: readonly Cue[] }) {
  const tr = useT();
  const hasSpeakers = props.cues.some((c) => c.speaker !== null);
  const row = (children: React.ReactNode) => <div className="row gap6">{children}</div>;
  return (
    <div className="page">
      <div className="caption">{tr("ed_spk_note")}</div>
      <div className="spk-table" role="grid" data-arrow-owner tabIndex={0}>
        <div className="spk-head" role="row">
          <span role="columnheader">{tr("ed_col_speaker")}</span>
          <span role="columnheader">{tr("ed_spk_col_time")}</span>
          <span role="columnheader">{tr("ed_spk_col_cues")}</span>
          <span role="columnheader">{tr("ed_spk_col_share")}</span>
        </div>
        {/* 話者ごとの集計（Python 版 _refresh_speakers）は、字幕の編集をつなぐ担当が入れる */}
        {hasSpeakers ? null : <div className="dust table-empty">{tr("ed_spk_empty")}</div>}
      </div>
      <div className="well spk-tools">
        {row(
          <>
            <Button title={tr("tip_ed_spk_listen")} disabled>
              {tr("ed_spk_listen")}
            </Button>
            <span className="dust">{tr("ed_name")}</span>
            <input className="name-entry" title={tr("tip_ed_name")} disabled />
            <Button disabled>{tr("ed_spk_rename")}</Button>
          </>,
        )}
        {row(
          <>
            <span className="dust">{tr("ed_spk_merge_a")}</span>
            <select disabled />
            <Button kind="primary" title={tr("tip_ed_spk_merge")} disabled>
              {tr("ed_spk_merge")}
            </Button>
          </>,
        )}
        {row(
          <>
            <span className="dust">{tr("ed_spk_small_a")}</span>
            <input className="small-entry" defaultValue="30" disabled />
            <span className="dust">{tr("ed_spk_small_b")}</span>
            <Button title={tr("tip_ed_spk_small")} disabled>
              {tr("ed_spk_apply")}
            </Button>
          </>,
        )}
        {row(
          <>
            <span className="dust">{tr("ed_spk_sand_a")}</span>
            <input className="small-entry" defaultValue="10" disabled />
            <span className="dust">{tr("ed_spk_sand_b")}</span>
            <Button title={tr("tip_ed_spk_sand")} disabled>
              {tr("ed_spk_apply")}
            </Button>
          </>,
        )}
        {row(
          <Button title={tr("tip_ed_spk_renumber")} disabled>
            {tr("ed_spk_renumber")}
          </Button>,
        )}
      </div>
    </div>
  );
}

function TextPage() {
  const tr = useT();
  const fmt = useApp((s) => s.textFormat);
  return (
    <div className="page">
      <div className="row gap8">
        <Segmented options={{ srt: ".srt", txt: ".txt", md: ".md" }} value={fmt} onChange={setTextFormat} />
        <span className="caption stretch">{tr("ed_preview_note")}</span>
      </div>
      {/* 書き出す字幕の本文（Python 版 SubtitleDoc.render）は、字幕の書き出しをつなぐ担当が入れる */}
      <textarea className="text-preview literal" readOnly value="" />
    </div>
  );
}

export function ReviewPanel() {
  const tr = useT();
  const doc = useApp(currentDoc);
  const tab = useApp((s) => s.reviewTab);
  const view = useApp((s) => s.view);
  const cues = doc?.cues ?? [];
  const has = cues.length > 0;
  // 字幕が無いときの案内（Python 版 _update_empty）
  let emptyKey: TextKey = "ed_empty";
  if (doc && !has && doc.status === "idle") emptyKey = "rv_empty_file";
  else if (!doc || (["idle", "queued", "processing"].includes(doc.status) && !has)) emptyKey = "rv_empty";
  const tabs: Record<ReviewTab, string> = {
    edit: tr("rv_tab_subs"),
    speakers: tr("rv_tab_speakers"),
    text: tr("rv_tab_text"),
  };
  return (
    <section className="panel review-panel" data-scope="review" tabIndex={-1}>
      <div className="row gap6">
        <Segmented options={tabs} value={tab} onChange={setReviewTab} title={tr("tip_ed_view")} />
        <span className="caption nowrap">{has ? tr("ed_count", cues.length) : ""}</span>
        <span className="warn" />
        <span className="caption stretch nowrap" />
        <Button kind="ghost" title={tr("tip_ed_keys")} onClick={HANDLERS.showKeys}>
          {tr("ed_keys")}
        </Button>
        <Button kind="ghost" title={tr("tip_ed_polish")} onClick={stub("polish")}>
          {tr("ed_polish")}
        </Button>
      </div>
      <div className="review-body">
        {!has ? (
          <div className="dust empty-label">{tr(emptyKey)}</div>
        ) : tab === "edit" ? (
          <EditPage cues={cues} />
        ) : tab === "speakers" ? (
          <SpeakersPage cues={cues} />
        ) : (
          <TextPage />
        )}
      </div>
      <div className="row gap10">
        <Switch
          checked={view.timestamps}
          onChange={(v) => setView({ timestamps: v })}
          label={tr("ed_timestamps")}
          title={tr("tip_ed_timestamps")}
        />
        <Switch
          checked={view.speakerNames}
          onChange={(v) => setView({ speakerNames: v })}
          label={tr("ed_speaker_names")}
          title={tr("tip_ed_speaker_names")}
        />
        <Switch
          checked={view.reading}
          onChange={(v) => setView({ reading: v })}
          label={tr("ed_reading")}
          title={tr("tip_ed_reading")}
        />
        <span className="stretch" />
        <MenuButton
          label={tr("rv_more")}
          items={[
            { label: tr("rv_copy"), title: tr("tip_ed_copy"), onSelect: stub("copy"), disabled: !has },
            { label: tr("rv_save_as"), title: tr("tip_ed_save_as"), onSelect: HANDLERS.saveAs, disabled: !has },
            { label: tr("rv_save_all"), onSelect: stub("save_all"), disabled: !has },
          ]}
        />
        <Button kind="primary" title={tr("tip_ed_save")} disabled={!has} onClick={HANDLERS.save}>
          {tr("rv_save")}
        </Button>
      </div>
    </section>
  );
}
