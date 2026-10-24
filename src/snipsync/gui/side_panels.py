"""左のファイル一覧と、ログの欄。"""
from __future__ import annotations

from datetime import datetime
from pathlib import Path

from PySide6.QtCore import QRectF, QSize, Qt, Signal
from PySide6.QtGui import (
    QColor,
    QFont,
    QStandardItem,
    QStandardItemModel,
    QTextCharFormat,
    QTextCursor,
)
from PySide6.QtWidgets import (
    QFileDialog,
    QFrame,
    QHBoxLayout,
    QListView,
    QPlainTextEdit,
    QStyle,
    QStyledItemDelegate,
    QVBoxLayout,
)

from snipsync.gui import theme as T
from snipsync.gui.project import FAILED, IDLE, PROCESSING, REVIEW, SAVED
from snipsync.gui.widgets.controls import button, caption, label

STATUS_COLOR = {PROCESSING: T.PENCIL, REVIEW: T.SPEED, SAVED: T.OK, FAILED: T.CUT, IDLE: T.DUST}


class FileDelegate(QStyledItemDelegate):
    """ファイル名と、状態（処理中・字幕あり・保存済み…）を、1 行に出す。"""

    def __init__(self, tr, parent=None):
        super().__init__(parent)
        self.tr_ = tr

    def sizeHint(self, option, index):
        return QSize(option.rect.width(), 44)

    def paint(self, p, option, index):
        p.save()
        sel = bool(option.state & QStyle.State_Selected)                  # 選択されている
        rect = QRectF(option.rect).adjusted(4, 2, -4, -2)
        if sel:
            p.setBrush(QColor(T.blend(T.PENCIL, T.PANEL, 0.22)))
            p.setPen(Qt.NoPen)
            p.drawRoundedRect(rect, T.R_CONTROL, T.R_CONTROL)
        elif option.state & QStyle.State_MouseOver:                         # マウスが乗っている
            p.setBrush(QColor(T.RAISED))
            p.setPen(Qt.NoPen)
            p.drawRoundedRect(rect, T.R_CONTROL, T.R_CONTROL)
        name, status = index.data(Qt.DisplayRole), index.data(Qt.UserRole)
        no = index.row() + 1
        f = QFont(T.Fonts.ui)
        f.setPixelSize(T.SIZE_BODY)
        p.setFont(f)
        p.setPen(QColor(T.DUST))
        p.drawText(rect.adjusted(8, 0, 0, 0), Qt.AlignVCenter | Qt.AlignLeft, str(no))
        p.setPen(QColor(T.CHALK))
        fm = p.fontMetrics()
        text = fm.elidedText(name, Qt.ElideMiddle, int(rect.width() - 36))
        top = rect.adjusted(30, 4, -6, -rect.height() / 2 + 2)
        p.drawText(top, Qt.AlignVCenter | Qt.AlignLeft, text)
        label_text = self.tr_("status_" + status)
        if label_text:
            f.setPixelSize(T.SIZE_CAPTION)
            p.setFont(f)
            p.setPen(QColor(STATUS_COLOR.get(status, T.DUST)))
            p.drawText(rect.adjusted(30, rect.height() / 2 - 2, -6, 0), Qt.AlignVCenter | Qt.AlignLeft, "● " + label_text)
        p.restore()


class FilesPanel(QFrame):
    addRequested = Signal()
    openRequested = Signal()

    def __init__(self, tr, project, can_edit=lambda: True):
        super().__init__()
        self.setObjectName("sidebar")
        self.tr_, self.project, self.can_edit = tr, project, can_edit
        self.setMinimumWidth(170)
        lay = QVBoxLayout(self)
        lay.setContentsMargins(10, 10, 10, 10)
        lay.setSpacing(8)
        self.title = label("", "title")
        lay.addWidget(self.title)
        head = QHBoxLayout()
        head.setSpacing(4)
        self.btn_add = button("", "")
        self.btn_add.clicked.connect(self.addRequested)
        self.btn_remove = button("", "ghost")
        self.btn_remove.clicked.connect(lambda: project.remove(project.index) if self.can_edit() else None)
        head.addWidget(self.btn_add)
        head.addWidget(self.btn_remove)
        head.addStretch(1)
        lay.addLayout(head)
        self.model = QStandardItemModel(self)
        self.view = QListView()
        self.view.setModel(self.model)
        self.view.setItemDelegate(FileDelegate(tr, self.view))
        self.view.setMouseTracking(True)
        self.view.setEditTriggers(QListView.NoEditTriggers)
        self.view.setSelectionMode(QListView.SingleSelection)
        self.view.setStyleSheet("QListView { background: transparent; border: 0; }")
        self.view.clicked.connect(lambda i: project.select(i.row()))
        lay.addWidget(self.view, 1)
        self.hint = caption("")
        self.hint.setAlignment(Qt.AlignCenter)
        self.hint.mousePressEvent = lambda _e: self.openRequested.emit()
        self.hint.setCursor(Qt.PointingHandCursor)
        lay.addWidget(self.hint)
        project.filesChanged.connect(self.refresh)
        project.currentChanged.connect(lambda _d: self._sync_selection())
        project.docChanged.connect(lambda _d, what: self.refresh() if what == "status" else None)
        self.relabel()

    def relabel(self) -> None:
        self.title.setText(self.tr_("files_title"))
        self.btn_add.setText(self.tr_("files_add"))
        self.btn_add.setToolTip(self.tr_("tip_files_add"))
        self.btn_remove.setText(self.tr_("files_remove"))
        self.btn_remove.setToolTip(self.tr_("tip_clear"))
        self.hint.setText(self.tr_("files_hint"))
        self.refresh()

    def refresh(self) -> None:
        self.model.clear()
        for doc in self.project.files:
            item = QStandardItem(doc.name)
            item.setData(doc.status, Qt.UserRole)
            item.setToolTip(doc.path)
            self.model.appendRow(item)
        self.hint.setVisible(not self.project.files)
        self.btn_remove.setEnabled(bool(self.project.files))
        self._sync_selection()

    def _sync_selection(self) -> None:
        if 0 <= self.project.index < self.model.rowCount():
            self.view.setCurrentIndex(self.model.index(self.project.index, 0))


