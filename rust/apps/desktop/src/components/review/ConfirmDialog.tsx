// 確かめる窓（Python 版の QMessageBox）。state/review.ts の ask()（「いいえ」「はい」）と choose()（ボタンを並べる。
// 未保存の字幕の「保存する」「保存しない」「キャンセル」）が開く。Escape は、閉じたのと同じ答え。
import { useEffect, useRef } from "react";
import { answerChoice, answerConfirm, useReviewUi, type Choice } from "../../state/review";
import { Button } from "../controls";
import { useTx } from "./useTx";

export function ConfirmDialog() {
  const tx = useTx();
  const c = useReviewUi((s) => s.confirm);
  const primary = useRef<HTMLSpanElement>(null);
  useEffect(() => {
    if (c) primary.current?.querySelector("button")?.focus();
  }, [c]);
  if (!c) return null;
  const buttons: Choice[] = c.choices ?? [
    { value: "no", label: tx("x_no") },
    { value: "yes", label: tx("x_yes"), kind: "primary" },
  ];
  return (
    <div
      className="modal-backdrop"
      role="presentation"
      onKeyDown={(e) => {
        if (e.key === "Escape") {
          e.stopPropagation();
          answerConfirm(false);
        }
      }}
    >
      <div className="modal well" role="alertdialog" aria-modal="true" aria-labelledby="confirm-title">
        <div className="title" id="confirm-title">
          {c.title}
        </div>
        <div className="modal-text">{c.text}</div>
        <div className="row gap6">
          <span className="stretch" />
          {buttons.map((b) => (
            <span key={b.value} ref={b.kind === "primary" ? primary : undefined}>
              <Button kind={b.kind ?? ""} onClick={() => answerChoice(b.value)}>
                {b.label}
              </Button>
            </span>
          ))}
        </div>
      </div>
    </div>
  );
}
