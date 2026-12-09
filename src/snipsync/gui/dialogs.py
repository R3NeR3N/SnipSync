"""補助の画面: 手動の編集の一覧・文字起こしの清書・更新の確認。いずれも、メインの窓の上に開く、設定や確認の小さな画面。"""
from __future__ import annotations

import os
import threading
import time
import webbrowser
from pathlib import Path

from PySide6.QtCore import Qt
from PySide6.QtWidgets import (
    QDialog,
    QFileDialog,
    QFrame,
    QGridLayout,
    QHBoxLayout,
    QLineEdit,
    QMessageBox,
    QPlainTextEdit,
    QProgressBar,
    QScrollArea,
    QVBoxLayout,
    QWidget,
)

from snipsync.core import manualcuts as mc
from snipsync.core import models, polish, updater
from snipsync.core.subtitles import speaker_label
from snipsync.core.transcript import cues_to_md, cues_to_txt, reading_turns
from snipsync.gui.fmt import fmt_time
from snipsync.gui.update_logic import NOTES_LIMIT, Findings, collect, mb, notes_for
from snipsync.gui.widgets.controls import Segmented, Switch, button, caption, label

# ── ショートカットキーの一覧 ────────────────────────────────────────────────────────────
SHORTCUTS = (
    ("sc_g_play", (
        (("Space",), "sc_play_toggle"), (("L",), "sc_faster"), (("J",), "sc_slower"), (("K",), "sc_pause"),
        (("↑",), "sc_cut_prev"), (("↓",), "sc_cut_next"))),
    ("sc_g_subs", (
        (("Ctrl+\\", "Ctrl+Enter"), "sc_split"), (("Ctrl+J",), "sc_merge"), (("Ctrl+D", "Delete"), "sc_delete"),
        (("Ctrl+R",), "sc_revert"), (("Alt+↑",), "sc_prev"), (("Alt+↓",), "sc_next"), (("Ctrl+A",), "sc_select_all"))),
    ("sc_g_speaker", ((("Ctrl+1〜9",), "sc_speaker"), (("Ctrl+0",), "sc_speaker_none"))),
    ("sc_g_common", (
        (("Ctrl+Z",), "sc_undo"), (("Ctrl+Shift+Z", "Ctrl+Y"), "sc_redo"), (("Ctrl+S",), "sc_save"),
        (("Ctrl+I", "Ctrl+O"), "sc_open"))),
)


class ShortcutsDialog(QDialog):
    """キーの一覧。種類ごとに分け、左にキー、右にその働きを並べる。"""

    def __init__(self, win):
        super().__init__(win)
        tr = win.tr_
        self.setWindowTitle(tr("sc_title"))
        lay = QVBoxLayout(self)
        lay.setContentsMargins(24, 20, 24, 16)
        lay.setSpacing(4)
        grid = QGridLayout()
        grid.setHorizontalSpacing(20)
        grid.setVerticalSpacing(8)
        grid.setColumnStretch(1, 1)
        row = 0
        for title_key, items in SHORTCUTS:
            heading = label(tr(title_key), "title")
            heading.setContentsMargins(0, 0 if row == 0 else 12, 0, 0)
            grid.addWidget(heading, row, 0, 1, 2)
            row += 1
            for keys, text_key in items:
                cell = QHBoxLayout()
                cell.setSpacing(6)
                for i, k in enumerate(keys):
                    if i:
                        cell.addWidget(label("/", "dust"))
                    cell.addWidget(label(k, "keycap"))
                cell.addStretch(1)
                grid.addLayout(cell, row, 0)
                grid.addWidget(label(tr(text_key)), row, 1)
                row += 1
        lay.addLayout(grid)
        lay.addSpacing(12)
        lay.addWidget(caption(tr("sc_note")))
        foot = QHBoxLayout()
        foot.addStretch(1)
        ok = button(tr("upd_close"), "")
        ok.clicked.connect(self.accept)
        foot.addWidget(ok)
        lay.addLayout(foot)


