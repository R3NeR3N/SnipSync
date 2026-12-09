"""字幕を消すと同時にカットする: 時刻の対応（core/timemap.py）、編集の印（CueEditor）、セッションのタイムラインの情報。"""
import json
import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).parent.parent / "src"))

from snipsync.core import session as sess  # noqa: E402
from snipsync.core.autoeditor import CUT_SPEED  # noqa: E402
from snipsync.core.manualcuts import CUT, ManualEdit, apply_manual_edits  # noqa: E402
from snipsync.core.subtitle_edit import CueEditor  # noqa: E402
from snipsync.core.subtitles import Cue  # noqa: E402
from snipsync.core.timemap import (  # noqa: E402
    MIN_CUE_LENGTH,
    TimeMap,
    edited_range_to_source,
    manual_retime,
    retime_cues,
)

TB = 30.0
# 元の動画: 0-10 秒 残す / 10-20 秒 カット / 20-40 秒 残す / 40-50 秒 4 倍速 / 50-60 秒 残す
CHUNKS = [(0, 300, 1.0), (300, 600, CUT_SPEED), (600, 1200, 1.0), (1200, 1500, 4.0), (1500, 1800, 1.0)]


def test_the_time_map_converts_both_ways_across_cuts_and_speed_ups():
    tm = TimeMap(CHUNKS, TB)
    assert tm.duration == pytest.approx(10 + 20 + 2.5 + 10)                       # 残る 10 + 20、4 倍速の 10 秒が 2.5 秒、残る 10
    assert tm.edited_to_source(5.0) == pytest.approx(5.0)
    assert tm.edited_to_source(10.0) == pytest.approx(20.0)                       # カットの先へ飛ぶ
    assert tm.edited_to_source(31.0) == pytest.approx(40.0 + 1.0 * 4)             # 4 倍速の中: 編集後 1 秒 = 元の 4 秒
    assert tm.source_to_edited(25.0) == pytest.approx(15.0)
    assert tm.source_to_edited(15.0) == pytest.approx(10.0)                       # 切られた所は、次に残る所の頭
    assert tm.source_to_edited(999.0) == pytest.approx(tm.duration)


def test_an_edited_range_becomes_a_source_range_with_the_margin_and_clamped_to_the_video():
    tm = TimeMap(CHUNKS, TB)
    a, b = edited_range_to_source(tm, 12.0, 14.0, margin=0.1)
    assert (a, b) == (pytest.approx(22.0 - 0.1), pytest.approx(24.0 + 0.1))
    a0, b0 = edited_range_to_source(tm, 0.02, 1.0, margin=0.1)
    assert a0 == 0.0                                                              # 先頭より前へは、出ない
    a1, b1 = edited_range_to_source(tm, tm.duration - 1.0, tm.duration, margin=5.0)
    assert b1 <= 60.0 + 1e-6                                                      # 終わりより後へも、出ない
    cross = edited_range_to_source(tm, 8.0, 12.0)                                 # すでにカットされた所をまたぐ
    assert cross == (pytest.approx(8.0), pytest.approx(22.0))


def test_cutting_a_deleted_cue_shifts_every_later_cue_forward_by_the_cut_length():
    old = TimeMap(CHUNKS, TB)
    rng = edited_range_to_source(old, 12.0, 14.0, margin=0.0)                    # 元の 22-24 秒
    new_chunks = apply_manual_edits(CHUNKS, TB, [ManualEdit(*rng, CUT)])
    new = TimeMap(new_chunks, TB)
    assert new.duration == pytest.approx(old.duration - 2.0)
    cues = [Cue(0.0, 5.0, "前", 0), Cue(12.0, 14.0, "消す", 0), Cue(16.0, 19.0, "後", 1), Cue(31.0, 33.0, "倍速のあと", 1)]
    out = retime_cues([c for c in cues if c.text != "消す"], old, new)
    assert [(c.start, c.end, c.text) for c in out] == [(0.0, 5.0, "前"), (14.0, 17.0, "後"), (29.0, 31.0, "倍速のあと")]


