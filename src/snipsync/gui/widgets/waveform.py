"""波形（カットマップ）。削除・倍速の区間を色で重ね、字幕の帯を並べる。拡大・移動・区間の選択ができる。

横軸は、元の動画の時刻。操作:
  ホイール = 時間の拡大・縮小（カーソルの位置が動かない）／ Shift + ホイール = 左右へ／ Ctrl + ホイール = 波形の大きさ
  クリック = その位置へ移る／ ドラッグ = 区間を選ぶ（手動のカット・倍速にできる）
"""
from __future__ import annotations

import numpy as np
from PySide6.QtCore import QPointF, QRectF, Qt, Signal
from PySide6.QtGui import QColor, QFont, QPainter, QPen, QPixmap, QPolygonF
from PySide6.QtWidgets import QSizePolicy, QWidget

from snipsync.gui import theme as T
from snipsync.gui.fmt import fmt_time_step, nice_step_fine

RULER = 8          # 上の、削除・倍速の帯の高さ
FOOT = 22          # 下の、時間の目盛りの高さ
CUE_BAND = 20      # 字幕の帯の高さ
DRAG_PX = 6        # これ以上ドラッグしたら、位置の指定ではなく、区間の選択とみなす
MIN_VIEW = 0.5     # 最大まで拡大したときの、表示する長さ（秒）
GAINS = (0.5, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0)


