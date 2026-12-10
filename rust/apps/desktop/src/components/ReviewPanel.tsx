// 中央下の字幕の欄（Python 版 gui/review_panel.py の ReviewPanel）。
//   見出し: 字幕 / 話者 / テキスト のタブ・件数・未保存・状態・検索・キー操作・整える
//   本文: 字幕が無ければ案内、あれば選んだタブのページ（components/review/*）
//   下: 時刻・話者名・読みやすく のスイッチ … その他・保存
// data-scope="review" の中にフォーカスがあるときだけ、字幕の欄のショートカット（Ctrl+J など）が効く。
import type { TextKey } from "../i18n";
import { useT } from "../i18n/useT";
import { HANDLERS } from "../shortcuts/dispatch";
import { setReviewTab, setView } from "../state/actions";
import { currentDoc, useApp, type ReviewTab } from "../state/app";
import { copy, saveAll, setFind, useReviewUi } from "../state/review";
import { Button, MenuButton, Segmented, Switch } from "./controls";
import { ConfirmDialog } from "./review/ConfirmDialog";
import { EditPage } from "./review/EditPage";
import { FindReplace } from "./review/FindReplace";
import { SpeakersPage } from "./review/SpeakersPage";
import { TextPage } from "./review/TextPage";
import { useTx } from "./review/useTx";
import "./review/review.css";

const stub = (what: string) => () => console.info("[SnipSync] まだ中身がありません:", what);

function baseName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path;
}

export function ReviewPanel() {
  const tr = useT();
  const tx = useTx();
  const doc = useApp(currentDoc);
  const tab = useApp((s) => s.reviewTab);
  const view = useApp((s) => s.view);
  const anyUnsaved = useApp((s) => s.files.some((f) => f.review?.unsaved && f.review.dest.length > 0));
  const flashText = useReviewUi((s) => s.flash);
  const findOpen = useReviewUi((s) => s.find.open);
  const review = doc?.review ?? null;
  const n = review?.cues.length ?? 0;
  const has = n > 0;
  // 字幕が無いときの案内（Python 版 _update_empty）
  let emptyKey: TextKey = "ed_empty";
  if (doc && !has && doc.status === "idle") emptyKey = "rv_empty_file";
  else if (!doc || (["idle", "queued", "processing"].includes(doc.status) && !has)) emptyKey = "rv_empty";
  const tabs: Record<ReviewTab, string> = {
    edit: tr("rv_tab_subs"),
    speakers: tr("rv_tab_speakers"),
    text: tr("rv_tab_text"),
  };
  const dirty = has && review?.unsaved ? tr(review.pending ? "ed_pending" : "ed_dirty") : "";
  const status = flashText || (has && review?.dest.length ? tr("ed_dest", review.dest.map(baseName).join(", ")) : "");
  return (
    <section className="panel review-panel" data-scope="review" tabIndex={-1}>
      <div className="row gap6 wrap">
        <Segmented options={tabs} value={tab} onChange={setReviewTab} title={tr("tip_ed_view")} />
        <span className="caption nowrap count">{has ? tr("ed_count", n) : ""}</span>
        <span className="warn nowrap">{dirty}</span>
        <span className="caption stretch nowrap review-status" title={status}>
          {status}
        </span>
        <Button kind="ghost" disabled={!has} onClick={() => setFind({ open: !findOpen })}>
          {tx("x_find")}
        </Button>
        <Button kind="ghost" title={tr("tip_ed_keys")} onClick={HANDLERS.showKeys}>
          {tr("ed_keys")}
        </Button>
        <Button kind="ghost" title={tr("tip_ed_polish")} disabled={!has} onClick={stub("polish")}>
          {tr("ed_polish")}
        </Button>
      </div>
      {has ? <FindReplace /> : null}
      <div className="review-body">
        {!has || !review ? (
          <div className="dust empty-label">{tr(emptyKey)}</div>
        ) : tab === "edit" ? (
          <EditPage view={review} />
        ) : tab === "speakers" ? (
          <SpeakersPage view={review} />
        ) : (
          <TextPage />
        )}
      </div>
      <div className="row gap10 wrap">
        <Switch
          checked={view.timestamps}
          onChange={(v) => setView({ timestamps: v })}
          label={tr("ed_timestamps")}
          title={tr("tip_ed_timestamps")}
        />
        <Switch
          checked={view.speakerNames}
          onChange={(v) => setView({ speakerNames: v })}
          disabled={!review?.speakers.length}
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
            { label: tr("rv_copy"), title: tr("tip_ed_copy"), onSelect: () => void copy(), disabled: !has },
            { label: tr("rv_save_as"), title: tr("tip_ed_save_as"), onSelect: HANDLERS.saveAs, disabled: !has },
            { label: tr("rv_save_all"), onSelect: () => void saveAll(), disabled: !anyUnsaved },
          ]}
        />
        <Button
          kind="primary"
          title={tr("tip_ed_save")}
          disabled={!has || !review || !(review.unsaved || !review.dest.length)}
          onClick={HANDLERS.save}
        >
          {tr("rv_save")}
        </Button>
      </div>
      <ConfirmDialog />
    </section>
  );
}