def test_a_cue_swallowed_by_the_cut_disappears_and_a_partly_cut_cue_is_shortened():
    old = TimeMap(CHUNKS, TB)
    new = TimeMap(apply_manual_edits(CHUNKS, TB, [ManualEdit(22.0, 26.0, CUT)]), TB)
    swallowed = Cue(12.5, 13.5, "のまれる", 0)                                    # 元の 22.5-23.5 秒: すべてカット内
    partial = Cue(11.0, 15.0, "一部", 0)                                          # 元の 21-25 秒: 後ろ側がカット内
    out = retime_cues([swallowed, partial], old, new)
    assert [c.text for c in out] == ["一部"]
    assert out[0].start == pytest.approx(11.0) and out[0].end - out[0].start < 4.0 and out[0].end - out[0].start >= MIN_CUE_LENGTH


def test_a_cue_that_was_already_tiny_is_kept_when_the_cut_does_not_touch_it():
    old = TimeMap(CHUNKS, TB)
    new = TimeMap(apply_manual_edits(CHUNKS, TB, [ManualEdit(22.0, 26.0, CUT)]), TB)
    tiny = Cue(1.0, 1.02, "ん", 0)                                                # 文字起こしが作った、0.02 秒の字幕
    swallowed_tiny = Cue(12.6, 12.62, "の", 0)                                    # 元の 22.6 秒: カットの中
    out = retime_cues([tiny, swallowed_tiny], old, new)
    assert [c.text for c in out] == ["ん"]
    ed = CueEditor([Cue(1.0, 1.02, "ん", 0), Cue(2.0, 5.0, "あ", 0)])
    ed.retime(lambda t: t)
    assert [c.text for c in ed.cues] == ["ん", "あ"]


def test_without_any_new_cut_the_times_do_not_change():
    tm = TimeMap(CHUNKS, TB)
    cues = [Cue(1.0, 2.0, "a", 0), Cue(11.0, 13.0, "b", 1), Cue(30.5, 32.0, "c", None)]
    out = retime_cues(cues, tm, TimeMap(CHUNKS, TB))
    assert [(c.start, c.end) for c in out] == [(1.0, 2.0), (11.0, 13.0), (30.5, 32.0)]


# ── CueEditor: カットの印 ─────────────────────────────────────────────────────────────────
def editor():
    return CueEditor([Cue(0.0, 5.0, "あ", 0), Cue(5.0, 8.0, "い", 1), Cue(8.0, 12.0, "う", 0)])


def test_delete_and_cut_removes_the_cue_marks_the_span_and_undoes_together():
    ed = editor()
    ed.delete_and_cut(1, (5.0, 8.0))
    assert [c.text for c in ed.cues] == ["あ", "う"] and ed.cuts == [(5.0, 8.0)] and ed.dirty
    assert ed.undo()
    assert [c.text for c in ed.cues] == ["あ", "い", "う"] and ed.cuts == []
    assert ed.redo() and ed.cuts == [(5.0, 8.0)]


def test_a_plain_delete_leaves_no_cut():
    ed = editor()
    ed.delete(1)
    assert ed.cuts == [] and len(ed) == 2


def test_the_cut_marks_survive_the_session_state_and_make_it_dirty_when_added():
    ed = editor()
    ed.delete_and_cut(0, (0.0, 5.2))
    back = CueEditor.from_state(json.loads(json.dumps(ed.export_state())))
    assert back.cuts == [(0.0, 5.2)] and not back.dirty
    assert editor().export_state()["cuts"] == []


def test_retime_moves_cues_and_the_original_clears_the_marks_and_the_history_and_drops_tiny_cues():
    ed = editor()
    ed.set_text(0, "あ！")
    ed.delete_and_cut(1, (5.0, 8.0))
    ed.retime(lambda t: t if t <= 5.0 else max(5.0, t - 3.0))
    assert [(c.start, c.end, c.text) for c in ed.cues] == [(0.0, 5.0, "あ！"), (5.0, 9.0, "う")]
    assert ed.cuts == [] and not ed.can_undo and not ed.can_redo
    assert ed.is_changed(0) and not ed.is_changed(1)                              # 変えた印は、付け直したあとも、そのまま
    tiny = editor()
    tiny.retime(lambda t: 1.0 if 5.0 <= t <= 8.0 else t)                          # 「い」が、長さ 0 になる
    assert [c.text for c in tiny.cues] == ["あ", "う"]


# ── セッションのタイムラインの情報 ──────────────────────────────────────────────────────────
def session_with(tl, cuts=None):
    ed = editor()
    state = ed.export_state()
    if cuts is not None:
        state["cuts"] = cuts
    return sess.Session(title="t", source="x.mp4", editor=state, timeline=tl)


