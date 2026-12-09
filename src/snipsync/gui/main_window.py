"""メインウィンドウ。ファイル一覧・波形と再生・字幕の欄・設定・ログ・状態を、一つの窓にまとめる。"""
from __future__ import annotations

import os
import time
from pathlib import Path

from PySide6.QtCore import QEvent, QObject, Qt, QTimer
from PySide6.QtGui import QAction, QIcon, QKeySequence, QPixmap, QShortcut
from PySide6.QtWidgets import (
    QAbstractItemView,
    QAbstractSlider,
    QAbstractSpinBox,
    QApplication,
    QComboBox,
    QFileDialog,
    QFrame,
    QHBoxLayout,
    QLineEdit,
    QMainWindow,
    QMenu,
    QMessageBox,
    QPlainTextEdit,
    QProgressBar,
    QSplitter,
    QTextEdit,
    QVBoxLayout,
    QWidget,
)

from snipsync.buildinfo import get_build, version_label
from snipsync.core.autoeditor import MEDIA_EXTS
from snipsync.core.manualcuts import from_json as manual_from_json
from snipsync.core.pipeline import kill_running_children
from snipsync.core.session import SessionError
from snipsync.gui import theme as T
from snipsync.gui.context import Context
from snipsync.gui.document import SubtitleDoc
from snipsync.gui.project import SAVED
from snipsync.gui.review_panel import ReviewPanel
from snipsync.gui.settings_panel import SettingsPanel
from snipsync.gui.side_panels import FilesPanel, LogPanel
from snipsync.gui.translator import LANGS
from snipsync.gui.widgets.controls import Segmented, button, caption, label
from snipsync.gui.work_panel import WorkPanel
from snipsync.presets import load_store, save_store, set_last_used
from snipsync.version import APP_VERSION


class _ArrowGuard(QObject):
    """↑↓ は「前後のカット点へ」に使う。ただし、矢印キーで動く部品（表・入力欄・選択欄など）にいるときは、その部品に任せる。
    ショートカットは、部品が「このキーは使う」と答えたとき（ShortcutOverride を受け付けたとき）だけ、遠慮する。表や選択欄は答えないので、ここで答える。"""
    OWNERS = (QAbstractItemView, QComboBox, QAbstractSpinBox, QAbstractSlider, QLineEdit, QTextEdit, QPlainTextEdit)

    def eventFilter(self, obj, event):
        if (event.type() == QEvent.ShortcutOverride and event.key() in (Qt.Key_Up, Qt.Key_Down)
                and not event.modifiers() and isinstance(obj, self.OWNERS)):
            event.accept()
        return False


