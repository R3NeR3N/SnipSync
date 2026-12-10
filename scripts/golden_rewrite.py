"""字幕を保存したあとの、タイムラインの書き直し（Python 版 gui/export.py の rewrite_timeline）の正解データを書き出す。

    .venv\\Scripts\\python.exe scripts/golden_rewrite.py        # → rust/golden/rewrite.json

本物の処理（run_pipeline・auto-editor）は呼ばない。代わりの処理が、受け取った設定を記録し、見本のタイムライン
（rust/golden/nle_samples）を出力先へ写して結果を返す。記録するもの:
- run_pipeline に渡した設定（PipelineParams）と、出力先
- 戻り値（成功か・名前または理由）と、ログ
- 書き直したあとのタイムライン（.fcpxml・.xml）と、Resolve のマーカーの EDL の中身

突き合わせは rust/apps/desktop/src-tauri/tests/golden_rewrite.rs。
"""
from __future__ import annotations

import dataclasses
import json
import shutil
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core.manualcuts import to_json as manual_to_json  # noqa: E402
from snipsync.core.markers import cut_point_markers  # noqa: E402
from snipsync.core.pipeline import PipelineResult  # noqa: E402
from snipsync.core.transcript import Cue  # noqa: E402
from snipsync.gui import export  # noqa: E402
from snipsync.gui.translator import Translator  # noqa: E402

OUT = ROOT / "rust" / "golden" / "rewrite.json"
SAMPLES = ROOT / "rust" / "golden" / "nle_samples"

CUES = [
    {"start": 0.5, "end": 1.4, "text": "はじめ", "speaker": 0},
    {"start": 2.0, "end": 2.8, "text": "つぎ", "speaker": 1},
    {"start": 3.5, "end": 4.2, "text": "おわり", "speaker": 0},
]
CHUNKS = [[0, 30, 1.0], [30, 60, 99999.0], [60, 180, 1.0]]

CASES = [
    {   # Resolve: マーカーは EDL。カット点に、話者交代と字幕の先頭を足して、書き直す
        "name": "resolve_edl", "lang": "ja", "sample": "2026-06-20 11-04-28_resolve.fcpxml",
        "timeline": {"export": "resolve", "markers": True, "tb": 30.0, "chunks": CHUNKS},
        "settings": {"margin": 0.3, "threshold": 5.0, "cut_mode": "vad", "silence": "speed", "speed": 4.0,
                     "manual": [[2.5, 5.0, "cut", 8.0]]},
        "names": {"0": "Ren"}, "stem": "talk", "run_ok": True, "result_chunks": CHUNKS, "cut_marks": [1.0, 2.0],
    },
    {   # Premiere: マーカーはタイムラインの中。区間が予定と違えば、警告
        "name": "premiere_xml", "lang": "en", "sample": "2026-06-20 11-04-28_premiere.xml",
        "timeline": {"export": "premiere", "markers": True, "tb": 30.0, "chunks": CHUNKS},
        "settings": {},
        "names": {}, "stem": "talk", "run_ok": True, "result_chunks": [[0, 180, 1.0]], "cut_marks": [],
    },
    {   # マーカーなし: タイムラインは処理が書いたまま
        "name": "fcp_no_markers", "lang": "ja", "sample": "2026-06-20 11-04-28_final-cut-pro.fcpxml",
        "timeline": {"export": "final-cut-pro", "markers": False, "tb": 30.0, "chunks": CHUNKS},
        "settings": {"margin": 0.1, "silence": "cut", "speed": 3.0, "manual": []},
        "names": {}, "stem": "clip", "run_ok": True, "result_chunks": CHUNKS, "cut_marks": [],
    },
    {   # 処理が失敗した
        "name": "failed_run", "lang": "ja", "sample": "2026-06-20 11-04-28_resolve.fcpxml",
        "timeline": {"export": "resolve", "markers": True, "tb": 30.0, "chunks": CHUNKS},
        "settings": {}, "names": {}, "stem": "talk", "run_ok": False, "result_chunks": [], "cut_marks": [],
    },
    {   # 元の動画が無い（処理は呼ばない）
        "name": "no_source", "lang": "en", "sample": None,
        "timeline": {"export": "resolve", "markers": True, "tb": 30.0, "chunks": CHUNKS},
        "settings": {}, "names": {}, "stem": "talk", "run_ok": True, "result_chunks": [], "cut_marks": [],
    },
]

