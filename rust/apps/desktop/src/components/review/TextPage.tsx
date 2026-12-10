// 字幕の欄の「書き出しの確認」タブ（Python 版 review_panel.py の _show_view）。保存される内容を、そのまま見せる。
import { useEffect } from "react";
import { useT } from "../../i18n/useT";
import { setTextFormat } from "../../state/actions";
import { currentDoc, useApp } from "../../state/app";
import { refreshPreview, useReviewUi } from "../../state/review";
import { Segmented } from "../controls";

export function TextPage() {
  const tr = useT();
  const fmt = useApp((s) => s.textFormat);
  const view = useApp((s) => s.view);
  const lineChars = useApp((s) => s.settings.line_chars);
  const lang = useApp((s) => s.lang);
  const review = useApp((s) => currentDoc(s)?.review);
  const body = useReviewUi((s) => s.preview);
  // 字幕・形式・表示の切り替えが続いたら、最後の 1 回だけ作り直す
  useEffect(() => {
    const timer = setTimeout(() => void refreshPreview(), 80);
    return () => clearTimeout(timer);
  }, [fmt, view, lineChars, lang, review]);
  return (
    <div className="page">
      <div className="row gap8">
        <Segmented options={{ srt: ".srt", txt: ".txt", md: ".md" }} value={fmt} onChange={setTextFormat} />
        <span className="caption stretch">{tr("ed_preview_note")}</span>
      </div>
      <textarea className="text-preview literal" readOnly value={body} />
    </div>
  );
}