def open_shortcuts(win) -> None:
    ShortcutsDialog(win).exec()


# ── 手動のカット・倍速の一覧 ────────────────────────────────────────────────────────────
class ManualListDialog(QDialog):
    def __init__(self, win):
        super().__init__(win)
        self.win, self.tr_ = win, win.tr_
        self.setWindowTitle(self.tr_("man_title"))
        self.resize(560, 420)
        lay = QVBoxLayout(self)
        lay.addWidget(caption(self.tr_("man_note")))
        self.scroll = QScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setFrameShape(QFrame.NoFrame)
        self.scroll.setStyleSheet("QScrollArea, QScrollArea > QWidget > QWidget { background: transparent; }")
        lay.addWidget(self.scroll, 1)
        foot = QHBoxLayout()
        foot.addStretch(1)
        self.btn_all = button(self.tr_("man_clear_all"), "danger")
        self.btn_all.clicked.connect(self._clear_all)
        btn_close = button(self.tr_("upd_close"), "")
        btn_close.clicked.connect(self.close)
        foot.addWidget(self.btn_all)
        foot.addWidget(btn_close)
        lay.addLayout(foot)
        win.project.docChanged.connect(self._on_changed)
        win.project.currentChanged.connect(lambda _d: self.refresh())
        self.refresh()

    def _on_changed(self, _doc, what) -> None:
        if what == "manual":
            self.refresh()

    def describe(self, e: mc.ManualEdit) -> str:
        span = f"{fmt_time(e.start)} – {fmt_time(e.end)}"
        length = f"{e.length:.1f}"
        if e.action == mc.CUT:
            return self.tr_("man_row_cut", span, length)
        return self.tr_("man_row_speed", f"{e.speed:g}", span, length)

    def refresh(self) -> None:
        doc = self.win.project.current
        edits = list(doc.manual) if doc else []
        body = QWidget()
        bl = QVBoxLayout(body)
        bl.setSpacing(6)
        if not edits:
            bl.addWidget(caption(self.tr_("man_none")))
        for e in edits:
            row = QHBoxLayout()
            row.addWidget(label(self.describe(e), "mono"), 1)
            play = button(self.tr_("man_play"), "ghost")
            play.clicked.connect(lambda _c=False, e=e: self.win.playback.play_from_source(e.start))
            rem = button(self.tr_("man_remove"), "")
            rem.clicked.connect(lambda _c=False, e=e: self.win.work.remove_manual(e))
            row.addWidget(play)
            row.addWidget(rem)
            bl.addLayout(row)
        bl.addStretch(1)
        self.scroll.setWidget(body)
        self.btn_all.setEnabled(bool(edits))

    def _clear_all(self) -> None:
        self.win.work.clear_manual()


def open_manual_list(win) -> None:
    dlg = getattr(win, "_manual_dlg", None)
    if dlg is not None and dlg.isVisible():
        dlg.raise_()
        return
    win._manual_dlg = ManualListDialog(win)
    win._manual_dlg.show()


