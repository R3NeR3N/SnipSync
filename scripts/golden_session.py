"""Rust 版（rust/）の正解データのうち、セッション・抜けの埋め直し・言語の混ざった録音の分を、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_session.py        # → rust/golden/session.json

対象は core/session.py・core/gapfill.py・core/mixedlang.py。乱数の種を固定しているので、Python 側を変えない限り、
同じ内容になる。

- セッション（read）: ファイルの中身（壊れた JSON・型違い・NaN/inf・負の値など）と、Python 版が読んだ結果。結果は、
  title・source・saved_at と、それを write_session がもう一度書いた文字列（written）で表す（型・キーの順・数値の
  表記まで比べられる）。読めないときは、例外の種類と文面。
- セッション（write）: Session と、write_session が書いた文字列。保存の日時は固定（NOW）。
- 文字起こしは、偽のエンジンが乱数で返した答えを、呼び出しの順に記録する。Rust 側は、同じ順に同じ答えを返して、
  呼び出しの引数と結果を比べる。
- unicode: Python の str.isdecimal・str.isprintable の表（Rust 側に埋め込んだ表と、同じかを確かめる）。
"""
from __future__ import annotations

import json
import random
import sys
import tempfile
from collections import Counter
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import session as sess  # noqa: E402
from snipsync.core.gapfill import (  # noqa: E402
    Seg,
    Word,
    fill_gaps,
    find_gaps,
    split_pieces,
    uncovered_speech,
)
from snipsync.core.mixedlang import (  # noqa: E402
    SAMPLE_RATE,
    _not_before,
    _shift,
    chunk_ranges,
    main_languages,
    transcribe_mixed,
)
from snipsync.core.subtitle_edit import CueEditor  # noqa: E402
from snipsync.core.subtitles import Cue  # noqa: E402

OUT = ROOT / "rust" / "golden" / "session.json"
NOW = "2026-12-10T09:00:00"


class FixedNow:
    """write_session が、保存の日時に使う（実行のたびに変わらないように）。"""

    @staticmethod
    def now():
        return FixedNow()

    def isoformat(self, timespec: str = "") -> str:
        return NOW


sess.datetime = FixedNow  # ty: ignore[invalid-assignment]  日時を固定する（datetime の代わりに、同じ名前の関数だけを持つ）


# ── Unicode の表 ──────────────────────────────────────────────────────────────────────────
def ranges(pred) -> list[list[int]]:
    out: list[list[int]] = []
    for c in range(0x110000):
        if pred(chr(c)):
            if out and out[-1][1] == c - 1:
                out[-1][1] = c
            else:
                out.append([c, c])
    return out


# ── セッション ────────────────────────────────────────────────────────────────────────────
def written(session: sess.Session, tmp: Path) -> str:
    path = tmp / "w.snipsync.json"
    sess.write_session(path, session)
    return path.read_text(encoding="utf-8")


def read_case(raw: bytes, tmp: Path) -> dict:
    path = tmp / "r.snipsync.json"
    path.write_bytes(raw)
    try:
        s = sess.read_session(path)
    except sess.SessionError as exc:
        kind = "Decode" if exc.__cause__ is not None else "SessionError"
        return {"error": kind, "message": str(exc)}
    except (TypeError, OverflowError, RecursionError, ValueError) as exc:      # Python 版で、SessionError にならないもの
        return {"error": type(exc).__name__, "message": str(exc)}
    return {"title": s.title, "source": s.source, "saved_at": s.saved_at, "written": written(s, tmp)}


def dumps(obj) -> str:
    return json.dumps(obj, ensure_ascii=False, separators=(",", ":"))


