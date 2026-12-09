"""小さな操作部品（ボタン・スイッチ・選択肢・スライダー・項目）。色や大きさは gui.theme から。"""
from __future__ import annotations

from collections.abc import Callable

from PySide6.QtCore import QRectF, Qt, Signal
from PySide6.QtGui import QColor, QPainter, QPen
from PySide6.QtWidgets import (
    QButtonGroup,
    QCheckBox,
    QHBoxLayout,
    QLabel,
    QPushButton,
    QSizePolicy,
    QSlider,
    QVBoxLayout,
    QWidget,
)

from snipsync.gui import theme as T


def button(text: str = "", kind: str = "", parent=None, *, tip: str = "") -> QPushButton:
    """kind: "" / primary / danger / ghost / tab。"""
    b = QPushButton(text, parent)
    if kind:
        b.setProperty("kind", kind)
    b.setCursor(Qt.PointingHandCursor)
    if tip:
        b.setToolTip(tip)
    return b


def label(text: str = "", role: str = "", parent=None) -> QLabel:
    """role: "" / dust（補足）/ title / warn / mono。"""
    lb = QLabel(text, parent)
    if role:
        lb.setProperty("role", role)
    return lb


def caption(text: str = "", parent=None) -> QLabel:
    lb = label(text, "caption", parent)
    lb.setWordWrap(True)
    lb.setContentsMargins(0, 0, 6, 0)          # 文字の描き方の違い（画面の拡大率が 125% など）で、右端が切れないように
    return lb


class Switch(QCheckBox):
    """オン・オフのスイッチ。オンは黄色。"""

    W, H = 36, 20

    def __init__(self, text: str = "", parent=None):
        super().__init__(text, parent)
        self.setCursor(Qt.PointingHandCursor)

    def sizeHint(self):
        s = super().sizeHint()
        text_w = self.fontMetrics().horizontalAdvance(self.text())
        return s.__class__(self.W + (10 + text_w if self.text() else 0) + 2, max(self.H + 4, s.height()))

    def minimumSizeHint(self):                          # noqa: N802  長い文は折り返すので、幅は狭くできる
        s = super().minimumSizeHint()
        return s.__class__(self.W + 12 + 80 if self.text() else self.W + 2, max(self.H + 4, s.height()))

    def hasHeightForWidth(self):                        # noqa: N802
        return bool(self.text())

    def heightForWidth(self, w):                        # noqa: N802
        box = self.fontMetrics().boundingRect(0, 0, max(40, w - self.W - 12), 10000, Qt.TextWordWrap, self.text())
        return max(self.H + 4, box.height() + 4)

    def hitButton(self, pos):
        return self.rect().contains(pos)

    def paintEvent(self, _e):
        p = QPainter(self)
        p.setRenderHint(QPainter.Antialiasing, True)
        on, enabled = self.isChecked(), self.isEnabled()
        y = (self.height() - self.H) / 2
        track = QRectF(1, y, self.W, self.H)
        if enabled:
            fill = T.PENCIL if on else T.EDGE
        else:
            fill = T.blend(T.PENCIL, T.PANEL, 0.35) if on else T.blend(T.EDGE, T.PANEL, 0.6)
        p.setPen(Qt.NoPen)
        p.setBrush(QColor(fill))
        p.drawRoundedRect(track, self.H / 2, self.H / 2)
        knob = QRectF(track.left() + (self.W - self.H + 3 if on else 3), y + 3, self.H - 6, self.H - 6)
        p.setBrush(QColor(T.PENCIL_INK if on and enabled else (T.CHALK if enabled else T.DUST)))
        p.drawEllipse(knob)
        if self.hasFocus():
            p.setPen(QPen(QColor(T.PENCIL), 1))
            p.setBrush(Qt.NoBrush)
            p.drawRoundedRect(track.adjusted(-2, -2, 2, 2), self.H / 2 + 2, self.H / 2 + 2)
        if self.text():
            p.setPen(QColor(T.CHALK if enabled else T.EDGE))
            p.drawText(QRectF(self.W + 12, 0, self.width() - self.W - 12, self.height()), Qt.AlignVCenter | Qt.AlignLeft | Qt.TextWordWrap, self.text())


