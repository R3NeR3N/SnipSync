"""作業の中心: 波形（カットマップ）・拡大の操作・再生・手動のカット・倍速・長さの表示。

どの部品も、いま選んでいるファイル（Project.current）の状態を見せる。窓は一つなので、ここで手動の区間を変えると、
字幕の表（同じ窓の中）の時刻も、そのまま付け直される（MainWindow が、結びつける）。
"""
from __future__ import annotations

from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import (
    QComboBox,
    QFrame,
    QHBoxLayout,
    QLineEdit,
    QScrollBar,
    QVBoxLayout,
    QWidget,
)

from snipsync.core.manualcuts import CUT, SPEED, ManualEdit, format_precise, normalize, parse_time
from snipsync.core.player import RATES
from snipsync.gui import theme as T
from snipsync.gui.fmt import fmt_time, fmt_time_step
from snipsync.gui.widgets.controls import button, caption, label
from snipsync.gui.widgets.waveform import GAINS, MIN_VIEW, Waveform


class Legend(QWidget):
    def __init__(self, tr):
        super().__init__()
        self.tr_ = tr
        lay = QHBoxLayout(self)
        lay.setContentsMargins(0, 0, 0, 0)
        lay.setSpacing(12)
        self._labels = []
        for key, color in (("legend_keep", T.KEEP), ("legend_cut", T.CUT), ("legend_speed", T.SPEED)):
            lb = label("", "dust")
            lb.setProperty("legend", key)
            lb.setTextFormat(Qt.RichText)
            self._labels.append((lb, key, color))
            lay.addWidget(lb)
        self.relabel()

    def relabel(self) -> None:
        for lb, key, color in self._labels:
            lb.setText(f'<span style="color:{color}">■</span> {self.tr_(key)}')