# Rust の PipelineParams と比べる項目（Python の名前）
PARAM_FIELDS = ("margin", "threshold", "export_key", "do_srt", "model_size", "use_gpu", "snap_srt", "cut_mode",
                "silent_speed", "hotwords", "diarize", "num_speakers", "speaker_labels", "markers", "line_chars",
                "txt", "md", "refine_timing", "tidy_speakers", "keep_chunks", "reading", "language", "multilingual",
                "punctuate", "hold_subtitles", "out_stem", "ui_lang")


def run_case(case: dict, work: Path) -> dict:
    src_dir, out_dir = work / "src", work / "out"
    src_dir.mkdir()
    out_dir.mkdir()
    source = src_dir / "talk.mp4"
    if case["sample"] is not None:
        source.write_bytes(b"")
    timeline = {**case["timeline"], "path": str(out_dir / f"{case['stem']}_snipsynced.x"), "source": str(source)}
    record: dict = {"calls": []}

    def fake_run(ae, inp, out, params, on_log, should_stop, tr):
        p = dataclasses.asdict(params)
        record["calls"].append({
            "ae": str(ae), "inp_name": Path(inp).name, "out_is_out_dir": Path(out) == out_dir,
            "params": {k: p[k] for k in PARAM_FIELDS} | {"manual_edits": manual_to_json(list(params.manual_edits))},
        })
        if not case["run_ok"]:
            return PipelineResult(ok=False, stopped=False, timeline_path=None, srt_path=None)
        ext = Path(case["sample"]).suffix
        tl = Path(out) / f"{params.out_stem}_snipsynced{ext}"
        shutil.copyfile(SAMPLES / case["sample"], tl)
        result = PipelineResult(ok=True, stopped=False, timeline_path=tl, srt_path=None,
                                chunks=[list(c) for c in case["result_chunks"]], chunks_tb=30.0)
        if params.markers and params.export_key == "resolve":
            result.marker_cuts = cut_point_markers(case["cut_marks"] + [6.0], tr("marker_cut"))
            result.marker_edl_path = Path(out) / f"{params.out_stem}_markers.edl"
            result.markers_added = len(result.marker_cuts)
        return result

    export.run_pipeline = fake_run
    export.get_auto_editor_path = lambda log: Path("C:/ae/auto-editor.exe")
    logs: list = []
    tr = Translator(case["lang"])
    cues = [Cue(c["start"], c["end"], c["text"], c["speaker"]) for c in CUES]
    names = {int(k): v for k, v in case["names"].items()}
    ok, detail, _result = export.rewrite_timeline(
        timeline=timeline, settings=case["settings"], out_dir=out_dir, stem=case["stem"], cues=cues, names=names,
        saved=True, lang=case["lang"], tr=tr, log=lambda m, t="": logs.append([m, t]))
    files = {}
    for f in sorted(out_dir.iterdir()):
        files[f.name] = f.read_bytes().decode("utf-8").replace("\r\n", "\n")
    return {"ok": ok, "detail": detail, "logs": logs, "calls": record["calls"], "files": files}


def main() -> None:
    cases = []
    for case in CASES:
        with tempfile.TemporaryDirectory(prefix="snipsync-golden-rewrite-") as tmp:
            out = run_case(case, Path(tmp))
        cases.append({"input": {**case, "cues": CUES}, "output": out})
    OUT.write_text(json.dumps({"cases": cases}, ensure_ascii=False, indent=1) + "\n", encoding="utf-8")
    print(f"OK: {OUT}（{len(cases)} 件）")


if __name__ == "__main__":
    main()