class Segmented(QWidget):
    """横に並ぶ選択肢（1 つだけ選べる）。選んだものが黄色。"""

    changed = Signal(str)

    def __init__(self, options: dict, parent=None, vertical: bool = False):
        super().__init__(parent)
        self._group = QButtonGroup(self)
        self._group.setExclusive(True)
        self._vertical = vertical
        self._lay = QVBoxLayout(self) if vertical else QHBoxLayout(self)
        self._lay.setContentsMargins(0, 0, 0, 0)
        self._lay.setSpacing(2 if vertical else 1)
        self._buttons: dict[str, QPushButton] = {}
        self._key = None
        self.relabel(options)

    def relabel(self, options: dict) -> None:
        """選択肢を作り直す（言語の切り替え）。選んでいたものは、残っていれば選び直す。"""
        keep = self._key
        for b in self._buttons.values():
            self._group.removeButton(b)
            b.deleteLater()
        while self._lay.count():                      # 前の余白も含めて、すべて外す（残すと、選択肢が右へ寄る）
            self._lay.takeAt(0)
        self._buttons = {}
        keys = list(options)
        for i, (key, text) in enumerate(options.items()):
            b = QPushButton(text)
            b.setCheckable(True)
            b.setProperty("kind", "seg")
            b.setProperty("pos", "only" if self._vertical else ("first" if i == 0 else ("last" if i == len(keys) - 1 else "mid")))
            if self._vertical:
                b.setStyleSheet(f"text-align: left; border-radius: {T.R_CONTROL}px;")
            b.setCursor(Qt.PointingHandCursor)
            b.clicked.connect(lambda _c=False, k=key: self._clicked(k))
            self._group.addButton(b)
            self._lay.addWidget(b)
            self._buttons[key] = b
        if not self._vertical:
            self._lay.addStretch(1)
        if keep in self._buttons:
            self._buttons[keep].setChecked(True)
        elif keys:
            self._key = keys[0]
            self._buttons[keys[0]].setChecked(True)

    def _clicked(self, key: str) -> None:
        if key != self._key:
            self._key = key
            self.changed.emit(key)

    def key(self) -> str | None:
        return self._key

    def set_key(self, key: str) -> None:
        if key in self._buttons:
            self._key = key
            self._buttons[key].setChecked(True)

    def setEnabled(self, on: bool) -> None:           # noqa: N802
        super().setEnabled(on)
        for b in self._buttons.values():
            b.setEnabled(on)


class SliderRow(QWidget):
    """スライダーと、いまの値（文字）。値は範囲を steps 等分した刻み。"""

    valueChanged = Signal(float)

    def __init__(self, lo: float, hi: float, steps: int, fmt: Callable[[float], str], parent=None, width: int = 220):
        super().__init__(parent)
        self.lo, self.hi, self.steps, self.fmt = lo, hi, steps, fmt
        lay = QHBoxLayout(self)
        lay.setContentsMargins(0, 0, 0, 0)
        lay.setSpacing(T.R_PANEL)
        self.slider = QSlider(Qt.Horizontal)
        self.slider.setRange(0, steps)
        self.slider.setMinimumWidth(min(width, 140))
        self.slider.setCursor(Qt.PointingHandCursor)
        self.value_label = QLabel()
        self.value_label.setProperty("role", "mono")
        self.value_label.setMinimumWidth(78)
        lay.addWidget(self.slider, 1)
        lay.addWidget(self.value_label)
        self.slider.valueChanged.connect(self._moved)
        self._silent = False

    def _value_of(self, pos: int) -> float:
        return self.lo + (self.hi - self.lo) * pos / self.steps

    def _moved(self, pos: int) -> None:
        v = self._value_of(pos)
        self.value_label.setText(self.fmt(v))
        if not self._silent:
            self.valueChanged.emit(v)

    def value(self) -> float:
        return self._value_of(self.slider.value())

    def set_value(self, v: float) -> None:
        pos = round((v - self.lo) / (self.hi - self.lo) * self.steps)
        self._silent = True
        self.slider.setValue(max(0, min(self.steps, pos)))
        self._silent = False
        self.value_label.setText(self.fmt(self.value()))

    def refresh_text(self) -> None:
        self.value_label.setText(self.fmt(self.value()))

    def setEnabled(self, on: bool) -> None:           # noqa: N802
        super().setEnabled(on)
        self.value_label.setStyleSheet("" if on else f"color: {T.DUST};")


class Field(QWidget):
    """設定の 1 項目: 見出し・操作部品・補足の 3 段。"""

    def __init__(self, title: str, body: QWidget | None = None, cap: str = "", parent=None):
        super().__init__(parent)
        lay = QVBoxLayout(self)
        lay.setContentsMargins(0, 0, 0, 0)
        lay.setSpacing(4)
        self.title = label(title, "title") if title else None
        if self.title is not None:
            self.title.setProperty("role", "")
            self.title.setStyleSheet("font-weight: bold;")
            lay.addWidget(self.title)
        self.body = body
        if body is not None:
            lay.addWidget(body)
        self.cap = caption(cap) if cap is not None else None
        if self.cap is not None:
            lay.addWidget(self.cap)
            self.cap.setVisible(bool(cap))

    def retitle(self, title: str, cap: str | None = None) -> None:
        if self.title is not None:
            self.title.setText(title)
        if cap is not None and self.cap is not None:
            self.cap.setText(cap)
            self.cap.setVisible(bool(cap))


def expanding(widget: QWidget) -> QWidget:
    widget.setSizePolicy(QSizePolicy.Expanding, widget.sizePolicy().verticalPolicy())
    return widget
