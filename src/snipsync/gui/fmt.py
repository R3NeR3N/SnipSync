"""時刻の書式。画面に依存しない。"""
from __future__ import annotations


def fmt_time(sec: float) -> str:
    sec = max(0, int(round(sec)))
    h, m, s = sec // 3600, sec % 3600 // 60, sec % 60
    return f"{h}:{m:02d}:{s:02d}" if h else f"{m}:{s:02d}"


def hms(sec: float) -> str:
    sec = int(sec)
    return f"{sec // 3600:02d}:{sec % 3600 // 60:02d}:{sec % 60:02d}"


def nice_step_fine(span: float, width_px: int, min_px: int = 96) -> float:
    """拡大しているときの、時間軸の目盛りの間隔（秒）。0.05 秒まで細かくできる。"""
    per_px = span / max(width_px, 1)
    for step in (0.05, 0.1, 0.2, 0.5, 1, 2, 5, 10, 15, 30, 60, 120, 300, 600, 900, 1800, 3600, 7200):
        if step / per_px >= min_px:
            return step
    return 7200


def fmt_time_step(sec: float, step: float) -> str:
    """目盛りの間隔に合わせた時刻。1 秒より細かいときは、小数も出す。"""
    if step >= 1:
        return fmt_time(sec)
    digits = 2 if step < 0.1 else 1
    sec = max(0.0, sec)
    m, s = int(sec // 60), sec % 60
    h, m = m // 60, m % 60
    body = f"{s:0{3 + digits}.{digits}f}"
    return f"{h}:{m:02d}:{body}" if h else f"{m}:{body}"
