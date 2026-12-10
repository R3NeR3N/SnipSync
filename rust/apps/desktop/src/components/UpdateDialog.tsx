// 更新の確認の窓（Python 版 gui/dialogs.py の UpdateDialog）: 本体の欄・AI モデルの欄・下の一文・進み具合の帯、
// 足もとに「起動時に更新を確認する」・停止・今すぐ確認・閉じる。取得の途中は閉じない（Escape も効かない）。
// 未保存の字幕を確かめる窓（ConfirmDialog）が、この窓の上に出る（.update-backdrop の z-index を、それより下にしてある）。
import { useEffect } from "react";
import { useT } from "../i18n/useT";
import { useApp } from "../state/app";
import {
  appHead,
  checkNow,
  closeUpdates,
  installUpdate,
  mb,
  modelsLine,
  notesOf,
  setAutoCheck,
  skipApp,
  skipModel,
  statusText,
  stopTransfer,
  updateModel,
  useUpdates,
} from "../state/updates";
import { updateCommands } from "../backend/update-commands";
import { Button, Switch } from "./controls";
import { useTx } from "./review/useTx";
import "./review/review.css";

export function UpdateDialog() {
  const tr = useT();
  const tx = useTx();
  const lang = useApp((s) => s.lang);
  const s = useUpdates((u) => u);
  // Escape で閉じる（停止ボタンが消えるとフォーカスが窓の外へ出るので、窓全体で受ける）。
  // 上に出た確認の窓（ConfirmDialog）の Escape は、そちらが止めるので、ここへは来ない。
  useEffect(() => {
    if (!s.open) return;
    const esc = (e: KeyboardEvent) => e.key === "Escape" && closeUpdates();
    window.addEventListener("keydown", esc);
    return () => window.removeEventListener("keydown", esc);
  }, [s.open]);
  if (!s.open) return null;
  const v = s.view;
  const r = v?.release ?? null;
  return (
    <div className="modal-backdrop update-backdrop" role="presentation">
      <div className="modal update-modal" role="dialog" aria-modal="true" aria-labelledby="update-title">
        <div className="title" id="update-title">
          {tr("upd_title")}
        </div>
        <div className="update-body">
          {v ? (
            <>
              <section className="well update-section" data-section="app">
                <div className="title">{tr("upd_app_head")}</div>
                {r ? (
                  <>
                    <div>{appHead(v, lang)}</div>
                    <textarea className="update-notes" readOnly value={notesOf(r, lang)} />
                    <div className="row gap6">
                      {r.canInstall ? (
                        <Button kind="primary" disabled={s.busy} onClick={() => void installUpdate()}>
                          {tr("upd_install")}
                        </Button>
                      ) : (
                        <Button kind="primary" onClick={() => void updateCommands.openPage()}>
                          {tr("upd_open_page")}
                        </Button>
                      )}
                      <Button kind="ghost" disabled={s.busy} onClick={() => void skipApp()}>
                        {tr("upd_skip")}
                      </Button>
                      <span className="stretch" />
                    </div>
                    {r.canInstall ? null : <div className="caption">{tx("x_upd_manual_note")}</div>}
                  </>
                ) : (
                  <div className="caption">{appHead(v, lang)}</div>
                )}
              </section>
              <section className="well update-section" data-section="models">
                <div className="title">{tr("upd_models_head")}</div>
                {v.models.length === 0 ? (
                  <div className="caption">{modelsLine(v, lang)}</div>
                ) : (
                  <>
                    {v.models.map((m) => (
                      <div className="row gap6" key={m.key}>
                        <span className="stretch">{`${m.key}  ${m.size ? tr("upd_model_size", mb(m.size)) : ""}`.trim()}</span>
                        <Button disabled={s.busy} onClick={() => void updateModel(m.key)}>
                          {tr("upd_model_update")}
                        </Button>
                        <Button kind="ghost" disabled={s.busy} onClick={() => void skipModel(m.key)}>
                          {tr("upd_skip_short")}
                        </Button>
                      </div>
                    ))}
                    <div className="caption">{tr("upd_model_note")}</div>
                  </>
                )}
              </section>
            </>
          ) : null}
        </div>
        <div className="caption update-status" role="status">
          {statusText(s.status, lang)}
        </div>
        {s.transfer && s.frac >= 0 ? (
          <div className="progress update-progress" role="progressbar" aria-valuemin={0} aria-valuemax={1} aria-valuenow={s.frac}>
            <div className="progress-chunk" style={{ width: `${s.frac * 100}%` }} />
          </div>
        ) : null}
        <div className="row gap6">
          <Switch checked={s.auto} disabled={s.busy} label={tr("upd_auto")} title={tr("tip_upd_auto")} onChange={(on) => void setAutoCheck(on)} />
          <span className="stretch" />
          {s.transfer ? (
            <Button kind="danger" disabled={s.stopping} onClick={() => void stopTransfer()}>
              {tr("upd_stop")}
            </Button>
          ) : null}
          <Button disabled={s.busy} onClick={() => void checkNow()}>
            {tr("upd_check_now")}
          </Button>
          <Button disabled={s.busy} onClick={closeUpdates}>
            {tr("upd_close")}
          </Button>
        </div>
      </div>
    </div>
  );
}
