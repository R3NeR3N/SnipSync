"""元に戻す・やり直す（Ctrl+Z / Ctrl+Y）。字幕の編集と、手動のカット・倍速を、1 本の流れにする。

字幕の編集の履歴は CueEditor に、手動のカット・倍速の履歴は FileDoc にある。どちらにも、操作の順番を表す番号（tick）が付いていて、
元に戻すときは、新しいほうの操作から戻す。やり直すときは、最後に戻した操作から、やり直す。
"""
from __future__ import annotations

from PySide6.QtCore import QObject, Signal

NONE = 10 ** 18          # 「無い」を表す、大きな番号（やり直しの、小さいほうを選ぶ比較に使う）


class HistoryController(QObject):
    applied = Signal(object, str)         # (FileDoc, "subs" または "manual")。元に戻した・やり直したあと

    def __init__(self, project):
        super().__init__()
        self.project = project

    # ── 状態 ──
    @staticmethod
    def _editor(doc):
        return doc.sub.editor if doc is not None and doc.sub is not None else None

    def _undo_tops(self, doc) -> tuple[int, int]:
        ed = self._editor(doc)
        return (ed.undo_tick if ed is not None else 0), (doc.manual_undo[-1][0] if doc.manual_undo else 0)

    def _redo_tops(self, doc) -> tuple[int, int]:
        """やり直せる操作の番号（字幕、手動）。無ければ NONE。あとから別の操作をしたときの、古いやり直しは、ここで捨てる。"""
        ed = self._editor(doc)
        latest = max(self._undo_tops(doc))
        while doc.manual_redo and doc.manual_redo[-1][0] < latest:
            doc.manual_redo.clear()                   # 戻したあとに、別の操作をした: やり直せない
        e = ed.redo_tick if ed is not None and ed.redo_tick else NONE
        return e, (doc.manual_redo[-1][0] if doc.manual_redo else NONE)

    def can_undo(self, doc=None) -> bool:
        doc = doc or self.project.current
        return doc is not None and any(self._undo_tops(doc))

    def can_redo(self, doc=None) -> bool:
        doc = doc or self.project.current
        return doc is not None and min(self._redo_tops(doc)) != NONE

    # ── 操作 ──
    def undo(self) -> bool:
        doc = self.project.current
        if doc is None:
            return False
        e, m = self._undo_tops(doc)
        if not (e or m):
            return False
        if e > m:
            self._editor(doc).undo()
            kind = "subs"
        else:
            tick, before = doc.manual_undo.pop()
            doc.manual_redo.append((tick, list(doc.manual)))
            doc.manual = before
            kind = "manual"
        self.applied.emit(doc, kind)
        return True

    def redo(self) -> bool:
        doc = self.project.current
        if doc is None:
            return False
        e, m = self._redo_tops(doc)
        if min(e, m) == NONE:
            return False
        if e < m:
            self._editor(doc).redo()
            kind = "subs"
        else:
            tick, after = doc.manual_redo.pop()
            doc.manual_undo.append((tick, list(doc.manual)))
            doc.manual = after
            kind = "manual"
        self.applied.emit(doc, kind)
        return True
