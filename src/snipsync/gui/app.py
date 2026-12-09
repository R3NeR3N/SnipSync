"""Qt 版の起動。"""
from __future__ import annotations

import os
import sys

os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")   # モデル取得時の利用統計を送らない（faster_whisper より前）
os.environ.setdefault("HF_HUB_DISABLE_XET", "1")         # Xet 方式の転送は 1.5GB で止まり続けることがある（models.py 参照）


def _decode_test(path: str, out: str) -> None:
    import time

    from snipsync.core.vad import decode_mix
    started = time.time()
    samples = decode_mix(path)
    with open(out, "w", encoding="utf-8") as f:
        f.write(f"{time.time() - started:.1f} s, {len(samples) / 16000:.0f} s of audio" + chr(10))


def capabilities() -> dict:
    try:
        from faster_whisper import WhisperModel  # noqa: F401  (imported only to probe availability)
        whisper = True
    except ImportError:
        whisper = False
    from snipsync.core import gpu
    from snipsync.core.diarize import sherpa_available
    from snipsync.core.subtitles import cuda_available
    cuda = cuda_available()
    status, name = gpu.summarize(gpu.detect_gpus(), cuda)
    return {"whisper": whisper, "cuda": cuda, "sherpa": sherpa_available(), "gpu_status": status, "gpu_name": name}


def create_window(app=None, lang: str = "ja"):
    """窓を作る（試験でも使う）。"""
    from PySide6.QtGui import QIcon
    from PySide6.QtWidgets import QApplication

    from snipsync.gui import theme as T
    from snipsync.gui.context import build_context
    from snipsync.gui.main_window import MainWindow
    from snipsync.presets import load_store

    app = app or QApplication.instance() or QApplication(sys.argv)
    if not getattr(app, "_snipsync_styled", False):         # 見た目は、一度だけ（開いている窓すべての部品を、そのたびに、整え直さない）
        T.load_fonts()
        app.setFont(T.app_font())
        app.setStyleSheet(T.qss())
        app._snipsync_styled = True
    caps = capabilities()
    holder: dict = {}
    ctx = build_context(lang, caps, confirm_gpu=lambda: holder["win"].confirm_gpu())
    store = load_store()
    if store.get("last_used"):
        ctx.settings.apply_dict(store["last_used"])
    win = MainWindow(ctx)
    holder["win"] = win
    icon = T.asset_path("assets/icon/snipsync.ico")
    if icon.exists():
        win.setWindowIcon(QIcon(str(icon)))
    ctx.log(ctx.tr("log_gpu_" + caps["gpu_status"], caps["gpu_name"]), "muted" if caps["gpu_status"] in ("cuda", "none") else "warn")
    if not caps["whisper"]:
        ctx.log(ctx.tr("log_whisper_unavailable"), "warn")
    return win


def main() -> None:
    if os.environ.get("SNIPSYNC_DECODE_TEST"):         # 診断用: 音声の読み込みだけを行い、時間を書いて終わる（EXE で、並列の読み込みが動くかの確認）
        _decode_test(os.environ["SNIPSYNC_DECODE_TEST"], os.environ.get("SNIPSYNC_DECODE_TEST_OUT", "decode_test.txt"))
        return
    if sys.platform == "win32":
        try:    # Python から起動しても、タスクバーに python.exe ではなく SnipSync のアイコンを出す
            import ctypes
            ctypes.windll.shell32.SetCurrentProcessExplicitAppUserModelID("R3NeR3N.SnipSync")
        except Exception:
            pass
    from PySide6.QtCore import QTimer
    from PySide6.QtWidgets import QApplication

    from snipsync.core import updater
    updater.cleanup_old()                    # 前回の更新で残った古い exe を片付ける
    app = QApplication(sys.argv)
    win = create_window(app)
    win.show()
    QTimer.singleShot(2500, lambda: win.auto_check_updates() if hasattr(win, "auto_check_updates") else None)
    sys.exit(app.exec())


if __name__ == "__main__":
    main()
