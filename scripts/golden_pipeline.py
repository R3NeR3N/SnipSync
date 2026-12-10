"""Rust 版（rust/）の処理の流れのうち、計算だけの部分の正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_pipeline.py        # → rust/golden/pipeline.json

対象は core/pipeline.py の _output_ext・settings_lines・run_folder_name と、core/preview.py の compute_preview
（音声の読み込み・fps・声の検出・auto-editor の実行は差し替え、集計だけを見る）。
乱数の種を固定するので、PYTHONHASHSEED を変えても同じ内容になる。
突き合わせは rust/crates/snipsync-pipeline/tests/golden.rs。

表し方: 文言は stub_tr（"キー:引数,引数"）で文字列にする（Python 版のテストと同じ）。
preview の音声は、整数の式で作る（Rust でも同じ値が作れる）: i 番目は ((i * 7919) % 2001 - 1000) / 1024 に、
無音の区間（silent に入るサンプル）だけ 0 を掛けたもの。
"""
from __future__ import annotations

import datetime as dt
import json
import random
import sys
import tempfile
from pathlib import Path
from unittest import mock

import numpy as np

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import pipeline, preview  # noqa: E402
from snipsync.core.manualcuts import ManualEdit  # noqa: E402
from snipsync.core.pipeline import PipelineParams  # noqa: E402

OUT = ROOT / "rust" / "golden" / "pipeline.json"
SR = 16000


def stub_tr(key, *args):
    return f"{key}:{','.join(str(a) for a in args)}"


INPUTS = ["C:\\v\\clip.mp4", "C:\\v\\clip.MOV", "C:\\v\\a.mkv", "C:\\v\\a.webm", "C:\\v\\a.m4v", "C:\\v\\a.avi",
          "C:\\v\\a.wmv", "C:\\v\\a.flv", "C:\\v\\a.WAV", "C:\\v\\a.flac", "C:\\v\\a.mp3", "C:\\v\\a.m4a",
          "C:\\v\\a.aac", "C:\\v\\a.wma", "C:\\v\\a.ogg", "C:\\v\\a.opus", "C:\\v\\noext", "C:\\v\\.mp4",
          "C:\\v\\dots.in.name.Mp4", "C:\\v\\trail.", "C:\\v\\録画 2026.10.04.mov", "C:\\v\\x.ts"]
EXPORTS = ["resolve", "premiere", "final-cut-pro", "media"]


def output_ext_cases():
    return [{"export": e, "input": i, "ext": pipeline._output_ext(e, Path(i))} for e in EXPORTS for i in INPUTS]


MODELS = ["small", "large-v3", "kotoba-ja", "distil-en", "turbo", "tiny"]
LANGS = ["auto", "ja", "en", "", "zh"]
DETECTED = [None, "ja", "en", "", "zh"]
HOTWORDS = ["", "OpenAI, Claude", "a、b，c\nd", " , ,", "単語", "x,,y, z ,"]


def settings_cases(rng: random.Random):
    out = []
    for _ in range(160):
        p = PipelineParams(margin=0.2, threshold=4.0, export_key="premiere", do_srt=True,
                           model_size=rng.choice(MODELS))
        p.language = rng.choice(LANGS)
        p.multilingual = rng.random() < 0.3
        p.line_chars = rng.choice([0, 0, 12, 20, 42, -1])
        p.punctuate = rng.random() < 0.5
        p.speaker_labels = rng.random() < 0.5
        p.hotwords = rng.choice(HOTWORDS)
        args = {
            "device": rng.choice(["cpu", "cuda"]),
            "language": rng.choice(DETECTED),
            "aligned": rng.random() < 0.5,
            "refined": rng.random() < 0.5,
            "speakers": rng.choice([0, 0, 1, 2, 5]),
            "manual": rng.random() < 0.5,
        }
        lines = pipeline.settings_lines(stub_tr, p, **args)
        out.append({
            "params": {"model_size": p.model_size, "language": p.language, "multilingual": p.multilingual,
                       "line_chars": p.line_chars, "punctuate": p.punctuate, "speaker_labels": p.speaker_labels,
                       "hotwords": p.hotwords},
            **args,
            "lines": lines,
        })
    return out


FOLDER_MODELS = ["large-v3", "small", "", None, 'a/b:c*? "d"', "  ..x..  ", "-.-", "モデル\tA", "a\u3000b",
                 "a\x1cb", "a\x85b", "x|y<z>", "...", "kotoba-ja"]


def folder_cases():
    whens = [dt.datetime(2026, 10, 4, 19, 3, 57), dt.datetime(1999, 1, 2, 3, 4, 5), dt.datetime(2030, 12, 31, 23, 59, 59)]
    out = []
    for m in FOLDER_MODELS:
        for w in whens:
            for with_model in (True, False):
                out.append({"model": m, "when": [w.year, w.month, w.day, w.hour, w.minute, w.second],
                            "with_model": with_model,
                            "name": pipeline.run_folder_name(m, w, with_model=with_model)})
    return out