def random_editor(rng: random.Random) -> dict:
    words = ["はじめまして", "Hello, world", "そうですね。", "OK", "改行\nあり", 'quote " and \\ back', "絵文字😀", ""]
    cues = []
    t = 0.0
    for _ in range(rng.randint(0, 6)):
        a = round(t + rng.uniform(0, 2), rng.choice([2, 3, 6]))
        b = round(a + rng.uniform(0.1, 5), rng.choice([2, 3, 6]))
        cues.append(Cue(a, b, rng.choice(words), rng.choice([None, 0, 1, 2])))
        t = b
    ed = CueEditor(cues)
    if cues and rng.random() < 0.5:
        ed.rename_speaker(rng.choice([0, 1]), rng.choice(["山田", "Bob", ""]))
    if len(cues) >= 2 and rng.random() < 0.5:
        ed.merge_next(0)
    if cues and rng.random() < 0.3:
        ed.set_text(0, "直した")
    return ed.export_state()


def random_timeline(rng: random.Random) -> dict:
    chunks, frame = [], 0
    for _ in range(rng.randint(1, 5)):
        n = rng.randint(1, 300)
        chunks.append([frame, frame + n, rng.choice([1.0, 1, 2.5, 99999.0, 99999])])
        frame += n
    tl: dict = {"path": "G:\\out\\talk.fcpxml", "source": "G:\\in\\talk.mp4", "tb": rng.choice([30, 29.97002997002997, 60.0, 25]),
                "chunks": chunks, "export": rng.choice(["premiere", "resolve", "final-cut-pro"]), "markers": rng.choice([True, False, 1, 0])}
    if rng.random() < 0.5:
        tl["base_chunks"] = [list(c) for c in chunks]
    if rng.random() < 0.3:
        tl["export_pending"] = True
    return tl


def random_settings(rng: random.Random) -> dict:
    keys = list(sess.SETTING_KEYS) + ["output_dir", "model", "extra"]
    rng.shuffle(keys)
    vals = [0.2, 4.0, "audio", True, None, 1.5, 42, [[1.0, 2.0, "cut", 8.0]], 1e16, 1e-7, -0.0, 0.1, 2**70,
            float("nan"), float("inf"), float("-inf"), 5e-324, 1.7976931348623157e308, "日本語", "a\u2028b\x7f\x00"]
    return {k: rng.choice(vals) for k in keys[: rng.randint(0, len(keys))]}


def write_cases(rng: random.Random, tmp: Path) -> list[dict]:
    cases = []
    titles = ["talk", "会議 2026", "", "a/b", "it's \"x\"", "tab\there", "😀"]
    sources = ["G:\\a\\talk.mp4", "", "/home/u/v.mp4", "名前 with spaces.mov", "ctrl\x01\x1f"]
    for _ in range(60):
        s = sess.Session(title=rng.choice(titles), source=rng.choice(sources), settings=random_settings(rng),
                         editor=random_editor(rng), saved_at=rng.choice(["", "2026-01-02T03:04:05"]),
                         timeline=random_timeline(rng) if rng.random() < 0.7 else {})
        cases.append({"title": s.title, "source": s.source, "saved_at": s.saved_at, "settings": dumps(s.settings),
                      "editor": dumps(s.editor), "timeline": dumps(s.timeline), "out": written(s, tmp)})
    return cases


def base_doc(rng: random.Random) -> dict:
    return {"format": 1, "title": "talk", "source": "G:\\a\\talk.mp4", "settings": random_settings(rng),
            "editor": random_editor(rng), "timeline": random_timeline(rng), "saved_at": "2026-01-02T03:04:05"}


def with_(doc: dict, path: tuple, value) -> dict:
    """doc を写して、path（キーの並び）の値を value に替える。value が DELETE なら、キーを消す。"""
    doc = json.loads(json.dumps(doc))
    cur = doc
    for k in path[:-1]:
        cur = cur[k]
    if value is DELETE:
        cur.pop(path[-1], None)
    else:
        cur[path[-1]] = value
    return doc


DELETE = object()
BIG = 10**400                     # float にすると、あふれる整数
HUGE = 2**70


def py_text(doc) -> bytes:
    """Python が書く JSON（NaN・Infinity・巨大な整数を、そのまま書く）。"""
    return json.dumps(doc, ensure_ascii=False).encode("utf-8")


