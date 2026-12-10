"""Rust 版の処理の流れ（rust/crates/snipsync-pipeline）を、固定版の auto-editor の実物で Python 版と突き合わせる。

    1. cargo test -p snipsync-pipeline --test real_binary -- --ignored --test-threads=1
       （SNIPSYNC_AE・SNIPSYNC_WORK を設定。<作業>/rust/<形式>/ に書き、合成動画を <作業>/input/ に作る）
    2. .venv/Scripts/python.exe scripts/compare_pipeline_real.py <作業> <auto-editor.exe>
       （uv run は使わない。作業コピーに uv.lock が無いと版を解決し直し、共有の .venv を書き換える）

同じ入力・同じ設定で Python 版の run_pipeline を走らせて <作業>/python/<形式>/ に書き、ファイルの名前と中身を比べる。
テキスト（.xml・.fcpxml・.edl・.srt・.txt）は、出力先のパスの違い（生・/ 区切り・URL の % 表記）だけを置き換えて、
バイト列で比べる。メディア（.mp4・.wav）はバイト列で比べ、違えば長さを並べる。区間（chunks）と字幕（cues）は数値で比べる。
文字起こしは、Rust 版のテストと同じ文を返す偽物に差し替える（音声の読み込み・組み立て・声の検出は本物）。
"""
from __future__ import annotations

import json
import shutil
import sys
from pathlib import Path
from urllib.parse import quote

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import pipeline as pl  # noqa: E402


def stub_tr(key, *args):
    return f"{key}:{','.join(str(a) for a in args)}" if args else key


class W:
    def __init__(self, start, end, word):
        self.start, self.end, self.word = start, end, word


class S:
    def __init__(self, start, end, text, words):
        self.start, self.end, self.text, self.words = start, end, text, words


class Info:
    language = "ja"
    language_probability = 1.0
    duration = 0.0


def fake_transcribe(_wav, _model):
    segs = [S(0.1, 1.4, "最初の音", [W(0.1, 0.7, "最初"), W(0.7, 1.4, "の音")]),
            S(1.6, 3.2, "次の音", [W(1.6, 2.2, "次"), W(2.2, 3.2, "の音")])]
    return iter(segs), Info()


def run_python(ae, inp: Path, out: Path, params, transcribe=None):
    if out.exists():
        shutil.rmtree(out)
    out.mkdir(parents=True)
    logs = []
    res = pl.run_pipeline(ae, inp, out, params, on_log=lambda m, lvl="": logs.append((m, lvl)),
                          should_stop=lambda: False, tr=stub_tr, transcribe=transcribe)
    (out.parent / f"{out.name}.log").write_text("\n".join(f"[{lvl}] {m}" for m, lvl in logs), encoding="utf-8")
    (out.parent / f"{out.name}.result.json").write_text(json.dumps({
        "ok": res.ok, "chunks_tb": res.chunks_tb, "chunks": [list(c) for c in res.chunks],
        "cues": [[c.start, c.end, c.text] for c in res.cues], "markers_added": res.markers_added,
    }, ensure_ascii=False), encoding="utf-8")
    return res, logs


def path_forms(p: Path) -> list[str]:
    s = str(p)
    f = s.replace("\\", "/")
    return [s, f, quote(f, safe="/:")]


def compare_dir(py: Path, rs: Path) -> list[str]:
    notes = []
    py_files = sorted(str(p.relative_to(py)) for p in py.rglob("*") if p.is_file())
    rs_files = sorted(str(p.relative_to(rs)) for p in rs.rglob("*") if p.is_file())
    if py_files != rs_files:
        notes.append(f"ファイルの一覧が違う: Python {py_files} / Rust {rs_files}")
    for rel in sorted(set(py_files) & set(rs_files)):
        a, b = (py / rel).read_bytes(), (rs / rel).read_bytes()
        if Path(rel).suffix.lower() in (".xml", ".fcpxml", ".edl", ".srt", ".txt", ".md"):
            text = a.decode("utf-8")
            for old, new in zip(path_forms(py), path_forms(rs), strict=True):
                text = text.replace(old, new)
            a = text.encode("utf-8")
        if a == b:
            notes.append(f"一致: {rel}（{len(b)} バイト）")
        else:
            notes.append(f"不一致: {rel}（Python {len(a)} / Rust {len(b)} バイト）")
    return notes


def compare_result(py_json: Path, rs_json: Path) -> str:
    a = json.loads(py_json.read_text(encoding="utf-8"))
    b = json.loads(rs_json.read_text(encoding="utf-8"))
    same = all(a[k] == b[k] for k in ("ok", "chunks", "cues", "markers_added")) and (
        (not a["chunks"]) or a["chunks_tb"] == b["chunks_tb"])
    return ("一致" if same else "不一致") + f": ok={a['ok']}/{b['ok']} chunks={len(a['chunks'])}/{len(b['chunks'])} " \
        f"cues={len(a['cues'])}/{len(b['cues'])} markers={a['markers_added']}/{b['markers_added']}"


def main():
    work, ae = Path(sys.argv[1]), sys.argv[2]
    inp = work / "input" / "clip.mp4"
    assert inp.exists(), "先に Rust 版のテスト（real_binary）を走らせて、合成動画と Rust 版の出力を作る"
    report = []
    for key in ("premiere", "resolve", "final-cut-pro", "media"):
        params = pl.PipelineParams(margin=0.2, threshold=4.0, export_key=key, do_srt=False, model_size="small",
                                   markers=True, keep_chunks=True)
        res, logs = run_python(ae, inp, work / "python" / key, params)
        report.append(f"== {key}: ok={res.ok}")
        report += ["  " + n for n in compare_dir(work / "python" / key, work / "rust" / key)]
        report.append("  区間: " + compare_result(work / "python" / f"{key}.result.json",
                                                 work / "rust" / f"{key}.result.json"))
    params = pl.PipelineParams(margin=0.2, threshold=4.0, export_key="premiere", do_srt=True, model_size="small",
                               markers=True, txt=True, punctuate=False)
    res, logs = run_python(ae, inp, work / "python" / "srt", params, transcribe=fake_transcribe)
    report.append(f"== srt: ok={res.ok} srt={res.srt_path}")
    report += ["  " + n for n in compare_dir(work / "python" / "srt", work / "rust" / "srt")]
    report.append("  区間と字幕: " + compare_result(work / "python" / "srt.result.json",
                                                   work / "rust" / "srt.result.json"))
    # 映像が H.264 でない動画も、メディアを書き出せる（-vprofile high を付けない。PITFALLS 2026-12-11）
    for key, src in (("media_mpeg4", work / "input_mpeg4" / "part2.mp4"),
                     ("media_hevc", work / "input_hevc" / "hevc.mp4")):
        if not src.exists():
            report.append(f"== {key}: 入力が無い（{src}）")
            continue
        params = pl.PipelineParams(margin=0.2, threshold=4.0, export_key="media", do_srt=False, model_size="small",
                                   keep_chunks=True)
        res, logs = run_python(ae, src, work / "python" / key, params)
        report.append(f"== {key}: ok={res.ok}")
        report += ["  " + n for n in compare_dir(work / "python" / key, work / "rust" / key)]
        report.append("  区間: " + compare_result(work / "python" / f"{key}.result.json",
                                                 work / "rust" / f"{key}.result.json"))
    text = "\n".join(report)
    (work / "compare_report.txt").write_text(text, encoding="utf-8")
    print(text)


if __name__ == "__main__":
    main()