def good_timeline():
    return {"path": "D:/out/t_snipsynced.fcpxml", "source": "x.mp4", "tb": 30.0, "chunks": [[0, 300, 1.0], [300, 600, 99999.0]],
            "export": "resolve", "markers": True, "export_pending": False}


def test_the_session_keeps_the_timeline_and_the_pending_cuts(tmp_path):
    path = tmp_path / "t.snipsync.json"
    sess.write_session(path, session_with(good_timeline(), [[5.0, 8.0]]))
    got = sess.read_session(path)
    assert got.timeline["chunks"] == [[0, 300, 1.0], [300, 600, 99999.0]] and got.timeline["tb"] == 30.0
    assert got.timeline["export"] == "resolve" and got.timeline["markers"] is True
    assert CueEditor.from_state(got.editor).cuts == [(5.0, 8.0)]


@pytest.mark.parametrize("tl", [
    None, "x", {}, {"tb": 30.0}, {"tb": 0, "chunks": [[0, 1, 1.0]]}, {"tb": 30.0, "chunks": []}, {"tb": 30.0, "chunks": [[5, 1, 1.0]]},
    {"tb": 30.0, "chunks": [[0, 1]]}, {"tb": "30", "chunks": [[0, 1, 1.0]]}, {"tb": float("nan"), "chunks": [[0, 1, 1.0]]},
])
def test_a_malformed_timeline_drops_only_this_feature_and_the_rest_still_opens(tmp_path, tl):
    path = tmp_path / "t.snipsync.json"
    data = {"format": 1, "title": "t", "editor": editor().export_state(), "timeline": tl}
    path.write_text(json.dumps(data), encoding="utf-8")
    got = sess.read_session(path)
    assert got.timeline == {} and len(got.editor["items"]) == 3


def test_malformed_pending_cuts_are_refused(tmp_path):
    path = tmp_path / "t.snipsync.json"
    for bad in ("x", [[1]], [["a", "b"]], [[1, float("inf")]]):
        state = editor().export_state()
        state["cuts"] = bad
        path.write_text(json.dumps({"format": 1, "editor": state}), encoding="utf-8")
        with pytest.raises(sess.SessionError):
            sess.read_session(path)


def test_a_session_written_before_this_feature_still_opens(tmp_path):
    path = tmp_path / "old.snipsync.json"
    state = editor().export_state()
    del state["cuts"]
    path.write_text(json.dumps({"format": 1, "title": "old", "editor": state}), encoding="utf-8")
    got = sess.read_session(path)
    assert got.timeline == {} and CueEditor.from_state(got.editor).cuts == []


# ── .srt の置き場所の案内 ───────────────────────────────────────────────────────────────────
def test_timecode_uses_the_timeline_frame_rate_or_falls_back_to_seconds():
    from snipsync.core.timemap import timecode
    assert timecode(19.7, 60.0) == "00:00:19:42"
    assert timecode(0.0, 60.0) == "00:00:00:00"
    assert timecode(3725.5, 30.0) == "01:02:05:15"
    assert timecode(19.7, 29.97) == "00:00:19:21"                                 # 29.97 は、30 の目盛りで数える
    assert timecode(19.7, None) == "00:00:19.7"
    assert timecode(-1.0, 30.0) == "00:00:00:00"


def test_the_placement_note_gives_the_time_of_the_first_subtitle():
    from snipsync.core.timemap import srt_placement_lines
    tr = lambda key, *args: f"{key}:{'|'.join(map(str, args))}"  # noqa: E731
    assert srt_placement_lines(19.7, 60.0, tr) == ["log_srt_place:00:00:19:42|19.7"]
    assert srt_placement_lines(23.2, 50.0, tr) == ["log_srt_place:00:00:23:10|23.2"]


