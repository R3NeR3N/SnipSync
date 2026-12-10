"""Rust 版（rust/）の字幕・句読点・文字起こしの正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_subtitles.py        # → rust/golden/subtitles.json

対象は core/punctuation.py・core/subtitles.py・core/transcript.py（ファイルや GPU を扱う関数は除く）。
乱数の種を固定しているので、Python 側を変えない限り、同じ内容になる。突き合わせは
rust/crates/snipsync-core/tests/golden_subtitles.rs。

表し方: 語は [開始, 終了, 本文] か [開始, 終了, 本文, 話者]、話者分離の区間は [開始, 終了, 話者]、
字幕は [開始, 終了, 本文, 話者]、セグメントは [開始, 終了, 本文, 語の列か null]、
発言（Passage）は [話者, 開始, 終了, [[段落の開始, 本文], ...]]。
"""
from __future__ import annotations

import json
import random
import sys
import unicodedata
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

import budoux  # noqa: E402

from snipsync.core import punctuation as pu  # noqa: E402
from snipsync.core import subtitles as st  # noqa: E402
from snipsync.core import transcript as tr  # noqa: E402
from snipsync.core.subtitles import Cue  # noqa: E402

OUT = ROOT / "rust" / "golden" / "subtitles.json"

# ── 文の見本 ────────────────────────────────────────────────────────────────────

JA = [
    "今日はとても良い天気なので、近くの公園まで散歩に行こうと思います。",
    "はいそうですねありがとうございます私はこう思うんですけど皆さんはどうですか",
    "この動画では無音の部分を自動でカットして字幕を付ける方法を紹介します",
    "えっとまず最初にファイルを選んでから書き出しのボタンを押してください",
    "会議の議事録を毎月まとめるのはけっこう大変な作業なんですよね",
    "日本語の字幕は文節の途中で改行すると読みにくくなってしまいます。",
    "あのすいません、さっきの話なんですけど、もう一度説明してもらえますか？",
    "廃棄物をうまいこと処理したいというご相談をよくいただきます",
    "カタカナのアプリケーションやソフトウェアの名前も混ざることがあります",
    "東京都千代田区丸の内一丁目から新宿駅西口までの所要時間は約三十分です",
    "うんうんなるほどねじゃあそれでいこうかな",
    "私たちは、話者分離の結果を使って、誰が話しているかを字幕に表示します。",
    "でも、それだとちょっと長すぎるので、二行に収まるように分けましょう。",
    "ちなみに、この機能は設定画面からいつでも切り替えることができます",
    "それでは本日の発表を始めさせていただきますよろしくお願いいたします",
]
ZH = [
    "今天天气很好，我们一起去公园散步吧。",
    "这个视频介绍如何自动剪掉静音部分并添加字幕。",
    "我觉得这个方法非常有用，大家可以试一试。",
    "首先选择文件，然后点击导出按钮就可以了。",
    "会议记录每个月都要整理一次，工作量其实挺大的。",
    "中文字幕如果在词语中间换行，就会很难阅读。",
    "请问刚才那个问题能不能再解释一遍？",
    "说话人分离的结果可以用来显示是谁在说话。",
    "這個影片介紹如何自動剪掉靜音部分並加上字幕。",
    "我們可以從設定畫面隨時切換這個功能。",
    "北京到上海的高铁大约需要四个半小时左右。",
    "人工智能技术正在改变我们的工作方式和生活习惯。",
]
EN = [
    "Today the weather is really nice, so I think I will go for a walk in the park.",
    "This video shows how to automatically cut silent parts and add subtitles.",
    "First choose a file, then press the export button at the bottom of the window.",
    "Speaker diarization tells us who is talking at each moment in the recording.",
    "Supercalifragilisticexpialidocious is a very long word that does not fit on one line.",
    "Well, um, I think that we should probably try a different approach here.",
    "The quick brown fox jumps over the lazy dog near the riverbank.",
    "Can you explain that again? I did not quite understand the second part.",
    "Subtitles that break in the middle of a phrase are harder to read.",
    "https://example.com/a/very/long/path/that/has/no/spaces/at/all/in/it",
    "We released version 0.3.0 on December 10, 2026, with many fixes.",
    "Okay, so let's get started with today's presentation about video editing.",
]
MIXED = [
    "今日はPython 3.13のtyとruffについて話します。",
    "SnipSyncはauto-editorとfaster-whisperを使っています",
    "このファイルは1920x1080の60fpsで、長さは12分34秒です。",
    "DaVinci ResolveとPremiere Proの両方に書き出せます！",
    "GPU（CUDA）が無い場合はCPUで動きます、大丈夫です",
    "ＡＢＣ１２３と全角の英数字もまざることがあります😀絵文字も",
    "Whisperのlarge-v3モデルはとても精度が高いですね",
    "中文和English混在的句子也要能正确换行才行。",
    "OK、じゃあ次のslideに行きましょう。Next slide please.",
    "URLはhttps://example.com/pathです、確認してください",
]


