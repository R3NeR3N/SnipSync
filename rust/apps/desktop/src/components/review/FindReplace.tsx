// 字幕の検索・置換の帯（Python 版に無い機能）。当たった件数を出し、「次へ」で選び、「すべて置換」は元に戻す 1 回分。
import { useEffect, useRef } from "react";
import { useApp } from "../../state/app";
import { findHits, findNext, replaceAll, setFind, useReviewUi } from "../../state/review";
import { Button, Switch } from "../controls";
import { useTx } from "./useTx";

export function FindReplace() {
  const tx = useTx();
  const f = useReviewUi((s) => s.find);
  // 字幕・選びが変わると件数も変わる
  const hits = useApp((s) => findHits(s, f).length);
  const ref = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (f.open) ref.current?.focus();
  }, [f.open]);
  if (!f.open) return null;
  return (
    <div
      className="row gap6 wrap find-bar"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          setFind({ open: false });
        }
      }}
    >
      <input
        ref={ref}
        className="find-entry"
        placeholder={tx("x_find_placeholder")}
        value={f.find}
        onChange={(e) => setFind({ find: e.currentTarget.value })}
        onKeyDown={(e) => e.key === "Enter" && findNext()}
      />
      <input
        className="find-entry"
        placeholder={tx("x_replace_placeholder")}
        value={f.replace}
        onChange={(e) => setFind({ replace: e.currentTarget.value })}
      />
      <Switch checked={f.matchCase} onChange={(v) => setFind({ matchCase: v })} label={tx("x_match_case")} />
      <Switch checked={f.inSelection} onChange={(v) => setFind({ inSelection: v })} label={tx("x_in_selection")} />
      <span className="caption nowrap">{f.find ? (hits ? tx("x_hits", hits) : tx("x_no_hits")) : ""}</span>
      <span className="stretch" />
      <Button disabled={!hits} onClick={findNext}>
        {tx("x_find_next")}
      </Button>
      <Button kind="primary" disabled={!hits} onClick={() => void replaceAll()}>
        {tx("x_replace_all")}
      </Button>
      <Button kind="ghost" onClick={() => setFind({ open: false })}>
        {tx("x_find_close")}
      </Button>
    </div>
  );
}
