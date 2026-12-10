// 字幕の欄の「話者」タブ（Python 版 review_panel.py の _fill_speakers・_spk_*）。
// 話者ごとの発話時間の表（複数選択）・サンプルを聞く・名前・まとめる・寄せる（確認つき）・番号の振り直し。
import { useEffect, useMemo, useState } from "react";
import type { ReviewView } from "../../backend/review";
import { useT } from "../../i18n/useT";
import { speakerListen, speakerMerge, speakerPlan, speakerRename, speakerRenumber } from "../../state/review";
import { toFixedHalfEven } from "../../util/py";
import { hms } from "../../waveform/fmt";
import { Button } from "../controls";

/** 「まとめる」先の候補は、よく話した順の上位だけ（Python 版 SPEAKER_TARGETS）。 */
const SPEAKER_TARGETS = 30;
const SMALL_SPEAKER_SECONDS = 30;
const SANDWICHED_CHARS = 10;

/** 欄の数（読めない・負なら既定。Python 版 _number）。 */
function number(text: string, fallback: number, int = false): number {
  const s = text.trim();
  const v = int ? (/^[+-]?\d+$/.test(s) ? Number(s) : NaN) : s === "" ? NaN : Number(s);
  return Number.isFinite(v) && v >= 0 ? v : fallback;
}

export function SpeakersPage(props: { view: ReviewView }) {
  const tr = useT();
  const { view } = props;
  const names = useMemo(() => new Map(view.names), [view.names]);
  const nameOf = (sp: number) => names.get(sp) || tr("ed_speaker_n", sp + 1);
  const total = view.stats.reduce((a, s) => a + s.seconds, 0) || 1;
  const [picked, setPicked] = useState<number[]>([]);
  const [name, setName] = useState("");
  const [small, setSmall] = useState(String(SMALL_SPEAKER_SECONDS));
  const [sand, setSand] = useState(String(SANDWICHED_CHARS));
  // 話者が消えたら、選びから外す
  useEffect(() => {
    setPicked((p) => p.filter((sp) => view.speakers.includes(sp)));
  }, [view.speakers]);
  useEffect(() => {
    setName(picked.length === 1 ? (names.get(picked[0] as number) ?? "") : "");
  }, [picked, names]);
  // まとめる先（同じ名前が並ぶときは番号を添える）
  const top = view.stats.slice(0, SPEAKER_TARGETS);
  const labels = top.map((s) => nameOf(s.speaker));
  const targets = top.map((s, k) => ({
    speaker: s.speaker,
    label: labels.filter((l) => l === labels[k]).length === 1 ? labels[k] : `${labels[k]} (${s.speaker + 1})`,
  }));
  const [target, setTarget] = useState<number | null>(null);
  const targetValue = targets.some((x) => x.speaker === target) ? target : (targets[0]?.speaker ?? null);

  const click = (sp: number, e: React.MouseEvent) => {
    if (e.ctrlKey || e.metaKey) setPicked((p) => (p.includes(sp) ? p.filter((x) => x !== sp) : [...p, sp]));
    else if (e.shiftKey && picked.length) {
      const order = view.stats.map((s) => s.speaker);
      const [a, b] = [order.indexOf(picked[0] as number), order.indexOf(sp)].sort((x, y) => x - y) as [number, number];
      setPicked(order.slice(a, b + 1));
    } else setPicked([sp]);
  };
  const one = picked.length === 1;
  const row = (children: React.ReactNode) => <div className="row gap6">{children}</div>;
  return (
    <div className="page">
      <div className="caption">{tr(view.stats.length ? "ed_spk_note" : "ed_spk_empty")}</div>
      <div className="spk-table" role="grid" data-arrow-owner tabIndex={0} aria-multiselectable>
        <div className="spk-head" role="row">
          <span role="columnheader">{tr("ed_col_speaker")}</span>
          <span role="columnheader">{tr("ed_spk_col_time")}</span>
          <span role="columnheader">{tr("ed_spk_col_cues")}</span>
          <span role="columnheader">{tr("ed_spk_col_share")}</span>
        </div>
        {view.stats.length ? (
          view.stats.map((s) => (
            <div
              key={s.speaker}
              role="row"
              aria-selected={picked.includes(s.speaker)}
              className={`spk-row ${picked.includes(s.speaker) ? "selected" : ""}`}
              onClick={(e) => click(s.speaker, e)}
            >
              <span style={{ color: `var(--speaker-${(s.speaker % 4) + 1})` }}>{nameOf(s.speaker)}</span>
              <span className="mono">{hms(s.seconds)}</span>
              <span className="mono">{s.cues}</span>
              <span className="mono">{toFixedHalfEven((s.seconds / total) * 100, 1)}%</span>
            </div>
          ))
        ) : (
          <div className="dust table-empty">{tr("ed_spk_empty")}</div>
        )}
      </div>
      <div className="well spk-tools">
        {row(
          <>
            <Button title={tr("tip_ed_spk_listen")} disabled={!picked.length} onClick={() => speakerListen(picked)}>
              {tr("ed_spk_listen")}
            </Button>
            <span className="dust">{tr("ed_name")}</span>
            <input
              className="name-entry"
              title={tr("tip_ed_name")}
              disabled={!one}
              placeholder={one ? nameOf(picked[0] as number) : tr("ed_name_placeholder")}
              value={name}
              onChange={(e) => setName(e.currentTarget.value)}
              onKeyDown={(e) => e.key === "Enter" && one && void speakerRename(picked[0] as number, name)}
            />
            <Button disabled={!one} onClick={() => one && void speakerRename(picked[0] as number, name)}>
              {tr("ed_spk_rename")}
            </Button>
          </>,
        )}
        {row(
          <>
            <span className="dust">{tr("ed_spk_merge_a")}</span>
            <select
              value={targetValue ?? ""}
              disabled={!targets.length}
              onChange={(e) => setTarget(Number(e.currentTarget.value))}
            >
              {targets.map((x) => (
                <option key={x.speaker} value={x.speaker}>
                  {x.label}
                </option>
              ))}
            </select>
            <Button
              kind="primary"
              title={tr("tip_ed_spk_merge")}
              disabled={!picked.length}
              onClick={() => void speakerMerge(picked, targetValue)}
            >
              {tr("ed_spk_merge")}
            </Button>
          </>,
        )}
        {row(
          <>
            <span className="dust">{tr("ed_spk_small_a")}</span>
            <input className="small-entry" value={small} onChange={(e) => setSmall(e.currentTarget.value)} />
            <span className="dust">{tr("ed_spk_small_b")}</span>
            <Button
              title={tr("tip_ed_spk_small")}
              disabled={!view.stats.length}
              onClick={() => void speakerPlan("small", number(small, SMALL_SPEAKER_SECONDS))}
            >
              {tr("ed_spk_apply")}
            </Button>
          </>,
        )}
        {row(
          <>
            <span className="dust">{tr("ed_spk_sand_a")}</span>
            <input className="small-entry" value={sand} onChange={(e) => setSand(e.currentTarget.value)} />
            <span className="dust">{tr("ed_spk_sand_b")}</span>
            <Button
              title={tr("tip_ed_spk_sand")}
              disabled={!view.stats.length}
              onClick={() => void speakerPlan("sandwiched", number(sand, SANDWICHED_CHARS, true))}
            >
              {tr("ed_spk_apply")}
            </Button>
          </>,
        )}
        {row(
          <Button title={tr("tip_ed_spk_renumber")} disabled={!view.stats.length} onClick={() => void speakerRenumber()}>
            {tr("ed_spk_renumber")}
          </Button>,
        )}
      </div>
    </div>
  );
}
