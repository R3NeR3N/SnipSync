"""録音の言語の指定と、言語が混ざった録音（pipeline.transcribe_kwargs）。Whisper は動かさない。"""
from types import SimpleNamespace

import pytest

from snipsync.core import models
from snipsync.core.pipeline import transcribe_kwargs


def params(**kw):
    base = dict(language="auto", multilingual=False, punctuate=True)
    return SimpleNamespace(**{**base, **kw})


def never():
    raise AssertionError("言語の判定は、いま要らない")


def test_auto_without_punctuation_leaves_the_language_to_whisper():
    kw = transcribe_kwargs(params(punctuate=False), models.MODELS["large-v3"], True, never)
    assert kw["language"] is None and "multilingual" not in kw and "initial_prompt" not in kw


def test_auto_with_punctuation_detects_once_and_adds_the_japanese_sample():
    kw = transcribe_kwargs(params(), models.MODELS["large-v3"], True, lambda: "ja")
    assert kw["language"] == "ja" and kw["initial_prompt"]


def test_auto_with_punctuation_does_not_fix_a_language_without_a_sample():
    kw = transcribe_kwargs(params(), models.MODELS["large-v3"], True, lambda: "fr")
    assert kw["language"] is None and "initial_prompt" not in kw


def test_a_chosen_language_is_used_without_detecting():
    kw = transcribe_kwargs(params(language="en"), models.MODELS["large-v3"], True, never)
    assert kw["language"] == "en" and "initial_prompt" not in kw
    kw = transcribe_kwargs(params(language="ja"), models.MODELS["large-v3"], True, never)
    assert kw["language"] == "ja" and kw["initial_prompt"]
    kw = transcribe_kwargs(params(language="ja", punctuate=False), models.MODELS["large-v3"], True, never)
    assert "initial_prompt" not in kw


def test_mixed_languages_are_detected_per_stretch_and_never_pinned_or_prompted():
    for lang in ("auto", "ja"):
        kw = transcribe_kwargs(params(language=lang, multilingual=True), models.MODELS["large-v3"], True, never)
        assert kw["language"] is None and "multilingual" not in kw and "initial_prompt" not in kw


def test_models_that_fix_the_language_ignore_the_setting():
    kotoba = transcribe_kwargs(params(language="en", multilingual=True), models.MODELS["kotoba-ja"], True, never)
    assert kotoba["language"] == "ja" and "multilingual" not in kotoba
    distil = transcribe_kwargs(params(language="ja", multilingual=True), models.MODELS["distil-en"], True, never)
    assert distil["language"] is None and "multilingual" not in distil


def test_settings_carry_the_language_to_the_pipeline_and_the_fixed_models_are_known():
    from snipsync.gui.settings import LANGUAGE_FIXED_MODELS, LANGUAGES, SettingsModel
    assert {"kotoba-ja", "distil-en"} <= LANGUAGE_FIXED_MODELS and "large-v3" not in LANGUAGE_FIXED_MODELS
    m = SettingsModel()
    assert m.set(language="en", multilingual=True) == {"language", "multilingual"}
    p = m.build_params("ja")
    assert p.language == "en" and p.multilingual is True
    assert m.set(language="xx") == set() and m.language == "en"        # 知らない言語は、無視する
    assert "auto" in LANGUAGES


# ── 発言のまとまりごとに言語を判定する（core/mixedlang.py）──────────────────────────────────
class FakeModel:
    """音声の中身（正の値なら英語、負なら日本語）で、言語を決める偽のモデル。language を指定されたら、それに従う。"""

    def __init__(self, sure=0.9):
        self.calls, self.sure = [], sure

    def transcribe(self, audio, **kw):
        from dataclasses import dataclass

        @dataclass
        class W:
            start: float
            end: float
            word: str

        @dataclass
        class S:
            start: float
            end: float
            text: str
            words: list

        self.calls.append(kw)
        lang = kw.get("language") or self.guess(audio)
        n = len(audio) / 16000
        probs = [(lang, self.sure)] if lang in ("ja", "en") else [(lang, self.sure), ("ja", 0.2), ("en", 0.3)]
        return [S(0.0, n, lang, [W(0.0, n, lang)])], SimpleNamespace(language=lang, language_probability=self.sure,
                                                                    all_language_probs=probs)

    @staticmethod
    def guess(audio):
        peak = audio.max()
        return "id" if peak > 0.8 else ("en" if peak > 0 else "ja")


def make_samples(parts, sr=16000):
    """parts: [(開始秒, 終了秒, 値)]。値が正なら英語、負なら日本語の声。それ以外は無音。"""
    import numpy as np
    total = max(e for _s, e, _v in parts) + 1.0
    x = np.zeros(int(total * sr), dtype=np.float32)
    for s, e, v in parts:
        x[int(s * sr):int(e * sr)] = v
    return x


