// 確かめる窓（Python 版の QMessageBox.question。「はい」「いいえ」）。state/review.ts の ask() が開く。
import { useEffect, useRef } from "react";
import { answerConfirm, useReviewUi } from "../../state/review";
import { Button } from "../controls";
import { useTx } from "./useTx";

export function ConfirmDialog() {
  const tx = useTx();
  const c = useReviewUi((s) => s.confirm);
  const yes = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    if (c) yes.current?.querySelector("button")?.focus();
  }, [c]);
  if (!c) return null;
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
          <Button onClick={() => answerConfirm(false)}>{tx("x_no")}</Button>
          <span ref={yes}>
            <Button kind="primary" onClick={() => answerConfirm(true)}>
              {tx("x_yes")}
            </Button>
          </span>
        </div>
      </div>
    </div>
  );
}
