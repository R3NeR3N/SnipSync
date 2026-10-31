"""字幕の欄: 表・選んだ字幕の編集・話者・書き出しの確認・保存。波形と同じ窓の中にある。

いまのファイル（Project.current）の字幕（FileDoc.sub）を見せる。手動のカット・倍速を変えると、時刻は、そのまま付け直される。
"""
from __future__ import annotations

from bisect import bisect_right

from PySide6.QtCore import QAbstractTableModel, QModelIndex, QPointF, QRect, Qt, QTimer, Signal
from PySide6.QtGui import (
    QAction,
    QBrush,
    QColor,
    QFont,
    QKeySequence,
    QPainter,
    QPalette,
    QPolygonF,
    QShortcut,
)
from PySide6.QtWidgets import (
    QApplication,
    QComboBox,
    QFileDialog,
    QFrame,
    QHBoxLayout,
    QHeaderView,
    QLineEdit,
    QMenu,
    QMessageBox,
    QPlainTextEdit,
    QStackedLayout,
    QStackedWidget,
    QStyle,
    QStyledItemDelegate,
    QStyleOptionViewItem,
    QTableView,
    QVBoxLayout,
    QWidget,
)

from snipsync.core.speaker_cleanup import count_after, plan_sandwiched, plan_small_speakers
from snipsync.gui import theme as T
from snipsync.gui.document import DEFAULT_CUT_MARGIN
from snipsync.gui.fmt import hms
from snipsync.gui.widgets.controls import Segmented, Switch, button, caption, label

_NO_PARENT = QModelIndex()
MAX_SPEAKERS = 6
SMALL_SPEAKER_SECONDS = 30      # 話者の自動整理の初期値: 発話の合計がこれに満たない話者を、近い話者へ寄せる
SANDWICHED_CHARS = 10           # 同: 前後を同じ話者に挟まれた、これ以下の字数の発言を寄せる
SPEAKER_TARGETS = 30            # 「まとめる」先の候補は、よく話した順の上位だけ
SUBTITLE_KEYS = ("srt", "model", "snap_srt", "line_chars", "diarize", "speakers", "hotwords", "punctuate",
                 "language", "multilingual")        # 字幕の中身を決める設定。変えたら、字幕を作り直さないと、反映されない


class CueModel(QAbstractTableModel):
    """字幕の表（時刻・話者・本文）。中身は、字幕の編集（CueEditor）そのもの。"""

    def __init__(self, tr):
        super().__init__()
        self.tr_ = tr
        self.sub = None
        self._mono = QFont(T.Fonts.mono)
        self._mono.setPixelSize(T.SIZE_BODY)
        self.playing = -1                 # いま再生している字幕の行（なければ -1）
        self._spans = None                # 各字幕の、元の動画の時刻（開始・終了）。再生位置から、行を探すのに使う

    def set_sub(self, sub) -> None:
        self.beginResetModel()
        self.sub, self.playing, self._spans = sub, -1, None
        self.endResetModel()

    def reset(self) -> None:
        self.beginResetModel()
        self.playing, self._spans = -1, None
        self.endResetModel()

    def refresh(self) -> None:
        self._spans = None
        n = self.rowCount()
        if n:
            self.dataChanged.emit(self.index(0, 0), self.index(n - 1, 2))

    def row_at_source(self, t: float) -> int:
        """元の動画の時刻 t に、声が出ている字幕の行（なければ -1）。"""
        if self.sub is None:
            return -1
        if self._spans is None:
            bands = self.sub.source_bands()
            self._spans = ([b[0] for b in bands], [b[1] for b in bands])
        starts, ends = self._spans
        i = bisect_right(starts, t) - 1
        return i if 0 <= i < len(ends) and t < ends[i] else -1

    def set_playing(self, row: int) -> None:
        if row == self.playing:
            return
        old, self.playing = self.playing, row
        for r in (old, row):
            if 0 <= r < self.rowCount():
                self.dataChanged.emit(self.index(r, 0), self.index(r, 2))

    def rowCount(self, parent=_NO_PARENT) -> int:
        return len(self.sub.editor) if self.sub is not None and not parent.isValid() else 0

    def columnCount(self, parent=_NO_PARENT) -> int:
        return 3

    def speaker_name(self, speaker) -> str:
        if speaker is None:
            return ""
        return self.sub.editor.speaker_name(speaker, self.tr_("ed_speaker_n", speaker + 1))

    def data(self, index, role=Qt.DisplayRole):
        if self.sub is None or not index.isValid():
            return None
        ed, i, col = self.sub.editor, index.row(), index.column()
        c = ed.cue(i)
        if role == Qt.DisplayRole:
            return (hms(c.start), self.speaker_name(c.speaker), c.text.replace("\n", " "))[col]
        if role == Qt.BackgroundRole and c.speaker is not None:
            return QBrush(QColor(T.blend(T.SPEAKERS[c.speaker % len(T.SPEAKERS)], T.WELL, T.SPEAKER_TINT)))
        if role == Qt.ForegroundRole:
            if ed.is_changed(i):
                return QBrush(QColor(T.PENCIL))
            if col == 1 and c.speaker is not None:
                return QBrush(QColor(T.SPEAKERS[c.speaker % len(T.SPEAKERS)]))
        if role == Qt.UserRole:                                       # 話者の色（表の左端の帯）
            return T.SPEAKERS[c.speaker % len(T.SPEAKERS)] if c.speaker is not None else None
        if role == Qt.FontRole and col == 0:
            return self._mono
        if role == Qt.ToolTipRole and col == 0:
            return self.tr_("ed_time_note")
        return None

    def headerData(self, section, orientation, role=Qt.DisplayRole):
        if orientation == Qt.Horizontal and role == Qt.DisplayRole:
            return (self.tr_("ed_col_time"), self.tr_("ed_col_speaker"), self.tr_("ed_col_text"))[section]
        return None


class CueDelegate(QStyledItemDelegate):
    """字幕の表の 1 行を描く。選んでいる行は、フォーカスが外れても、同じ濃さの地・太字・左の黄色い線で見える。
    いま再生している行は、時刻の横に三角を付ける。"""

    def paint(self, painter, option, index):
        selected = bool(option.state & QStyle.State_Selected)
        playing = index.row() == getattr(index.model(), "playing", -1)
        opt = QStyleOptionViewItem(option)
        self.initStyleOption(opt, index)
        opt.state &= ~(QStyle.State_Selected | QStyle.State_HasFocus)
        if selected:
            painter.fillRect(option.rect, QColor(T.SELECT))
            opt.backgroundBrush = QBrush(Qt.NoBrush)
            opt.palette.setColor(QPalette.Text, QColor(T.CHALK))
            opt.palette.setColor(QPalette.WindowText, QColor(T.CHALK))
            opt.font.setBold(True)
        super().paint(painter, opt, index)
        if index.column() == 0:
            if selected:
                painter.fillRect(QRect(option.rect.left(), option.rect.top(), 4, option.rect.height()), QColor(T.PENCIL))
            else:
                color = index.data(Qt.UserRole)
                if color:
                    painter.fillRect(QRect(option.rect.left(), option.rect.top(), 4, option.rect.height()), QColor(color))
            if playing:
                cx, cy = option.rect.right() - 14, option.rect.center().y()
                painter.save()
                painter.setRenderHint(QPainter.Antialiasing, True)
                painter.setPen(Qt.NoPen)
                painter.setBrush(QColor(T.CHALK if selected else T.PENCIL))
                painter.drawPolygon(QPolygonF([QPointF(cx - 4, cy - 6), QPointF(cx - 4, cy + 6), QPointF(cx + 6, cy)]))
                painter.restore()