# ── 文字起こしの清書 ────────────────────────────────────────────────────────────────────
class PolishDialog(QDialog):
    def __init__(self, win, sub):
        super().__init__(win)
        self.win, self.tr_, self.sub = win, win.tr_, sub
        self.gui = win.ctx.gui
        self.prefs = polish.load_settings()
        self.busy = False
        self.stop = False
        self.out_dir: Path | None = None
        self.setWindowTitle(self.tr_("pl_title"))
        self.resize(640, 470)
        t = self.tr_
        lay = QVBoxLayout(self)
        lay.setSpacing(10)
        lay.addWidget(caption(t("pl_note")))
        self.mode = Segmented({"local": t("pl_mode_local"), "paste": t("pl_mode_paste")})
        self.mode.set_key(self.prefs["mode"])
        self.mode.changed.connect(lambda _k: self._show_mode())
        lay.addWidget(self.mode)

        self.local_box = QFrame()
        self.local_box.setObjectName("panel")
        ll = QVBoxLayout(self.local_box)
        r1 = QHBoxLayout()
        r1.addWidget(label(t("pl_endpoint"), "dust"))
        self.endpoint = QLineEdit(self.prefs["endpoint"])
        r1.addWidget(self.endpoint, 1)
        ll.addLayout(r1)
        r2 = QHBoxLayout()
        r2.addWidget(label(t("pl_model"), "dust"))
        self.model = QLineEdit(self.prefs["model"])
        self.model.setPlaceholderText(t("pl_model_hint"))
        r2.addWidget(self.model, 1)
        ll.addLayout(r2)
        self.btn_check = button(t("pl_check"), "")
        self.btn_check.clicked.connect(self._check)
        ll.addWidget(self.btn_check, 0, Qt.AlignLeft)
        ll.addWidget(caption(t("pl_local_note")))
        guide = QHBoxLayout()
        guide.addWidget(caption(t("pl_guide")))
        for key, lab in (("browser", "pl_guide_web"), ("claude", "pl_guide_claude"), ("chatgpt", "pl_guide_chatgpt")):
            b = button(t(lab), "ghost")
            b.clicked.connect(lambda _c=False, k=key: self._open_guide(k))
            guide.addWidget(b)
        guide.addStretch(1)
        ll.addLayout(guide)
        lay.addWidget(self.local_box)

        self.paste_box = QFrame()
        self.paste_box.setObjectName("panel")
        pl = QVBoxLayout(self.paste_box)
        r3 = QHBoxLayout()
        r3.addWidget(label(t("pl_chunk"), "dust"))
        self.chunk = QLineEdit(str(polish.PASTE_CHUNK_CHARS))
        self.chunk.setFixedWidth(90)
        self.chunk.setAlignment(Qt.AlignRight)
        r3.addWidget(self.chunk)
        r3.addStretch(1)
        pl.addLayout(r3)
        pl.addWidget(caption(t("pl_paste_note")))
        lay.addWidget(self.paste_box)

        self.status = caption("")
        lay.addWidget(self.status)
        self.bar = QProgressBar()
        self.bar.setRange(0, 1000)
        lay.addWidget(self.bar)
        foot = QHBoxLayout()
        foot.addStretch(1)
        self.btn_open = button(t("pl_open_folder"), "")
        self.btn_open.clicked.connect(self._open_folder)
        self.btn_open.setEnabled(False)
        self.btn_stop = button(t("upd_stop"), "danger")
        self.btn_stop.clicked.connect(self._on_stop)
        self.btn_stop.setEnabled(False)
        self.btn_run = button(t("pl_run"), "primary")
        self.btn_run.clicked.connect(self._run)
        self.btn_close = button(t("upd_close"), "")
        self.btn_close.clicked.connect(self.close)
        for b in (self.btn_open, self.btn_stop, self.btn_run, self.btn_close):
            foot.addWidget(b)
        lay.addLayout(foot)
        self._show_mode()

    def _show_mode(self) -> None:
        local = self.mode.key() == "local"
        self.local_box.setVisible(local)
        self.paste_box.setVisible(not local)
        self.btn_run.setText(self.tr_("pl_run" if local else "pl_make"))

    def _open_guide(self, which: str) -> None:
        webbrowser.open(polish.guide_links(self.tr_.lang)[which])
        self.status.setText(self.tr_("pl_guide_opened"))

    def _set_busy(self, busy: bool) -> None:
        self.busy = busy
        self.btn_run.setEnabled(not busy)
        self.btn_check.setEnabled(not busy)
        self.btn_stop.setEnabled(busy and self.mode.key() == "local")

    def closeEvent(self, e) -> None:
        if self.busy:
            e.ignore()
            return
        self._save_prefs()
        e.accept()

    def _on_stop(self) -> None:
        self.stop = True
        self.btn_stop.setEnabled(False)

    def _save_prefs(self) -> None:
        self.prefs.update(mode=self.mode.key(), endpoint=self.endpoint.text().strip(), model=self.model.text().strip())
        try:
            polish.save_settings(self.prefs)
        except OSError:
            pass

    def _material(self):
        """いまの字幕から、読みやすく整えた段落と、行を作る。"""
        ed, lang = self.sub.editor, self.tr_.lang
        passages = reading_turns(ed.cues, names=ed.names, ui_lang=lang)
        lines = polish.lines_from_passages(passages, lambda s: ed.speaker_name(s, speaker_label(s, lang)))
        return passages, lines

    def _target_dir(self) -> Path | None:
        base = self.sub.paths.get("srt") or next(iter(self.sub.paths.values()), None)
        if base is None:
            chosen = QFileDialog.getExistingDirectory(self, self.tr_("pl_pick_dir"))
            return Path(chosen) if chosen else None
        return Path(base).parent

    def _stem(self) -> str:
        base = self.sub.paths.get("srt") or next(iter(self.sub.paths.values()), None)
        return Path(base).stem if base else (self.sub.stem or "transcript")

    def _open_folder(self) -> None:
        if self.out_dir:
            os.startfile(str(self.out_dir))

    def _run(self) -> None:
        if self.busy:
            return
        passages, lines = self._material()
        if not lines:
            self.status.setText(self.tr_("pl_empty"))
            return
        folder = self._target_dir()
        if folder is None:
            return
        self._save_prefs()
        if self.mode.key() == "paste":
            self._make_paste_set(lines, folder)
        else:
            self._run_local(passages, lines, folder)

    def _make_paste_set(self, lines, folder: Path) -> None:
        try:
            chars = int(self.chunk.text().strip())
            if chars < 500:
                raise ValueError
        except ValueError:
            chars = polish.PASTE_CHUNK_CHARS
        try:
            written = polish.write_paste_set(lines, folder / f"{self._stem()}_polish", lang=self.tr_.lang, max_chars=chars)
        except OSError as exc:
            self.status.setText(self.tr_("pl_failed", exc))
            return
        self.out_dir = written[0].parent
        self.btn_open.setEnabled(True)
        self.bar.setValue(1000)
        self.status.setText(self.tr_("pl_paste_done", len(written) - 1, self.out_dir.name))

    def _run_local(self, passages, lines, folder: Path) -> None:
        model = self.model.text().strip()
        if not model:
            self.status.setText(self.tr_("pl_need_model"))
            return
        try:
            client = polish.LocalLLM(self.endpoint.text(), model)
        except polish.PolishError:
            self.status.setText(self.tr_("pl_not_local"))
            return
        n = len(polish.split_chunks(lines, polish.CHUNK_CHARS))
        if QMessageBox.question(self, self.tr_("pl_confirm_title"), self.tr_("pl_confirm", len(lines), n)) != QMessageBox.Yes:
            return
        self.stop = False
        self._set_busy(True)
        self.bar.setValue(0)
        self.status.setText(self.tr_("pl_progress", 0, n))
        lang = self.tr_.lang

        def progress(done, total):
            self.gui.post(lambda: (self.bar.setValue(int(done / total * 1000)), self.status.setText(self.tr_("pl_progress", done, total))))

        def work():
            try:
                result = polish.polish_local(lines, client, lang=lang, on_progress=progress, should_stop=lambda: self.stop)
            except polish.PolishCancelled:
                self.gui.post(lambda: self._finished(self.tr_("pl_stopped")))
            except polish.PolishError as exc:
                self.gui.post(lambda e=str(exc): self._finished(self.tr_("pl_failed", e)))
            else:
                self.gui.post(lambda: self._local_done(passages, lines, result, folder))

        threading.Thread(target=work, daemon=True).start()

    def _finished(self, message: str) -> None:
        self._set_busy(False)
        self.status.setText(message)

    def _local_done(self, passages, lines, result, folder: Path) -> None:
        fixed = polish.apply_to_passages(passages, lines, result.texts)
        ed = self.sub.editor
        cues, lang, stem = ed.cues, self.tr_.lang, self._stem()
        speakers = any(c.speaker is not None for c in cues)
        try:
            (folder / f"{stem}_polished.txt").write_text(
                cues_to_txt(cues, speakers=speakers, ui_lang=lang, names=ed.names, passages=fixed), encoding="utf-8")
            (folder / f"{stem}_polished.md").write_text(
                cues_to_md(cues, title=f"{stem}_polished", speakers=speakers, ui_lang=lang, names=ed.names, passages=fixed),
                encoding="utf-8")
        except OSError as exc:
            self._finished(self.tr_("pl_failed", exc))
            return
        self.out_dir = folder
        self.btn_open.setEnabled(True)
        self._finished(self.tr_("pl_local_done", len(result.texts), len(lines), result.fallbacks, f"{stem}_polished"))

    def _check(self) -> None:
        try:
            client = polish.LocalLLM(self.endpoint.text(), self.model.text())
        except polish.PolishError:
            self.status.setText(self.tr_("pl_not_local"))
            return
        self._set_busy(True)
        self.status.setText(self.tr_("upd_checking"))

        def work():
            try:
                names = client.models()
            except polish.PolishError as exc:
                self.gui.post(lambda e=str(exc): self._finished(self.tr_("pl_check_failed", e)))
            else:
                self.gui.post(lambda: self._checked(names))

        threading.Thread(target=work, daemon=True).start()

    def _checked(self, names) -> None:
        if names and not self.model.text().strip():
            self.model.setText(names[0])
        shown = ", ".join(names[:5])
        self._finished(self.tr_("pl_check_ok", len(names), shown) if names else self.tr_("pl_check_none"))


