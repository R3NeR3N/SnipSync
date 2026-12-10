"""Rust 版の画面（rust/apps/desktop/）の正解データを、いまの Python 版の画面から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_gui.py        # → rust/golden/gui.json

中身:
- i18n: src/snipsync/i18n.py の I18N（i18n_gui・i18n_tips を足したあとの全キー）。ja と en。
- theme: gui/theme.py の色・大きさ・角丸・余白の値（SELECT など、計算で作る色も）。
- shortcuts: 実際に窓を作り（画面は出さない）、登録されている QShortcut を全部読む（キー・効く範囲・持ち主の部品）。
- fmt: gui/fmt.py の fmt_time・fmt_time_step・nice_step_fine と、core の hms・format_precise の入出力。
  あわせて、Python の format(x, ".Nf") と round(x) の例（画面の文字列・色を Python と同じに丸めるため）。
- detail: 拡大したときの細かい波形（gui/preview.py の PreviewController.detail）の入出力。

突き合わせは rust/apps/desktop/src/**/*.test.ts（vitest）と、rust/apps/desktop/src-tauri/tests/golden_gui.rs。
"""
from __future__ import annotations

import json
import os
import sys
import tempfile
from pathlib import Path
from types import SimpleNamespace

ROOT = Path(__file__).resolve().parent.parent
os.environ["QT_QPA_PLATFORM"] = "offscreen"
os.environ["APPDATA"] = tempfile.mkdtemp(prefix="snipsync-golden-gui-")  # 利用者の設定を読み書きしない
sys.path.insert(0, str(ROOT / "src"))

import numpy as np  # noqa: E402
from PySide6.QtCore import Qt  # noqa: E402
from PySide6.QtGui import QKeySequence, QShortcut  # noqa: E402
from PySide6.QtWidgets import QApplication  # noqa: E402

from snipsync.core.manualcuts import format_precise  # noqa: E402
from snipsync.core.transcript import hms  # noqa: E402
from snipsync.gui import fmt  # noqa: E402
from snipsync.gui import theme as T  # noqa: E402
from snipsync.gui.preview import PreviewController  # noqa: E402
from snipsync.gui.widgets import waveform as W  # noqa: E402
from snipsync.i18n import I18N  # noqa: E402

OUT = ROOT / "rust" / "golden" / "gui.json"

THEME_NAMES = ("BENCH", "PANEL", "WELL", "EDGE", "RAISED", "CHALK", "DUST", "PENCIL", "PENCIL_HOVER", "PENCIL_INK",
               "CUT", "SPEED", "KEEP", "OK", "WARN", "SELECT", "SPEAKER_TINT", "R_PANEL", "R_CONTROL", "R_STRIP",
               "S1", "S2", "S3", "S4", "S6", "SIZE_WORDMARK", "SIZE_TITLE", "SIZE_BODY", "SIZE_CAPTION", "SIZE_MONO")
CONTEXTS = {Qt.WindowShortcut: "window", Qt.WidgetWithChildrenShortcut: "widget_with_children",
            Qt.WidgetShortcut: "widget", Qt.ApplicationShortcut: "application"}


def theme() -> dict:
    out = {name: getattr(T, name) for name in THEME_NAMES}
    out["SPEAKERS"] = list(T.SPEAKERS)
    out["UI_NAMES"], out["MONO_NAMES"], out["LITERAL_NAMES"] = list(T.UI_NAMES), list(T.MONO_NAMES), list(T.LITERAL_NAMES)
    out["FONT_FILES"] = list(T.FONT_FILES)
    # 波形で使う、重ねた色（widgets/waveform.py の _paint_wave・_paint_cues）
    out["blends"] = {
        "cut_wave": T.blend(T.CUT, T.WELL, 0.7),
        "keep_bar": T.blend(T.KEEP, T.WELL, 0.45),
        "file_selected": T.blend(T.PENCIL, T.PANEL, 0.22),
        "danger_hover": T.blend(T.CUT, T.PANEL, 0.18),
        "row_selected": T.blend(T.PENCIL, T.WELL, 0.28),
        "cue_fill": [T.blend(c, T.WELL, 0.28) for c in T.SPEAKERS],
        "cue_fill_selected": [T.blend(c, T.WELL, 0.55) for c in T.SPEAKERS],
        "speaker_tint": [T.blend(c, T.WELL, T.SPEAKER_TINT) for c in T.SPEAKERS],
    }
    out["waveform"] = {"RULER": W.RULER, "FOOT": W.FOOT, "CUE_BAND": W.CUE_BAND, "DRAG_PX": W.DRAG_PX,
                       "MIN_VIEW": W.MIN_VIEW, "GAINS": list(W.GAINS)}
    return out