class ReviewPanel(QFrame):
    polishRequested = Signal()
    historyChanged = Signal()               # 元に戻す・やり直すの、できる・できないが変わったかもしれない

    def __init__(self, ctx):
        super().__init__()
        self.setObjectName("panel")
        self.ctx = ctx
        self.tr_, self.project, self.saver = ctx.tr, ctx.project, ctx.saver
        self.model = CueModel(self.tr_)
        self._sels: list[int] = []
        self._sel: int | None = None
        self._loading = False
        self._status_timer = QTimer(self)
        self._status_timer.setSingleShot(True)
        self._status_timer.timeout.connect(lambda: self.status.setText(""))
        self._preview_timer = QTimer(self)
        self._preview_timer.setSingleShot(True)
        self._preview_timer.timeout.connect(self._show_text_view)
        self._build()
        self._bind_keys()
        ctx.project.currentChanged.connect(lambda _d: self.set_doc(self.project.current))
        ctx.project.docChanged.connect(self._on_doc_changed)
        ctx.saver.message.connect(self.flash)
        ctx.playback.positionChanged.connect(self._on_play_position)
        ctx.history.applied.connect(self._on_history)
        ctx.settings.changed.connect(lambda _n: self._update_stale())
        self.relabel()
        self.set_doc(self.project.current)

    # ── 組み立て ──
    @property
    def doc(self):
        return self.project.current

    @property
    def sub(self):
        d = self.doc
        return d.sub if d is not None else None

    def _build(self) -> None:
        outer = QVBoxLayout(self)
        outer.setContentsMargins(12, 8, 12, 10)
        outer.setSpacing(6)

        head = QHBoxLayout()
        head.setSpacing(6)
        self.tabs = Segmented(self._tab_options())
        self.tabs.changed.connect(self._on_tab)
        head.addWidget(self.tabs)
        self.count_lbl = caption("")
        self.count_lbl.setWordWrap(False)
        head.addWidget(self.count_lbl)
        self.dirty_lbl = label("", "warn")
        head.addWidget(self.dirty_lbl)
        self.status = caption("")
        self.status.setWordWrap(False)
        head.addWidget(self.status, 1)
        self.btn_keys, self.btn_polish = button("", "ghost"), button("", "ghost")
        self.btn_keys.clicked.connect(self._show_keys)
        self.btn_polish.clicked.connect(self.polishRequested)
        for b in (self.btn_keys, self.btn_polish):
            head.addWidget(b)
        outer.addLayout(head)
        self.stale_lbl = label("", "warn")                 # 設定を変えたあとの案内（字幕には、まだ反映されていない）
        self.stale_lbl.setWordWrap(True)
        self.stale_lbl.hide()
        outer.addWidget(self.stale_lbl)

        self.stack = QStackedWidget()
        self.stack.addWidget(self._build_edit_page())
        self.stack.addWidget(self._build_speaker_page())
        self.stack.addWidget(self._build_text_page())
        self.body = QStackedLayout()
        self.empty_lbl = label("", "dust")
        self.empty_lbl.setAlignment(Qt.AlignCenter)
        self.empty_lbl.setWordWrap(True)
        self.body.addWidget(self.empty_lbl)
        self.body.addWidget(self.stack)
        outer.addLayout(self.body, 1)

        foot = QHBoxLayout()
        foot.setSpacing(10)
        self.sw_ts = Switch()
        self.sw_sp = Switch()
        self.sw_rd = Switch()
        self.sw_ts.setChecked(self.saver.view.timestamps)
        self.sw_sp.setChecked(self.saver.view.speaker_names)
        self.sw_rd.setChecked(self.saver.view.reading)
        self.sw_ts.toggled.connect(lambda v: self._set_view(timestamps=v))
        self.sw_sp.toggled.connect(lambda v: self._set_view(speaker_names=v))
        self.sw_rd.toggled.connect(lambda v: self._set_view(reading=v))
        for w in (self.sw_ts, self.sw_sp, self.sw_rd):
            foot.addWidget(w)
        foot.addStretch(1)
        self.btn_save = button("", "primary")
        self.btn_save.clicked.connect(self.save)
        self.btn_more = button("", "")
        menu = QMenu(self)
        menu.setToolTipsVisible(True)
        self.act_copy, self.act_save_as, self.act_save_all = QAction(self), QAction(self), QAction(self)
        self.act_copy.triggered.connect(self.copy)
        self.act_save_as.triggered.connect(self.save_as)
        self.act_save_all.triggered.connect(self.save_all)
        for a in (self.act_copy, self.act_save_as, self.act_save_all):
            menu.addAction(a)
        self.btn_more.setMenu(menu)
        foot.addWidget(self.btn_more)
        foot.addWidget(self.btn_save)
        outer.addLayout(foot)

    def _tab_options(self) -> dict:
        return {"edit": self.tr_("rv_tab_subs"), "speakers": self.tr_("rv_tab_speakers"), "text": self.tr_("rv_tab_text")}

    # ── 字幕の表と、選んだ字幕の編集 ──
    def _build_edit_page(self) -> QWidget:
        page = QWidget()
        lay = QVBoxLayout(page)
        lay.setContentsMargins(0, 0, 0, 0)
        lay.setSpacing(8)
        self.table = QTableView()
        self.table.setModel(self.model)
        self.table.setItemDelegate(CueDelegate(self.table))
        self.table.setSelectionBehavior(QTableView.SelectRows)
        self.table.setSelectionMode(QTableView.ExtendedSelection)
        self.table.setEditTriggers(QTableView.NoEditTriggers)
        self.table.setShowGrid(False)
        self.table.setWordWrap(False)
        self.table.setMouseTracking(True)
        self.table.verticalHeader().hide()
        self.table.verticalHeader().setDefaultSectionSize(30)
        hh = self.table.horizontalHeader()
        hh.setHighlightSections(False)
        hh.setSectionResizeMode(0, QHeaderView.Fixed)
        hh.setSectionResizeMode(1, QHeaderView.Fixed)
        hh.setStretchLastSection(True)
        self.table.setColumnWidth(0, 96)
        self.table.setColumnWidth(1, 110)
        self.table.selectionModel().selectionChanged.connect(lambda *_: self._on_select())
        self.table.clicked.connect(self._on_table_click)
        self.table.entered.connect(lambda i: self.table.viewport().setCursor(Qt.PointingHandCursor if i.column() == 0 else Qt.ArrowCursor))
        self.table.setMinimumHeight(70)
        lay.addWidget(self.table, 1)

        self.detail = QFrame()
        self.detail.setObjectName("well")
        dl = QVBoxLayout(self.detail)
        dl.setContentsMargins(12, 8, 12, 10)
        dl.setSpacing(6)
        row = QHBoxLayout()
        self.detail_title = label("", "title")
        self.detail_time = label("", "mono")
        self.detail_time.setCursor(Qt.PointingHandCursor)
        self.detail_time.mousePressEvent = lambda _e: self._play_selected()
        row.addWidget(self.detail_title)
        row.addWidget(self.detail_time)
        row.addStretch(1)
        self.time_note = caption("")
        self.time_note.setWordWrap(False)
        row.addWidget(self.time_note)
        dl.addLayout(row)
        self.text = QPlainTextEdit()
        self.text.setUndoRedoEnabled(False)          # 元に戻すは、字幕の編集（CueEditor）の 1 本に統一する
        self.text.setFixedHeight(54)
        self.text.textChanged.connect(self._on_text_changed)
        dl.addWidget(self.text)
        tools = QHBoxLayout()
        tools.setSpacing(6)
        self.speaker_lbl, self.name_lbl = label("", "dust"), label("", "dust")
        self.speaker_combo = QComboBox()
        self.speaker_combo.setMinimumWidth(110)
        self.speaker_combo.activated.connect(self._on_speaker)
        self.name_edit = QLineEdit()
        self.name_edit.setFixedWidth(110)
        self.name_edit.editingFinished.connect(self._on_rename)
        tools.addWidget(self.speaker_lbl)
        tools.addWidget(self.speaker_combo)
        tools.addWidget(self.name_lbl)
        tools.addWidget(self.name_edit)
        tools.addSpacing(8)
        self.btn_revert, self.btn_split = button("", ""), button("", "")
        self.btn_merge, self.btn_delete = button("", ""), button("", "danger")
        self.btn_revert.clicked.connect(self.revert)
        self.btn_split.clicked.connect(self.split)
        self.btn_merge.clicked.connect(self.merge)
        self.btn_delete.clicked.connect(self.delete)
        for b in (self.btn_revert, self.btn_split, self.btn_merge):
            tools.addWidget(b)
        tools.addStretch(1)
        tools.addWidget(self.btn_delete)
        dl.addLayout(tools)
        cut = QHBoxLayout()
        cut.setSpacing(6)
        self.cut_switch = Switch()
        self.cut_switch.toggled.connect(lambda _v: self._update_cut_info())
        self.cut_margin_lbl, self.cut_margin_unit = label("", "dust"), label("", "dust")
        self.cut_margin = QLineEdit(str(DEFAULT_CUT_MARGIN))
        self.cut_margin.setFixedWidth(52)
        self.cut_margin.setAlignment(Qt.AlignRight)
        self.cut_info = caption("")
        for w in (self.cut_switch, self.cut_margin_lbl, self.cut_margin, self.cut_margin_unit, self.cut_info):
            cut.addWidget(w)
        cut.addStretch(1)
        dl.addLayout(cut)
        lay.addWidget(self.detail)
        return page

    # ── 話者の一覧 ──
    def _build_speaker_page(self) -> QWidget:
        page = QWidget()
        lay = QVBoxLayout(page)
        lay.setContentsMargins(0, 0, 0, 0)
        lay.setSpacing(8)
        self.spk_note = caption("")
        lay.addWidget(self.spk_note)
        self.spk_model = QAbstractTableModelStub(self)
        self.spk_table = QTableView()
        self.spk_table.setModel(self.spk_model)
        self.spk_table.setItemDelegate(CueDelegate(self.spk_table))      # 選んでいる行は、字幕の表と同じ見え方（濃い地・太字・左の帯）
        self.spk_table.setSelectionBehavior(QTableView.SelectRows)
        self.spk_table.setSelectionMode(QTableView.ExtendedSelection)
        self.spk_table.setEditTriggers(QTableView.NoEditTriggers)
        self.spk_table.setShowGrid(False)
        self.spk_table.verticalHeader().hide()
        self.spk_table.verticalHeader().setDefaultSectionSize(30)
        self.spk_table.horizontalHeader().setHighlightSections(False)
        self.spk_table.horizontalHeader().setStretchLastSection(False)
        self.spk_table.horizontalHeader().setSectionResizeMode(0, QHeaderView.Stretch)
        self.spk_table.selectionModel().selectionChanged.connect(lambda *_: self._spk_selection_changed())
        self.spk_table.setMinimumHeight(100)
        lay.addWidget(self.spk_table, 1)

        panel = QFrame()
        panel.setObjectName("well")
        pl = QVBoxLayout(panel)
        pl.setContentsMargins(12, 8, 12, 10)
        pl.setSpacing(8)
        r1 = QHBoxLayout()
        self.btn_spk_listen = button("", "")
        self.btn_spk_listen.clicked.connect(self._spk_listen)
        self.spk_name_lbl = label("", "dust")
        self.spk_name = QLineEdit()
        self.spk_name.setFixedWidth(130)
        self.spk_name.returnPressed.connect(self._spk_rename)
        self.btn_spk_rename = button("", "")
        self.btn_spk_rename.clicked.connect(self._spk_rename)
        for w in (self.btn_spk_listen, self.spk_name_lbl, self.spk_name, self.btn_spk_rename):
            r1.addWidget(w)
        r1.addStretch(1)
        pl.addLayout(r1)
        r2 = QHBoxLayout()
        self.spk_merge_a = label("", "dust")
        self.spk_target = QComboBox()
        self.spk_target.setMinimumWidth(180)
        self.btn_spk_merge = button("", "primary")
        self.btn_spk_merge.clicked.connect(self._spk_merge)
        for w in (self.spk_merge_a, self.spk_target, self.btn_spk_merge):
            r2.addWidget(w)
        r2.addStretch(1)
        pl.addLayout(r2)
        r3 = QHBoxLayout()
        self.spk_small_a, self.spk_small_b = label("", "dust"), label("", "dust")
        self.spk_min = QLineEdit(str(SMALL_SPEAKER_SECONDS))
        self.spk_min.setFixedWidth(56)
        self.btn_spk_small = button("", "")
        self.btn_spk_small.clicked.connect(self._spk_small)
        for w in (self.spk_small_a, self.spk_min, self.spk_small_b, self.btn_spk_small):
            r3.addWidget(w)
        r3.addStretch(1)
        pl.addLayout(r3)
        r4 = QHBoxLayout()
        self.spk_sand_a, self.spk_sand_b = label("", "dust"), label("", "dust")
        self.spk_chars = QLineEdit(str(SANDWICHED_CHARS))
        self.spk_chars.setFixedWidth(56)
        self.btn_spk_sand = button("", "")
        self.btn_spk_sand.clicked.connect(self._spk_sandwiched)
        for w in (self.spk_sand_a, self.spk_chars, self.spk_sand_b, self.btn_spk_sand):
            r4.addWidget(w)
        r4.addStretch(1)
        pl.addLayout(r4)
        r5 = QHBoxLayout()
        self.btn_spk_renum = button("", "")
        self.btn_spk_renum.clicked.connect(self._spk_renumber)
        r5.addWidget(self.btn_spk_renum)
        r5.addStretch(1)
        pl.addLayout(r5)
        lay.addWidget(panel)
        self._spk_targets: dict = {}
        return page

    # ── 書き出しの確認 ──
    def _build_text_page(self) -> QWidget:
        page = QWidget()
        lay = QVBoxLayout(page)
        lay.setContentsMargins(0, 0, 0, 0)
        lay.setSpacing(6)
        row = QHBoxLayout()
        self.fmt = Segmented({"srt": ".srt", "txt": ".txt", "md": ".md"})
        self.fmt.changed.connect(lambda _k: self._show_text_view())
        row.addWidget(self.fmt)
        self.preview_note = caption("")
        row.addWidget(self.preview_note, 1)
        lay.addLayout(row)
        self.preview_text = QPlainTextEdit()
        self.preview_text.setReadOnly(True)
        f = QFont(T.Fonts.mono)
        f.setPixelSize(T.SIZE_BODY)
        self.preview_text.setFont(f)
        lay.addWidget(self.preview_text, 1)
        return page

    # ── 状態の反映 ──
    def set_doc(self, doc) -> None:
        sub = doc.sub if doc is not None else None
        self.model.set_sub(sub)
        self._sels, self._sel = [], None
        has = sub is not None and sub.has_cues
        self.body.setCurrentIndex(1 if has else 0)
        self._update_empty()
        if has:
            self.table.selectRow(0)
        self._load_detail()
        self._update_chrome()
        self._show_view()

    def _update_empty(self) -> None:
        """字幕が無いときの案内。言語を切り替えたときも、これで書き直す。"""
        doc, sub = self.doc, self.sub
        if doc is not None and sub is None and doc.status == "idle":
            key = "rv_empty_file"
        elif doc is None or doc.status in ("idle", "queued", "processing") and sub is None:
            key = "rv_empty"
        else:
            key = "ed_empty"
        self.empty_lbl.setText(self.tr_(key))

    def _update_stale(self) -> None:
        """字幕を作ったときと、字幕の中身を決める設定が違うとき、「作り直さないと、反映されない」と知らせる。"""
        sub, s = self.sub, self.ctx.settings.to_dict()
        old = sub.settings if sub is not None else {}
        changed = [k for k in SUBTITLE_KEYS if k in old and k in s and old[k] != s[k]]
        if changed and sub is not None and sub.has_cues:
            names = " / ".join(self.tr_("stale_" + k) for k in changed)
            self.stale_lbl.setText(self.tr_("rv_stale", names))
            self.stale_lbl.show()
        else:
            self.stale_lbl.hide()

    def _on_play_position(self, source_sec: float, _edited: float) -> None:
        """再生している字幕の行に、印を付ける。再生中は、見える所へ、表を動かす。"""
        if self.sub is None or not self.sub.has_cues:
            return
        row = self.model.row_at_source(source_sec)
        if row != self.model.playing:
            self.model.set_playing(row)
            if row >= 0 and self.ctx.playback.playing and self.stack.currentIndex() == 0:
                self.table.scrollTo(self.model.index(row, 0), QTableView.EnsureVisible)

    def _on_doc_changed(self, doc, what) -> None:
        if doc is not self.doc:
            return
        if what == "subs":
            self.set_doc(doc)
        elif what == "saved":
            self.model.refresh()
            self._update_chrome()
        elif what == "manual":
            self._apply_manual(doc)
        elif what == "status":
            self._update_chrome()

    def _apply_manual(self, doc) -> None:
        """窓が一つなので、手動のカット・倍速が変わったら、この表の時刻を、そのまま付け直す。"""
        sub = doc.sub
        if sub is None:
            return
        out = sub.manual_changed(doc.manual)
        if out.reason:
            if getattr(sub, "_warned", None) != out.reason:
                sub._warned = out.reason
                self.flash(self.tr_(out.reason))
            return
        if not out.applied:
            return
        keep = self._sel
        self.model.reset()
        if len(sub.editor):
            self.table.selectRow(min(keep or 0, len(sub.editor) - 1))
        self._load_detail()
        self._update_chrome()
        self._show_view()
        doc.changed.emit("subs_times")
        text = self.tr_("ed_retimed")
        self.flash(text + (" " + self.tr_("ed_retimed_dropped", out.dropped) if out.dropped else ""))

    def _update_chrome(self) -> None:
        sub, doc = self.sub, self.doc
        has = sub is not None and sub.has_cues
        n = len(sub.editor) if sub is not None else 0
        self.count_lbl.setText(self.tr_("ed_count", n) if has else "")
        self.dirty_lbl.setText((self.tr_("ed_pending") if sub.pending else self.tr_("ed_dirty")) if has and sub.unsaved else "")
        self.historyChanged.emit()
        for w in (self.btn_save, self.btn_more, self.btn_polish):
            w.setEnabled(has)
        self.btn_save.setEnabled(has and sub.unsaved or has and not sub.paths)
        unsaved_docs = [d for d in self.project.files if d.sub is not None and d.sub.unsaved]
        self.act_save_all.setEnabled(bool(unsaved_docs))
        self.sw_sp.setEnabled(bool(has and sub.editor.speakers()))
        self._update_cut_info()
        self._update_stale()
        if has and sub.paths and not self.status.text():
            self.status.setText(self.tr_("ed_dest", ", ".join(p.name for p in sub.paths.values())))
        self.tabs.setEnabled(True)
        if doc is not None:
            pass

    def flash(self, message: str) -> None:
        self.status.setText(message)
        self._status_timer.start(6000)

    def _on_tab(self, key: str) -> None:
        self._show_view()

    def _show_view(self) -> None:
        key = self.tabs.key()
        if self.sub is None:
            return
        if key == "edit":
            self.stack.setCurrentIndex(0)
        elif key == "speakers":
            self.stack.setCurrentIndex(1)
            self._fill_speakers()
        else:
            self.stack.setCurrentIndex(2)
            self._show_text_view()
        on = key == "text"
        self.sw_ts.setEnabled(on and self.fmt.key() in ("txt", "md"))
        self.sw_rd.setEnabled(on and self.fmt.key() in ("txt", "md"))

    def _show_text_view(self) -> None:
        sub = self.sub
        if sub is None or self.stack.currentIndex() != 2:
            return
        fmt = self.fmt.key()
        text = sub.render(fmt, self.saver.view, self.ctx.settings.line_chars, self.tr_.lang) if sub.has_cues else self.tr_("ed_empty")
        self.preview_text.setPlainText(text)
        self.sw_ts.setEnabled(fmt in ("txt", "md"))
        self.sw_rd.setEnabled(fmt in ("txt", "md"))

    def _set_view(self, **kw) -> None:
        for k, v in kw.items():
            setattr(self.saver.view, k, v)
        self._preview_timer.start(80)

    # ── 選択と編集 ──
    def _on_select(self) -> None:
        sub = self.sub
        if sub is None:
            return
        sels = sorted({i.row() for i in self.table.selectionModel().selectedRows()})
        if sels == self._sels:
            return
        sub.editor.end_typing()                       # 別の字幕へ移ったら、文字入力のまとまりはここで区切る
        self._sels = sels
        self._sel = sels[0] if len(sels) == 1 else None
        sub.selected = list(sels)
        self._load_detail()
        if self.doc is not None:
            self.doc.changed.emit("selection")

    def select_row(self, row: int) -> None:
        if self.sub is not None and 0 <= row < len(self.sub.editor):
            self.tabs.set_key("edit")
            self._show_view()
            self.table.selectRow(row)
            self.table.scrollTo(self.model.index(row, 0))

    def _on_table_click(self, index) -> None:
        if index.column() == 0 and not (QApplication.keyboardModifiers() & (Qt.ShiftModifier | Qt.ControlModifier)):
            self._play_cue(index.row())

    def _play_selected(self) -> None:
        if self._sel is not None:
            self._play_cue(self._sel)

    def _play_cue(self, i: int) -> None:
        """字幕の頭から再生する。字幕のタイムラインで、元の動画の時刻にしてから移る（本体のプレビューの区間に左右されない）。"""
        sub, pb = self.sub, self.ctx.playback
        if sub is None:
            return
        if not pb.available:
            self.flash(self.tr_("tr_unavailable"))
            return
        if not pb.ready:
            self.flash(self.tr_("ed_play_not_ready"))
            return
        start = sub.editor.cue(i).start
        src = sub.source_of(start)
        if src is not None:
            pb.play_from_source(src)
        else:
            pb.play_from_edited(start)

    def _speaker_values(self) -> list[str]:
        sub = self.sub
        top = max([MAX_SPEAKERS, *(sp + 1 for sp in sub.editor.speakers())])
        return [self.tr_("ed_speaker_none")] + [self.model.speaker_name(i) or self.tr_("ed_speaker_n", i + 1) for i in range(top)]

    def _shared_speaker(self):
        """選んでいる字幕の話者が全部同じならその番号。違う・話者なしなら None。"""
        found = {self.sub.editor.cue(i).speaker for i in self._sels}
        return found.pop() if len(found) == 1 else None

    def _load_detail(self) -> None:
        sub = self.sub
        self._loading = True
        n = len(self._sels)
        single = self._sel is not None
        has = sub is not None and sub.has_cues
        self.text.setEnabled(single)
        if single:
            c = sub.editor.cue(self._sel)
            self.text.setPlainText(c.text)
            self.detail_title.setText(self.tr_("ed_detail"))
            self.detail_time.setText(f"{hms(c.start)} – {hms(c.end)}")
        elif n > 1:
            self.text.clear()
            self.detail_title.setText(self.tr_("ed_detail_multi", n))
            self.detail_time.setText(self.tr_("ed_multi_note"))
        else:
            self.text.clear()
            self.detail_title.setText(self.tr_("ed_detail"))
            self.detail_time.setText(self.tr_("ed_detail_none"))
        self.speaker_combo.blockSignals(True)
        self.speaker_combo.clear()
        if has:
            self.speaker_combo.addItems(self._speaker_values())
            self.speaker_combo.setEnabled(bool(n))
            if n and len({sub.editor.cue(i).speaker for i in self._sels}) > 1:
                self.speaker_combo.setCurrentIndex(-1)
                self.speaker_combo.setPlaceholderText(self.tr_("ed_speaker_mixed"))
            elif n:
                shared = self._shared_speaker()
                self.speaker_combo.setCurrentIndex(0 if shared is None else shared + 1)
        else:
            self.speaker_combo.setEnabled(False)
        self.speaker_combo.blockSignals(False)
        spk = self._shared_speaker() if has and self._sels else None
        self.name_edit.setEnabled(spk is not None)
        self.name_edit.setPlaceholderText(self.model.speaker_name(spk) if spk is not None else self.tr_("ed_name_placeholder"))
        self.name_edit.setText(sub.editor.names.get(spk, "") if spk is not None else "")
        self.btn_split.setEnabled(single)
        self.btn_delete.setEnabled(n > 0)
        self.btn_merge.setEnabled(n > 1 or (single and self._sel < len(sub.editor) - 1))
        self.btn_revert.setEnabled(single and sub.editor.is_changed(self._sel))
        self.detail_time.setCursor(Qt.PointingHandCursor if single else Qt.ArrowCursor)
        self._loading = False

    def _on_text_changed(self) -> None:
        if self._loading or self._sel is None or self.sub is None:
            return
        if self.sub.editor.set_text(self._sel, self.text.toPlainText()):
            self.model.refresh()
            self.btn_revert.setEnabled(self.sub.editor.is_changed(self._sel))
            self._after_edit(select=False)

    def _after_edit(self, select: bool = True) -> None:
        self._update_chrome()
        if self.doc is not None:
            self.doc.changed.emit("subs_text")          # 波形の字幕の帯・状態の表示を、更新する
        if self.stack.currentIndex() == 2:
            self._preview_timer.start(80)

    def _on_speaker(self, index: int) -> None:
        sub = self.sub
        if not self._sels or sub is None:
            return
        if sub.editor.set_speakers(self._sels, None if index == 0 else index - 1):
            self.model.refresh()
            self._load_detail()
            self._after_edit()

    def _on_rename(self) -> None:
        """話者名の欄の確定。その話者のすべての字幕の表示と、書き出しの名前が変わる。"""
        sub = self.sub
        if self._loading or not self._sels or sub is None:
            return
        spk = self._shared_speaker()
        if spk is None:
            return
        if sub.editor.rename_speaker(spk, self.name_edit.text()):
            self.model.refresh()
            self._load_detail()
            self._after_edit()
            self._show_view()

    def _reload(self, select: int | None = None) -> None:
        """件数が変わった（分割・結合・削除・元に戻す）。表を作り直して、select 番目を選ぶ。"""
        sub = self.sub
        self.model.reset()
        self._sels, self._sel = [], None
        n = len(sub.editor)
        self.body.setCurrentIndex(1 if n else 0)
        if n:
            self.table.selectRow(min(max(select if select is not None else 0, 0), n - 1))
            self.table.scrollTo(self.model.index(min(max(select or 0, 0), n - 1), 0))
        else:
            self.empty_lbl.setText(self.tr_("ed_empty"))
        self._load_detail()
        self._after_edit()
        self._show_view()

    def revert(self) -> None:
        """この字幕を取り込んだときの状態へ。結合・分割したものは、元の字幕に戻る（件数が変わる）。"""
        if self._sel is not None and self.sub.editor.revert(self._sel):
            self._reload(self._sel)

    def undo(self) -> None:
        """直前の操作を取り消す（字幕の編集も、手動のカット・倍速も、新しいほうから）。"""
        self.ctx.history.undo()

    def redo(self) -> None:
        self.ctx.history.redo()

    def _on_history(self, doc, kind: str) -> None:
        """元に戻した・やり直した。字幕の編集なら、表を描き直す（手動の区間の変更は、波形と字幕の付け直しが、別に受け取る）。"""
        if doc is not self.doc:
            return
        if kind == "subs":
            self._reload(self._sels[0] if self._sels else None)
            self._sync_cuts()
        else:
            self.historyChanged.emit()

    def split(self) -> None:
        """カーソル位置で2件に分け、あとの方を選ぶ（続けて、その先で分けられる）。"""
        if self._sel is None:
            return
        offset = self.text.textCursor().position()
        if self.sub.editor.split(self._sel, offset):
            self._reload(self._sel + 1)
            self._focus_text("start")

    def merge(self) -> None:
        """1 件選んでいれば、次の字幕と結合し、つなぎ目にカーソルを置く（続けて、さらに次と結合できる）。
        複数選んでいれば、続いている字幕を、続きごとに 1 件にする。"""
        if self.sub is None:
            return
        if len(self._sels) > 1:
            first = self._sels[0]
            if self.sub.editor.merge_runs(self._sels):
                self._reload(first)
            else:
                self.flash(self.tr_("ed_merge_apart"))
        elif self._sel is not None:
            joint = len(self.sub.editor.cue(self._sel).text)
            if self.sub.editor.merge_next(self._sel):
                self._reload(self._sel)
                self._focus_text(joint)

    def delete(self) -> None:
        """選んでいる字幕を消す（複数でも、まとめて）。「映像・音声もカットする」がオンなら、その区間（前後に余白つき）に、カットの印も付ける。"""
        sub = self.sub
        if sub is None or not self._sels:
            return
        picked = list(self._sels)
        ranges = []
        if self._cut_wanted():
            ranges = [r for r in (sub.cut_range(i, self._cut_margin()) for i in picked) if r is not None]
        if sub.editor.delete_many(picked, ranges):
            self._reload(picked[0])
            self._sync_cuts()
            self._focus_text("start")

    def _focus_text(self, at="end") -> None:
        if self._sel is None:
            return
        self.text.setFocus()
        cur = self.text.textCursor()
        if at == "start":
            cur.setPosition(0)
        elif at == "end":
            cur.movePosition(cur.MoveOperation.End)
        else:
            cur.setPosition(min(int(at), len(self.text.toPlainText())))
        self.text.setTextCursor(cur)

    def _set_speaker_key(self, number: int) -> None:
        """Ctrl+1〜9 で話者 N に、Ctrl+0 でなしにする（選んでいる字幕すべて）。"""
        sub = self.sub
        if self._sels and sub is not None and sub.editor.set_speakers(self._sels, None if number == 0 else number - 1):
            self.model.refresh()
            self._load_detail()
            self._after_edit()

    def _move_row(self, delta: int) -> None:
        sub = self.sub
        n = len(sub.editor) if sub else 0
        if not n:
            return
        base = self._sels[0] if self._sels else -1
        self.table.selectRow(min(max(base + delta, 0), n - 1))
        self._focus_text("end")

    # ── 字幕を消すと同時に、映像・音声もカットする ──
    def _cut_margin(self) -> float:
        try:
            return min(max(float(self.cut_margin.text().strip()), 0.0), 2.0)
        except ValueError:
            return DEFAULT_CUT_MARGIN

    def _cut_wanted(self) -> bool:
        sub = self.sub
        return sub is not None and sub.can_cut() and self.cut_switch.isChecked()

    def _update_cut_info(self) -> None:
        sub = self.sub
        can = sub is not None and sub.can_cut()
        for w in (self.cut_switch, self.cut_margin):
            w.setEnabled(bool(can))
        cuts = sub.editor.cuts if sub is not None else []
        if not can:
            note = self.tr_("ed_cut_unavailable") if sub is not None else ""
        elif cuts:
            note = self.tr_("ed_cut_pending", len(cuts), f"{sum(b - a for a, b in cuts):.1f}")
        else:
            note = ""
        self.cut_info.setText(note)

    def _sync_cuts(self) -> None:
        """カットの印を、波形（本体のプレビュー）へ知らせる。同じ窓の中なので、そのまま出る。"""
        doc, sub = self.doc, self.sub
        if doc is None or sub is None:
            return
        new = [(float(a), float(b)) for a, b in sub.editor.cuts] if sub.can_cut() else []
        if new != doc.subtitle_cuts:
            doc.subtitle_cuts = new
            self.ctx.preview.mark_stale()
        self._update_cut_info()

    # ── 保存・コピー ──
    def _confirm_cut(self, plan: dict) -> bool:
        key = "ed_cut_confirm_overwrite" if plan["overwrite"] else "ed_cut_confirm_new"
        return QMessageBox.question(self, self.tr_("ed_cut_confirm_title"),
                                    self.tr_(key, plan["count"], f"{plan['saved']:.1f}", plan["name"])) == QMessageBox.Yes

    def save(self) -> bool:
        doc = self.doc
        if doc is None or doc.sub is None or not doc.sub.has_cues:
            return False
        if not doc.sub.paths:
            return self.save_as()
        ok = self.saver.save(doc, self._confirm_cut)
        if ok:
            self._after_saved()
        return ok

    def save_as(self) -> bool:
        doc, sub = self.doc, self.sub
        if doc is None or sub is None or not sub.has_cues:
            return False
        ext = self.fmt.key() if self.fmt.key() in ("txt", "md", "srt") else "srt"
        filters = ";;".join(f".{e} (*.{e})" for e in ([ext] + [x for x in ("srt", "txt", "md") if x != ext]))
        start = str(next(iter(sub.paths.values())).parent / f"{sub.stem or 'subtitles'}.{ext}") if sub.paths else f"{sub.stem or 'subtitles'}.{ext}"
        path, _ = QFileDialog.getSaveFileName(self, self.tr_("ed_save_as"), start, filters)
        if not path:
            return False
        ok = self.saver.save_as(doc, path, self._confirm_cut)
        if ok:
            self._after_saved()
        return ok

    def save_all(self) -> None:
        for d in list(self.project.files):
            if d.sub is not None and d.sub.unsaved and d.sub.paths:
                self.saver.save(d, self._confirm_cut)
        self._after_saved()

    def _after_saved(self) -> None:
        self._sync_cuts()
        self.model.refresh()
        self._update_chrome()

    def copy(self) -> None:
        sub = self.sub
        if sub is None:
            return
        key = self.fmt.key() if self.tabs.key() == "text" else "txt"
        QApplication.clipboard().setText(sub.render(key, self.saver.view, self.ctx.settings.line_chars, self.tr_.lang))
        self.flash(self.tr_("ed_copied"))

    # ── 話者の一覧 ──
    def _fill_speakers(self) -> None:
        sub = self.sub
        if sub is None:
            return
        stats = sub.editor.speaker_stats()
        total = sum(s.seconds for s in stats) or 1.0
        keep = set(self._spk_selected())
        rows = []
        for st in stats:
            rows.append((st.speaker, self.model.speaker_name(st.speaker), hms(st.seconds), str(st.cues), f"{st.seconds / total * 100:.1f}%"))
        self.spk_model.set_rows(rows, (self.tr_("ed_col_speaker"), self.tr_("ed_spk_col_time"), self.tr_("ed_spk_col_cues"),
                                       self.tr_("ed_spk_col_share")))
        hh = self.spk_table.horizontalHeader()
        for col, width in ((1, 110), (2, 90), (3, 90)):
            hh.setSectionResizeMode(col, QHeaderView.Fixed)
            self.spk_table.setColumnWidth(col, width)
        for r, row in enumerate(rows):
            if row[0] in keep:
                self.spk_table.selectRow(r) if not self.spk_table.selectionModel().isRowSelected(r) else None
        self.spk_note.setText(self.tr_("ed_spk_note" if stats else "ed_spk_empty"))
        top = stats[:SPEAKER_TARGETS]
        names = [self.model.speaker_name(s.speaker) for s in top]
        self._spk_targets = {}
        self.spk_target.clear()
        for st, name in zip(top, names, strict=True):
            lab = name if names.count(name) == 1 else f"{name} ({st.speaker + 1})"
            self._spk_targets[lab] = st.speaker
            self.spk_target.addItem(lab)
        self._spk_selection_changed()

    def _spk_selected(self) -> list[int]:
        return [self.spk_model.rows[i.row()][0] for i in self.spk_table.selectionModel().selectedRows()]

    def _spk_selection_changed(self) -> None:
        sel = self._spk_selected()
        one = len(sel) == 1
        self.btn_spk_listen.setEnabled(bool(sel))
        self.btn_spk_rename.setEnabled(one)
        self.btn_spk_merge.setEnabled(bool(sel))
        if one and self.sub is not None:
            self.spk_name.setText(self.sub.editor.names.get(sel[0], ""))
        elif not sel:
            self.spk_name.setText("")

    def _spk_listen(self) -> None:
        """選んだ話者の、いちばん長い字幕を、プレビューで再生する（誰の声かを確かめる）。"""
        sel = set(self._spk_selected())
        for st in self.sub.editor.speaker_stats():
            if st.speaker in sel:
                self._play_cue(st.longest)
                return

    def _after_speaker_change(self) -> None:
        self.model.refresh()
        self._load_detail()
        self._after_edit()
        self._show_view()

    def _spk_rename(self) -> None:
        sel = self._spk_selected()
        if len(sel) == 1 and self.sub.editor.rename_speaker(sel[0], self.spk_name.text()):
            self._after_speaker_change()

    def _spk_merge(self) -> None:
        sel = self._spk_selected()
        target = self._spk_targets.get(self.spk_target.currentText())
        if not sel:
            self.flash(self.tr_("ed_spk_pick"))
            return
        if target is None:
            return
        before = len(self.sub.editor.speakers())
        if self.sub.editor.merge_speakers(sel, target):
            self._after_speaker_change()
            self.flash(self.tr_("ed_spk_merged", before, len(self.sub.editor.speakers())))

    @staticmethod
    def _number(edit: QLineEdit, default, cast=float):
        try:
            value = cast(edit.text().strip())
        except ValueError:
            return default
        return value if value >= 0 else default

    def _apply_plan(self, plan: dict) -> None:
        """計画を見せて、よければ適用する（話者のラベルの数と、変わる字幕の数を、先に知らせる）。"""
        if not plan:
            self.flash(self.tr_("ed_spk_nothing"))
            return
        cues = self.sub.editor.cues
        before, after = len(self.sub.editor.speakers()), count_after(cues, plan)
        if QMessageBox.question(self, self.tr_("ed_spk_confirm_title"),
                                self.tr_("ed_spk_confirm", before, after, len(plan))) != QMessageBox.Yes:
            return
        if self.sub.editor.reassign(plan):
            self._after_speaker_change()
            self.flash(self.tr_("ed_spk_merged", before, after))

    def _spk_small(self) -> None:
        self._apply_plan(plan_small_speakers(self.sub.editor.cues, self._number(self.spk_min, SMALL_SPEAKER_SECONDS)))

    def _spk_sandwiched(self) -> None:
        self._apply_plan(plan_sandwiched(self.sub.editor.cues, self._number(self.spk_chars, SANDWICHED_CHARS, int)))

    def _spk_renumber(self) -> None:
        if self.sub.editor.renumber_speakers():
            self._after_speaker_change()
            self.flash(self.tr_("ed_spk_renumbered"))

    # ── キー操作 ──
    def _bind_keys(self) -> None:
        def add(seq, fn):
            sc = QShortcut(QKeySequence(seq), self)
            sc.setContext(Qt.WidgetWithChildrenShortcut)
            sc.activated.connect(fn)
            return sc
        add("Ctrl+J", self.merge)
        add("Ctrl+D", self.delete)
        add("Delete", self.delete)                      # DaVinci Resolve と同じ。文字を打っているときは、文字の削除に使われる
        add("Backspace", self.delete)
        add("Ctrl+\\", self.split)                      # Resolve の「クリップを分割」。日本語配列の「¥」キーも
        add("Ctrl+¥", self.split)
        add("Ctrl+R", self.revert)
        add("Alt+Up", lambda: self._move_row(-1))
        add("Alt+Down", lambda: self._move_row(1))
        add("Ctrl+A", lambda: self.table.selectAll() if self.stack.currentIndex() == 0 else None)
        for n in range(10):
            add(f"Ctrl+{n}", lambda n=n: self._set_speaker_key(n))

    def _show_keys(self) -> None:
        rows = [("Space", "sc_play_toggle"), ("L", "sc_play"), ("K", "sc_pause"), ("↑", "sc_cut_prev"), ("↓", "sc_cut_next"),
                ("Ctrl+\\ / Ctrl+Enter", "sc_split"), ("Ctrl+J", "sc_merge"), ("Ctrl+D / Delete", "sc_delete"),
                ("Ctrl+R", "sc_revert"), ("Alt+↑", "sc_prev"), ("Alt+↓", "sc_next"), ("Ctrl+1 – 9", "sc_speaker"),
                ("Ctrl+0", "sc_speaker_none"), ("Ctrl+Z", "sc_undo"), ("Ctrl+Shift+Z / Ctrl+Y", "sc_redo"),
                ("Ctrl+S", "sc_save"), ("Ctrl+I / Ctrl+O", "sc_open"), ("Ctrl+A", "sc_select_all")]
        text = "\n".join(f"{k:<24}{self.tr_(v)}" for k, v in rows) + "\n\n" + self.tr_("sc_note")
        box = QMessageBox(self)
        box.setWindowTitle(self.tr_("sc_title"))
        box.setText(text)
        box.exec()

    # ── 言語 ──
    def relabel(self) -> None:
        tr = self.tr_
        self.tabs.relabel(self._tab_options())
        self.btn_keys.setText(tr("ed_keys"))
        self.btn_polish.setText(tr("ed_polish"))
        self.act_copy.setText(tr("rv_copy"))
        self.act_save_as.setText(tr("rv_save_as"))
        self.act_save_all.setText(tr("rv_save_all"))
        self.btn_more.setText(tr("rv_more"))
        self.act_copy.setToolTip(tr("tip_ed_copy"))
        self.act_save_as.setToolTip(tr("tip_ed_save_as"))
        self.btn_save.setText(tr("rv_save"))
        self.sw_ts.setText(tr("ed_timestamps"))
        self.sw_sp.setText(tr("ed_speaker_names"))
        self.sw_rd.setText(tr("ed_reading"))
        self.time_note.setText(tr("ed_time_note"))
        self.speaker_lbl.setText(tr("ed_speaker"))
        self.name_lbl.setText(tr("ed_name"))
        self.btn_revert.setText(tr("ed_revert"))
        self.btn_split.setText(tr("ed_split"))
        self.btn_merge.setText(tr("ed_merge"))
        self.btn_delete.setText(tr("ed_delete"))
        self.btn_split.setToolTip(tr("ed_split_hint"))
        self.cut_switch.setText(tr("ed_cut_with_delete"))
        self.cut_margin_lbl.setText(tr("ed_cut_margin"))
        self.cut_margin_unit.setText(tr("ed_cut_margin_unit"))
        self.preview_note.setText(tr("ed_preview_note"))
        for w, key in ((self.btn_spk_listen, "ed_spk_listen"), (self.btn_spk_rename, "ed_spk_rename"), (self.spk_name_lbl, "ed_name"),
                       (self.spk_merge_a, "ed_spk_merge_a"), (self.btn_spk_merge, "ed_spk_merge"), (self.spk_small_a, "ed_spk_small_a"),
                       (self.spk_small_b, "ed_spk_small_b"), (self.btn_spk_small, "ed_spk_apply"), (self.spk_sand_a, "ed_spk_sand_a"),
                       (self.spk_sand_b, "ed_spk_sand_b"), (self.btn_spk_sand, "ed_spk_apply"), (self.btn_spk_renum, "ed_spk_renumber")):
            w.setText(tr(key))
        for w, key in ((self.btn_keys, "tip_ed_keys"),
                       (self.text, "tip_ed_text"), (self.speaker_combo, "tip_ed_speaker"),
                       (self.btn_revert, "tip_ed_revert"), (self.btn_merge, "tip_ed_merge"), (self.btn_delete, "tip_ed_delete"),
                       (self.cut_switch, "tip_ed_cut"), (self.btn_polish, "tip_ed_polish"), (self.tabs, "tip_ed_view"),
                       (self.sw_ts, "tip_ed_timestamps"), (self.sw_sp, "tip_ed_speaker_names"), (self.sw_rd, "tip_ed_reading"),
                       (self.btn_save, "tip_ed_save"), (self.detail_time, "tip_ed_time"),
                       (self.name_edit, "tip_ed_name"), (self.spk_name, "tip_ed_name"),
                       (self.btn_spk_listen, "tip_ed_spk_listen"), (self.btn_spk_merge, "tip_ed_spk_merge"),
                       (self.btn_spk_small, "tip_ed_spk_small"), (self.btn_spk_sand, "tip_ed_spk_sand"),
                       (self.btn_spk_renum, "tip_ed_spk_renumber")):
            w.setToolTip(tr(key))
        self.model.reset() if self.sub is not None else None
        self._update_empty()
        self._load_detail()
        self._update_chrome()
        self._show_view()


