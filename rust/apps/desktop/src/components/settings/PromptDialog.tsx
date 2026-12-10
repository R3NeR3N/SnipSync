// 1 行の文字を聞く窓（Python 版の QInputDialog.getText）。窓の中に重ねて出す（OS の窓は、文字の入力を持たないため）。
import { useEffect, useRef } from "react";
import { Button } from "../controls";
import "./dialog.css";

export function PromptDialog(props: {
  title: string;
  label: string;
  ok: string;
  cancel: string;
  onDone: (value: string | null) => void;
}) {
  const input = useRef<HTMLInputElement>(null);
  useEffect(() => input.current?.focus(), []);
  const ok = () => props.onDone(input.current?.value ?? "");
  const cancel = () => props.onDone(null);
  return (
    <div className="dialog-backdrop" onPointerDown={(e) => e.target === e.currentTarget && cancel()}>
      <div className="dialog" role="dialog" aria-modal="true" aria-label={props.title}>
        <div className="title">{props.title}</div>
        <label className="col gap6">
          <span>{props.label}</span>
          <input
            ref={input}
            className="wide-entry"
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return; // 日本語入力の変換中の Enter は、確定に使う
              if (e.key === "Enter") ok();
              else if (e.key === "Escape") cancel();
            }}
          />
        </label>
        <div className="row gap6 dialog-buttons">
          <span className="stretch" />
          <Button kind="primary" onClick={ok}>
            {props.ok}
          </Button>
          <Button onClick={cancel}>{props.cancel}</Button>
        </div>
      </div>
    </div>
  );
}