def read_inputs(rng: random.Random) -> list[bytes]:
    raws: list[bytes] = []
    # 壊れた JSON・文字コード
    for text in ["", "   ", "not json", "{", "}", "[1,]", '{"a":1,}', "{'a':1}", "nul", "tru", "01", "1.", ".5", "-", "--1",
                 "1e", "1e+", '"\\x"', '"\\u12"', '"\\uZZZZ"', '"a\tb"', '"a\nb"', "{} x", "{}\n", "\u00a0{}", "\x0b{}", "{}\x0c",
                 "NaN", "-NaN", "infinity", "-Infinity", "[NaN,Infinity,-Infinity]", '{"a" 1}', '{"a":1 "b":2}', '{1:2}',
                 "[1 2]", '"unterminated', "\ufeff{}", "\ufeff\ufeff{}", "1" * 4301, "-" + "1" * 4301, "[" * 3500 + "]" * 3500,
                 '{"format":1,"editor":{"original":[],"items":[],"x":' + "[" * 500 + "]" * 500 + "}}",
                 "\t\r\n " + '{"format":1,"editor":{"original":[],"items":[]}}' + " \n",
                 '{"format":1,"editor":{"original":[],"items":[]},"title":"\\ud83d\\ude00\\u0041\\/\\b\\f\\n\\r\\t\\"\\\\"}',
                 '{"format":1,"editor":{"original":[],"items":[]},"settings":{"margin":1E400,"threshold":-0,"speed":-0.0,"line_chars":0.1e1,"cut_mode":1.0E+2,"silence":' + "9" * 4300 + "}}",
                 '{"format":1,"format":2,"editor":{"original":[],"items":[]}}',
                 '{"format":2,"format":1,"editor":{"items":[],"original":[],"items":[[0,1,"a",null,[0]]],"original":[[0,1,"a",null]],"b":1,"a":2,"b":3}}',
                 ]:
        raws.append(text.encode("utf-8"))
    raws += [b"\xff\xfe{\x00}\x00", b"\xef\xbb\xbf" + b'{"format":1,"editor":{"original":[],"items":[]}}', b'{"a":"\xe3\x81"}',
             b'"\xc0\xaf"', b'{"format":1,"editor":{"original":[],"items":[]},"title":"\xed\xa0\x80"}']
    # 形の違う JSON
    for doc in [[], 1, "s", None, {}, {"format": 2}, {"format": "1"}, {"format": True, "editor": {"original": [], "items": []}},
                {"format": 1.0, "editor": {"original": [], "items": []}}, {"format": 1}, {"format": 1, "editor": []},
                {"format": 1, "editor": {"items": []}}, {"format": 1, "editor": {"original": []}},
                {"format": 1, "editor": {"original": {}, "items": []}}]:
        raws.append(py_text(doc))
    base = {"format": 1, "editor": {"original": [[0, 1.5, "あ", None], [1.5, 3, "b", 0]], "items": [[0, 3, "あb", 0, [0, 1]]]}}
    raws.append(py_text(base))
    # 字幕の行
    rows = [[0, 1], [0, 1, "a", None, [0], 9], "row", None, [0, "x", "a", None], ["0", 1, "a", None], [True, False, "a", None],
            [float("nan"), 1, "a", None], [0, float("inf"), "a", None], [0, 1, 5, None], [0, 1, "a", -1], [0, 1, "a", True],
            [0, 1, "a", 1.0], [0, 1, "a", HUGE], [BIG, 1, "a", None], [0, BIG, "a", None], ["x", BIG, "a", None], [-5, -9.5, "", 0],
            [1e308, 1e-308, "a", 0]]
    for row in rows:
        raws.append(py_text(with_(base, ("editor", "original"), [row])))
    for ids in [[], [0], [1], [2], [-1], [True], [False, True], [0.0], [HUGE], ["0"], None, 0, [BIG]]:
        raws.append(py_text(with_(base, ("editor", "items"), [[0, 3, "x", None, ids]])))
    raws.append(py_text(with_(base, ("editor", "items"), [[0, 3, "x", None]])))
    for dropped in [None, 5, 1.5, True, "", "ab", {}, {"a": 1}, [], [[0, 1, "d", 1, [1]]], [[0, 1, "d", 1, [2]]], [[0, 1, "d", 1]]]:
        raws.append(py_text(with_(base, ("editor", "dropped"), dropped)))
    for key, value in [("item_src", None), ("item_src", [None]), ("item_src", [[0, 1, 2]]), ("item_src", []),
                       ("item_src", [[0, 1]]), ("item_src", [[0, 1, float("nan")]]), ("item_src", [[0, 1, BIG]]),
                       ("item_src", [["a", 1, BIG]]), ("item_src", [[BIG, "a", 1]]), ("item_src", [[True, False, 1]]),
                       ("item_src", "x"), ("item_src", [None, None]),
                       ("dropped_src", []), ("dropped_src", [None]), ("dropped_src", None),
                       ("original_src", []), ("original_src", [[0, 1], [2, 3]]), ("original_src", [[0, 1]]),
                       ("original_src", None), ("original_src", [[0, 1, 2], [0, 1]]), ("original_src", [[0, BIG], [0, 1]]),
                       ("original_src", [[0, float("-inf")], [0, 1]]),
                       ("names", None), ("names", {}), ("names", {"0": "山田"}), ("names", {"０": "a"}), ("names", {"²": "a"}),
                       ("names", {"一": "a"}), ("names", {"-1": "a"}), ("names", {"": "a"}), ("names", {"1": 5}),
                       ("names", {"1": None}), ("names", []), ("names", {"10": "x", "2": ""}),
                       ("cuts", None), ("cuts", []), ("cuts", [[1, 2]]), ("cuts", [[1, 2, 3]]), ("cuts", [[1, "2"]]),
                       ("cuts", [[1, float("nan")]]), ("cuts", [[BIG, 1]]), ("cuts", [["a", BIG]]), ("cuts", {}), ("cuts", [[-1, -2]])]:
        raws.append(py_text(with_(base, ("editor", key), value)))
    raws.append(py_text(with_(with_(base, ("editor", "dropped"), ""), ("editor", "dropped_src"), [])))
    raws.append(py_text(with_(with_(base, ("editor", "dropped"), {}), ("editor", "dropped_src"), [None])))
    # 設定
    for settings in [None, [], "x", 5, {}, {"margin": float("nan"), "zzz": 1, "manual": [[1, 2, "cut", 8]], "threshold": BIG}]:
        raws.append(py_text(with_(base, ("settings",), settings)))
    # タイムライン
    tl = {"chunks": [[0, 30, 1.0], [30, 60, 99999]], "tb": 30, "path": "a.fcpxml", "source": "s.mp4", "export": "premiere", "markers": True}
    tls = [None, [], "x", tl]
    for tb in [None, True, False, 0, -1, 0.0, float("nan"), float("inf"), BIG, 10**300, "30", 29.97, 30.0, HUGE]:
        tls.append({**tl, "tb": tb})
    for chunks in [None, [], "x", [[0, 30]], [[0, 30, 1, 2]], [[30, 30, 1]], [[-1, 30, 1]], [[0, 30, "1"]],
                   [[False, True, True]], [[0, 30, float("nan")]], [[0, BIG, 1]], [[9007199254740993, 9007199254740992.0, 1]],
                   [[9007199254740992.0, 9007199254740993, 1]], [[0, 0.5, 1]], [[0.5, 1, 1]], [[-0.0, 1, 1]], [[0, HUGE, 1]],
                   [[10**300, 1e301, 1]], [[1e300, 10**300 + 1, 1]], [[0, 30, 1], "bad"]]:
        tls.append({**tl, "chunks": chunks})
    for base_chunks in [None, [], [[0, 30, 1]], [[1, 0, 1]], "x"]:
        tls.append({**tl, "base_chunks": base_chunks})
    for pending in [True, False, 1, "true", None]:
        tls.append({**tl, "export_pending": pending})
    for markers in [None, False, 0, 0.0, -0.0, "", [], {}, float("nan"), "0", [0], 1, BIG, 0.5]:
        tls.append({**tl, "markers": markers})
    tls.append({k: v for k, v in tl.items() if k != "markers"})
    tls.append({"tb": 30, "chunks": [[0, 30, 1]], "path": 5, "source": None, "export": ["premiere"], "unknown": 1})
    tls.append({"markers": 1, "export": "x", "source": "s", "path": "p", "base_chunks": [[0, 1, 1]], "chunks": [[0, 30, 1]], "tb": 25,
                "export_pending": True})
    for t in tls:
        raws.append(py_text(with_(base, ("timeline",), t)))
    # 名前・元の動画・保存の日時（str() になる値）
    values = ["talk", "a/b", "a\\b", "c:", "a\x00b", ".", "..", "", " ", "a.", "...", "con", "a\tb", "会議", ["a"], ["a/b"],
              ["a\n"], [1.5, None, True], {"a": 1}, 5, 0, 1.5, 1e16, 1e-5, float("nan"), float("inf"), True, False, [], {},
              ["é", "\u200b"], ["it's"], ['say "hi"'], ["it's \"x\""], [[]], [{}], None, -0.0, [-0.0, 0.1], HUGE,
              ["\x7f", "\x85", "\xa0", "\u3000", "\U0001F600", "\U000E0001", "\ue000", "\U0010FFFF", "\u0378"],
              [["nested", ["deep"]]], {"k": ["v"]}, ["\x00\x1f"], ["a\\b"], ["\u2028"]]
    for key in ("title", "source", "saved_at"):
        for v in values:
            raws.append(py_text(with_(base, (key,), v)))
        raws.append(py_text(with_(base, (key,), DELETE)))
    # 乱数で作った、ふつうのセッション
    for _ in range(80):
        raws.append(py_text(base_doc(rng)))
    return raws


