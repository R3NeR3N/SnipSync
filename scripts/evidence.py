"""画面の証拠を撮る。画面を出さずに（offscreen）メイン画面を作り、利用者が通る順に操作して、各段階を画像に保存する。

    .venv\\Scripts\\python.exe scripts/evidence.py        # → local/evidence/<時刻>/*.png と report.txt

波形の計算（auto-editor）と文字起こしは、試験と同じ偽物に差し替える。確かめられるのは画面の組み立てと表示だけで、
実際の音声の処理は確かめない。Qt が警告・エラーを出すか、途中で例外が出ると、終了コード 1 で終わる。
"""

from __future__ import annotations

import os
import sys
import tempfile
import time
import traceback
from datetime import datetime
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parents[1]
os.environ["QT_QPA_PLATFORM"] = "offscreen"
WINDOWS_FONTS = Path(os.environ.get("WINDIR", r"C:\Windows")) / "Fonts"
if WINDOWS_FONTS.is_dir():  # offscreen は OS のフォントを探さない。実際の画面と同じフォントで描くために渡す
    os.environ.setdefault("QT_QPA_FONTDIR", str(WINDOWS_FONTS))
os.environ["APPDATA"] = tempfile.mkdtemp(prefix="snipsync-evidence-")  # 利用者の設定を読み書きしない
sys.path.insert(0, str(ROOT / "src"))

import numpy as np  # noqa: E402
from PySide6.QtCore import QTimer, QtMsgType, qInstallMessageHandler  # noqa: E402
from PySide6.QtWidgets import QApplication  # noqa: E402

from snipsync.core.subtitles import Cue  # noqa: E402
from snipsync.gui import preview as pv  # noqa: E402
from snipsync.gui.app import create_window  # noqa: E402
from snipsync.gui.dialogs import ShortcutsDialog  # noqa: E402
from snipsync.gui.document import SubtitleDoc  # noqa: E402

OUT = ROOT / "local" / "evidence" / datetime.now().strftime("%Y%m%d-%H%M%S")
problems: list[str] = []
steps: list[str] = []


OFFSCREEN_ONLY = ("does not support propagateSizeHints",)  # 画面なしの描画だけが出す警告。実際の画面では出ない


def on_qt_message(kind, _context, message):
    if any(text in message for text in OFFSCREEN_ONLY):
        return
    if kind in (QtMsgType.QtWarningMsg, QtMsgType.QtCriticalMsg, QtMsgType.QtFatalMsg):
        problems.append(f"Qt: {message}")


def on_exception(kind, value, tb):  # 部品の中（シグナルの先）で出た例外も拾う
    problems.append("".join(traceback.format_exception(kind, value, tb)).strip())


def pump(app, ms: int = 120):
    end = time.time() + ms / 1000
    while time.time() < end:
        app.processEvents()
        time.sleep(0.005)


def shot(widget, name: str, note: str):
    file = f"{len(steps) + 1:02d}-{name}.png"
    widget.grab().save(str(OUT / file))
    steps.append(f"{file}  {note}")


def fake_preview(path, _cfg, _ae, cache):
    cache["path"], cache["samples"] = path, None
    peaks = np.abs(np.sin(np.linspace(0, 40, 600))) * np.linspace(0.3, 1.0, 600)
    return SimpleNamespace(peaks=peaks, regions=[(2.0, 3.0, "cut"), (6.0, 7.0, "speed")], duration=10.0, fps=30.0,
                           stats={"original": 10.0, "result": 8.0, "saved_pct": 20, "cuts": 2}, chunks=[(0, 300, 1.0)])


def scenario(app, work: Path):
    win = create_window(app, "ja")
    win.resize(1440, 900)
    win.show()
    pump(app)
    shot(win, "empty", "起動したところ（ファイルなし）")

    media = work / "talk.wav"
    media.write_bytes(b"")
    if not win.set_files([str(media)]):
        raise RuntimeError("ファイルを一覧に入れられなかった")
    for _ in range(100):
        pump(app, 30)
        if win.project.current.preview is not None:
            break
    else:
        raise RuntimeError("波形の下見が出なかった")
    shot(win, "file-loaded", "ファイルを入れ、カットの下見（波形）が出たところ")

    doc = win.project.current
    cues = [Cue(0.0, 2.0, "最初の字幕", 0), Cue(2.0, 4.0, "二つ目の字幕", 1), Cue(5.0, 8.0, "あとの字幕", 1)]
    timeline = {"path": str(work / "talk_snipsynced.fcpxml"), "source": str(media), "tb": 30.0,
                "chunks": [[0, 300, 1.0]], "base_chunks": [[0, 300, 1.0]], "export": "resolve", "markers": False}
    doc.sub = SubtitleDoc(cues=cues, stem="talk", paths={"srt": work / "talk.srt"}, source=doc.path,
                          settings={"manual": []}, timeline=timeline, pending=True)
    doc.set_status("review")
    doc.changed.emit("subs")
    pump(app)
    shot(win, "subtitles", "処理のあと、字幕を見直す画面")

    dlg = ShortcutsDialog(win)
    dlg.show()
    pump(app)
    shot(dlg, "shortcuts", "ショートカットの一覧")
    dlg.close()

    def shoot_and_cancel():                 # 確認の窓は exec() で待つので、出たあとに撮って、閉じる
        box = app.activeModalWidget()
        if box is None:
            QTimer.singleShot(100, shoot_and_cancel)
            return
        shot(box, "close-busy", "処理中に窓を閉じようとしたときの確認")
        box.reject()

    win.run.running = True
    QTimer.singleShot(300, shoot_and_cancel)
    stopped = win.confirm_busy()
    win.run.running = False
    if stopped:
        raise RuntimeError("確認の窓を閉じただけで、止めて閉じる側に進んだ")

    win.tr_.set_lang("en")
    pump(app)
    shot(win, "english", "英語に切り替えたところ")
    win.tr_.set_lang("ja")

    win.ctx.playback.close()
    win._forced_close = True
    win.close()
    pump(app)


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    qInstallMessageHandler(on_qt_message)
    sys.excepthook = on_exception
    pv.compute_preview = fake_preview
    pv.get_auto_editor_path = lambda log: Path("ae.exe")
    app = QApplication.instance() or QApplication(sys.argv)
    with tempfile.TemporaryDirectory(prefix="snipsync-evidence-work-") as work:
        try:
            scenario(app, Path(work))
        except Exception:
            problems.append("手順が止まった: " + traceback.format_exc().strip())
    report = "\n".join([f"SnipSync の画面の証拠 {OUT.name}", "", *steps, "",
                        f"問題 {len(problems)} 件:" if problems else "問題なし", *problems])
    (OUT / "report.txt").write_text(report + "\n", encoding="utf-8")
    print(report)
    print(f"\n保存先: {OUT}")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
