"""文字起こしの抜けを埋める（core/gapfill.py）。Whisper が、長い音声の一部をまとめて飛ばしたときに、補う。"""
import sys
from pathlib import Path
from types import SimpleNamespace as NS

import pytest

sys.path.insert(0, str(Path(__file__).parent.parent / "src"))

from snipsync.core import gapfill  # noqa: E402
from snipsync.core.gapfill import fill_gaps, find_gaps, uncovered_speech  # noqa: E402


def seg(start, end, text="あ", nsp=0.0, lp=-0.2, words=None):
    return NS(start=start, end=end, text=text, no_speech_prob=nsp, avg_logprob=lp, words=words or [])


def test_speech_that_has_no_subtitle_is_found_with_a_margin_around_each_subtitle():
    speech = [(0.0, 10.0)]
    pieces = uncovered_speech(speech, [seg(2.0, 3.0)])
    assert pieces == [(0.0, pytest.approx(1.6)), (pytest.approx(3.4), 10.0)]
    assert uncovered_speech(speech, [seg(0.0, 10.0)]) == []
    assert uncovered_speech([], [seg(0.0, 1.0)]) == []


def test_only_stretches_with_enough_unexplained_speech_are_reported_and_close_ones_are_joined():
    speech = [(0.0, 1.0), (4.0, 5.0), (5.5, 9.5), (30.0, 31.0)]
    gaps = find_gaps(speech, [seg(0.0, 1.0), seg(30.0, 31.0)], total=40.0)
    assert gaps == [(pytest.approx(3.7), pytest.approx(9.8))]                      # 4〜9.5 秒（5 秒ぶん）。前後に 0.3 秒
    short = find_gaps([(0.0, 1.0), (5.0, 6.5)], [seg(0.0, 1.0)], total=40.0)         # 1.5 秒だけ: 少ないので、やり直さない
    assert short == []


def test_skipped_stretches_are_transcribed_again_and_added_with_times_shifted_to_the_timeline():
    existing = [seg(0.0, 1.0, "最初"), seg(30.0, 32.0, "最後")]
    speech = [(0.0, 1.0), (5.0, 28.0), (30.0, 32.0)]
    calls = []

    def window(a, b):
        calls.append((round(a, 1), round(b, 1)))
        if a > 5.0:                                          # 2 回目以降は、もう無い
            return []
        return [seg(0.5, 3.0, "台詞1", words=[NS(start=0.5, end=1.0, word="台")]), seg(4.0, 20.0, "台詞2")]

    merged, count, seconds = fill_gaps(existing, speech, 40.0, window)
    assert calls[0] == (4.8, 28.2)             # 声の範囲（5〜28 秒）の前後に 0.2 秒
    assert [s.text for s in merged] == ["最初", "台詞1", "台詞2", "最後"]
    assert count == 2 and seconds == pytest.approx(0.5 + 16.0)
    first = merged[1]
    assert first.start == pytest.approx(4.8 + 0.5) and first.words[0].start == pytest.approx(4.8 + 0.5)
    assert [s.start for s in merged] == sorted(s.start for s in merged)             # 時刻順


def test_nothing_is_transcribed_again_when_there_is_no_gap():
    def window(a, b):
        raise AssertionError("抜けが無いのに、やり直した")

    segs = [seg(0.0, 5.0), seg(5.2, 10.0)]
    merged, count, _ = fill_gaps(segs, [(0.0, 10.0)], 10.0, window)
    assert merged == segs and count == 0


def test_only_lines_whisper_itself_would_discard_are_dropped():
    speech = [(5.0, 15.0)]

    def window(a, b):
        if a > 5.0:                                          # 2 回目以降は、もう無い
            return []
        return [seg(0.0, 2.0, "正しい（声ではない確率が高くても、自信がある）", nsp=0.91, lp=-0.14),
                seg(3.0, 5.0, "でたらめ", nsp=0.9, lp=-1.8),
                seg(6.0, 7.0, "  ", nsp=0.0, lp=0.0)]

    merged, count, _ = fill_gaps([], speech, 20.0, window)
    assert [s.text for s in merged] == ["正しい（声ではない確率が高くても、自信がある）"] and count == 1


def test_lines_that_land_inside_an_existing_subtitle_are_not_added_twice():
    existing = [seg(10.0, 10.5, "A")]
    speech = [(0.0, 40.0)]

    def window(a, b):
        if a > 1.0:
            return []
        return [seg(9.9, 10.4, "重なる"), seg(20.0, 22.0, "新しい")]

    merged, count, _ = fill_gaps(existing, speech, 40.0, window)
    assert [s.text for s in merged] == ["A", "新しい"] and count == 1