def open_polish(win) -> None:
    sub = win.review.sub
    if sub is None or not sub.has_cues:
        return
    PolishDialog(win, sub).exec()


# ── 更新の確認 ────────────────────────────────────────────────────────────────────────────
class UpdateDialog(QDialog):
    def __init__(self, win, findings: Findings | None = None):
        """findings を渡すと、その結果を見せる。渡さなければ、開いてすぐ確認する。"""
        super().__init__(win)
        self.win, self.tr_, self.gui = win, win.tr_, win.ctx.gui
        self.prefs = updater.load_state()
        self.findings = findings
        self.busy = False
        self.stop = False
        self._buttons: list = []
        self.setWindowTitle(self.tr_("upd_title"))
        self.resize(660, 600)
        lay = QVBoxLayout(self)
        self.scroll = QScrollArea()
        self.scroll.setWidgetResizable(True)
        self.scroll.setFrameShape(QFrame.NoFrame)
        lay.addWidget(self.scroll, 1)
        self.status = caption("")
        lay.addWidget(self.status)
        self.bar = QProgressBar()
        self.bar.setRange(0, 1000)
        self.bar.hide()
        lay.addWidget(self.bar)
        foot = QHBoxLayout()
        self.auto = Switch(self.tr_("upd_auto"))
        self.auto.setChecked(bool(self.prefs["check_enabled"]))
        self.auto.toggled.connect(self._on_auto)
        self.auto.setToolTip(self.tr_("tip_upd_auto"))
        foot.addWidget(self.auto)
        foot.addStretch(1)
        self.btn_stop = button(self.tr_("upd_stop"), "danger")
        self.btn_stop.clicked.connect(self._on_stop)
        self.btn_stop.hide()
        self.btn_check = button(self.tr_("upd_check_now"), "")
        self.btn_check.clicked.connect(self.check_now)
        btn_close = button(self.tr_("upd_close"), "")
        btn_close.clicked.connect(self.close)
        for b in (self.btn_stop, self.btn_check, btn_close):
            foot.addWidget(b)
        lay.addLayout(foot)
        if findings is None:
            self.check_now()
        else:
            self._render()

    def _section(self, title: str):
        box = QFrame()
        box.setObjectName("panel")
        bl = QVBoxLayout(box)
        bl.addWidget(label(title, "title"))
        return box, bl

    def _render(self) -> None:
        f = self.findings
        if f is None:
            return
        body = QWidget()
        bl = QVBoxLayout(body)
        self._buttons = []
        app_box, app_lay = self._section(self.tr_("upd_app_head"))
        self._render_app(app_lay, f)
        bl.addWidget(app_box)
        mod_box, mod_lay = self._section(self.tr_("upd_models_head"))
        self._render_models(mod_lay, f)
        bl.addWidget(mod_box)
        bl.addStretch(1)
        self.scroll.setWidget(body)
        self._set_busy(self.busy)

    def _render_app(self, lay, f: Findings) -> None:
        if f.release is None:
            key = ("upd_app_error", f.app_error) if f.app_error else ("upd_uptodate", updater.APP_VERSION)
            lay.addWidget(caption(self.tr_(*key)))
            return
        r = f.release
        head = (self.tr_("upd_available_sized", r.version, updater.APP_VERSION, mb(r.size)) if r.size
                else self.tr_("upd_available", r.version, updater.APP_VERSION))
        lay.addWidget(label(head))
        notes = QPlainTextEdit()
        notes.setReadOnly(True)
        text = notes_for(r.notes, self.tr_.lang)
        notes.setPlainText((text[:NOTES_LIMIT] + "…") if len(text) > NOTES_LIMIT else text or r.tag)
        notes.setFixedHeight(150)
        lay.addWidget(notes)
        row = QHBoxLayout()
        if updater.can_install(r):
            b = button(self.tr_("upd_install"), "primary")
            b.clicked.connect(self._install)
            row.addWidget(b)
            self._buttons.append(b)
        else:
            page = button(self.tr_("upd_open_page"), "primary")
            page.clicked.connect(lambda: webbrowser.open(r.page_url))
            row.addWidget(page)
        skip = button(self.tr_("upd_skip"), "ghost")
        skip.clicked.connect(self._skip_app)
        row.addWidget(skip)
        row.addStretch(1)
        self._buttons.append(skip)
        lay.addLayout(row)
        if not updater.can_install(r):
            lay.addWidget(caption(self.tr_("upd_manual_note")))

    def _render_models(self, lay, f: Findings) -> None:
        if not f.model_updates:
            key = "upd_models_partial" if f.models_failed else ("upd_models_latest" if f.models_checked else "upd_models_none")
            lay.addWidget(caption(self.tr_(key)))
            return
        for m in f.model_updates:
            row = QHBoxLayout()
            detail = self.tr_("upd_model_size", mb(m.size)) if m.size else ""
            row.addWidget(label(f"{m.key}  {detail}".strip()), 1)
            b1, b2 = button(self.tr_("upd_model_update"), ""), button(self.tr_("upd_skip_short"), "ghost")
            b1.clicked.connect(lambda _c=False, m=m: self._update_model(m))
            b2.clicked.connect(lambda _c=False, m=m: self._skip_model(m))
            row.addWidget(b1)
            row.addWidget(b2)
            self._buttons += [b1, b2]
            lay.addLayout(row)
        lay.addWidget(caption(self.tr_("upd_model_note")))

    def _set_busy(self, busy: bool) -> None:
        self.busy = busy
        self.btn_check.setEnabled(not busy)
        self.auto.setEnabled(not busy)
        for b in self._buttons:
            b.setEnabled(not busy)
        if not busy:
            self.btn_stop.hide()
            self.bar.hide()

    def _progress(self, done, total) -> None:
        def show():
            if done is None:
                self.bar.hide()
                return
            self.bar.show()
            self.bar.setValue(int(min(1.0, done / total) * 1000) if total else 0)
            self.status.setText(self.tr_("upd_downloading", mb(done), mb(total) if total else "?"))
        self.gui.post(show)

    def _on_stop(self) -> None:
        self.stop = True
        self.btn_stop.setEnabled(False)

    def _on_auto(self, on: bool) -> None:
        self.prefs["check_enabled"] = bool(on)
        updater.save_state(self.prefs)

    def closeEvent(self, e) -> None:
        if self.busy:                    # 取得の途中で閉じない（止めるなら「停止」）
            e.ignore()
            return
        e.accept()

    def check_now(self) -> None:
        if self.busy:
            return
        self._set_busy(True)
        self.status.setText(self.tr_("upd_checking"))

        def work():
            found = collect(self.prefs, manual=True)
            self.gui.post(lambda: self._checked(found))

        threading.Thread(target=work, daemon=True).start()

    def _checked(self, found: Findings) -> None:
        self.findings = found
        self.prefs["last_check"] = time.time()
        updater.save_state(self.prefs)
        self._set_busy(False)
        self.status.setText("")
        self._render()

    def _skip_app(self) -> None:
        self.prefs["skip_version"] = self.findings.release.version
        updater.save_state(self.prefs)
        self.close()

    def _blocked(self) -> bool:
        if self.win.run.running or self.win.ctx.jobs.busy:
            self.status.setText(self.tr_("upd_busy_running"))
            return True
        return False

    def _start_transfer(self, text: str) -> None:
        self.stop = False
        self._set_busy(True)
        self.btn_stop.setEnabled(True)
        self.btn_stop.show()
        self.status.setText(text)

    def _install(self) -> None:
        if self._blocked():
            return
        release = self.findings.release
        dest = updater.new_exe_path()
        self._start_transfer(self.tr_("upd_downloading", "0", mb(release.size)))

        def work():
            try:
                updater.download(release, dest, on_progress=self._progress, should_stop=lambda: self.stop)
            except updater.UpdateCancelled:
                self.gui.post(lambda: self._failed(self.tr_("upd_stopped")))
            except updater.UpdateError as exc:
                self.gui.post(lambda e=str(exc): self._failed(self.tr_("upd_failed", e)))
            else:
                self.gui.post(lambda: self._installed(dest))

        threading.Thread(target=work, daemon=True).start()

    def _failed(self, message: str) -> None:
        self._set_busy(False)
        self.status.setText(message)
        updater.new_exe_path().unlink(missing_ok=True)

    def _installed(self, new_exe) -> None:
        """取得と照合が済んだ。未保存の字幕の確認を済ませてから入れ替え、再起動する。"""
        if not self.win.confirm_unsaved():
            self._failed(self.tr_("upd_stopped"))
            return
        self.status.setText(self.tr_("upd_installing"))
        try:
            updater.swap_and_relaunch(new_exe)
        except updater.UpdateError as exc:
            self._failed(self.tr_("upd_failed", str(exc)))
            return
        self.win.exit_now()
        self.win.close_without_asking()

    def _skip_model(self, m) -> None:
        self.prefs["skip_models"][m.key] = m.remote
        updater.save_state(self.prefs)
        self.findings.model_updates = [x for x in self.findings.model_updates if x.key != m.key]
        self._render()

    def _update_model(self, m) -> None:
        if self._blocked():
            return
        self._start_transfer(self.tr_("upd_downloading", "0", mb(m.size) if m.size else "?"))

        def work():
            try:
                models.download_model(m.key, on_progress=self._progress, should_stop=lambda: self.stop)
            except models.DownloadCancelled:
                self.gui.post(lambda: self._model_failed(self.tr_("upd_stopped")))
            except models.DownloadFailed as exc:
                self.gui.post(lambda e=str(exc): self._model_failed(self.tr_("upd_failed", e)))
            else:
                self.gui.post(lambda: self._model_done(m))

        threading.Thread(target=work, daemon=True).start()

    def _model_failed(self, message: str) -> None:
        self._set_busy(False)
        self.status.setText(message)

    def _model_done(self, m) -> None:
        self.findings.model_updates = [x for x in self.findings.model_updates if x.key != m.key]
        self.findings.models_checked = max(1, self.findings.models_checked)
        self._set_busy(False)
        self._render()
        self.status.setText(self.tr_("upd_model_done", m.key))


def open_updates(win, findings: Findings | None = None) -> None:
    dlg = getattr(win, "_update_dlg", None)
    if dlg is not None and dlg.isVisible():
        dlg.raise_()
        return
    win._update_dlg = UpdateDialog(win, findings)
    win._update_dlg.show()
