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
        lang = kw.get("language") or ("en" if audio.max() > 0 else "ja")
        n = len(audio) / 16000
        return [S(0.0, n, lang, [W(0.0, n, lang)])], SimpleNamespace(language=lang, language_probability=self.sure)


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


def test_an_unsure_or_short_utterance_keeps_the_previous_language():
    from snipsync.core.mixedlang import transcribe_mixed
    samples = make_samples([(1.0, 4.0, -0.5), (6.0, 6.6, 0.5)])         # 後ろは 0.6 秒だけ: 判定は当てにならない
    model = FakeModel()
    gen, _info = transcribe_mixed(model, samples, [(1.0, 4.0), (6.0, 6.6)], dict(beam_size=5))
    assert [s.text for s in gen] == ["ja", "ja"]
    assert [kw.get("language") for kw in model.calls] == [None, None, "ja"]        # 3 回目: 前の言語で、やり直した
    long_but_unsure = make_samples([(1.0, 4.0, -0.5), (6.0, 9.0, 0.5)])
    gen, _info = transcribe_mixed(FakeModel(sure=0.4), long_but_unsure, [(1.0, 4.0), (6.0, 9.0)], dict(beam_size=5))
    assert [s.text for s in gen] == ["ja", "ja"]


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