def test_the_subtitle_head_marker_sits_at_the_first_cue_and_merges_with_a_marker_on_the_same_frame():
    from snipsync.core.markers import merge_head_marker, resolve_marks, subtitle_head_marker
    cues = [Cue(23.2, 25.0, "a", 0), Cue(30.0, 31.0, "b", 1)]
    head = subtitle_head_marker(cues, "字幕の先頭")
    assert head == [(23.2, "字幕の先頭")] and subtitle_head_marker([], "x") == []
    marks = resolve_marks([(10.0, "カット 1")], [(23.2, "話者1"), (30.0, "話者2")], head)
    assert [(t, n) for t, n, _ in marks] == [(10.0, "カット 1"), (23.2, "字幕の先頭 / 話者1"), (30.0, "話者2")]
    assert marks[1][2] == "ResolveColorGreen"
    alone = resolve_marks([(10.0, "カット 1")], [], head)
    assert [(t, n, c) for t, n, c in alone] == [(10.0, "カット 1", "ResolveColorBlue"), (23.2, "字幕の先頭", "ResolveColorGreen")]
    assert merge_head_marker([(5.0, "x")], head) == [(5.0, "x"), (23.2, "字幕の先頭")]


# ── 手動の区間の足し引きで、字幕の時刻を付け直す ────────────────────────────────────────────────
def _timeline(chunks=None, base=True):
    tl = {"chunks": chunks or CHUNKS, "tb": TB}
    if base:
        tl["base_chunks"] = CHUNKS
    return tl


def test_manual_retime_overlays_the_edits_on_the_auto_sections_and_maps_times_through_the_source():
    edits = [ManualEdit(2.0, 4.0, CUT)]
    new_chunks, fn = manual_retime(_timeline(), edits)
    assert new_chunks == [list(c) for c in apply_manual_edits(CHUNKS, TB, edits)]
    assert fn(1.0) == pytest.approx(1.0)                         # 切った所より前は、そのまま
    assert fn(5.0) == pytest.approx(3.0)                         # あとは、切った 2 秒ぶん早くなる
    assert fn(3.0) == pytest.approx(2.0)                         # 切った所の中は、切った所の頭へ寄る


def test_manual_retime_can_take_an_edit_away_again_and_returns_to_the_auto_sections():
    edits = [ManualEdit(2.0, 4.0, CUT)]
    cut_chunks, _ = manual_retime(_timeline(), edits)
    back, fn = manual_retime(_timeline(chunks=cut_chunks), [])
    assert back == [list(c) for c in CHUNKS]
    assert fn(3.0) == pytest.approx(5.0)


def test_manual_retime_does_nothing_when_nothing_changes_or_the_information_is_missing():
    assert manual_retime(_timeline(), []) is None
    assert manual_retime(_timeline(base=False), [ManualEdit(2.0, 4.0, CUT)]) is None
    assert manual_retime({"base_chunks": CHUNKS, "chunks": CHUNKS}, [ManualEdit(2.0, 4.0, CUT)]) is None    # tb が無い


def test_retime_can_keep_the_pending_cut_marks_because_they_are_in_source_seconds():
    ed = CueEditor([Cue(0.0, 2.0, "a", 0), Cue(5.0, 8.0, "b", 0)])
    ed._cuts = [(1.0, 2.0)]
    ed.retime(lambda t: t - 1.0, keep_cuts=True)
    assert ed.cuts == [(1.0, 2.0)] and ed.cues[1].start == 4.0
    ed.retime(lambda t: t)
    assert ed.cuts == []


# ── 手動のカットを外すと、消えた字幕も、短くなった字幕も、戻る（元に戻せる付け直し）──────────────────────────
def _retime_to(ed, timeline, edits):
    new_chunks, rt = manual_retime(timeline, edits)
    ed.retime_lossless(rt)
    return {**timeline, "chunks": new_chunks}


def _four_cues():
    return CueEditor([Cue(0.5, 1.5, "前", 0), Cue(2.5, 3.5, "カットの中", 0), Cue(4.0, 6.0, "半分かかる", 1), Cue(8.0, 9.0, "あと", 1)])


def test_cues_swallowed_by_a_manual_cut_come_back_when_the_cut_is_taken_away():
    ed = _four_cues()
    tl = _retime_to(ed, _timeline(), [ManualEdit(2.0, 5.0, CUT)])
    assert [c.text for c in ed.cues] == ["前", "半分かかる", "あと"]                   # 「カットの中」は消える
    assert ed.cues[1].end - ed.cues[1].start == pytest.approx(1.0)                  # 半分かかる字幕は、短くなる
    _retime_to(ed, tl, [])
    assert [(c.text, c.start, c.end) for c in ed.cues] == [("前", 0.5, 1.5), ("カットの中", 2.5, 3.5), ("半分かかる", 4.0, 6.0), ("あと", 8.0, 9.0)]