def combos(rng: random.Random, base: list[str], count: int, joiner: str = "") -> list[str]:
    """見本の文を 1〜3 個つないだ長い文を、count 個（重なりなし）。"""
    out: list[str] = []
    seen: set[str] = set()
    while len(out) < count:
        text = joiner.join(rng.sample(base, rng.randint(1, 3)))
        if text not in seen:
            seen.add(text)
            out.append(text)
    return out


def corpus(rng: random.Random) -> dict[str, list[str]]:
    return {
        "ja": combos(rng, JA, 36),
        "zh": combos(rng, ZH, 34),
        "en": combos(rng, EN, 34, " "),
        "mixed": combos(rng, MIXED + JA[:4] + EN[:3], 34),
    }


# ── 語・区間の作り方 ────────────────────────────────────────────────────────────

def split_words(rng: random.Random, text: str) -> list[str]:
    """Whisper の語のように分ける（空白区切りなら「 語」、そうでなければ 1〜3 文字）。"""
    if " " in text and rng.random() < 0.8:
        parts = text.split(" ")
        return [parts[0]] + [" " + p for p in parts[1:]]
    out, i = [], 0
    while i < len(text):
        n = rng.choice([1, 1, 2, 2, 3])
        out.append(text[i:i + n])
        i += n
    return out


# 語と語の間（秒）。句読点のしきい値（0.15・0.2・0.35・0.4・1.0）ちょうどと、その少し手前を含める
GAPS = [0.0, 0.0, 0.0, 0.0, 0.02, 0.1, 0.149, 0.15, 0.18, 0.199, 0.2, 0.3, 0.349, 0.35, 0.38, 0.399, 0.4, 0.45,
        0.7, 0.999, 1.0, 1.1]


def timed_words(rng: random.Random, text: str, t0: float = 0.0) -> list[list]:
    words, t = [], t0
    for piece in split_words(rng, text):
        t += rng.choice(GAPS)
        dur = rng.choice([0.0, 0.05, 0.12, 0.2, 0.3, 0.45, 0.6])
        start = round(t, 3) if rng.random() < 0.9 else t
        words.append([start, round(t + dur, 3), piece])
        t += dur
    return words


def random_turns(rng: random.Random, total: float, raw_ids: list[int]) -> list[list]:
    turns, t = [], 0.0
    while t < total:
        length = rng.uniform(0.1, 4.0)
        turns.append([round(t, 3), round(t + length, 3), rng.choice(raw_ids)])
        t += length + rng.choice([0.0, 0.0, 0.3, 1.5])
    rng.shuffle(turns)
    return turns


def word_json(w) -> list:
    return list(w)


def cue_json(c: Cue) -> list:
    return [c.start, c.end, c.text, c.speaker]


def passage_json(p: tr.Passage) -> list:
    return [p.speaker, p.start, p.end, [list(x) for x in p.paras]]


