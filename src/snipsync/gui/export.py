"""書き出しまわり（タイムライン・マーカー・セッション）。画面に依存しない。処理の本体は snipsync.core。

字幕を保存するときの、タイムラインへの反映（話者交代のマーカーを足す・手動の区間が変わっていたら書き直す）を、ここにまとめる。
"""
from __future__ import annotations

import dataclasses
from pathlib import Path

from snipsync.core.aebin import get_auto_editor_path
from snipsync.core.manualcuts import from_json as manual_from_json
from snipsync.core.markers import (
    add_markers,
    merge_head_marker,
    resolve_marks,
    speaker_turn_markers,
    subtitle_head_marker,
    write_marker_edl,
)
from snipsync.core.pipeline import PipelineParams, run_pipeline
from snipsync.core.session import Session, session_path, write_session
from snipsync.core.subtitle_edit import CueEditor


def timeline_info(result, source, params) -> dict:
    """字幕と一緒に持つ、書き出したタイムラインの情報（無ければ空）。"""
    chunks, tb = getattr(result, "chunks", None), getattr(result, "chunks_tb", 0.0)
    if not (result.ok and chunks and tb and result.timeline_path):
        return {}
    return {"path": str(result.timeline_path), "source": str(source), "tb": tb,
            "chunks": chunks, "base_chunks": getattr(result, "base_chunks", None) or chunks,
            "export": params.export_key, "markers": bool(params.markers)}


def add_speaker_markers(result, saved: bool, saved_cues, names, lang: str, tr, log=None) -> int:
    """保存した字幕（編集後）から、話者交代のマーカーをタイムラインへ入れる。入れた数を返す。"""
    if not result.speaker_markers_pending:
        return 0
    result.speaker_markers_pending = False
    if not saved:
        if log:
            log(tr("log_markers_speaker_skipped"), "muted")
        return 0
    speaker = speaker_turn_markers(saved_cues or [], lang, names)
    head = subtitle_head_marker(saved_cues or [], tr("marker_srt_head"))
    if result.marker_edl_path:          # Resolve: マーカーは EDL。カット点に、話者交代を足して、書き直す
        try:
            written = write_marker_edl(result.marker_edl_path, result.timeline_path,
                                       resolve_marks(result.marker_cuts, speaker, head), title=result.marker_edl_path.stem)
        except Exception:
            written = 0
        count = len(speaker) if written else 0
        result.markers_added = written or result.markers_added
    else:
        added = add_markers(result.timeline_path, merge_head_marker(speaker, head))
        count = len(speaker) if added else 0
        result.markers_added += added
    if count and log:
        log(tr("log_markers_speaker_added", count), "success")
    return count


def rewrite_timeline(*, timeline: dict, settings: dict, out_dir, stem: str, cues, names, saved: bool = True,
                     lang: str, tr, log):
    """タイムライン（と、マーカー）を、settings の手動の区間で書き直す。呼んだスレッドで、最後まで行う。
    返す: (成功か, 名前または理由, 書き直した処理の結果)。"""
    source = Path(timeline.get("source", ""))
    if not source.exists():
        return False, tr("ed_reexport_nosource"), None
    params = PipelineParams(
        margin=float(settings.get("margin", 0.2)), threshold=float(settings.get("threshold", 4.0)),
        export_key=timeline.get("export", "resolve"), do_srt=False, model_size="small",
        cut_mode=settings.get("cut_mode", "threshold"),
        silent_speed=float(settings.get("speed", 8.0)) if settings.get("silence") == "speed" else None,
        markers=bool(timeline.get("markers")), keep_chunks=True, punctuate=False,
        manual_edits=tuple(manual_from_json(settings.get("manual"))), out_stem=stem, ui_lang=lang)
    ae = get_auto_editor_path(log)
    result = run_pipeline(ae, source.resolve(), Path(out_dir), params, on_log=log, should_stop=lambda: False, tr=tr)
    if not result.ok:
        return False, tr("ed_reexport_failed_run"), result
    if params.markers:                              # 話者交代のマーカーを、いまの字幕で足す
        result.speaker_markers_pending = True
        add_speaker_markers(result, saved, cues, names, lang, tr, log)
    expected = timeline.get("chunks")
    if expected and [list(c) for c in result.chunks] != [list(c) for c in expected]:
        log(tr("log_reexport_mismatch"), "warn")
    return True, Path(result.timeline_path).name, result


def stem_of_timeline(timeline_path: str | Path) -> str:
    """タイムラインのファイル名から、書き直すときの名前の幹（`_snipsynced` を除く）。"""
    p = Path(timeline_path)
    stem = p.name[:-len(p.suffix)] if p.suffix else p.name
    return stem[:-len("_snipsynced")] if stem.endswith("_snipsynced") else stem


def write_run_session(path_base, *, title: str, source: str, settings: dict, cues, timeline: dict, state: dict | None = None) -> Path:
    """字幕のそばに、編集の続きを残すファイル（セッション）を書く。state は、字幕の編集の状態（無ければ、cues から作る）。"""
    return write_session(session_path(path_base), Session(
        title=title, source=str(source), settings=settings, editor=state or CueEditor(cues).export_state(), timeline=timeline or {}))


def replace_params(params: PipelineParams, **kw) -> PipelineParams:
    return dataclasses.replace(params, **kw)