class Waveform(QWidget):
    seekRequested = Signal(float)        # クリック: 元の時刻（秒）
    selectionChanged = Signal(object)    # 選んだ区間 (開始秒, 終了秒)。外したら None
    viewChanged = Signal()               # 表示する範囲・波形の大きさが変わった
    cueClicked = Signal(int)             # 字幕の帯を押した（字幕の番号）
    emptyClicked = Signal()              # 空の状態の枠を押した（ファイルを選ぶ）

    def __init__(self, tr):
        super().__init__()
        self.tr_ = tr
        self.setMinimumHeight(120)
        self.setSizePolicy(QSizePolicy.Expanding, QSizePolicy.Expanding)
        self.setMouseTracking(True)
        self.setAttribute(Qt.WA_OpaquePaintEvent, True)
        self.detail_fn = None            # 拡大したときの細かい波形: (開始秒, 終了秒, 本数) -> 長さ「本数」の配列、または None
        self._state = "empty"
        self._error = ""
        self._peaks = None
        self._top = 1.0                  # 全体でいちばん大きな音（波形の大きさの基準）
        self._regions: list = []
        self._duration = 0.0
        self._vs = 0.0                   # 表示している範囲の開始（秒）
        self._vl: float | None = None    # 表示している範囲の長さ（None = 全体）
        self._gain_i = GAINS.index(1.0)
        self._stale = False
        self._selection = None
        self._playhead: float | None = None
        self._hover_x: int | None = None
        self._cues: list = []            # (開始秒, 終了秒, 色, 選んでいるか)。元の時刻
        self._press_x: int | None = None
        self._dragging = False
        self._user_moved = False         # 利用者が、拡大・縮小・移動を操作した（次に再生を始めるまで、再生位置を追いかけない）
        self._auto_scroll = False        # 再生位置を追いかけて動かしている最中（利用者の操作では、ない）
        self._cache: QPixmap | None = None

    # ── 状態 ──
    def set_empty(self):
        self._state, self._peaks, self._regions, self._cues = "empty", None, [], []
        self._reset_view()
        self._invalidate()

    def set_busy(self):
        self._state = "busy"
        self._invalidate()

    def set_error(self, msg: str):
        self._state, self._error = "error", msg
        self._invalidate()

    def set_data(self, peaks, regions, duration: float):
        same = self._state == "ready" and abs(duration - self._duration) < 0.5       # 同じ動画の再計算では、拡大を保つ
        self._state, self._peaks, self._regions, self._duration, self._stale = "ready", peaks, regions, duration, False
        self._top = float(peaks.max()) or 1.0 if peaks is not None and len(peaks) else 1.0
        if not same:
            self._reset_view()
        self._invalidate()
        self.viewChanged.emit()

    def set_cues(self, cues: list) -> None:
        """字幕の帯を出す。cues: [(開始秒, 終了秒, 色, 選んでいるか)]（元の時刻）。"""
        if cues != self._cues:
            self._cues = cues
            self._invalidate()

    def set_stale(self, stale: bool):
        if self._state == "ready" and stale != self._stale:
            self._stale = stale
            self._invalidate()

    @property
    def has_data(self) -> bool:
        return self._state == "ready"

    @property
    def is_stale(self) -> bool:
        return self._stale

    @property
    def duration(self) -> float:
        return self._duration

    # ── 表示範囲（拡大・縮小・移動） ──
    def _reset_view(self):
        self._vs, self._vl = 0.0, None

    def view(self) -> tuple[float, float]:
        dur = self._duration
        if self._vl is None or dur <= 0 or self._vl >= dur:
            return 0.0, dur
        vs = min(max(0.0, self._vs), dur - self._vl)
        return vs, vs + self._vl

    @property
    def zoomed(self) -> bool:
        return self._vl is not None and self._vl < self._duration

    @property
    def gain(self) -> float:
        return GAINS[self._gain_i]

    @property
    def following(self) -> bool:
        return self._auto_scroll

    def view_fraction(self) -> tuple[float, float]:
        if self._duration <= 0:
            return 0.0, 1.0
        a, b = self.view()
        return a / self._duration, b / self._duration

    def zoom_time(self, factor: float, anchor: float | None = None):
        """表示する長さを factor 倍にする（0.5 = 2 倍に拡大）。anchor（秒）の画面上の位置は、動かさない。"""
        if self._state != "ready" or self._duration <= 0:
            return
        a, b = self.view()
        length = b - a
        new = min(self._duration, max(min(MIN_VIEW, self._duration), length * factor))
        if new >= self._duration - 1e-6:
            self._reset_view()
        else:
            anchor = (a + b) / 2 if anchor is None else min(max(anchor, a), b)
            rel = (anchor - a) / length if length > 0 else 0.5
            self._vl = new
            self._vs = min(max(0.0, anchor - rel * new), self._duration - new)
        self._changed()

    def zoom_all(self):
        self._reset_view()
        self._changed()

    def pan(self, seconds: float):
        if self.zoomed:
            self._vs = min(max(0.0, self.view()[0] + seconds), self._duration - self._vl)
            self._changed()

    def center_on(self, seconds: float):
        """拡大しているとき、seconds が真ん中に来るように動かす。"""
        if self.zoomed:
            self._vs = min(max(0.0, seconds - self._vl / 2), self._duration - self._vl)
            self._changed()

    def zoom_gain(self, step: int):
        i = min(max(self._gain_i + step, 0), len(GAINS) - 1)
        if i != self._gain_i:
            self._gain_i = i
            self._changed(time_axis=False)

    def reset_gain(self):
        self._gain_i = GAINS.index(1.0)
        self._changed(time_axis=False)

    def set_view_fraction(self, first: float):
        """スクロールバーから: 表示の開始を、全体の first（0〜1）の位置へ。"""
        if not self.zoomed:
            return
        length = self.view()[1] - self.view()[0]
        self._vs = min(max(0.0, first * self._duration), self._duration - length)
        self._changed()

    def _changed(self, time_axis: bool = True):
        """表示が変わった。時間の方向の操作（拡大・縮小・移動）なら、再生位置の追いかけを、いったん止める。"""
        if time_axis and not self._auto_scroll:
            self._user_moved = True
        self._invalidate()
        self.viewChanged.emit()

    def resume_follow(self):
        """再生を始める（または、位置を指定して再生する）とき。再生位置を、また追いかけるようにする。"""
        self._user_moved = False

    def follow(self, source_sec: float | None):
        """再生中、拡大している波形を、再生位置に合わせて動かす。再生位置が、表示範囲の真ん中に来たら、そこに固定して、
        波形のほうを動かす（始めの半分は、線が右へ進む。終わりの近くは、端で止まる）。表示範囲の外にあるときは、真ん中に出す。
        利用者が、拡大・縮小・移動を操作したときは、次に再生を始めるまで、何もしない。"""
        if source_sec is None or self._state != "ready" or not self.zoomed or self._user_moved:
            return
        a, b = self.view()
        if a <= source_sec <= b and source_sec < (a + b) / 2:
            return
        vs = min(max(0.0, source_sec - self._vl / 2), self._duration - self._vl)
        if abs(vs - a) < 1e-9:
            return
        if a <= source_sec <= b and self.width() > 1 and abs(vs - a) / (b - a) * self.width() < 1.0:
            return                          # 1 ピクセルに満たない動きでは、描き直さない（動きが 1 ピクセルに届くまで、ためる）
        self._vs = vs
        self._auto_scroll = True
        try:
            self._changed()
        finally:
            self._auto_scroll = False

    # ── 再生位置・選択 ──
    def set_playhead(self, source_sec: float | None):
        if source_sec != self._playhead:
            self._playhead = source_sec
            self.update()

    @property
    def selection(self):
        return self._selection

    def set_selection(self, sel) -> None:
        """選んでいる区間（開始秒, 終了秒）。None で外す。"""
        self._selection = sel
        self.update()

    # ── 座標 ──
    def _x_of(self, t: float, w: int | None = None) -> int:
        a, b = self.view()
        w = self.width() if w is None else w
        return int((t - a) / (b - a) * w) if b > a else 0

    def _time_at(self, x: float) -> float:
        a, b = self.view()
        w = max(self.width(), 1)
        return min(b, max(a, a + x / w * (b - a)))

    def _wave_bounds(self) -> tuple[float, float]:
        top = RULER + 12
        bottom = self.height() - FOOT - (CUE_BAND + 4 if self._cues else 0)
        return top, max(bottom, top + 20)

    def _cue_band_y(self) -> tuple[int, int]:
        y1 = self.height() - FOOT
        return y1 - CUE_BAND - 2, y1 - 2

    def _kind_at(self, x: int):
        t = self._time_at(x)
        for s, e, kind in self._regions:
            if s <= t < e:
                return kind
        return None

    # ── 入力 ──
    def mousePressEvent(self, e):
        if e.button() != Qt.LeftButton:
            return
        self._press_x, self._dragging = int(e.position().x()), False
        if self._state == "empty":
            self.emptyClicked.emit()

    def mouseMoveEvent(self, e):
        x = int(e.position().x())
        if e.buttons() & Qt.LeftButton and self._state == "ready" and self._press_x is not None and self._duration > 0:
            if self._dragging or abs(x - self._press_x) >= DRAG_PX:
                self._dragging = True
                a, b = sorted((self._time_at(self._press_x), self._time_at(x)))
                self._selection = (a, b)
                self.update()
            return
        if self._state == "ready":
            self._hover_x = x
            self.setCursor(Qt.PointingHandCursor)
            self.update()
        elif self._state == "empty":
            self.setCursor(Qt.PointingHandCursor)

    def leaveEvent(self, _e):
        self._hover_x = None
        self.update()

    def mouseReleaseEvent(self, e):
        if e.button() != Qt.LeftButton or self._state != "ready" or self._press_x is None:
            self._press_x, self._dragging = None, False
            return
        x, y = int(e.position().x()), int(e.position().y())
        if self._dragging and self._selection:
            self.selectionChanged.emit(self._selection)
        elif self._duration > 0:
            cue = self._cue_at(x, y)
            if cue is not None:
                self.cueClicked.emit(cue)
            else:
                self.seekRequested.emit(self._time_at(x))
        self._press_x, self._dragging = None, False

    def _cue_at(self, x: int, y: int) -> int | None:
        if not self._cues:
            return None
        y0, y1 = self._cue_band_y()
        if not (y0 <= y <= y1):
            return None
        t = self._time_at(x)
        for i, (s, e, _color, _sel) in enumerate(self._cues):
            if s <= t <= e:
                return i
        return None

    def wheelEvent(self, e):
        if self._state != "ready" or self._duration <= 0:
            return
        up = e.angleDelta().y() > 0
        mods = e.modifiers()
        if mods & Qt.ControlModifier:                        # Ctrl: 波形の大きさ
            self.zoom_gain(1 if up else -1)
        elif mods & Qt.ShiftModifier:                        # Shift: 左右へ
            a, b = self.view()
            self.pan((b - a) * 0.15 * (-1 if up else 1))
        else:                                                # ホイール: 時間の拡大・縮小（カーソルの位置が動かない）
            self.zoom_time(0.8 if up else 1.25, self._time_at(e.position().x()))
        e.accept()

    # ── 描画 ──
    def _invalidate(self):
        self._cache = None
        self.update()

    def resizeEvent(self, e):
        self._cache = None
        super().resizeEvent(e)

    def paintEvent(self, _e):
        w, h = self.width(), self.height()
        dpr = self.devicePixelRatioF()
        if self._cache is None or self._cache.size().width() != int(w * dpr) or self._cache.size().height() != int(h * dpr):
            pm = QPixmap(int(w * dpr), int(h * dpr))
            pm.setDevicePixelRatio(dpr)
            p0 = QPainter(pm)
            p0.setRenderHint(QPainter.Antialiasing, True)
            self._paint_base(p0, w, h)
            p0.end()
            self._cache = pm
        p = QPainter(self)
        p.drawPixmap(0, 0, self._cache)
        if self._state == "ready":
            p.setRenderHint(QPainter.Antialiasing, True)
            self._paint_overlay(p, w, h)

    def _paint_base(self, p: QPainter, w: int, h: int):
        p.fillRect(0, 0, w, h, QColor(T.WELL))
        if self._state == "ready" and self._peaks is not None and self._duration > 0:
            self._paint_wave(p, w, h)
            if self._stale:
                self._chip(p, w // 2, h // 2, self.tr_("map_stale"), T.PENCIL)
            return
        p.setPen(QColor(T.CHALK))
        if self._state == "empty":
            pen = QPen(QColor(T.EDGE), 1, Qt.DashLine)
            p.setPen(pen)
            p.drawRoundedRect(QRectF(6, 6, w - 12, h - 12), T.R_CONTROL, T.R_CONTROL)
            f = QFont(T.Fonts.ui)
            f.setPixelSize(T.SIZE_TITLE)
            f.setBold(True)
            p.setFont(f)
            p.setPen(QColor(T.CHALK))
            p.drawText(QRectF(0, h / 2 - 28, w, 24), Qt.AlignCenter, self.tr_("map_empty_1"))
            f.setBold(False)
            f.setPixelSize(T.SIZE_CAPTION)
            p.setFont(f)
            p.setPen(QColor(T.DUST))
            p.drawText(QRectF(0, h / 2 + 2, w, 22), Qt.AlignCenter, self.tr_("map_empty_2"))
        elif self._state == "busy":
            p.drawText(QRectF(0, 0, w, h), Qt.AlignCenter, self.tr_("map_busy"))
        elif self._state == "error":
            p.setPen(QColor(T.CUT))
            p.drawText(QRectF(20, 0, w - 40, h), Qt.AlignCenter | Qt.TextWordWrap, self.tr_("map_error", self._error))

    def _visible_peaks(self, a: float, b: float, w: int):
        """表示範囲の、横 1 ピクセルごとの波形の大きさ（0..1 を、全体の最大で割ったもの）。"""
        if self.zoomed and self.detail_fn is not None:
            fine = self.detail_fn(a, b, w)
            if fine is not None and len(fine) == w:
                return np.asarray(fine, dtype=np.float32) / self._top
        n = len(self._peaks)
        i0, i1 = a / self._duration * n, b / self._duration * n
        idx = np.minimum(n - 1, (i0 + (np.arange(w) + 0.5) / w * (i1 - i0)).astype(int))
        return np.asarray(self._peaks, dtype=np.float32)[idx] / self._top

    def _paint_wave(self, p: QPainter, w: int, h: int):
        top, bottom = self._wave_bounds()
        mid = (top + bottom) / 2
        room = mid - top
        va, vb = self.view()
        span = vb - va
        wave_color = {"keep": T.KEEP, "cut": T.blend(T.CUT, T.WELL, 0.7), "speed": T.SPEED}
        bar_color = {"keep": T.blend(T.KEEP, T.WELL, 0.45), "cut": T.CUT, "speed": T.SPEED}
        kinds = np.zeros(w, dtype=np.int8)          # 0 = 残る, 1 = 削除, 2 = 倍速
        names = ("keep", "cut", "speed")
        for s, e, kind in self._regions:
            if e < va or s > vb:
                continue
            x0 = max(0, self._x_of(s, w))
            x1 = min(w, max(self._x_of(e, w), x0 + 1))
            p.fillRect(QRectF(x0, 0, x1 - x0, RULER), QColor(bar_color[kind]))
            kinds[x0:x1] = names.index(kind)
        peaks = self._visible_peaks(va, vb, w)
        halves = np.minimum(room, np.maximum(1.0, peaks * self.gain * room))
        p.setPen(QPen(QColor(T.EDGE), 1))
        p.drawLine(QPointF(0, mid), QPointF(w, mid))
        p.setPen(Qt.NoPen)
        change = np.flatnonzero(np.diff(kinds)) + 1
        starts = np.concatenate(([0], change))
        ends = np.concatenate((change, [w]))
        for s, e in zip(starts, ends, strict=True):
            xs = np.arange(s, e)
            upper = [QPointF(float(x), float(mid - halves[x])) for x in xs]
            lower = [QPointF(float(x), float(mid + halves[x])) for x in xs[::-1]]
            p.setBrush(QColor(wave_color[names[int(kinds[s])]]))
            p.drawPolygon(QPolygonF(upper + lower))
        if self._cues:
            self._paint_cues(p, w)
        # 時間の目盛り
        step = nice_step_fine(span, w)
        base = self.height() - FOOT
        mono = QFont(T.Fonts.mono)
        mono.setPixelSize(T.SIZE_CAPTION - 1)
        p.setFont(mono)
        p.setPen(QColor(T.DUST))
        t = (va // step) * step
        if t < va:
            t += step
        while t <= vb:
            x = self._x_of(t, w)
            p.drawLine(QPointF(x, base + 1), QPointF(x, base + 6))
            if x < w - 36:
                p.drawText(QPointF(x + 4, base + 17), fmt_time_step(t, step))
            t += step

    def _paint_cues(self, p: QPainter, w: int):
        y0, y1 = self._cue_band_y()
        va, vb = self.view()
        f = QFont(T.Fonts.ui)
        f.setPixelSize(T.SIZE_CAPTION - 1)
        p.setFont(f)
        for s, e, color, selected in self._cues:
            if e < va or s > vb:
                continue
            x0 = max(0, self._x_of(s, w))
            x1 = min(w, max(self._x_of(e, w), x0 + 2))
            rect = QRectF(x0, y0, x1 - x0 - 1, y1 - y0)
            fill = T.blend(color, T.WELL, 0.55 if selected else 0.28)
            p.setPen(QPen(QColor(T.PENCIL if selected else color), 1))
            p.setBrush(QColor(fill))
            p.drawRoundedRect(rect, 3, 3)

    def _chip(self, p: QPainter, x, y, text, color):
        f = QFont(T.Fonts.ui)
        f.setPixelSize(T.SIZE_BODY)
        f.setBold(True)
        p.setFont(f)
        fm = p.fontMetrics()
        tw = fm.horizontalAdvance(text)
        r = QRectF(x - tw / 2 - 12, y - 14, tw + 24, 28)
        p.setPen(QPen(QColor(T.EDGE), 1))
        p.setBrush(QColor(T.PANEL))
        p.drawRoundedRect(r, 6, 6)
        p.setPen(QColor(color))
        p.drawText(r, Qt.AlignCenter, text)

    def _paint_overlay(self, p: QPainter, w: int, h: int):
        a, b = self.view()
        bottom = h - FOOT
        if self._selection is not None and not (self._selection[1] < a or self._selection[0] > b):
            x0 = max(0, self._x_of(self._selection[0], w))
            x1 = min(w, max(self._x_of(self._selection[1], w), x0 + 1))
            c = QColor(T.PENCIL)
            c.setAlpha(60)
            p.fillRect(QRectF(x0, 0, x1 - x0, bottom + 6), c)
            p.setPen(QPen(QColor(T.PENCIL), 1))
            p.drawLine(QPointF(x0, 0), QPointF(x0, bottom + 6))
            p.drawLine(QPointF(x1, 0), QPointF(x1, bottom + 6))
        if self._hover_x is not None and 0 <= self._hover_x < w:
            x = self._hover_x
            p.setPen(QPen(QColor(T.PENCIL), 1))
            p.drawLine(QPointF(x, 0), QPointF(x, bottom + 6))
            kind = self._kind_at(x)
            label = fmt_time_step(self._time_at(x), 0.1 if (b - a) < 60 else 1)
            if kind:
                label += "  " + self.tr_("hover_" + kind)
            f = QFont(T.Fonts.mono)
            f.setPixelSize(T.SIZE_CAPTION)
            p.setFont(f)
            tw = p.fontMetrics().horizontalAdvance(label)
            tx = x + 8 if x < w - tw - 24 else x - tw - 20
            r = QRectF(tx - 5, RULER + 4, tw + 10, 20)
            p.setPen(QPen(QColor(T.EDGE), 1))
            p.setBrush(QColor(T.PANEL))
            p.drawRoundedRect(r, 4, 4)
            colors = {"cut": T.CUT, "speed": T.SPEED}
            p.setPen(QColor(colors.get(kind, T.CHALK)))
            p.drawText(r, Qt.AlignCenter, label)
        if self._playhead is not None and a <= self._playhead <= b:
            x = min(w - 1, max(0, self._x_of(self._playhead, w)))
            p.setPen(QPen(QColor(T.CHALK), 2))
            p.drawLine(QPointF(x, 0), QPointF(x, bottom + 6))