def test_speech_is_grouped_into_utterances_at_pauses():
    from snipsync.core.mixedlang import chunk_ranges
    speech = [(1.0, 2.0), (2.2, 3.0), (5.0, 6.0), (6.1, 40.0)]
    got = chunk_ranges(speech, 41.0)
    assert got[0] == (0.8, 3.2)                       # 0.2 秒の間は、つなげる。前後に余白
    assert got[1][0] == 4.8                           # 2 秒の間は、区切る
    assert all(b - a <= 25.0 + 0.4 for a, b in got[:2])
    assert chunk_ranges([], 10.0) == []


def test_each_utterance_is_transcribed_in_its_own_language_with_times_in_the_whole_recording():
    from snipsync.core.mixedlang import transcribe_mixed
    samples = make_samples([(1.0, 4.0, -0.5), (6.0, 9.0, 0.5), (11.0, 14.0, -0.5)])
    speech = [(1.0, 4.0), (6.0, 9.0), (11.0, 14.0)]
    model = FakeModel()
    gen, info = transcribe_mixed(model, samples, speech, dict(beam_size=5, language="ja", multilingual=True, word_timestamps=True,
                                                              initial_prompt="見本。"))
    segs = list(gen)
    assert [s.text for s in segs] == ["ja", "en", "ja"]
    assert segs[1].start == pytest.approx(6.0, abs=0.01) and segs[1].words[0].start == pytest.approx(6.0, abs=0.01)   # まとまりは 5.8 から。声は 0.2 秒あとから
    assert info.language == "ja"                                   # いちばん長く話された言語
    assert all(kw["condition_on_previous_text"] is False and kw["language"] is None for kw in model.calls)   # 言語は、呼び出しが決める
    assert all("initial_prompt" not in kw and "multilingual" not in kw for kw in model.calls)


def test_a_language_outside_the_main_ones_is_replaced_by_the_best_of_them():
    """この録音で、ある程度話された言語（日本語・英語）の外（インドネシア語など）と判定されたら、中から選び直す。短い返事は、訳さない。"""
    from snipsync.core.mixedlang import transcribe_mixed
    # 日本語 12 秒・英語 12 秒を話したあとに、短い英語（0.9）と、雑音（0.9、判定は別の言語になる）が来る
    samples = make_samples([(1.0, 13.0, -0.5), (15.0, 27.0, 0.5), (29.0, 29.9, 0.5), (31.0, 31.9, 0.9)])
    speech = [(1.0, 13.0), (15.0, 27.0), (29.0, 29.9), (31.0, 31.9)]
    model = FakeModel()
    got = [s.text for s in transcribe_mixed(model, samples, speech, dict(beam_size=5))[0]]
    assert got[:3] == ["ja", "en", "en"]                   # 短い英語は、英語のまま（前の言語の日本語に寄せない）
    assert got[3] == "en"                                  # 外の言語は、英語に（確からしさは、日本語 0.2 < 英語 0.3）
    assert [kw.get("language") for kw in model.calls][-2:] == [None, "en"]        # 最後だけ、選び直して、やり直した


def test_the_main_languages_need_enough_speech_before_they_restrict_anything():
    from collections import Counter

    from snipsync.core.mixedlang import main_languages
    assert main_languages(Counter({"ja": 10.0})) == set()                       # 話された長さが、足りない: 制限しない
    assert main_languages(Counter({"ja": 50.0, "en": 20.0, "id": 1.0})) == {"ja", "en"}
    assert main_languages(Counter()) == set()


def test_stop_ends_early():
    from snipsync.core.mixedlang import transcribe_mixed
    samples = make_samples([(1.0, 4.0, -0.5), (6.0, 9.0, 0.5)])
    stop = {"now": False}
    gen, _info = transcribe_mixed(FakeModel(), samples, [(1.0, 4.0), (6.0, 9.0)], dict(beam_size=5), should_stop=lambda: stop["now"])
    assert next(gen).text == "ja"
    stop["now"] = True
    assert list(gen) == []


def test_a_word_placed_at_the_head_of_an_utterance_is_moved_to_where_the_voice_starts():
    from dataclasses import dataclass

    from snipsync.core.mixedlang import PAD, _not_before

    @dataclass
    class W:
        start: float
        end: float
        word: str

    @dataclass
    class S:
        start: float
        end: float
        text: str
        words: list

    seg = S(0.0, 3.0, "展示", [W(0.0, 0.0, "展"), W(0.0, 3.0, "示")])
    out = _not_before(seg, PAD)
    assert out.start == PAD and out.words[0].start == PAD and out.words[0].end == PAD and out.words[1].start == 0.0
    ok = S(0.3, 2.0, "a", [W(0.3, 2.0, "a")])
    assert _not_before(ok, PAD) is ok


def test_punctuation_is_not_added_to_english_words_inside_a_japanese_recording():
    from snipsync.core.punctuation import punctuate_words
    words = [(0.0, 0.5, "Hello"), (0.5, 1.0, "everyone"), (3.0, 3.5, "今日は"), (3.5, 4.0, "晴れです"), (7.0, 7.5, "I"), (7.5, 8.0, "agree")]
    out = punctuate_words(words, "ja")
    assert out[0][2] == "Hello" and out[1][2] == "everyone" and out[4][2] == "I" and out[5][2] == "agree"
    assert out[3][2].endswith("。")                                   # 日本語の文には、これまでどおり付く
