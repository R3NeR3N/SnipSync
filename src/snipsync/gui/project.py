"""開いているファイルの一覧と、ファイルごとの状態（手動のカット・倍速・プレビュー・字幕）。

窓は一つなので、区間のデータも一つだけ: 手動の区間 → プレビューの区間 → 字幕の時刻、の一方向に流れる。
"""
from __future__ import annotations

from pathlib import Path

from PySide6.QtCore import QObject, Signal

from snipsync.core.autoeditor import MEDIA_EXTS
from snipsync.core.manualcuts import CUT, ManualEdit, normalize
from snipsync.core.preview import CutPreview
from snipsync.core.subtitle_edit import next_tick

MAX_MANUAL_HISTORY = 200

# 字幕・処理の状態（一覧の印）
IDLE, QUEUED, PROCESSING, REVIEW, SAVED, FAILED = "idle", "queued", "processing", "review", "saved", "failed"


class FileDoc(QObject):
    """1 つの動画・音声ファイルの、いまの状態。"""

    changed = Signal(str)          # manual / preview / status / subs

    def __init__(self, path: str):
        super().__init__()
        self.path = str(path)
        self.manual: list[ManualEdit] = []
        self.manual_undo: list = []                          # (操作の番号, 変更前の手動の区間)。元に戻す（history.py）
        self.manual_redo: list = []                          # (操作の番号, 変更後の手動の区間)
        self.subtitle_cuts: list[tuple[float, float]] = []   # 字幕を消すと同時にカットする、保存前の印（元の動画の秒）
        self.preview: CutPreview | None = None
        self.preview_error: str | None = None
        self.status = IDLE
        self.sub = None                                       # SubtitleDoc（処理で字幕ができたとき）
        self.play_samples = None                              # 再生用に読み込んだ元の音

    @property
    def name(self) -> str:
        return Path(self.path).name

    def change_manual(self, edits) -> bool:
        """手動のカット・倍速を、edits にする（元に戻せるように、変更前を覚える）。変わらなければ False。"""
        edits = list(edits)
        if edits == self.manual:
            return False
        self.manual_undo.append((next_tick(), list(self.manual)))
        del self.manual_undo[:-MAX_MANUAL_HISTORY]
        self.manual_redo.clear()
        self.manual = edits
        return True

    def reset_manual(self, edits=()) -> None:
        """手動の区間を、履歴なしで置き換える（セッションを開いた・字幕のカットの印を取り込んだ、など）。"""
        self.manual = list(edits)
        self.manual_undo.clear()
        self.manual_redo.clear()

    def all_manual(self) -> tuple:
        """プレビュー・処理に使う、手動の区間。手動のカット・倍速に、字幕を消したときのカットの印を足したもの。"""
        marks = [ManualEdit(a, b, CUT) for a, b in self.subtitle_cuts]
        return tuple(normalize([*self.manual, *marks]))

    def set_status(self, status: str) -> None:
        if status != self.status:
            self.status = status
            self.changed.emit("status")

    def same_file(self, other: str) -> bool:
        try:
            return bool(other) and Path(self.path).resolve() == Path(other).resolve()
        except OSError:
            return False


class Project(QObject):
    filesChanged = Signal()
    currentChanged = Signal(object)            # FileDoc または None
    docChanged = Signal(object, str)           # (FileDoc, 何が変わったか)

    def __init__(self):
        super().__init__()
        self.files: list[FileDoc] = []
        self.index = 0

    @property
    def current(self) -> FileDoc | None:
        return self.files[self.index] if 0 <= self.index < len(self.files) else None

    @staticmethod
    def collect_paths(paths) -> list[str]:
        """ファイル/フォルダを受け取り、対応する拡張子のファイルだけを入力にする。"""
        found: list[str] = []
        for p in paths:
            path = Path(p)
            if path.is_dir():
                found += [str(f) for f in sorted(path.iterdir()) if f.is_file() and f.suffix.lower() in MEDIA_EXTS]
            elif path.suffix.lower() in MEDIA_EXTS or path.exists():
                found.append(str(path))
        return found

    def set_files(self, paths) -> bool:
        """入力のファイルを、選び直す。手動の区間は、ファイルごとなので、選び直したら、消える。"""
        found = self.collect_paths(paths)
        if not found:
            return False
        self.files = [self._adopt(FileDoc(p)) for p in found]
        self.index = 0
        self.filesChanged.emit()
        self.currentChanged.emit(self.current)
        return True

    def add_files(self, paths) -> int:
        """いまの一覧に足す（すでにあるものは、足さない）。足した数。"""
        added = 0
        for p in self.collect_paths(paths):
            if not any(d.same_file(p) for d in self.files):
                self.files.append(self._adopt(FileDoc(p)))
                added += 1
        if added:
            first = len(self.files) == added
            self.filesChanged.emit()
            if first:
                self.index = 0
                self.currentChanged.emit(self.current)
        return added

    def clear(self) -> None:
        self.files, self.index = [], 0
        self.filesChanged.emit()
        self.currentChanged.emit(None)

    def remove(self, index: int) -> None:
        if not (0 <= index < len(self.files)):
            return
        del self.files[index]
        self.index = min(self.index, max(len(self.files) - 1, 0))
        self.filesChanged.emit()
        self.currentChanged.emit(self.current)

    def remove_many(self, indices) -> None:
        """番号（0 から）のファイルを、まとめて外す。いま見ているファイルが外れたら、近いものへ移る。"""
        drop = {i for i in indices if 0 <= i < len(self.files)}
        if not drop:
            return
        current = self.current
        self.files = [d for i, d in enumerate(self.files) if i not in drop]
        if current in self.files:
            self.index = self.files.index(current)
        else:
            self.index = min(self.index, max(len(self.files) - 1, 0))
        self.filesChanged.emit()
        self.currentChanged.emit(self.current)

    def select(self, index: int) -> bool:
        if not (0 <= index < len(self.files)) or index == self.index:
            return False
        self.index = index
        self.currentChanged.emit(self.current)
        return True

    def index_of(self, path: str) -> int | None:
        for i, d in enumerate(self.files):
            if d.same_file(path):
                return i
        return None

    def doc_for(self, path: str) -> FileDoc | None:
        i = self.index_of(path)
        return self.files[i] if i is not None else None

    def _adopt(self, doc: FileDoc) -> FileDoc:
        doc.changed.connect(lambda what, d=doc: self.docChanged.emit(d, what))
        return doc