def test_a_cue_comes_back_in_time_order_and_keeps_the_text_that_was_typed_meanwhile():
    ed = _four_cues()
    tl = _retime_to(ed, _timeline(), [ManualEdit(2.0, 5.0, CUT)])
    ed.set_text(0, "前（直した）")
    tl = _retime_to(ed, tl, [ManualEdit(6.0, 7.0, CUT)])                            # カットを、別の所へ動かす
    assert [c.text for c in ed.cues] == ["前（直した）", "カットの中", "半分かかる", "あと"]
    assert ed.cues[1].start == pytest.approx(2.5)


def test_the_original_for_revert_is_also_restored_when_the_cut_is_taken_away():
    ed = _four_cues()
    tl = _retime_to(ed, _timeline(), [ManualEdit(2.0, 5.0, CUT)])
    assert not ed.is_changed(1)                                                     # 付け直しだけでは、「直した」ことにならない
    _retime_to(ed, tl, [])
    assert [not ed.is_changed(i) for i in range(len(ed))] == [True] * 4


ORIGINAL_FOUR = [("前", 0.5, 1.5), ("カットの中", 2.5, 3.5), ("半分かかる", 4.0, 6.0), ("あと", 8.0, 9.0)]


def test_undo_keeps_where_each_cue_came_from_so_the_cut_can_still_be_taken_away():
    """元に戻すで、字幕の「元の動画の秒」を捨てると、カットを外しても、短くなった字幕が元の長さに戻らない。"""
    ed = _four_cues()
    tl = _retime_to(ed, _timeline(), [ManualEdit(2.0, 5.0, CUT)])
    ed.set_text(0, "x")
    ed.undo()
    _retime_to(ed, tl, [])
    assert [(c.text, c.start, c.end) for c in ed.cues] == ORIGINAL_FOUR


def test_redo_keeps_where_each_cue_came_from_too():
    ed = _four_cues()
    tl = _retime_to(ed, _timeline(), [ManualEdit(2.0, 5.0, CUT)])
    ed.set_text(0, "x")
    ed.undo()
    ed.redo()
    _retime_to(ed, tl, [])
    assert [(c.start, c.end) for c in ed.cues] == [(s, e) for _t, s, e in ORIGINAL_FOUR]


def test_revert_after_a_cut_still_lets_the_cut_be_taken_away():
    ed = _four_cues()
    tl = _retime_to(ed, _timeline(), [ManualEdit(2.0, 5.0, CUT)])
    ed.set_text(1, "直した")                                                        # 短くなった「半分かかる」
    ed.revert(1)
    _retime_to(ed, tl, [])
    assert [(c.text, c.start, c.end) for c in ed.cues] == ORIGINAL_FOUR


def test_dropped_cues_survive_a_session_round_trip(tmp_path):
    ed = _four_cues()
    tl = _retime_to(ed, _timeline(), [ManualEdit(2.0, 5.0, CUT)])
    path = tmp_path / "s.snipsync.json"
    sess.write_session(path, sess.Session(title="t", source="x", settings={}, editor=ed.export_state(), timeline=tl))
    loaded = sess.read_session(path)
    ed2 = CueEditor.from_state(loaded.editor)
    assert [c.text for c in ed2.cues] == ["前", "半分かかる", "あと"]
    _retime_to(ed2, loaded.timeline or tl, [])
    assert [c.text for c in ed2.cues] == ["前", "カットの中", "半分かかる", "あと"]


def test_a_broken_retiming_record_is_refused(tmp_path):
    ed = _four_cues()
    state = ed.export_state()
    state["item_src"] = [[1.0, 2.0]]                                                # 件数も形も合わない
    path = tmp_path / "bad.snipsync.json"
    sess.write_session(path, sess.Session(title="t", source="x", settings={}, editor=state, timeline={}))
    with pytest.raises(sess.SessionError):
        sess.read_session(path)


def test_editor_history_ticks_order_the_operations():
    ed = CueEditor([Cue(0.0, 1.0, "a", 0), Cue(2.0, 3.0, "b", 0)])
    assert ed.undo_tick == 0 and ed.redo_tick == 0
    ed.delete(0)
    first = ed.undo_tick
    ed.set_text(0, "c")
    assert ed.undo_tick > first
    ed.undo()
    assert ed.redo_tick > first and ed.undo_tick == first
    ed.redo()
    assert ed.redo_tick == 0