def shortcuts() -> list[dict]:
    from snipsync.gui.app import create_window
    app = QApplication.instance() or QApplication(sys.argv)
    win = create_window(app, "ja")
    out = []
    for sc in win.findChildren(QShortcut):
        out.append({
            "keys": sc.key().toString(QKeySequence.SequenceFormat.PortableText),
            "context": CONTEXTS[sc.context()],
            "owner": type(sc.parent()).__name__,
        })
    win.close_without_asking()
    return out


def fmt_cases() -> dict:
    secs = [0.0, 0.4, 0.5, 1.5, 2.5, 59.5, 59.96, 60.0, 61.25, 599.99, 3599.5, 3600.0, 3725.04, 7322.75, -3.0, 12.345]
    steps = [0.05, 0.1, 0.2, 0.5, 1, 5, 60]
    spans = [(0.5, 1200), (3.0, 800), (10.0, 1300), (61.0, 1000), (600.0, 1300), (3600.0, 1300), (36000.0, 1300),
             (100000.0, 400), (1.0, 0)]
    return {
        "fmt_time": [[s, fmt.fmt_time(s)] for s in secs],
        "fmt_time_step": [[s, st, fmt.fmt_time_step(s, st)] for s in secs for st in steps],
        "nice_step_fine": [[span, w, fmt.nice_step_fine(span, w)] for span, w in spans],
        # 字幕の表の時刻（core/transcript.py の hms）と、手動区間の数値の欄（core/manualcuts.py の format_precise）
        "hms": [[s, hms(s)] for s in secs],
        "format_precise": [[s, format_precise(s)] for s in [*secs, 0.0005, 0.0015, 1.0005, 59.9995, 3599.9996]],
        # 数の丸め（文言の {:.Nf}・色の計算の round）。2 進数でちょうど真ん中の値と、そう見えて違う値（2.675 など）
        "format_f": [[x, d, format(x, f".{d}f")] for x in [0.0, 0.5, 1.5, 2.5, -2.5, -0.5, 0.125, 0.375, 2.675, 1.005,
                                                          12.345, 59.96, 0.25, 1.0005, 3599.9996, 1e-7, 123456.785]
                     for d in (0, 1, 2, 3)],
        "round": [[x, round(x)] for x in [0.5, 1.5, 2.5, -0.5, -1.5, 2.4999999999999996, 254.5, 255.5]],
    }


def synth(n: int) -> np.ndarray:
    """試験用の音。i 番目は (((i * 7919) mod 2001) - 1000) / 1000（float32）。Rust 側も同じ式で作る。"""
    i = np.arange(n, dtype=np.int64)
    return (((i * 7919) % 2001 - 1000) / 1000).astype(np.float32)


def detail_cases() -> dict:
    n = 16000 * 3 + 123
    samples = synth(n)
    fake = SimpleNamespace(doc=SimpleNamespace(path="x"), samples=SimpleNamespace(get=lambda _p: samples))
    cases = []
    for start, end, bins in [(0.0, 3.0, 300), (0.5, 0.51, 50), (1.0, 2.0, 1300), (2.9, 3.5, 40), (0.0, 0.0001, 10),
                             (3.2, 4.0, 10), (0.25, 1.75, 7)]:
        out = PreviewController.detail(fake, start, end, bins)
        cases.append({"start": start, "end": end, "bins": bins,
                      "out": None if out is None else [float(v) for v in np.asarray(out, dtype=np.float32)]})
    return {"n": n, "sample_rate": 16000, "cases": cases}


def main() -> None:
    data = {
        "i18n": I18N,
        "theme": theme(),
        "shortcuts": shortcuts(),
        "fmt": fmt_cases(),
        "detail": detail_cases(),
    }
    OUT.write_text(json.dumps(data, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"OK: {OUT}（i18n {len(I18N['ja'])} キー、ショートカット {len(data['shortcuts'])} 件）")


if __name__ == "__main__":
    main()