def session_cases(rng: random.Random) -> dict:
    with tempfile.TemporaryDirectory() as d:
        tmp = Path(d)
        reads = []
        for raw in read_inputs(rng):
            try:
                case: dict = {"text": raw.decode("utf-8")}
            except UnicodeDecodeError:
                case = {"hex": raw.hex()}
            case["out"] = read_case(raw, tmp)
            reads.append(case)
        return {"read": reads, "write": write_cases(rng, tmp)}


# ── 抜けの埋め直し（gapfill）──────────────────────────────────────────────────────────────
def seg_json(s) -> list:
    return [s.start, s.end, s.text, [[w.start, w.end, w.word] for w in (getattr(s, "words", None) or [])],
            s.no_speech_prob, s.avg_logprob]


def random_speech(rng: random.Random, total: float) -> list[tuple[float, float]]:
    out, t = [], rng.uniform(0, 2)
    while t < total:
        length = rng.choice([rng.uniform(0.1, 2), rng.uniform(1, 10), rng.uniform(5, 30)])
        out.append((round(t, rng.choice([2, 3, 6])), round(min(t + length, total), rng.choice([2, 3, 6]))))
        t += length + rng.choice([rng.uniform(0.05, 0.5), rng.uniform(0.3, 4)])
    if rng.random() < 0.1:
        rng.shuffle(out)
    return out


