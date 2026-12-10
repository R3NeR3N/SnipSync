// 上の帯（Python 版 main_window.py の _toolbar）: ロゴ・版・開く・処理を開始・中止 … 元に戻す・やり直す・更新・言語。
import logoUrl from "@assets/icon/snipsync.png";
import { APP_VERSION, LANGS, type Lang } from "../i18n";
import { useT } from "../i18n/useT";
import { HANDLERS } from "../shortcuts/dispatch";
import { openMedia, setLang } from "../state/actions";
import { currentDoc, useApp } from "../state/app";
import { useJobs } from "../state/jobs";
import { startRun, stopRun, useRun } from "../state/run";
import { openUpdates } from "../state/updates";
import { Button, MenuButton, Segmented } from "./controls";

export function Toolbar() {
  const tr = useT();
  const lang = useApp((s) => s.lang);
  const chosen = useApp((s) => s.chosen.length);
  const hasFiles = useApp((s) => s.files.length > 0);
  const canUndo = useApp((s) => currentDoc(s)?.review?.canUndo ?? false);
  const canRedo = useApp((s) => currentDoc(s)?.review?.canRedo ?? false);
  const running = useRun((r) => r.running);
  const stopping = useRun((r) => r.stopping);
  const rewriting = useJobs((j) => j.rewriting > 0);
  return (
    <header className="toolbar">
      <img className="logo" src={logoUrl} width={28} height={28} alt="" />
      <span className="wordmark">SnipSync</span>
      <span className="caption version">v{APP_VERSION}</span>
      <span className="gap16" />
      <MenuButton
        label={tr("btn_open")}
        title={tr("tip_pick")}
        disabled={running}
        items={[
          { label: tr("menu_open_media"), title: tr("tip_open_media"), onSelect: () => void openMedia() },
          { label: tr("menu_open_folder"), title: tr("tip_open_folder"), onSelect: HANDLERS.openFolder },
        ]}
      />
      <Button kind="primary" title={tr("tip_start")} disabled={!hasFiles || running || rewriting} onClick={() => void startRun()}>
        {chosen > 1 ? tr("btn_start_n", chosen) : tr("btn_start")}
      </Button>
      <Button kind="danger" title={tr("tip_stop")} disabled={!running || stopping} onClick={() => void stopRun()}>
        {tr("btn_stop")}
      </Button>
      <span className="stretch" />
      <Button title={tr("tip_ed_undo")} disabled={!canUndo} onClick={HANDLERS.undo}>
        {tr("ed_undo")}
      </Button>
      <Button title={tr("tip_ed_redo")} disabled={!canRedo} onClick={HANDLERS.redo}>
        {tr("ed_redo")}
      </Button>
      <span className="gap8" />
      <Button kind="ghost" title={tr("tip_updates")} onClick={() => void openUpdates()}>
        {tr("upd_btn")}
      </Button>
      <Segmented<Lang> options={LANGS} value={lang} onChange={setLang} title={tr("tip_lang")} />
    </header>
  );
}