def random_cues(rng: random.Random, texts: list[str], speakers=(None, 0, 1, 2)) -> list[Cue]:
    cues, t = [], rng.uniform(0, 3)
    for _ in range(rng.randint(0, 9)):
        t += rng.choice([0.0, 0.1, 0.5, 2.5])
        dur = rng.uniform(0.2, 5.0)
        text = rng.choice(texts)
        if rng.random() < 0.2:
            text = text[: len(text) // 2] + "\n" + text[len(text) // 2:]
        if rng.random() < 0.08:
            text = rng.choice(["", "   ", "\n"])
        cues.append(Cue(round(t, 3), round(t + dur, 3), text, rng.choice(speakers)))
        t += dur
    return cues


# ── 書き出す内容 ────────────────────────────────────────────────────────────────

def unicode_cases() -> dict:
    wide, ranges = [c for c in range(0x110000) if unicodedata.east_asian_width(chr(c)) in ("W", "F")], []
    for c in wide:
        if ranges and ranges[-1][1] == c - 1:
            ranges[-1][1] = c
        else:
            ranges.append([c, c])
    return {
        "unidata_version": unicodedata.unidata_version,
        "wide_ranges": ranges,
        "spaces": [c for c in range(0x110000) if chr(c).isspace()],
        "digits": [[c, unicodedata.decimal(chr(c))] for c in range(0x110000)
                   if unicodedata.decimal(chr(c), None) is not None],
    }


def budoux_cases(texts: dict[str, list[str]]) -> list:
    parsers = {"ja": budoux.load_default_japanese_parser(), "zh-hans": budoux.load_default_simplified_chinese_parser(),
               "zh-hant": budoux.load_default_traditional_chinese_parser()}
    every = [t for group in texts.values() for t in group] + ["", "a", "あ", "。。。", "ab", "abc"]
    return [{"text": t, "lang": lang, "out": p.parse(t)} for lang, p in parsers.items() for t in every]


LANGS = [None, "ja", "JA", "zh", "zh-cn", "zh-hans", "zh-hant", "en", ""]


def wrap_cases(rng: random.Random, texts: dict[str, list[str]]) -> list:
    out = []
    for group, items in texts.items():
        for text in items:
            lang = {"ja": "ja", "zh": "zh", "en": "en", "mixed": None}[group]
            for max_chars in sorted({-1, 0, 1, 2, rng.randint(3, 8), rng.randint(9, 16), 20, 42}):
                # 重なりを除くのに集合を使うと、並びが実行ごとに変わる（文字列のハッシュが毎回違う）ので、dict で順を保つ
                for hint in dict.fromkeys([lang, rng.choice(LANGS)]):
                    out.append({"text": text, "max_chars": max_chars, "lang": hint,
                                "out": st.wrap_text(text, max_chars, hint)})
    extra = ["  前後に空白  ", "　全角の空白　", "\x1c制御の空白\x1f", "a b  c   d", " ", "",
             "ああああああああああああああああ", "x" * 50, "改行\nを含む\n文"]
    for text in extra:
        for max_chars in (0, 1, 3, 5):
            for hint in (None, "ja", "en"):
                out.append({"text": text, "max_chars": max_chars, "lang": hint,
                            "out": st.wrap_text(text, max_chars, hint)})
    return out


def simple_cases(rng: random.Random, texts: dict[str, list[str]]) -> dict:
    every = [t for group in texts.values() for t in group]
    widths = [{"text": t, "out": st.display_width(t)} for t in every + ["", "ｱｲｳ", "Ａ", "😀", "́", "한국어"]]
    detect = [{"text": t, "hint": h, "out": st.detect_cjk_lang(t, h)}
              for t in ["今日は", "今日", "hello", "カタカナ", "", "中文"] for h in LANGS + ["ZH-HANT", "ko"]]
    secs = [0.0, 0.0004, 0.0005, 0.0015, 0.0025, 1.2345, 59.9995, 61.5, 3599.9996, 3600.0, 86399.9999,
            360000.0, -0.0004, -0.001, -1.0, -3661.5, 12.3456789]
    secs += [round(rng.uniform(0, 20000), rng.choice([2, 3, 4, 6])) for _ in range(60)]
    fmt = [{"sec": s, "out": st.format_timestamp(s)} for s in secs]
    stamps = ["00:00:00,000", "01:02:03,456", "1:2:3,4", "00:00:01.500", " 00:01:00,000 ", "99:59:59,999",
              "00:00:00", "00:00,000", "a:b:c,d", "00:00:01,5", "-1:00:00,000", "+1:00:00,000", "０１:０２:０３,４５６",
              "00:00:01,500,0", "1_0:00:00,000", "00 : 01 : 02 , 003", "00:00:01:000", "", ":::", "00:00:1e3,0",
              "00:00:01,-5", "١:٢:٣,٤"]
    parse = []
    for s in stamps:
        try:
            out = st.parse_timestamp(s)
        except ValueError:
            out = None
        parse.append({"text": s, "out": out})
    marks = ["3.5,a,b はい.そう?", "はい,そう.です!", "1,000円", "a.b", "。,.", ".start", "end.", "?!?!", ""]
    marks += rng.sample(every, 10)
    return {
        "display_width": widths,
        "detect_cjk_lang": detect,
        "format_timestamp": fmt,
        "parse_timestamp": parse,
        "normalize_marks": [{"text": t, "out": pu.normalize_marks(t)} for t in marks],
        "strip_subtitle_punctuation": [{"text": t, "out": pu.strip_subtitle_punctuation(t)} for t in marks],
        "prompt_for": [{"lang": h, "out": pu.prompt_for(h)} for h in LANGS],
    }


def speaker_cases(rng: random.Random, texts: dict[str, list[str]]) -> dict:
    norm, span, smooth, tag, punct = [], [], [], [], []
    for _ in range(80):
        turns = random_turns(rng, rng.uniform(0, 20), rng.sample([7, 3, 11, 0, 42], rng.randint(1, 4)))
        norm.append({"turns": turns, "out": [list(t) for t in st.normalize_turns(turns)]})
        nt = st.normalize_turns(turns)
        for _ in range(4):
            a = round(rng.uniform(-2, 22), 3)
            b = round(a + rng.choice([0.0, 0.1, 0.5, 2.0]), 3)
            gap = rng.choice([1.0, 1.0, 0.0, 0.3, 3.0])
            span.append({"start": a, "end": b, "turns": [list(t) for t in nt], "max_gap": gap,
                         "out": st.speaker_for_span(a, b, nt, gap)})
    for group, items in texts.items():
        for text in items:
            words = timed_words(rng, text)
            total = words[-1][1] if words else 1.0
            nt = st.normalize_turns(random_turns(rng, total, [0, 1, 2]))
            lang = rng.choice([{"ja": "ja", "zh": "zh", "en": "en", "mixed": None}[group], None, "en", "zh-hant"])
            w4 = [(w[0], w[1], w[2], rng.choice([None, 0, 0, 1, 2])) for w in words]
            smooth.append({"words": [list(w) for w in w4], "lang": lang,
                           "out": [list(w) for w in st.smooth_word_speakers(w4, lang)]})
            tag.append({"words": words, "turns": [list(t) for t in nt], "lang": lang,
                        "out": [list(w) for w in st.tag_words([tuple(w) for w in words], nt, lang)]})
    jtexts = texts["ja"] + texts["mixed"] + texts["en"][:8] + texts["zh"][:6]
    for text in jtexts:
        words = [tuple(w) for w in timed_words(rng, text)]
        if rng.random() < 0.5:
            words = [(w[0], w[1], w[2], rng.choice([0, 0, 0, 1])) for w in words]
        lang = rng.choice(["ja", None, "en", "JA"])
        punct.append({"words": [list(w) for w in words], "lang": lang,
                      "out": [list(w) for w in pu.punctuate_words(words, lang)]})
    punct.append({"words": [], "lang": "ja", "out": []})
    return {"normalize_turns": norm, "speaker_for_span": span, "smooth_word_speakers": smooth,
            "tag_words": tag, "punctuate_words": punct}


def cue_cases(rng: random.Random, texts: dict[str, list[str]]) -> dict:
    aligned, from_segs, refine, srt, aligned_srt = [], [], [], [], []
    every = [(g, t) for g, items in texts.items() for t in items]
    for _ in range(160):
        picks = rng.sample(every, rng.randint(1, 3))
        words, segs, t = [], [], 0.0
        for group, text in picks:
            ws = timed_words(rng, text, t)
            if ws:
                segs.append([ws[0][0], ws[-1][1], text, ws if rng.random() < 0.85 else None])
                words += ws
                t = ws[-1][1] + rng.uniform(0.0, 1.0)
        if rng.random() < 0.05:
            segs.append([t, t + 1.0, "   ", None])
        total = t + 0.5
        nt = st.normalize_turns(random_turns(rng, total, [0, 1, 2])) if rng.random() < 0.5 else None
        lang = rng.choice(["ja", "zh", "en", None])
        max_chars = rng.choice([0, 0, 4, 8, 12, 16])
        max_lines = rng.choice([1, 2, 2, 3])
        tagged = st.tag_words([tuple(w) for w in words], nt, lang) if nt else [tuple(w) for w in words]
        if rng.random() < 0.3:
            tagged = pu.punctuate_words(tagged, lang)
        bounds = sorted({0.0, *(round(rng.uniform(0, total), rng.choice([2, 3, 5])) for _ in range(rng.randint(0, 6)))})
        if rng.random() < 0.05:
            bounds = []
        natural = [(s[0], s[1]) for s in segs]
        cues = st.build_cut_aligned_cues(tagged, natural, bounds, max_chars=max_chars, max_lines=max_lines, lang=lang)
        aligned.append({"words": [list(w) for w in tagged], "natural": [list(n) for n in natural], "boundaries": bounds,
                        "max_chars": max_chars, "max_lines": max_lines, "lang": lang,
                        "out": [cue_json(c) for c in cues]})
        punctuate = rng.random() < 0.4
        made = st.cues_from_segments([(s[0], s[1], s[2], [tuple(w) for w in s[3]] if s[3] else None) for s in segs],
                                     nt, max_chars=max_chars, max_lines=max_lines, lang=lang, punctuate=punctuate)
        from_segs.append({"segments": segs, "turns": [list(x) for x in nt] if nt else None, "max_chars": max_chars,
                          "max_lines": max_lines, "lang": lang, "punctuate": punctuate,
                          "out": [cue_json(c) for c in made]})
        base = cues or made
        speech = []
        for c in base:
            if rng.random() < 0.8:
                a = c.start + rng.uniform(-0.5, 0.8)
                speech.append([round(a, 3), round(a + rng.uniform(-0.1, c.end - c.start + 1.0), 3)])
        for _ in range(rng.randint(0, 4)):
            a = rng.uniform(0, total)
            speech.append([round(a, 3), round(a + rng.uniform(0.05, 0.6), 3)])
        rng.shuffle(speech)
        cut_points = bounds + [c.end for c in base if rng.random() < 0.2]
        tot = rng.choice([None, round(total, 3), round(total + 2.0, 3)])
        kw = {} if rng.random() < 0.7 else {"onset_slack": 0.05, "gap_join": 0.5, "min_dur": 0.1}
        refined = st.refine_cue_times(base, speech, cut_points, tot, **kw)
        refine.append({"cues": [cue_json(c) for c in base], "speech": speech, "boundaries": cut_points, "total": tot,
                       "opts": kw, "out": [cue_json(c) for c in refined]})
        names = rng.choice([None, {0: "山田", 1: ""}, {2: "Alice"}])
        opts = {"max_chars": rng.choice([0, 6, 10]), "lang": lang, "speaker_labels": rng.random() < 0.5,
                "ui_lang": rng.choice(["ja", "en"]), "names": names, "strip_punct": rng.random() < 0.5}
        srt.append({"cues": [cue_json(c) for c in refined],
                    "opts": {**opts, "names": {str(k): v for k, v in names.items()} if names else None},
                    "out": st.format_srt(refined, **opts)})
        aligned_srt.append({"words": [list(w) for w in tagged], "natural": [list(n) for n in natural],
                            "boundaries": bounds, "out": st.build_cut_aligned_srt(tagged, natural, bounds)})
    return {"build_cut_aligned_cues": aligned, "cues_from_segments": from_segs, "refine_cue_times": refine,
            "format_srt": srt, "build_cut_aligned_srt": aligned_srt}


def transcript_cases(rng: random.Random, texts: dict[str, list[str]], written_srts: list[str]) -> dict:
    """written_srts: format_srt が書いた SRT（parse_srt で読み戻す）。"""
    every = [t for items in texts.values() for t in items] + ["はい", "うん", "そうですね", "OK", "Yes."]
    short = ["はい", "うん", "ええ", "そう。", "OK", "Yes."]
    hms_secs = [0.0, 0.9, 59.99, 60.0, 3599.5, 3600.0, 86400.7, -0.5, -1.0, -3601.2, 123456.0]
    join = [{"a": a, "b": b, "out": tr.join_text(a, b)} for a in ["", "hello", "はい", "x。", "a "]
            for b in ["", "world", "そう", "　x", "1"]]
    merges, readings, txts, mds = [], [], [], []
    for _ in range(140):
        pool = every if rng.random() < 0.6 else every + short * 6
        cues = random_cues(rng, pool)
        merges.append({"cues": [cue_json(c) for c in cues], "out": [cue_json(c) for c in tr.merge_turns(cues)]})
        names = rng.choice([None, {0: "山田"}, {1: "Bob", 0: ""}])
        ropts = {"ui_lang": rng.choice(["ja", "en"]), "backchannel": rng.choice(["bracket", "drop", "keep", "bogus"]),
                 "interject_chars": rng.choice([8, 8, 0, 20]), "para_chars": rng.choice([240, 20, 60]),
                 "para_gap": rng.choice([2.0, 0.5, 10.0])}
        passages = tr.reading_turns(cues, names=names, **ropts)
        jnames = {str(k): v for k, v in names.items()} if names else None
        readings.append({"cues": [cue_json(c) for c in cues], "names": jnames, "opts": ropts,
                         "out": [passage_json(p) for p in passages]})
        topts = {"timestamps": rng.random() < 0.7, "speakers": rng.random() < 0.7,
                 "ui_lang": rng.choice(["ja", "en"]), "reading": rng.random() < 0.5,
                 "backchannel": rng.choice(["bracket", "drop", "keep"])}
        given = passages if rng.random() < 0.25 else None
        txts.append({"cues": [cue_json(c) for c in cues], "names": jnames, "opts": topts,
                     "passages": [passage_json(p) for p in given] if given is not None else None,
                     "out": tr.cues_to_txt(cues, names=names, passages=given, **topts)})
        title = rng.choice(["会議", "meeting notes", ""])
        mds.append({"cues": [cue_json(c) for c in cues], "names": jnames, "opts": topts, "title": title,
                    "passages": [passage_json(p) for p in given] if given is not None else None,
                    "out": tr.cues_to_md(cues, title=title, names=names, passages=given, **topts)})
    prefixes = ["話者1：はい", "話者2:はい", "話者3: はい", "話者10：長い", "話者0：ゼロ", "話者１：全角", "話者：番号なし",
                "Speaker 1: yes", "speaker 2:no", "SPEAKER 3:  two spaces", "Speaker1: no space", "ſpeaker 4: s",
                "SpeaKer 5: k", "山田：はい", " 話者1：前に空白", "話者1", "話者1：", "Speaker 99999: big",
                "話者١：アラビア数字", "話者1:\n次の行", ""]
    split = [{"text": t, "out": list(tr.split_speaker_prefix(t))} for t in prefixes]
    srts = rng.sample(written_srts, 40)
    broken =["", "\n\n\n", "1\n00:00:01,000 --> 00:00:02,000\nはい\n", "00:00:01,000 --> 00:00:02,000\n連番なし",
              "1\r\n00:00:01,000 --> 00:00:02,000\r\nCRLF\r\n\r\n2\r\n00:00:03,000 --> 00:00:04,000\r\n二つ目",
              "1\n00:00:01,000 --> 00:00:02,000 --> 00:00:03,000\n矢印が二つ", "1\nこわれた時刻\n本文",
              "1\n00:00:xx,000 --> 00:00:02,000\n読めない", "1\n00:00:01,000 --> 00:00:02,000",
              "1\n00:00:01.5 --> 00:00:02.25\n点で区切る\n\n\n\n2\n00:00:03,000 --> 00:00:04,000\n  \n二行目",
              "ただの文\n\n二つ目の文", "1\n00:00:01,000 --> 00:00:02,000\n話者2：はい\n続き",
              "  \n1\n00:00:01,000-->00:00:02,000\nSpeaker 1: hi  \n"]
    parsed = []
    for text in broken + srts:
        for speakers in (False, True):
            parsed.append({"text": text, "speakers": speakers,
                           "out": [cue_json(c) for c in tr.parse_srt(text, speakers=speakers)]})
    return {"hms": [{"sec": s, "out": tr.hms(s)} for s in hms_secs], "join_text": join, "merge_turns": merges,
            "reading_turns": readings, "cues_to_txt": txts, "cues_to_md": mds, "split_speaker_prefix": split,
            "parse_srt": parsed}


def main() -> int:
    rng = random.Random(20261210)
    texts = corpus(rng)
    cues = cue_cases(rng, texts)
    data = {
        "unicode": unicode_cases(),
        "budoux": budoux_cases(texts),
        "wrap_text": wrap_cases(rng, texts),
        **simple_cases(rng, texts),
        **speaker_cases(rng, texts),
        **cues,
        **transcript_cases(rng, texts, [c["out"] for c in cues["format_srt"]]),
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n",
                   encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}  {OUT.stat().st_size // 1024} KB")
    for key, value in data.items():
        if isinstance(value, list):
            print(f"  {key}: {len(value)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