def make_samples(n: int, silent: list) -> np.ndarray:
    i = np.arange(n, dtype=np.int64)
    s = (((i * 7919) % 2001) - 1000).astype(np.float32) / np.float32(1024)
    for a, b in silent:
        s[a:b] = 0
    return s


def preview_cases(rng: random.Random):
    out = []
    for k in range(30):
        n = rng.choice([0, 5, 16000 * 3, 16000 * 12 + 77, 16000 * 30 + 5, 16000 * 30 + 5, 16000 * 21 + 3])
        silent = []
        if n:
            for _ in range(rng.randint(0, 3)):
                a = rng.randrange(n)
                silent.append([a, min(n, a + rng.randrange(1, 16000 * 4))])
        audio = k % 4 == 3
        path = "C:\\v\\in.wav" if audio else "C:\\v\\in.mp4"
        fps = rng.choice([30.0, 29.97002997002997, 25.0, 60.0, None, 23.976023976023978])
        mode = rng.choice(["threshold", "vad"])
        silent_speed = rng.choice([None, None, 4.0, 8.0])
        margin = rng.choice([0.0, 0.1, 0.2, 0.35])
        threshold = rng.choice([2.0, 4.0, 6.5])
        total = n / SR
        ranges = []
        t = rng.uniform(0, 0.5)
        while t < total:
            e = t + rng.uniform(0.1, 2.0)
            ranges.append([round(t, 3), round(min(e, total), 3)])
            t = e + rng.uniform(0.05, 1.5)
        tb = 30 if audio else (fps or 30)
        v1 = []
        f = 0
        tf = int(total * tb)
        while f < tf:
            e = min(tf, f + rng.randint(1, 60))
            v1.append([f, e, rng.choice([1.0, 99999.0, 1.0, 2.0])])
            f = e
        manual = []
        for _ in range(rng.choice([0, 0, 1, 2])):
            a = round(rng.uniform(0, max(total, 0.1)), 3)
            manual.append([a, round(a + rng.uniform(0.05, 3.0), 3), rng.choice(["cut", "speed"]),
                           rng.choice([2.0, 1.5, 4.0])])
        case = {"n": n, "silent": silent, "path": path, "fps": fps, "cut_mode": mode, "silent_speed": silent_speed,
                "margin": margin, "threshold": threshold, "ranges": ranges, "v1": v1, "manual": manual}
        samples = make_samples(n, silent)
        cmds = []

        def fake_run(cmd, _cmds=cmds, _chunks=v1, _path=path, **_kw):
            _cmds.append(cmd)
            out_json = Path(cmd[cmd.index("--output") + 1])
            if _chunks:
                out_json.write_text(json.dumps({"version": "1", "source": _path, "chunks": _chunks}),
                                    encoding="utf-8")
            return mock.Mock(returncode=0)

        cfg = preview.CutSettings(margin, threshold, cut_mode=mode, silent_speed=silent_speed,
                                  manual=tuple(ManualEdit(a, b, act, sp) for a, b, act, sp in manual))
        with mock.patch.object(preview, "probe_fps", return_value=fps), \
                mock.patch.object(preview, "decode_mix", return_value=samples), \
                mock.patch.object(preview, "detect_speech", return_value=[tuple(r) for r in ranges]), \
                mock.patch.object(preview.subprocess, "run", side_effect=fake_run):
            try:
                r = preview.compute_preview(path, cfg, "C:\\ae\\auto-editor.exe", {})
                case["result"] = {
                    "peaks": [float(x) for x in r.peaks],
                    "regions": [[a, b, kind] for a, b, kind in r.regions],
                    "stats": r.stats,
                    "duration": r.duration,
                    "chunks": [list(c) for c in r.chunks],
                    "fps": r.fps,
                }
            except preview.PreviewError as e:
                case["error"] = str(e)
        # v1 の書き出し先（一時フォルダー）は毎回変わるので、印に置き換える
        case["cmds"] = [[("<OUT>" if a.endswith("v1.json") else a) for a in c] for c in cmds]
        out.append(case)
    return out


def main():
    rng = random.Random(20261211)
    data = {
        "output_ext": output_ext_cases(),
        "settings_lines": settings_cases(rng),
        "run_folder_name": folder_cases(),
        "preview": preview_cases(rng),
    }
    OUT.write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8", newline="\n")
    print(OUT, {k: len(v) for k, v in data.items()})


if __name__ == "__main__":
    with tempfile.TemporaryDirectory():
        main()
