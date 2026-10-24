"""背景のスレッドの仕事と、画面のスレッドへの受け渡し。

Qt の部品は、画面のスレッドからしか触れない。背景のスレッドから、画面へ知らせるときは、シグナルを使う
（別のスレッドから出したシグナルは、受け取る側のスレッドで、順に処理される）。
"""
from __future__ import annotations

import threading
from collections.abc import Callable

from PySide6.QtCore import QObject, Qt, Signal


class GuiCall(QObject):
    """どのスレッドからでも、post(関数) で、画面のスレッドで、その関数を動かせる。画面のスレッドで作ること。"""

    _call = Signal(object)

    def __init__(self):
        super().__init__()
        self._call.connect(self._run, Qt.QueuedConnection)

    def post(self, fn: Callable[[], None]) -> None:
        self._call.emit(fn)

    @staticmethod
    def _run(fn):
        fn()


class LogHub(QObject):
    """ログ。どのスレッドからでも、hub(文言, 種類) で出せる。種類: info / success / error / warn / muted / ""。"""

    message = Signal(str, str)

    def __call__(self, msg: str, tag: str = "") -> None:
        self.message.emit(msg, tag)


def run_background(gui: GuiCall, work: Callable[[], object], done: Callable[[object, str | None], None]) -> threading.Thread:
    """work() を背景のスレッドで動かし、終わったら、画面のスレッドで done(結果, エラーの文言またはNone) を呼ぶ。"""

    def target():
        try:
            result, error = work(), None
        except Exception as exc:      # 利用者に見せてよい失敗は、文言になっている
            result, error = None, str(exc) or type(exc).__name__
        gui.post(lambda: done(result, error))

    thread = threading.Thread(target=target, daemon=True)
    thread.start()
    return thread