def random_words(rng: random.Random, a: float, b: float) -> list[Word]:
    words, t = [], a
    for i in range(rng.randint(0, 4)):
        s = t + rng.uniform(0, 0.5)
        e = s + rng.uniform(0, 1.0)
        words.append(Word(s, e, f"w{i}"))
        t = e
    if words and rng.random() < 0.2:
        words[0] = Word(a, b + rng.uniform(0, 10), "長い")        # 1 語に、区間全体の長さが付く
    return words


def random_segments(rng: random.Random, speech, total: float) -> list[Seg]:
    segs = []
    for a, b in speech:
        if rng.random() < 0.55:
            s = round(rng.uniform(a - 0.5, b), 2)
            e = round(min(total, s + rng.uniform(0.2, 6)), 2)
            segs.append(Seg(s, e, rng.choice(["あ", "hello"]), random_words(rng, s, e) if rng.random() < 0.5 else []))
    return sorted(segs, key=lambda s: s.start)


def random_raw(rng: random.Random, length: float) -> list[Seg]:
    raw, t = [], rng.uniform(0, min(1.5, length))
    for _ in range(rng.choice([0, 1, 1, 2, 3])):
        s = t
        e = s + rng.uniform(0.1, max(0.2, length / 2))
        text = rng.choice(["こんにちは", "Hello world", "", "  ", "\u3000", "\x1c", "続き", " ok "])
        nsp = rng.choice([0.0, 0.1, 0.7, 0.95])
        lp = rng.choice([-0.2, -0.9, -1.5])
        raw.append(Seg(s, e, text, random_words(rng, s, e) if rng.random() < 0.6 else [], nsp, lp))
        t = e + rng.uniform(0, 1)
    return raw


