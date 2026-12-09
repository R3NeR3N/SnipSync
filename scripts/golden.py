"""Rust 版（rust/）の正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden.py        # → rust/golden/*.json

乱数の種を固定しているので、Python 側を変えない限り、同じ内容になる。Python 側の不具合を直したら、書き出し直して、
Rust のテスト（cargo test）で差分を見る。浮動小数は、JSON にそのまま書く（Python の repr は、元の値に戻せる最短の表記）。
"""
from __future__ import annotations

import json
import random
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core.autoeditor import CUT_SPEED  # noqa: E402
from snipsync.core.manualcuts import (  # noqa: E402
    CUT,
    SPEED,
    ManualEdit,
    apply_manual_edits,
    format_precise,
    normalize,
    parse_time,
)
from snipsync.core.subtitles import Cue, chunks_to_boundaries  # noqa: E402
from snipsync.core.timemap import TimeMap, retime_cues, timecode  # noqa: E402

OUT = ROOT / "rust" / "golden"
TBS = [30.0, 30000 / 1001, 25.0, 24.0, 60.0, 24000 / 1001]


def random_chunks(rng: random.Random) -> list[list]:
    chunks, frame = [], 0
    for _ in range(rng.randint(1, 8)):
        length = rng.randint(1, 400)
        speed = rng.choice([1.0, 1.0, 1.0, 8.0, 2.5, CUT_SPEED, CUT_SPEED])
        chunks.append([frame, frame + length, speed])
        frame += length
    return chunks


def random_edits(rng: random.Random, seconds: float) -> list[ManualEdit]:
    edits = []
    for _ in range(rng.randint(0, 4)):
        a = round(rng.uniform(-1.0, seconds + 1.0), rng.choice([1, 2, 3, 6]))
        b = a + round(rng.uniform(-0.1, seconds / 2), rng.choice([1, 2, 3, 6]))
        action = rng.choice([CUT, SPEED, "bogus"])
        speed = rng.choice([8.0, 2.0, 1.0, 0.5, 16.0])
        edits.append(ManualEdit(a, b, action, speed))
    return edits


def edits_json(edits) -> list:
    return [[e.start, e.end, e.action, e.speed] for e in edits]


def manualcuts_cases(rng: random.Random) -> dict:
    apply, norm = [], []
    for _ in range(400):
        chunks, tb = random_chunks(rng), rng.choice(TBS)
        seconds = chunks[-1][1] / tb
        edits = random_edits(rng, seconds)
        result = apply_manual_edits([tuple(c) for c in chunks], tb, edits)
        apply.append({"chunks": chunks, "tb": tb, "edits": edits_json(edits), "out": [list(c) for c in result]})
        norm.append({"edits": edits_json(edits), "out": edits_json(normalize(edits))})
    texts = ["90", "90.5", "1:30", "1:30.25", "0:01:30.250", "１：３０", " 12 ", "", ":", "1:60", "-1", "a",
             "1:2:3:4", "nan", "59.999", "0:0:0", "2:", ":5", "1e2", "inf", "1:inf"]
    parse = [{"text": t, "out": parse_time(t)} for t in texts]
    secs = [0.0, 0.0004, 0.0005, 0.0015, 1.2345, 59.9995, 3599.9996, 3600.0, 86399.9999, -3.0, 12.3456789]
    secs += [round(rng.uniform(0, 20000), rng.choice([2, 3, 4, 6])) for _ in range(60)]
    precise = [{"sec": s, "out": format_precise(s)} for s in secs]
    return {"apply_manual_edits": apply, "normalize": norm, "parse_time": parse, "format_precise": precise}


def timemap_cases(rng: random.Random) -> dict:
    maps, bounds, codes, retimes = [], [], [], []
    for _ in range(300):
        chunks, tb = random_chunks(rng), rng.choice(TBS)
        tm = TimeMap([tuple(c) for c in chunks], tb)
        total = chunks[-1][1] / tb
        points = sorted({0.0, total, *(s.edited_start for s in tm.segments), *(s.edited_end for s in tm.segments),
                         *(round(rng.uniform(-1, tm.duration + 1), 4) for _ in range(12))})
        src_points = sorted({0.0, total, *(s.source_start for s in tm.segments), *(s.source_end for s in tm.segments),
                             *(round(rng.uniform(-1, total + 1), 4) for _ in range(12))})
        maps.append({
            "chunks": chunks, "tb": tb, "duration": tm.duration,
            "edited_to_source": [[t, tm.edited_to_source(t), tm.edited_to_source(t, end=True)] for t in points],
            "source_to_edited": [[t, tm.source_to_edited(t)] for t in src_points],
        })
        bounds.append({"chunks": chunks, "tb": tb, "out": chunks_to_boundaries(chunks, tb)})
        edits = random_edits(rng, total)
        new_chunks = apply_manual_edits([tuple(c) for c in chunks], tb, edits)
        new_tm = TimeMap(new_chunks, tb)
        cues = []
        for i in range(rng.randint(0, 6)):
            a = round(rng.uniform(0, max(tm.duration, 0.1)), 3)
            cues.append(Cue(a, round(a + rng.uniform(0.05, 4.0), 3), f"字幕{i}", rng.choice([None, 0, 1])))
        out = retime_cues(cues, tm, new_tm)
        retimes.append({"old_chunks": chunks, "new_chunks": [list(c) for c in new_chunks], "tb": tb,
                        "cues": [[c.start, c.end, c.text, c.speaker] for c in cues],
                        "out": [[c.start, c.end, c.text, c.speaker] for c in out]})
    for fps in [None, 0.0, 30.0, 29.97, 25.0, 23.976, 60.0]:
        for s in [0.0, 0.04, 0.05, 1.5, 59.99, 61.25, 3599.97, 3600.0, 7322.5, -1.0]:
            codes.append({"sec": s, "fps": fps, "out": timecode(s, fps)})
    return {"timemap": maps, "chunks_to_boundaries": bounds, "timecode": codes, "retime_cues": retimes}


def main() -> int:
    OUT.mkdir(parents=True, exist_ok=True)
    rng = random.Random(20261210)
    for name, data in (("manualcuts", manualcuts_cases(rng)), ("timemap", timemap_cases(rng))):
        path = OUT / f"{name}.json"
        path.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n", encoding="utf-8")
        print(f"{path.relative_to(ROOT)}  {path.stat().st_size // 1024} KB")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