class MainWindow(QMainWindow):
    def __init__(self, ctx: Context):
        super().__init__()
        self.ctx = ctx
        self.tr_ = ctx.tr
        self.project, self.settings, self.run, self.playback = ctx.project, ctx.settings, ctx.run, ctx.playback
        self.build = get_build()
        self.setAcceptDrops(True)
        self.resize(1360, 940)
        self._build()
        self._connect()
        self.relabel()
        self._update_state()
        ctx.log(self.tr_("log_welcome"), "muted")

    # ── 組み立て ──
    def _build(self) -> None:
        root = QWidget()
        root.setObjectName("root")
        self.setCentralWidget(root)
        outer = QVBoxLayout(root)
        outer.setContentsMargins(12, 10, 12, 8)
        outer.setSpacing(8)
        outer.addLayout(self._toolbar())

        self.files = FilesPanel(self.tr_, self.project, lambda: not self.run.running,
                                confirm_drop=lambda docs: self.confirm_unsaved(docs))
        self.work = WorkPanel(self.tr_, self.project, self.settings, self.ctx.preview, self.playback, self.ctx.log)
        self.review = ReviewPanel(self.ctx)
        self.settings_panel = SettingsPanel(self.tr_, self.settings, self.ctx.log)
        settings_frame = QFrame()
        settings_frame.setObjectName("panel")
        sl = QVBoxLayout(settings_frame)
        sl.setContentsMargins(12, 10, 12, 10)
        sl.addWidget(self.settings_panel)
        settings_frame.setMinimumWidth(390)
        self.settings_frame = settings_frame

        self.center = QSplitter(Qt.Vertical)
        self.center.setChildrenCollapsible(False)
        self.center.addWidget(self.work)
        self.center.addWidget(self.review)
        self.center.setStretchFactor(0, 2)
        self.center.setStretchFactor(1, 3)
        self.center.setSizes([340, 430])
        self.main_split = QSplitter(Qt.Horizontal)
        self.main_split.setChildrenCollapsible(False)
        self.main_split.addWidget(self.files)
        self.main_split.addWidget(self.center)
        self.main_split.addWidget(settings_frame)
        self.main_split.setStretchFactor(1, 1)
        self.main_split.setSizes([240, 700, 400])

        self.log_panel = LogPanel(self.tr_, version_label(APP_VERSION, self.build), self._output_dir)
        self.outer_split = QSplitter(Qt.Vertical)
        self.outer_split.setChildrenCollapsible(True)
        self.log_panel.setMinimumHeight(0)          # 隠せる（隠しても、窓の最小の大きさに数えない）
        self.outer_split.addWidget(self.main_split)
        self.outer_split.addWidget(self.log_panel)
        self.outer_split.setStretchFactor(0, 1)
        self.outer_split.setSizes([700, 120])
        outer.addWidget(self.outer_split, 1)
        outer.addLayout(self._status_bar())

    def _toolbar(self):
        row = QHBoxLayout()
        row.setSpacing(8)
        logo = label()
        icon = T.asset_path("assets/icon/snipsync.png")
        if icon.exists():
            logo.setPixmap(QPixmap(str(icon)).scaled(28, 28, Qt.KeepAspectRatio, Qt.SmoothTransformation))
        row.addWidget(logo)
        word = label("SnipSync", "title")
        word.setStyleSheet("font-size: 20px; font-weight: bold;")
        row.addWidget(word)
        self.version_lbl = caption(version_label(APP_VERSION, self.build))
        self.version_lbl.setWordWrap(False)
        row.addWidget(self.version_lbl)
        row.addSpacing(16)
        self.btn_open = button("", "")
        menu = QMenu(self)
        menu.setToolTipsVisible(True)
        self.act_media = QAction(self)
        self.act_folder = QAction(self)
        self.act_media.triggered.connect(self.open_media)
        self.act_folder.triggered.connect(self.open_folder)
        for a in (self.act_media, self.act_folder):
            menu.addAction(a)
        self.btn_open.setMenu(menu)
        row.addWidget(self.btn_open)
        self.btn_start = button("", "primary")
        self.btn_start.clicked.connect(self.start_run)
        self.btn_stop = button("", "danger")
        self.btn_stop.clicked.connect(self.run.stop)
        row.addWidget(self.btn_start)
        row.addWidget(self.btn_stop)
        row.addStretch(1)
        self.btn_undo, self.btn_redo = button("", ""), button("", "")
        self.btn_undo.clicked.connect(self.ctx.history.undo)
        self.btn_redo.clicked.connect(self.ctx.history.redo)
        row.addWidget(self.btn_undo)
        row.addWidget(self.btn_redo)
        row.addSpacing(8)
        self.btn_updates = button("", "ghost")
        row.addWidget(self.btn_updates)
        self.lang_seg = Segmented(LANGS)
        self.lang_seg.set_key(self.tr_.lang)
        self.lang_seg.changed.connect(self.tr_.set_lang)
        row.addWidget(self.lang_seg)
        return row

    def _status_bar(self):
        row = QHBoxLayout()
        row.setSpacing(10)
        self.state_lbl = label("", "dust")
        self.detail_lbl = caption("")
        self.detail_lbl.setWordWrap(False)
        self.progress = QProgressBar()
        self.progress.setTextVisible(False)
        self.progress.setFixedWidth(260)
        self.progress.setRange(0, 1000)
        self.btn_out_dir = button("", "ghost")
        self.btn_out_dir.clicked.connect(self._open_output)
        self.btn_log = button("", "ghost")
        self.btn_log.clicked.connect(self.toggle_log)
        row.addWidget(self.state_lbl)
        row.addWidget(self.detail_lbl, 1)
        row.addWidget(self.progress)
        row.addWidget(self.btn_out_dir)
        row.addWidget(self.btn_log)
        return row

    # ── 結びつけ ──
    def _connect(self) -> None:
        ctx = self.ctx
        ctx.log.message.connect(self.log_panel.append)
        ctx.log.message.connect(lambda _m, _t: self._update_log_button())
        self.outer_split.splitterMoved.connect(lambda *_: self._update_log_button())
        ctx.tr.changed.connect(self.relabel)
        ctx.run.stateChanged.connect(self._update_state)
        ctx.run.detail.connect(self._on_detail)
        ctx.jobs.busyChanged.connect(lambda _b: self._update_state())
        ctx.preview.stateChanged.connect(self._update_state)
        self.project.currentChanged.connect(lambda _d: self._update_state())
        self.work.openRequested.connect(self.open_media)
        self.work.wave.cueClicked.connect(self.review.select_row)
        self.files.chosenChanged.connect(self._update_start_label)
        ctx.history.applied.connect(self.work.on_history)
        ctx.history.applied.connect(lambda *_: self._update_history_buttons())
        self.review.historyChanged.connect(self._update_history_buttons)
        self.project.currentChanged.connect(lambda _d: self._update_history_buttons())
        self.project.docChanged.connect(lambda _d, what: self._update_history_buttons() if what == "manual" else None)
        self.files.openRequested.connect(self.open_media)
        self.review.polishRequested.connect(self.open_polish)
        self.work.manualRequested.connect(self.open_manual_list)
        self.btn_updates.clicked.connect(self.open_updates)
        # キーは DaVinci Resolve に合わせる: 再生・一時停止 Space / 速く L / 遅く J / 停止 K / 前後の編集点 ↑↓ / 取り消し Ctrl+Z / やり直し Ctrl+Shift+Z /
        # 読み込み Ctrl+I / 保存 Ctrl+S。これまでのキー（Ctrl+Y・Ctrl+O）も、そのまま使える。
        pb = self.playback
        for seq, fn in (("Ctrl+Z", self.ctx.history.undo), ("Ctrl+Y", self.ctx.history.redo), ("Ctrl+Shift+Z", self.ctx.history.redo),
                        ("Ctrl+I", self.open_media), ("Ctrl+O", self.open_media), ("Ctrl+Shift+O", self.open_folder),
                        ("Ctrl+S", self.review.save), ("Ctrl+Shift+S", self.review.save_as),
                        ("Ctrl+Return", self._ctrl_enter), ("Ctrl+Enter", self._ctrl_enter),
                        ("Space", pb.toggle), ("L", pb.faster), ("J", pb.slower), ("K", pb.pause), ("Up", pb.prev_cut), ("Down", pb.next_cut),
                        ("F1", self.review._show_keys)):
            sc = QShortcut(QKeySequence(seq), self)
            sc.activated.connect(fn)
        self._arrow_guard = _ArrowGuard(self)
        QApplication.instance().installEventFilter(self._arrow_guard)

    def _ctrl_enter(self) -> None:
        """Ctrl+Enter: 字幕の欄にいるときは「カーソル位置で分ける」、それ以外では「処理を開始」。
        同じキーを 2 つの動作に割り当てると、Qt は、どちらも実行しない（曖昧なキー）ので、1 つにまとめて、場所で分ける。"""
        w = QApplication.focusWidget()
        if w is not None and self.review.isAncestorOf(w):
            self.review.split()
        else:
            self.start_run()

    # ── 開く ──
    def _media_filter(self) -> str:
        exts = " ".join(f"*{e}" for e in sorted(MEDIA_EXTS))
        return f"Media files ({exts});;All files (*.*)"

    def _add_filter(self) -> str:
        exts = " ".join(f"*{e}" for e in sorted(MEDIA_EXTS))
        return (f"{self.tr_('add_types_all')} ({exts} *.srt *.snipsync.json);;Media files ({exts});;"
                f"{self.tr_('ed_open_types')} (*.snipsync.json *.srt);;All files (*.*)")

    def _blocked(self) -> bool:
        if self.run.running:
            self.ctx.log(self.tr_("busy_running"), "warn")
            return True
        return False

    def open_media(self) -> None:
        """「開く…」: 動画・音声・字幕・編集セッションを選んで、一覧に足す。"""
        if self._blocked():
            return
        paths, _ = QFileDialog.getOpenFileNames(self, self.tr_("add_dialog"), "", self._add_filter())
        if paths:
            self.add_paths(paths)

    def add_paths(self, paths) -> None:
        """一覧に足す（いまの一覧は、消さない）。動画・音声・フォルダーは一覧に足し、字幕（.srt）と編集セッションは、開いて足す。
        「開く…」と、ドロップは、これを使う。一覧を空にするときは、一覧で「すべて選ぶ」→「外す」。"""
        if self._blocked():
            return
        paths = [str(p) for p in paths]
        subs = [p for p in paths if p.lower().endswith((".srt", ".snipsync.json"))]
        media = [p for p in paths if p not in subs]
        if media and self.project.add_files(media):
            self.ctx.log(self.tr_("log_files_added", len(self.project.files)), "muted")
        for p in subs:
            self.open_subtitle_path(p)

    def open_folder(self) -> None:
        if self._blocked():
            return
        path = QFileDialog.getExistingDirectory(self, self.tr_("file_dialog"))
        if path:
            self.add_paths([path])

    def set_files(self, paths) -> bool:
        if self._blocked():
            return False
        if not self.confirm_unsaved():
            return False
        ok = self.project.set_files(paths)
        if ok:
            n = len(self.project.files)
            self.ctx.log(self.tr_("log_file", self.project.files[0].name) if n == 1 else self.tr_("log_files", n), "muted")
        return ok

    def open_subtitle_path(self, path) -> bool:
        """path を開く。セッションなら、話者名・変更の印・元の動画とカットの設定まで戻す。.srt は、字幕と話者だけ。"""
        path = Path(path)
        try:
            if SubtitleDoc.classify(path) == "session":
                sub = SubtitleDoc.from_session_file(path)
            else:
                sibling = SubtitleDoc.sibling_session(path)
                if sibling is not None and QMessageBox.question(self, self.tr_("ed_session_ask_title"), self.tr_("ed_session_ask")) == QMessageBox.Yes:
                    sub = SubtitleDoc.from_session_file(sibling)
                else:
                    sub = SubtitleDoc.from_srt_file(path)
        except (OSError, UnicodeDecodeError, SessionError, KeyError, ValueError) as exc:
            QMessageBox.critical(self, self.tr_("err_title"), self.tr_("ed_open_failed", exc))
            return False
        source = sub.source if sub.source and Path(sub.source).exists() else ""
        if sub.settings:
            self.settings.apply_dict(sub.settings)
        if source:
            self.project.add_files([source])
            doc = self.project.doc_for(source)
            self.project.select(self.project.index_of(source))
            doc.reset_manual(manual_from_json(sub.settings.get("manual")))
        else:
            self.project.add_files([str(path)])
            index = self.project.index_of(str(path))          # 開き直しなら、すでにある欄（いま選んでいる別のファイルではない）
            if index is None:
                return False
            doc = self.project.files[index]
            self.project.select(index)
        doc.sub = sub
        doc.set_status(SAVED)
        doc.changed.emit("subs")
        self.ctx.preview.mark_stale()
        self.review.flash(self.tr_("ed_session_opened") if SubtitleDoc.classify(path) == "session" else self.tr_("ed_saved", path.name))
        return True

    # ── 処理 ──
    def start_run(self) -> None:
        """選んでいるファイルだけを処理する（選びは、一覧で、Ctrl・Shift・「すべて選ぶ」）。"""
        docs = self.files.selected_docs()
        if not self.run.running and not self.confirm_unsaved(docs):       # 処理を始めると、そのファイルの字幕は、作り直される
            return
        why = self.run.start(docs)
        if why:
            title_key = "err_title" if why == "err_not_found" else "warn_title"
            (QMessageBox.critical if why == "err_not_found" else QMessageBox.warning)(self, self.tr_(title_key), self.tr_(why))

    def confirm_gpu(self) -> bool | None:
        """GPU の部品が無い。取得してよいか、先に聞く（はい=取得して GPU / いいえ=CPU で / キャンセル=開始しない）。"""
        box = QMessageBox(self)
        box.setWindowTitle(self.tr_("gpu_ask_title"))
        box.setText(self.tr_("gpu_ask"))
        box.setStandardButtons(QMessageBox.Yes | QMessageBox.No | QMessageBox.Cancel)
        ans = box.exec()
        return None if ans == QMessageBox.Cancel else ans == QMessageBox.Yes

    def _output_dir(self) -> str:
        return self.settings.output_dir or (str(self.run.last_out_dir) if self.run.last_out_dir else "")

    def _open_output(self) -> None:
        if self.run.last_out_dir:
            os.startfile(str(self.run.last_out_dir))

    # ── 状態の表示 ──
    def _on_detail(self, text: str, frac: float) -> None:
        self.detail_lbl.setText(text)
        if frac >= 0:
            self.progress.setRange(0, 1000)
            self.progress.setValue(int(frac * 1000))
        else:
            self._set_progress_idle_or_busy()

    def _set_progress_idle_or_busy(self) -> None:
        busy = self.run.running or self.ctx.jobs.busy
        self.progress.setRange(0, 0 if busy else 1000)
        if not busy:
            self.progress.setValue(0)

    def _update_history_buttons(self) -> None:
        h = self.ctx.history
        self.btn_undo.setEnabled(h.can_undo() and not self.run.running)
        self.btn_redo.setEnabled(h.can_redo() and not self.run.running)

    def _update_start_label(self) -> None:
        """「処理を開始」に、選んでいる件数を添える（2 件以上のとき）。"""
        n = len(self.files.selected_docs())
        self.btn_start.setText(self.tr_("btn_start_n", n) if n > 1 else self.tr_("btn_start"))

    def _update_state(self, *_a) -> None:
        tr, run = self.tr_, self.run
        if run.running:
            text = tr("state_stopping") if run.stop_requested else tr("state_running", max(run.index, 1), run.total)
        elif self.ctx.jobs.busy:
            text = tr("state_rewriting")
        elif self.ctx.preview.busy:
            text = tr("busy_preview")
        else:
            text = tr("state_idle")
        self.state_lbl.setText(text)
        busy = run.running or self.ctx.jobs.busy
        self.btn_start.setEnabled(bool(self.project.files) and not busy)
        self.btn_stop.setEnabled(run.running and not run.stop_requested)
        self.btn_open.setEnabled(not run.running)
        self.btn_out_dir.setEnabled(run.last_out_dir is not None)
        self._set_progress_idle_or_busy() if not self.detail_lbl.text() else None
        if not busy and not self.detail_lbl.text():
            self.progress.setRange(0, 1000)
            self.progress.setValue(0)

    def toggle_log(self) -> None:
        sizes = self.outer_split.sizes()
        total = sum(sizes)
        self.outer_split.setSizes([total, 0] if sizes[1] > 0 else [total - 160, 160])
        self._update_log_button()

    def _update_log_button(self) -> None:
        shown = self.outer_split.sizes()[1] > 0
        text = self.tr_("log_hide" if shown else "log_show")
        n = self.log_panel.error_count
        if n and not shown:                        # 隠しているとき、警告・エラーが出たら、件数を出す
            text += f" ({n})"
        self.btn_log.setText(text)

    # ── 窓まわり ──
    def dragEnterEvent(self, e) -> None:
        if e.mimeData().hasUrls():
            e.acceptProposedAction()

    def dropEvent(self, e) -> None:
        paths = [u.toLocalFile() for u in e.mimeData().urls() if u.isLocalFile()]
        if paths:
            self.add_paths(paths)

    def confirm_unsaved(self, docs=None) -> bool:
        """保存していない字幕があれば、確かめる（続けてよければ True）。docs は、調べるファイル（なければ、一覧の全部）。"""
        unsaved = [d for d in (self.project.files if docs is None else docs) if d.sub is not None and d.sub.unsaved]
        if not unsaved:
            return True
        box = QMessageBox(self)
        box.setWindowTitle(self.tr_("rv_confirm_title"))
        box.setText(self.tr_("rv_confirm_ask"))
        save = box.addButton(self.tr_("rv_confirm_save"), QMessageBox.AcceptRole)
        discard = box.addButton(self.tr_("rv_confirm_discard"), QMessageBox.DestructiveRole)
        box.addButton(self.tr_("rv_confirm_cancel"), QMessageBox.RejectRole)
        box.exec()
        if box.clickedButton() is save:
            self.review.save_all()
            return not any(d.sub is not None and d.sub.unsaved for d in self.project.files)
        return box.clickedButton() is discard

    def close_without_asking(self) -> None:
        self._forced_close = True
        self.close()

    def confirm_busy(self) -> bool:
        """処理・書き直しの途中なら、止めて閉じてよいかを確かめる（閉じてよければ True）。"""
        if not (self.run.running or self.ctx.jobs.busy):
            return True
        box = QMessageBox(self)
        box.setWindowTitle(self.tr_("close_busy_title"))
        box.setText(self.tr_("close_busy_ask"))
        stop = box.addButton(self.tr_("close_busy_stop"), QMessageBox.DestructiveRole)
        box.addButton(self.tr_("rv_confirm_cancel"), QMessageBox.RejectRole)
        box.exec()
        return box.clickedButton() is stop

    def closeEvent(self, e) -> None:
        forced = getattr(self, "_forced_close", False)
        if not forced and not (self.confirm_busy() and self.confirm_unsaved()):
            e.ignore()
            return
        self.playback.close()
        self.run.stop()
        kill_running_children()             # 背景のスレッドは、閉じると捨てられる。auto-editor は別のプロセスなので、ここで止める
        self.exit_now()
        e.accept()

    def exit_now(self) -> None:
        """設定を保存して終了する。"""
        try:
            store = load_store()
            set_last_used(store, self.settings.to_dict())
            save_store(store)
        except Exception as exc:
            print(f"Error saving presets on close: {exc}")

    # ── 言語 ──
    def relabel(self) -> None:
        tr = self.tr_
        self.setWindowTitle(tr("title"))
        self.btn_open.setText(tr("btn_open"))
        self.act_media.setText(tr("menu_open_media"))
        self.act_folder.setText(tr("menu_open_folder"))
        self.btn_undo.setText(tr("ed_undo"))
        self.btn_redo.setText(tr("ed_redo"))
        self.btn_undo.setToolTip(tr("tip_ed_undo"))
        self.btn_redo.setToolTip(tr("tip_ed_redo"))
        self._update_history_buttons()
        self.act_media.setToolTip(tr("tip_open_media"))
        self.act_folder.setToolTip(tr("tip_open_folder"))
        self._update_start_label()
        self.btn_stop.setText(tr("btn_stop"))
        self.btn_updates.setText(tr("upd_btn"))
        self.btn_out_dir.setText(tr("btn_open_out_dir"))
        for w, key in ((self.btn_start, "tip_start"), (self.btn_stop, "tip_stop"), (self.btn_updates, "tip_updates"),
                       (self.lang_seg, "tip_lang"), (self.btn_open, "tip_pick"), (self.btn_out_dir, "tip_open_out")):
            w.setToolTip(tr(key))
        self.files.relabel()
        self.work.relabel()
        self.review.relabel()
        self.settings_panel.relabel()
        self.log_panel.relabel()
        self._update_log_button()
        self._update_state()

    # ── あとで足す画面 ──
    def open_polish(self) -> None:
        from snipsync.gui.dialogs import open_polish
        open_polish(self)

    def open_manual_list(self) -> None:
        from snipsync.gui.dialogs import open_manual_list
        open_manual_list(self)

    def open_updates(self) -> None:
        from snipsync.gui.dialogs import open_updates
        open_updates(self)

    def auto_check_updates(self) -> None:
        """起動時の自動確認（1 日に 1 回まで）。新しい版があるときだけ、確認画面を開く。通信できなくても何も出さない。"""
        from snipsync.core import updater
        from snipsync.gui.tasks import run_background
        from snipsync.gui.update_logic import collect
        state = updater.load_state()
        if not updater.check_due(state):
            return

        def work():
            found = collect(state, manual=False)
            state["last_check"] = time.time()
            updater.save_state(state)
            return found

        def done(found, error):
            dlg = getattr(self, "_update_dlg", None)
            if error is None and found.has_news and not self.run.running and not (dlg is not None and dlg.isVisible()):
                from snipsync.gui.dialogs import open_updates
                open_updates(self, found)

        run_background(self.ctx.gui, work, done)

    def _focus_idle(self) -> None:
        QTimer.singleShot(0, self.setFocus)


__all__ = ["MainWindow", "QIcon"]