def test_when_whisper_skips_the_rest_after_one_short_line_the_window_is_moved_forward_and_tried_again():
    """実測した事象: 区間の先頭の短い 1 行だけを出して、残りを飛ばす。先頭を進めると、全部が文字になる。"""
    speech = [(1.0, 30.0)]
    starts = []

    def window(a, b):
        starts.append(round(a, 1))
        if a < 1.5:                                         # 先頭の「よーい」だけ出して、あとを飛ばす
            return [seg(0.1, 0.8, "よーい")]
        return [seg(0.5, 10.0, "台詞1"), seg(11.0, b - a, "台詞2")]

    merged, count, _ = fill_gaps([seg(0.0, 0.5, "開始"), seg(33.0, 35.0, "終わり")], speech, 40.0, window)
    assert len(starts) == 2 and starts[1] > starts[0]
    assert [s.text for s in merged] == ["開始", "よーい", "台詞1", "台詞2", "終わり"] and count == 3


def test_a_window_that_makes_no_progress_does_not_loop_forever():
    n = {"calls": 0}

    def window(a, b):
        n["calls"] += 1
        return [seg(0.0, 0.1, "あ")]                       # 毎回、ほとんど進まない

    merged, count, _ = fill_gaps([], [(0.0, 30.0)], 30.0, window)
    assert n["calls"] <= gapfill.MAX_ROUNDS and count <= n["calls"]


def test_an_empty_answer_ends_the_window():
    calls = []
    merged, count, seconds = fill_gaps([], [(0.0, 30.0)], 30.0, lambda a, b: calls.append(a) or [])
    assert merged == [] and count == 0 and seconds == 0.0 and len(calls) == 1


def test_a_one_word_line_that_claims_the_whole_window_does_not_hide_the_rest():
    """実測した事象: 「アクション」という 1 語の行が、区間全体（約 30 秒）の長さで返ってくる。語の時刻で進みを見る。"""
    speech = [(1.0, 30.0)]
    starts = []

    def window(a, b):
        starts.append(round(a, 1))
        if a < 1.0:
            return [seg(0.0, b - a, "よーい", words=[NS(start=0.1, end=0.7, word="よーい")])]
        return [seg(0.5, 10.0, "台詞1"), seg(11.0, b - a, "台詞2")]

    merged, count, _ = fill_gaps([seg(0.0, 0.5, "開始"), seg(33.0, 35.0, "終わり")], speech, 40.0, window)
    assert [s.text for s in merged] == ["開始", "よーい", "台詞1", "台詞2", "終わり"] and count == 3
    yoi = merged[1]
    assert yoi.end - yoi.start < 1.5                                   # 行の長さは、語の終わりまでに縮める
    assert starts[1] == pytest.approx(starts[0] + 0.7)


def test_a_long_gap_is_split_at_pauses_into_windows_of_a_few_seconds():
    speech = [(i * 4.0, i * 4.0 + 3.5) for i in range(10)]                  # 3.5 秒の声が、0.5 秒おきに 10 個（約 40 秒）
    pieces = gapfill.split_pieces(0.0, 40.0, speech)
    assert len(pieces) >= 3
    assert all(b - a <= gapfill.PIECE_MAX + 2 * gapfill.PIECE_PAD + 1e-9 for a, b in pieces)
    assert all(b - a >= gapfill.PIECE_MIN for a, b in pieces[:-1])
    assert pieces[0][0] == 0.0 and pieces[-1][1] == pytest.approx(39.5 + gapfill.PIECE_PAD)
    assert gapfill.split_pieces(0.0, 5.0, []) == [(0.0, 5.0)]                # 声が無ければ、そのまま


def test_the_pipeline_helper_retranscribes_gaps_without_the_prompt_and_logs_it(monkeypatch):
    import numpy as np

    from snipsync.core import pipeline
    monkeypatch.setattr(pipeline, "detect_speech", lambda samples, sr: [(0.0, 1.0), (5.0, 15.0)])
    calls, logs = [], []

    class Model:
        def transcribe(self, audio, **kwargs):
            calls.append((len(audio), kwargs))
            if len(calls) == 1:
                return iter([seg(0.0, 2.0, "台詞", words=[NS(start=0.0, end=1.0, word="台")])]), None
            return iter([]), None

    ctx = {"model": Model(), "kwargs": {"beam_size": 5, "language": None, "word_timestamps": True}}
    out = pipeline._fill_transcript_gaps([seg(0.0, 1.0, "最初")], np.zeros(16000 * 20, dtype=np.float32), ctx, "ja",
                                         lambda: False, lambda msg, tag="": logs.append(msg), lambda key, *a: key)
    assert [s.text for s in out] == ["最初", "台詞"]
    kwargs = calls[0][1]
    assert "initial_prompt" not in kwargs and kwargs["language"] == "ja"               # 見本文なし。言語は、検出した言語
    assert logs == ["log_srt_gaps_filled"]


def test_the_pipeline_helper_stops_when_asked(monkeypatch):
    import numpy as np

    from snipsync.core import pipeline
    monkeypatch.setattr(pipeline, "detect_speech", lambda samples, sr: [(0.0, 1.0), (5.0, 15.0)])
    ctx = {"model": object(), "kwargs": {}}
    with pytest.raises(pipeline.Stopped):
        pipeline._fill_transcript_gaps([seg(0.0, 1.0, "最初")], np.zeros(16000 * 20, dtype=np.float32), ctx, "ja",
                                       lambda: True, lambda *a, **k: None, lambda key, *a: key)