def gapfill_cases(rng: random.Random) -> dict:
    unc, gaps, pieces, fills = [], [], [], []
    for _ in range(150):
        total = round(rng.uniform(5, 200), 2)
        speech = random_speech(rng, total)
        segs = random_segments(rng, speech, total)
        pad = rng.choice([0.4, 0.4, 0.0, 1.0])
        unc.append({"speech": speech, "segments": [seg_json(s) for s in segs], "pad": pad,
                    "out": uncovered_speech(speech, segs, pad)})
        kw = {} if rng.random() < 0.6 else {"min_unexplained": rng.choice([0.0, 1.0, 5.0]), "join": rng.choice([0.0, 3.0]),
                                             "pad": rng.choice([0.0, 0.5])}
        params = [kw.get("min_unexplained", 3.0), kw.get("join", 1.5), kw.get("pad", 0.3)]
        gaps.append({"speech": speech, "segments": [seg_json(s) for s in segs], "total": total, "params": params,
                     "out": find_gaps(speech, segs, total, **kw)})
        a = round(rng.uniform(0, total), 2)
        b = round(rng.uniform(a, total), 2)
        pieces.append({"a": a, "b": b, "speech": speech, "out": split_pieces(a, b, speech)})
        calls = []

        def window(a, b, calls=calls):
            raw = random_raw(rng, b - a)
            calls.append({"a": a, "b": b, "raw": [seg_json(s) for s in raw]})
            return raw

        merged, count, seconds = fill_gaps(segs, speech, total, window)
        fills.append({"segments": [seg_json(s) for s in segs], "speech": speech, "total": total, "calls": calls,
                      "out": {"merged": [seg_json(s) for s in merged], "count": count, "seconds": seconds}})
    return {"uncovered_speech": unc, "find_gaps": gaps, "split_pieces": pieces, "fill_gaps": fills}


# ── 言語の混ざった録音（mixedlang）────────────────────────────────────────────────────────
class FakeModel:
    """乱数で、言語と区間を返す偽のエンジン。呼び出しの引数と答えを、順に記録する。"""

    def __init__(self, rng: random.Random):
        self.rng, self.calls = rng, []

    def transcribe(self, audio, language=None, **kw):
        rng = self.rng
        length = len(audio) / SAMPLE_RATE
        lang = language if language is not None else rng.choice(["ja", "ja", "en", "en", "id", None])
        segs, t = [], rng.uniform(0, 0.5)
        for _ in range(rng.choice([0, 1, 2, 3])):
            s = t
            e = s + rng.choice([0.0, rng.uniform(0.1, max(0.2, length / 2)), rng.uniform(1.0, max(1.1, length))])
            words = random_words(rng, s, e) if rng.random() < 0.6 else []
            if words and rng.random() < 0.4:
                words[0] = Word(0.0, rng.choice([0.0, 0.1, 0.5]), "頭")     # まとまりの頭に置かれた語
            segs.append(Seg(s, e, f"{lang}:{len(self.calls)}", words))
            t = e + rng.uniform(0, 1)
        langs = ["ja", "en", "id", "ko"]
        probs = rng.sample([0.05, 0.1, 0.15, 0.2, 0.3, 0.4, 0.5, 0.6], len(langs))   # 同じ値が無い（同点だと、Python は集合の並びで選ぶ）
        info = {"language": lang, "all_language_probs": list(zip(langs, probs, strict=True)) if rng.random() < 0.9 else None}
        self.calls.append({"start": audio.start, "stop": audio.stop, "language": language, "segs": [seg_json(s) for s in segs],
                           "info": info})
        return iter(segs), type("Info", (), info)()