class QAbstractTableModelStub(QAbstractTableModel):
    """話者の一覧の表（話者・発話時間・件数・割合）。"""

    def __init__(self, owner):
        super().__init__()
        self.owner = owner
        self.rows: list = []
        self.headers: tuple = ()

    def set_rows(self, rows, headers) -> None:
        self.beginResetModel()
        self.rows, self.headers = rows, headers
        self.endResetModel()

    def rowCount(self, parent=_NO_PARENT) -> int:
        return 0 if parent.isValid() else len(self.rows)

    def columnCount(self, parent=_NO_PARENT) -> int:
        return 4

    def data(self, index, role=Qt.DisplayRole):
        if not index.isValid():
            return None
        row = self.rows[index.row()]
        if role == Qt.DisplayRole:
            return row[index.column() + 1]
        if role == Qt.TextAlignmentRole and index.column() > 0:
            return int(Qt.AlignRight | Qt.AlignVCenter)
        if role == Qt.BackgroundRole:
            return QBrush(QColor(T.blend(T.SPEAKERS[row[0] % len(T.SPEAKERS)], T.WELL, T.SPEAKER_TINT)))
        if role == Qt.UserRole:                                       # 話者の色（表の左端の帯）
            return T.SPEAKERS[row[0] % len(T.SPEAKERS)]
        if role == Qt.ForegroundRole and index.column() == 0:
            return QBrush(QColor(T.SPEAKERS[row[0] % len(T.SPEAKERS)]))
        return None

    def headerData(self, section, orientation, role=Qt.DisplayRole):
        if orientation == Qt.Horizontal and role == Qt.DisplayRole and section < len(self.headers):
            return self.headers[section]
        return None
