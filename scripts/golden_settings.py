"""Python 版 SettingsModel の正規化（_normalize）と f"{x:g}" の結果を書き出す（Rust 版の画面 src/state/settings.test.ts の正解）。

使い方: <本体の .venv の python> scripts/golden_settings.py
"""
import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))
from snipsync.gui.settings import SettingsModel  # noqa: E402

OUT = ROOT / "rust" / "apps" / "desktop" / "src" / "state" / "settings.golden.json"

CASES = [
    ("margin", 0.5), ("margin", 3), ("margin", -1), ("margin", "abc"), ("margin", None), ("margin", "1.25"), ("margin", True),
    ("threshold", 60), ("threshold", 12.5), ("speed", 1.0), ("speed", 500), ("speed", "3"),
    ("line_chars", 20.7), ("line_chars", 99), ("line_chars", -3), ("line_chars", "15"), ("line_chars", "15.5"), ("line_chars", None),
    ("export", "premiere"), ("export", "davinci"), ("cut_mode", "vad"), ("cut_mode", "x"), ("silence", "speed"), ("silence", 1),
    ("model", "medium"), ("model", "large-v1"), ("speakers", "5"), ("speakers", "21"), ("speakers", 3),
    ("language", "en"), ("language", "fr"), ("srt", False), ("srt", 1), ("gpu", True), ("diarize", True),
    ("hotwords", "SnipSync"), ("hotwords", 12), ("output_dir", "D:/out"), ("txt", 1), ("txt", 0), ("review", ""),
]
CAPS = [{"whisper": True, "cuda": False, "sherpa": True}, {"whisper": False, "cuda": True, "sherpa": False}]
FMT = [8.0, 1.1, 2.5, 100.0, 3.14159265, 12.0, 1.5e-05, 1234567.0, 999999.5, 0.0001]


def main() -> None:
    normalize = []
    for caps in CAPS:
        for name, value in CASES:
            m = SettingsModel(caps)
            m.set(**{name: value})
            normalize.append({"caps": caps, "name": name, "value": value, "result": getattr(m.values, name)})
    data = {"normalize": normalize, "formatG": [[x, f"{x:g}"] for x in FMT]}
    OUT.write_text(json.dumps(data, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"wrote {OUT}")


if __name__ == "__main__":
    main()