class LogPanel(QFrame):
    """ログ。種類（info / success / error / warn / muted）で色を変える。"""

    cleared = Signal()

    def __init__(self, tr, version_text: str, output_dir_fn):
        super().__init__()
        self.setObjectName("root")
        self.tr_, self.version_text, self.output_dir_fn = tr, version_text, output_dir_fn
        self.error_count = 0
        lay = QVBoxLayout(self)
        lay.setContentsMargins(0, 0, 0, 0)
        lay.setSpacing(4)
        head = QHBoxLayout()
        self.title = label("", "dust")
        head.addWidget(self.title, 1)
        self.btn_save = button("", "ghost")
        self.btn_save.clicked.connect(self.save)
        self.btn_clear = button("", "ghost")
        self.btn_clear.clicked.connect(self.clear)
        head.addWidget(self.btn_save)
        head.addWidget(self.btn_clear)
        lay.addLayout(head)
        self.text = QPlainTextEdit()
        self.text.setObjectName("log")
        self.text.setReadOnly(True)
        self.text.setLineWrapMode(QPlainTextEdit.LineWrapMode.WidgetWidth)
        f = QFont(T.Fonts.literal)
        f.setPixelSize(T.SIZE_CAPTION)
        self.text.setFont(f)
        self.text.setMinimumHeight(40)
        lay.addWidget(self.text, 1)
        self._colors = {"info": T.SPEED, "success": T.OK, "error": T.CUT, "warn": T.WARN, "muted": T.DUST}
        self.relabel()

    def relabel(self) -> None:
        self.title.setText(self.tr_("log_header"))
        self.btn_save.setText(self.tr_("btn_log_save"))
        self.btn_clear.setText(self.tr_("btn_log_clear"))
        self.btn_clear.setToolTip(self.tr_("tip_log_clear"))

    def append(self, msg: str, tag: str = "") -> None:
        cur = self.text.textCursor()
        sb = self.text.verticalScrollBar()
        at_end = sb.value() >= sb.maximum() - 4
        cur.movePosition(QTextCursor.End)
        fmt = QTextCharFormat()
        if tag in self._colors:
            fmt.setForeground(QColor(self._colors[tag]))
        else:
            fmt.setForeground(QColor(T.CHALK))
        if cur.position() > 0:
            cur.insertBlock()
        cur.insertText(msg, fmt)
        if tag in ("error", "warn"):
            self.error_count += 1
        if at_end:
            sb.setValue(sb.maximum())

    def plain(self) -> str:
        return self.text.toPlainText().strip("\n")

    def clear(self) -> None:
        self.text.clear()
        self.error_count = 0
        self.cleared.emit()

    def save(self) -> None:
        """画面のログを、テキストファイルに書き出す（先頭に、版と日時を付ける。不具合の連絡に、そのまま添えられるように）。"""
        text = self.plain()
        if not text.strip():
            self.append(self.tr_("log_save_empty"), "muted")
            return
        stamp = datetime.now()
        start = self.output_dir_fn()
        path, _ = QFileDialog.getSaveFileName(
            self, self.tr_("log_save_title"), str(Path(start) / f"snipsync_log_{stamp:%Y%m%d_%H%M%S}.txt") if start
            else f"snipsync_log_{stamp:%Y%m%d_%H%M%S}.txt", "Text (*.txt);;All files (*.*)")
        if not path:
            return
        try:
            Path(path).write_text(f"SnipSync {self.version_text}  {stamp:%Y-%m-%d %H:%M:%S}\n\n{text}\n", encoding="utf-8-sig")
        except OSError as exc:
            self.append(self.tr_("log_save_failed", exc), "error")
            return
        self.append(self.tr_("log_saved", path), "muted")