def mixedlang_cases(rng: random.Random) -> dict:
    chunks, befores, shifts, mains, mixes = [], [], [], [], []
    for _ in range(150):
        total = round(rng.uniform(0, 120), 2)
        speech = random_speech(rng, total) if total > 0 else []
        if rng.random() < 0.2:
            speech += [(round(rng.uniform(-1, total), 3), round(rng.uniform(-1, total + 1), 3)) for _ in range(3)]
        kw = {} if rng.random() < 0.6 else {"gap": rng.choice([0.0, 0.35, 2.0]), "longest": rng.choice([1.0, 15.0, 60.0])}
        params = [kw.get("gap", 0.35), kw.get("longest", 15.0)]
        chunks.append({"speech": speech, "total": total, "params": params, "out": chunk_ranges(speech, total, **kw)})
    for _ in range(100):
        s = round(rng.uniform(0, 1), 2)
        e = s + rng.uniform(0, 3)
        words = random_words(rng, s, e) if rng.random() < 0.8 else []
        if words and rng.random() < 0.5:
            words[0] = Word(rng.choice([0.0, 0.1]), rng.choice([0.0, 0.05, 0.4]), "頭")
        seg = Seg(s, e, "t", words)
        lead = rng.choice([0.2, 0.0, 0.05, 0.5])
        befores.append({"seg": seg_json(seg), "lead": lead, "out": seg_json(_not_before(seg, lead))})
        offset = rng.choice([0.0, 12.5, rng.uniform(0, 1000)])
        shifts.append({"seg": seg_json(seg), "offset": offset, "out": seg_json(_shift(seg, offset))})
    for _ in range(80):
        spoken: Counter = Counter()
        for lang in rng.sample(["ja", "en", "id", "ko"], rng.randint(0, 4)):
            spoken[lang] = rng.choice([0.0, 0.5, 2.0, rng.uniform(0, 40)])
        mains.append({"spoken": list(spoken.items()), "out": sorted(main_languages(spoken))})
    for _ in range(120):
        n = rng.randint(0, 90 * SAMPLE_RATE)
        total = n / SAMPLE_RATE
        speech = random_speech(rng, total) if total > 0.5 else []
        model = FakeModel(rng)
        stops: list[bool] = []

        def should_stop(stops=stops):
            stops.append(rng.random() < 0.03)
            return stops[-1]

        gen, info = transcribe_mixed(model, range(n), speech, {"beam_size": 5}, should_stop=should_stop if rng.random() < 0.8 else None)
        segs = [seg_json(s) for s in gen]
        mixes.append({"samples": n, "speech": speech, "stops": stops, "calls": model.calls,
                      "out": {"segs": segs, "duration": info.duration, "language": info.language,
                              "language_probability": info.language_probability}})
    return {"chunk_ranges": chunks, "not_before": befores, "shift": shifts, "main_languages": mains, "transcribe_mixed": mixes}


def main() -> int:
    OUT.parent.mkdir(parents=True, exist_ok=True)
    rng = random.Random(20261210)
    data = {
        "unicode": {"isdecimal": ranges(str.isdecimal), "nonprintable": ranges(lambda ch: not ch.isprintable())},
        "session": session_cases(rng),
        "gapfill": gapfill_cases(rng),
        "mixedlang": mixedlang_cases(rng),
    }
    OUT.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n", encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}  {OUT.stat().st_size // 1024} KB")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