class WorkPanel(QFrame):
    manualRequested = Signal()          # 「手動の編集 N 件…」を押した
    openRequested = Signal()            # 空の枠を押した（ファイルを選ぶ）

    def __init__(self, tr, project, settings, preview, playback, log):
        super().__init__()
        self.setObjectName("well")
        self.tr_, self.project, self.settings, self.preview, self.playback, self.log = tr, project, settings, preview, playback, log
        self._zoom_state = None
        root = QVBoxLayout(self)
        root.setContentsMargins(14, 10, 14, 10)
        root.setSpacing(10)

        # 見出しは、ファイル名
        head = QHBoxLayout()
        head.setSpacing(12)
        self.name_lbl = label("", "title")
        head.addWidget(self.name_lbl)
        self.stats_time = label("", "title")
        self.stats_time.setProperty("role", "mono")
        self.stats_time.setStyleSheet(f"font-size: {T.SIZE_TITLE}px;")
        self.stats_text = caption("")
        self.stats_text.setWordWrap(False)
        head.addWidget(self.stats_time)
        head.addWidget(self.stats_text)
        head.addStretch(1)
        self.busy_lbl = label("", "warn")
        head.addWidget(self.busy_lbl)
        self.legend = Legend(self.tr_)
        head.addWidget(self.legend)
        self.btn_preview = button("", "")
        self.btn_preview.clicked.connect(self.preview.run)
        head.addWidget(self.btn_preview)
        root.addLayout(head)

        self.wave = Waveform(tr)
        self.wave.detail_fn = preview.detail
        self.wave.emptyClicked.connect(self.openRequested)
        self.wave.seekRequested.connect(playback.seek_source)
        self.wave.selectionChanged.connect(self._on_select)
        self.wave.viewChanged.connect(self._sync_zoom)
        root.addWidget(self.wave, 1)
        root.addLayout(self._zoom_bar())
        root.addLayout(self._transport())
        root.addLayout(self._manual_bar())

        preview.stateChanged.connect(self.refresh)
        preview.updated.connect(self._on_updated)
        playback.stateChanged.connect(self._update_transport)
        playback.positionChanged.connect(self._on_position)
        playback.jumped.connect(self.wave.resume_follow)
        project.currentChanged.connect(lambda _d: self._on_current())
        project.docChanged.connect(self._on_doc_changed)
        self.relabel()
        self._on_current()

    # ── 組み立て ──
    def _zoom_bar(self):
        row = QHBoxLayout()
        row.setSpacing(4)
        self.zoom_time_lbl, self.zoom_amp_lbl = label("", "dust"), label("", "dust")
        self.btn_zoom_out, self.btn_zoom_in = button("−", "ghost"), button("+", "ghost")
        self.btn_zoom_all = button("", "ghost")
        self.btn_amp_down, self.btn_amp_up = button("−", "ghost"), button("+", "ghost")
        self.btn_amp_reset = button("", "ghost")
        for b in (self.btn_zoom_out, self.btn_zoom_in, self.btn_amp_down, self.btn_amp_up):
            b.setFixedWidth(30)
        self.btn_zoom_out.clicked.connect(lambda: self.wave.zoom_time(1.5))
        self.btn_zoom_in.clicked.connect(lambda: self.wave.zoom_time(1 / 1.5))
        self.btn_zoom_all.clicked.connect(self.wave.zoom_all)
        self.btn_amp_down.clicked.connect(lambda: self.wave.zoom_gain(-1))
        self.btn_amp_up.clicked.connect(lambda: self.wave.zoom_gain(1))
        self.btn_amp_reset.clicked.connect(self.wave.reset_gain)
        for w in (self.zoom_time_lbl, self.btn_zoom_out, self.btn_zoom_in, self.btn_zoom_all):
            row.addWidget(w)
        row.addSpacing(12)
        for w in (self.zoom_amp_lbl, self.btn_amp_down, self.btn_amp_up, self.btn_amp_reset):
            row.addWidget(w)
        self.zoom_scroll = QScrollBar(Qt.Horizontal)
        self.zoom_scroll.setMinimumWidth(80)
        self.zoom_scroll.valueChanged.connect(self._on_scroll)
        row.addWidget(self.zoom_scroll, 1)
        self.zoom_info = caption("")
        self.zoom_info.setWordWrap(False)
        row.addWidget(self.zoom_info)
        for b, tip in ((self.btn_zoom_out, "tip_zoom_out"), (self.btn_zoom_in, "tip_zoom_in"), (self.btn_zoom_all, "tip_zoom_all"),
                       (self.btn_amp_down, "tip_amp_down"), (self.btn_amp_up, "tip_amp_up"), (self.btn_amp_reset, "tip_amp_reset")):
            b.setProperty("tipkey", tip)
        return row

    def _transport(self):
        row = QHBoxLayout()
        row.setSpacing(8)
        self.note = caption("")
        if not self.playback.available:
            row.addWidget(self.note, 1)
            return row
        self.btn_prev, self.btn_play, self.btn_next = button("", ""), button("", ""), button("", "")
        self.btn_play.setMinimumWidth(96)
        self.btn_prev.clicked.connect(self.playback.prev_cut)
        self.btn_play.clicked.connect(self.playback.toggle)
        self.btn_next.clicked.connect(self.playback.next_cut)
        for b, tip in ((self.btn_prev, "tip_prev"), (self.btn_play, "tip_play"), (self.btn_next, "tip_next")):
            b.setProperty("tipkey", tip)
            row.addWidget(b)
        self.clock = label("", "mono")
        self.clock.setProperty("tipkey", "tip_play_time")
        self.clock.setMinimumWidth(210)
        row.addSpacing(8)
        row.addWidget(self.clock)
        row.addStretch(1)
        self.rate_lbl = label("", "dust")
        row.addWidget(self.rate_lbl)
        self.rate = QComboBox()
        for r in RATES:
            self.rate.addItem(f"{r:g}×", r)
        self.rate.setCurrentIndex(RATES.index(1.0))
        self.rate.activated.connect(lambda i: self.playback.set_rate(float(self.rate.itemData(i))))
        self.playback.rateChanged.connect(lambda r: self.rate.setCurrentIndex(max(self.rate.findData(r), 0)))   # L・J のキーで変わったとき
        self.rate.setProperty("tipkey", "tip_speed")
        row.addWidget(self.rate)
        return row

    def _manual_bar(self):
        row = QHBoxLayout()
        row.setSpacing(6)
        self.manual_hint = caption("")
        self.manual_hint.setWordWrap(False)
        self.btn_man_num = button("", "ghost")
        self.btn_man_num.clicked.connect(self._numeric_start)
        self.man_from, self.man_to = label("", "dust"), label("", "dust")
        self.man_start, self.man_end = QLineEdit(), QLineEdit()
        for e in (self.man_start, self.man_end):
            e.setFixedWidth(110)
            e.setAlignment(Qt.AlignCenter)
            e.editingFinished.connect(self._commit_entries)
        self.man_len = caption("")
        self.man_len.setWordWrap(False)
        self.btn_man_cut, self.btn_man_speed = button("", ""), button("", "")
        self.btn_man_cut.clicked.connect(lambda: self.add_manual(CUT))
        self.btn_man_speed.clicked.connect(lambda: self.add_manual(SPEED))
        self.btn_man_unsel = button("", "ghost")
        self.btn_man_unsel.clicked.connect(self._clear_selection)
        self.btn_man_list = button("", "ghost")
        self.btn_man_list.clicked.connect(self.manualRequested)
        self._man_idle = [self.manual_hint, self.btn_man_num]
        self._man_sel = [self.man_from, self.man_start, self.man_to, self.man_end, self.man_len, self.btn_man_cut,
                         self.btn_man_speed, self.btn_man_unsel]
        for w in (*self._man_idle, *self._man_sel):
            row.addWidget(w)
        row.addStretch(1)
        row.addWidget(self.btn_man_list)
        return row

    # ── 手動のカット・倍速 ──
    @property
    def doc(self):
        return self.project.current

    def _speed(self) -> float:
        return max(1.1, min(100.0, float(self.settings.speed)))

    def _on_select(self, sel) -> None:
        """波形をドラッグして区間を選んだ。短すぎる選択は、誤操作として外す。"""
        if sel is not None and sel[1] - sel[0] < 0.2:
            self.wave.set_selection(None)
        self._update_manual()

    def _clear_selection(self) -> None:
        self.wave.set_selection(None)
        self._update_manual()

    def _numeric_start(self) -> None:
        """「数値で指定」: 再生位置（無ければ、いま見ている範囲の左端）から 5 秒の区間を作り、数値の欄を出す。"""
        dur = self.wave.duration
        if not self.wave.has_data or dur <= 0:
            return
        pos = self.playback.source_position
        start = pos if pos is not None else self.wave.view()[0]
        start = min(max(0.0, start), max(0.0, dur - 0.5))
        self.wave.set_selection((start, min(dur, start + 5.0)))
        self._update_manual()
        self.man_start.setFocus()

    def _fill_entries(self, sel) -> None:
        if sel:
            self.man_start.setText(format_precise(sel[0]))
            self.man_end.setText(format_precise(sel[1]))
            self.man_len.setText(self.tr_("manual_sel", f"{sel[1] - sel[0]:.3f}"))

    def _commit_entries(self) -> None:
        """数値の欄の確定（Enter か、欄を出たとき）。読めない・順序が逆の値は、直前の区間に戻す。"""
        sel = self.wave.selection
        if not sel:
            return
        s, e = parse_time(self.man_start.text()), parse_time(self.man_end.text())
        dur = self.wave.duration
        if s is None or e is None or e - s < 0.05 or s >= dur:
            self.log(self.tr_("manual_bad_time"), "warn")
            self._fill_entries(sel)
            return
        new = (s, min(e, dur))
        if new != sel:
            self.wave.set_selection(new)
            a, b = self.wave.view()
            if self.wave.zoomed and not (a <= new[0] <= b and a <= new[1] <= b):
                self.wave.center_on((new[0] + new[1]) / 2)
        self._fill_entries(new)

    def _update_manual(self) -> None:
        sel = self.wave.selection
        for w in self._man_idle:
            w.setVisible(not sel)
        for w in self._man_sel:
            w.setVisible(bool(sel))
        if sel:
            self._fill_entries(sel)
            self.btn_man_cut.setText(self.tr_("manual_cut"))
            self.btn_man_speed.setText(self.tr_("manual_speed", f"{self._speed():g}"))
        else:
            self.btn_man_num.setEnabled(self.wave.has_data)
        doc = self.doc
        n = len(doc.manual) if doc else 0
        self.btn_man_list.setVisible(n > 0)
        self.btn_man_list.setText(self.tr_("manual_list", n))
        self.btn_man_list.setToolTip(self.tr_("tip_manual_list"))

    def add_manual(self, action: str) -> None:
        sel, doc = self.wave.selection, self.doc
        if not sel or doc is None:
            return
        doc.change_manual(normalize([*doc.manual, ManualEdit(sel[0], sel[1], action, self._speed())]))
        self.wave.set_selection(None)
        self._manual_changed(doc)

    def remove_manual(self, edit: ManualEdit) -> None:
        doc = self.doc
        if doc is not None:
            doc.change_manual([e for e in doc.manual if e != edit])
            self._manual_changed(doc)

    def clear_manual(self) -> None:
        doc = self.doc
        if doc is not None:
            doc.change_manual([])
            self._manual_changed(doc)

    def on_history(self, doc, kind: str) -> None:
        """元に戻す・やり直すで、手動の区間が変わった。波形・字幕の時刻を、その区間に合わせる。"""
        if kind == "manual":
            self.wave.set_selection(None)
            self._manual_changed(doc)

    def _manual_changed(self, doc) -> None:
        self._update_manual()
        self.preview.mark_stale()                  # 手動の区間を重ねて、カットマップと再生を、少し待って自動で更新する
        self.log(self.tr_("log_manual_changed", len(doc.manual)), "muted")
        doc.changed.emit("manual")                 # 開いている字幕の時刻も、同じ区間へ付け直される（MainWindow）

    # ── 状態の表示 ──
    def _on_current(self) -> None:
        doc = self.doc
        self.wave.set_selection(None)
        self.wave.set_playhead(None)
        if doc is None:
            self.wave.set_empty()
        elif doc.preview is not None:
            self._show_preview(doc)
        else:
            self.wave.set_busy()
        self.refresh()

    def _on_updated(self, doc) -> None:
        if doc is not self.doc:
            return
        if doc.preview is not None:
            self._show_preview(doc)
        elif doc.preview_error:
            self.wave.set_error(doc.preview_error)
        self.refresh()

    def _show_preview(self, doc) -> None:
        r = doc.preview
        self.wave.set_data(r.peaks, r.regions, r.duration)
        self.wave.set_stale(self.preview.stale)

    def _on_doc_changed(self, doc, what) -> None:
        if doc is self.doc and what in ("subs", "status", "subs_times", "subs_text", "selection", "saved"):
            self.update_cues()

    def update_cues(self) -> None:
        """字幕の帯を、波形に出す（字幕の時刻は、編集後の時間なので、元の時刻へ直して）。"""
        doc = self.doc
        sub = getattr(doc, "sub", None) if doc else None
        self.wave.set_cues(sub.source_bands(sub.selected) if sub is not None else [])

    def refresh(self) -> None:
        doc = self.doc
        self.wave.set_stale(self.preview.stale and self.wave.has_data)
        if doc is None:
            self.name_lbl.setText(self.tr_("file_none"))
            self.name_lbl.setStyleSheet(f"color: {T.DUST};")
        else:
            self.name_lbl.setText(doc.name)
            self.name_lbl.setStyleSheet("")
        has = doc is not None
        has_data = self.wave.has_data
        self.btn_preview.setEnabled(has and not self.preview.busy)
        self.btn_preview.setText(self.tr_("btn_preview_again" if has_data else "btn_preview"))
        self.btn_preview.setToolTip(self.tr_("tip_preview"))
        self.legend.setVisible(has_data)
        stats = doc.preview.stats if has and doc.preview is not None else None
        if has_data and stats:
            self.stats_time.setText(f"{fmt_time(stats['original'])} → {fmt_time(stats['result'])}")
            self.stats_text.setText(self.tr_("stats_line", stats["saved_pct"], stats["cuts"]))
        else:
            self.stats_time.setText("")
            self.stats_text.setText("")
        self.busy_lbl.setText(self.tr_("busy_preview") if self.preview.busy else "")
        self._sync_zoom()
        self._update_manual()
        self.update_cues()
        self._update_transport()

    def _sync_zoom(self) -> None:
        w = self.wave
        first, last = w.view_fraction()
        a, b = w.view()
        parts = []
        if w.zoomed:
            parts.append(f"{fmt_time_step(a, 0.1)}–{fmt_time_step(b, 0.1)}")
        if w.gain != 1.0:
            parts.append(self.tr_("zoom_gain", f"{w.gain:g}"))
        state = (round(first, 4), round(last, 4), "  ".join(parts), w.has_data, w.zoomed, w.gain)
        if state == self._zoom_state:
            return
        self._zoom_state = state
        self.zoom_scroll.blockSignals(True)
        total = 10000
        self.zoom_scroll.setRange(0, int(total * (1 - (last - first))))
        self.zoom_scroll.setPageStep(int(total * (last - first)))
        self.zoom_scroll.setValue(int(first * total))
        self.zoom_scroll.setEnabled(w.zoomed)
        self.zoom_scroll.blockSignals(False)
        self.zoom_info.setText(state[2])
        self.btn_zoom_in.setEnabled(w.has_data and (b - a) > MIN_VIEW * 1.01)
        self.btn_zoom_out.setEnabled(w.zoomed)
        self.btn_zoom_all.setEnabled(w.zoomed)
        self.btn_amp_up.setEnabled(w.has_data and w.gain < GAINS[-1])
        self.btn_amp_down.setEnabled(w.has_data and w.gain > GAINS[0])
        self.btn_amp_reset.setEnabled(w.gain != 1.0)

    def _on_scroll(self, value: int) -> None:
        self.wave.set_view_fraction(value / 10000)

    # ── 再生 ──
    def _update_transport(self) -> None:
        pb = self.playback
        if not pb.available:
            self.note.setText(self.tr_("tr_unavailable"))
            return
        ready = pb.ready
        for b in (self.btn_prev, self.btn_play, self.btn_next):
            b.setEnabled(ready)
        self.rate.setEnabled(ready)
        self.btn_play.setText(self.tr_("tr_busy") if pb.loading else self.tr_("tr_pause" if pb.playing else "tr_play"))
        self._update_clock()
        if not pb.loaded:
            self.wave.set_playhead(None)

    def _update_clock(self) -> None:
        pb, doc = self.playback, self.doc
        if not pb.available:
            return
        if doc is None or doc.preview is None or not pb.ready and not pb.loaded:
            self.clock.setText("")
            return
        total = doc.preview.stats["result"]
        text = f"{fmt_time(pb.position)} / {fmt_time(total)}"
        if pb.loaded:                                   # 字幕の時刻は、カット後の時間。波形の目盛りは、元の動画の時間。両方を見せる
            text += "   " + self.tr_("tr_source_time", fmt_time(pb.source_position))
        if text != self.clock.text():
            self.clock.setText(text)

    def _on_position(self, source_sec: float, _edited: float) -> None:
        a, b = self.wave.view()
        if self.playback.playing or not (a <= source_sec <= b):      # 止まっているときは、見える範囲の中を押しても、波形を動かさない
            self.wave.follow(source_sec)
        self.wave.set_playhead(source_sec)
        self._update_clock()

    # ── 言語 ──
    def relabel(self) -> None:
        tr = self.tr_
        self.zoom_time_lbl.setText(tr("zoom_time"))
        self.zoom_amp_lbl.setText(tr("zoom_amp"))
        self.btn_zoom_all.setText(tr("zoom_all"))
        self.btn_amp_reset.setText(tr("zoom_amp_reset"))
        self.manual_hint.setText(tr("manual_hint"))
        self.btn_man_num.setText(tr("manual_numeric"))
        self.man_from.setText(tr("manual_from"))
        self.man_to.setText(tr("manual_to"))
        self.btn_man_unsel.setText(tr("manual_unselect"))
        self.legend.relabel()
        if self.playback.available:
            self.btn_prev.setText(tr("tr_prev"))
            self.btn_next.setText(tr("tr_next"))
            self.rate_lbl.setText(tr("tr_speed"))
        for w in self.findChildren(QWidget):
            key = w.property("tipkey")
            if key:
                w.setToolTip(tr(key))
        self._zoom_state = None
        self.wave.update()
        self.wave._invalidate()
        self.refresh()
