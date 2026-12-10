"""Rust 版（rust/）の清書（LLM）の正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_polish.py        # → rust/golden/polish.json

対象は core/polish.py（通信とファイルの読み書きは除く。送る要求の中身・返ってきた本文の読み取り・書くファイルの
中身は、偽の通信と一時フォルダで、本物の関数から取る）。乱数の種を固定しているので、Python 側を変えない限り、
同じ内容になる。突き合わせは rust/crates/snipsync-core/tests/golden_polish.rs。

表し方: 行（Line）は [番号, 話者名, 開始, 本文]、発言（Passage）は [話者, 開始, 終了, [[段落の開始, 本文], ...]]、
番号 → 文の dict は [[番号, 文], ...]、HTTP の要求は [メソッド, URL, [[ヘッダー名, 値], ...], 本文か null]。
Python で PolishError 以外の例外が出たものは {"error": "exception"}、PolishError は {"error": "failed", "message": 文}。
"""
from __future__ import annotations

import json
import os
import random
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import polish  # noqa: E402
from snipsync.core.subtitles import Cue  # noqa: E402
from snipsync.core.transcript import Passage, reading_turns  # noqa: E402

OUT = ROOT / "rust" / "golden" / "polish.json"

JA = ["今日は説明します次に進みます", "はいどうぞ", "それはちょっと違うと思います", "えーとまず最初にファイルを選んでください",
      "あのーさっきの話なんですけどもう一度いいですか", "なるほど", "うん", "会議の議事録を毎月まとめるのは大変です",
      "SnipSyncはauto-editorを使っています", "ＡＢＣ１２３と全角も混ざります😀", "（はい）そうですね",
      "東京都千代田区丸の内一丁目から新宿駅までは約三十分です"]
EN = ["today i will explain the next step", "yes go ahead", "i think that is a little different",
      "um first choose a file then press export", "ok", "the quick brown fox jumps over the lazy dog"]
LABELS = ["話者1", "話者2", "Speaker 1", "", "山田", " 先頭に空白", "末尾に空白 ", "A.B (x)*+?", "話者｜1", "\t",
          "Bob|Alice", "１"]


def line_json(ln: polish.Line) -> list:
    return [ln.id, ln.label, ln.start, ln.text]


def passage_json(p: Passage) -> list:
    return [p.speaker, p.start, p.end, [list(x) for x in p.paras]]


def pairs(d: dict) -> list:
    return [[k, v] for k, v in d.items()]


def random_cues(rng: random.Random) -> list[Cue]:
    cues, t = [], rng.uniform(0, 3)
    pool = JA + EN if rng.random() < 0.5 else JA
    for _ in range(rng.randint(0, 12)):
        t += rng.choice([0.0, 0.1, 0.5, 2.5])
        dur = rng.uniform(0.2, 5.0)
        cues.append(Cue(round(t, 3), round(t + dur, 3), rng.choice(pool), rng.choice([None, 0, 1, 2])))
        t += dur
    return cues


def random_names(rng: random.Random) -> dict[int, str]:
    return rng.choice([{}, {0: "山田"}, {1: "Bob", 0: ""}, {0: " 先頭に空白", 2: "A.B (x)*+?"}])


def material(rng: random.Random) -> tuple[list[Passage], dict[int, str], list[polish.Line]]:
    passages = reading_turns(random_cues(rng), para_gap=rng.choice([0.5, 2.0]), para_chars=rng.choice([20, 240]))
    names = random_names(rng)
    lines = polish.lines_from_passages(passages, lambda s: names.get(s, f"話者{s + 1}"))
    return passages, names, lines


def synthetic_lines(rng: random.Random, n: int | None = None) -> list[polish.Line]:
    n = rng.randint(0, 14) if n is None else n
    out = []
    for i in range(1, n + 1):
        text = rng.choice(JA + EN + ["あ" * rng.randint(1, 60), "", " ", "x"])
        out.append(polish.Line(i, rng.choice(LABELS), float(i) * 1.5, text))
    return out


# ── LLM の返事の見本（実物らしい返事と、崩れた返事） ───────────────────────────────────────

def fix(text: str) -> str:
    """句読点を足した、それらしい直し。"""
    if not text:
        return "。"
    half = len(text) // 2
    sep, end = (", ", ".") if text.isascii() else ("、", "。")
    return text[:half] + sep + text[half:] + end if half else text + end


STYLES = ["good", "good", "good", "preamble", "missing", "dup", "pipe", "tab", "speaker_full", "speaker_pipe",
          "speaker_tab", "speaker_spaced", "summary", "padded", "empty", "fullwidth", "crlf", "u2028", "fence",
          "bullets", "zeros", "spaces", "colon", "reorder", "context_echo", "bignum", "whitespace_only", "mixed",
          "extra_cols", "no_body"]


def reply_for(rng: random.Random, lines: list[polish.Line], style: str) -> str:
    good = [f"{ln.id}｜{fix(ln.text)}" for ln in lines]
    if style == "good":
        return "\n".join(good)
    if style == "preamble":
        return "はい、直しました。\n\n" + "\n".join(good) + "\n\n以上です。ほかに直す所があれば、言ってください。"
    if style == "missing":
        return "\n".join(g for g in good if rng.random() < 0.6)
    if style == "dup":
        return "\n".join(g + "\n" + g.split("｜")[0] + "｜二度目の答え" for g in good)
    if style == "pipe":
        return "\n".join(f"{ln.id}|{fix(ln.text)}" for ln in lines)
    if style == "tab":
        return "\n".join(f"{ln.id}\t{fix(ln.text)}" for ln in lines)
    if style == "speaker_full":
        return "\n".join(f"{ln.id}｜{ln.label}｜{fix(ln.text)}" for ln in lines)
    if style == "speaker_pipe":
        return "\n".join(f"{ln.id}|{ln.label}|{fix(ln.text)}" for ln in lines)
    if style == "speaker_tab":
        return "\n".join(f"{ln.id}\t{ln.label}\t{fix(ln.text)}" for ln in lines)
    if style == "speaker_spaced":
        return "\n".join(f"{ln.id} ｜ {ln.label} \t ｜ {fix(ln.text)}" for ln in lines)
    if style == "summary":
        return "\n".join(f"{ln.id}｜要約" for ln in lines)
    if style == "padded":
        return "\n".join(f"{ln.id}｜{ln.text}、そしてさらに付け足した長い説明の文がここに続きます{ln.text}" for ln in lines)
    if style == "empty":
        return ""
    if style == "fullwidth":
        return "\n".join(f"{str(ln.id).translate(str.maketrans('0123456789', '０１２３４５６７８９'))}｜{fix(ln.text)}"
                         for ln in lines)
    if style == "crlf":
        return "\r\n".join(good) + "\r\n"
    if style == "u2028":
        return "\u2028".join(good[: len(good) // 2]) + "\x1c" + "\x85".join(good[len(good) // 2:])
    if style == "fence":
        return "```\n" + "\n".join(good) + "\n```"
    if style == "bullets":
        return "\n".join(f"- {g}" if rng.random() < 0.5 else f"**{g}**" for g in good)
    if style == "zeros":
        return "\n".join(f"00{ln.id}｜{fix(ln.text)}" for ln in lines)
    if style == "spaces":
        return "\n".join(f"\u3000 {ln.id}\u00a0｜ \t{fix(ln.text)} \u3000\x1f" for ln in lines)
    if style == "colon":
        return "\n".join(f"{ln.id}{rng.choice(['：', '.', ')', ':', ' '])}{fix(ln.text)}" for ln in lines)
    if style == "reorder":
        shuffled = good[:]
        rng.shuffle(shuffled)
        return "\n".join(shuffled)
    if style == "context_echo":
        return "\n".join([f"{max(0, lines[0].id - 1)}｜前の文脈の行"] if lines else []) + "\n" + "\n".join(good)
    if style == "bignum":
        return "9" * 30 + "｜大きすぎる番号\n" + "\n".join(good) + "\n-1｜負の番号\n+2｜符号"
    if style == "whitespace_only":
        return "\n".join(f"{ln.id}｜ \u3000 " for ln in lines)
    if style == "extra_cols":
        return "\n".join(f"{ln.id}｜{fix(ln.text)}｜おまけ" for ln in lines)
    if style == "no_body":
        return "\n".join(f"{ln.id}｜" for ln in lines)
    # 残りは、行ごとに崩し方を変える
    out = []
    for ln in lines:
        out.append(reply_for(rng, [ln], rng.choice([s for s in STYLES if s != "mixed"])))
    return "\n".join(out)


def huge_reply(lines: list[polish.Line]) -> str:
    good = "\n".join(f"{ln.id}｜{fix(ln.text)}" for ln in lines)
    junk = "\n".join(f"{n}｜関係のない行" for n in range(100000, 102000))
    return good + "\n" + junk + "\n" + "1｜" + "長" * 40000 + "\n" + "ー" * 30000


# ── 書き出す内容 ────────────────────────────────────────────────────────────────

def parse_and_merge_cases(rng: random.Random) -> tuple[list, list]:
    parsed, merged = [], []
    for k in range(260):
        lines = synthetic_lines(rng) if k % 2 else material(rng)[2]
        style = STYLES[k % len(STYLES)] if k < 2 * len(STYLES) else rng.choice(STYLES)
        text = reply_for(rng, lines, style)
        wanted = [ln.id for ln in lines] + ([rng.randint(0, 40)] if rng.random() < 0.3 else [])
        out = polish.parse_response(text, wanted)
        parsed.append({"text": text, "wanted": wanted, "out": pairs(out)})
        accepted, fallback = polish.merge_result(lines, out)
        merged.append({"lines": [line_json(ln) for ln in lines], "raw": pairs(out),
                       "accepted": pairs(accepted), "fallback": fallback})
    lines = synthetic_lines(rng, 6)
    for text in [huge_reply(lines), "", "\n\n\n", "1｜", "1", "｜本文", "1｜a\n1｜b", "١٢｜アラビア数字",
                 "0" * 4300 + "1｜ちょうど 4301 桁", "1" * 4300 + "｜4300 桁", "x\n" + "2" * 5000 + "\tおわり"]:
        try:
            out = pairs(polish.parse_response(text, [1, 2, 12]))
        except ValueError:
            out = {"error": "exception"}
        parsed.append({"text": text, "wanted": [1, 2, 12], "out": out})
    # 話者名の付き方（返事の頭の話者名を外すか）
    for label in LABELS:
        for echo in ["{w}｜本文です。", "{w}|本文です。", "{w}\t本文です。", "  {w} \t｜ 本文です。", "{w}本文です。",
                     "{w} \t \t本文です。", "{w}｜｜本文です。", " \t{w}\t\t本文です。", "{w}：本文です。", "{w}{w}｜本文です。"]:
            lines = [polish.Line(1, label, 0.0, "本文です")]
            raw = {1: echo.format(w=label)}
            accepted, fallback = polish.merge_result(lines, raw)
            merged.append({"lines": [line_json(ln) for ln in lines], "raw": pairs(raw),
                           "accepted": pairs(accepted), "fallback": fallback})
    return parsed, merged


def acceptable_cases(rng: random.Random) -> list:
    out = []
    for n in [0, 1, 2, 5, 10, 13, 100]:
        original = "あ" * n
        for m in sorted({0, 1, int(n * 0.6), int(n * 0.6) + 1, max(0, int(n * 0.6) - 1), int(n * 1.6),
                         int(n * 1.6) + 1, n, 2 * n + 2}):
            fixed = "い" * m
            out.append({"original": original, "fixed": fixed, "out": polish.acceptable(original, fixed)})
    for original, fixed in [("今日は説明します", " \u3000\x1c "), ("abc", " ab"), ("", "x"), ("", "xy"), ("", "  "),
                            ("😀😀😀😀😀", "😀😀😀"), ("e\u0301" * 5, "é" * 5)]:
        out.append({"original": original, "fixed": fixed, "out": polish.acceptable(original, fixed)})
    for _ in range(60):
        a, b = rng.choice(JA + EN), rng.choice(JA + EN)
        out.append({"original": a, "fixed": b, "out": polish.acceptable(a, b)})
    return out


def chunk_cases(rng: random.Random) -> list:
    out = []
    for k in range(120):
        lines = synthetic_lines(rng) if k % 3 else material(rng)[2]
        max_chars = rng.choice([0, 1, 5, 20, 40, 100, 2500])
        context = rng.choice([0, 1, 2, 3])
        chunks = polish.split_chunks(lines, max_chars, context)
        messages = [[lang, [polish.build_user_message(c, lang) for c in chunks]] for lang in ("ja", "en", "fr", "")]
        out.append({"lines": [line_json(ln) for ln in lines], "max_chars": max_chars, "context": context,
                    "out": [[[ln.id for ln in c.context], [ln.id for ln in c.lines]] for c in chunks],
                    "messages": messages})
    return out


def passage_cases(rng: random.Random) -> tuple[list, list]:
    made, applied = [], []
    for _ in range(80):
        passages, names, lines = material(rng)
        made.append({"passages": [passage_json(p) for p in passages], "names": {str(k): v for k, v in names.items()},
                     "out": [line_json(ln) for ln in lines]})
        texts = {ln.id: f"直した{ln.id}。" for ln in lines if rng.random() < 0.5}
        if rng.random() < 0.2:
            texts[999] = "どの行でもない"
        fixed = polish.apply_to_passages(passages, lines, texts)
        applied.append({"passages": [passage_json(p) for p in passages], "lines": [line_json(ln) for ln in lines],
                        "texts": pairs(texts), "out": [passage_json(p) for p in fixed]})
    return made, applied


class FakeClient:
    """complete(system, user) で、決めておいた崩し方の返事を返す。error_at 回目は PolishError。"""

    def __init__(self, rng: random.Random, lines: list[polish.Line], max_chars: int, error_at: int | None):
        self.rng, self.error_at = rng, error_at
        self.chunks = polish.split_chunks(lines, max_chars)
        self.calls: list[list[str]] = []
        self.replies: list[str | None] = []

    def complete(self, system: str, user: str) -> str:
        i = len(self.calls)
        self.calls.append([system, user])
        if i == self.error_at:
            self.replies.append(None)
            raise polish.PolishError("HTTP 500")
        reply = reply_for(self.rng, self.chunks[i].lines, self.rng.choice(STYLES))
        self.replies.append(reply)
        return reply


def polish_local_cases(rng: random.Random) -> list:
    out = []
    for k in range(70):
        lines = material(rng)[2] if k % 2 else synthetic_lines(rng, rng.randint(0, 25))
        max_chars = rng.choice([10, 30, 80, 2500])
        lang = rng.choice(["ja", "en", "ko"])
        n = len(polish.split_chunks(lines, max_chars))
        error_at = rng.randrange(n) if n and rng.random() < 0.15 else None
        stop_at = rng.randrange(n + 1) if rng.random() < 0.15 else None
        client = FakeClient(rng, lines, max_chars, error_at)
        progress: list[list[int]] = []
        asked = [0]

        def should_stop(asked=asked, stop_at=stop_at) -> bool:
            asked[0] += 1
            return asked[0] - 1 == stop_at

        try:
            result = polish.polish_local(lines, client, lang=lang, max_chars=max_chars,
                                         on_progress=lambda d, t, progress=progress: progress.append([d, t]),
                                         should_stop=should_stop)
            res: dict = {"texts": pairs(result.texts), "fallbacks": result.fallbacks, "chunks": result.chunks}
        except polish.PolishCancelled:
            res = {"error": "cancelled"}
        except polish.PolishError as exc:
            res = {"error": "failed", "message": str(exc)}
        out.append({"lines": [line_json(ln) for ln in lines], "lang": lang, "max_chars": max_chars,
                    "replies": client.replies, "stop_at": stop_at, "calls": client.calls, "progress": progress,
                    "out": res})
    return out


URLS = [
    "http://127.0.0.1:11434/v1", "http://localhost:1234/v1", "http://[::1]:8080/v1", "https://api.example.com/v1",
    "http://192.168.0.5:11434/v1", "http://127.0.0.1.evil.com/v1", "ftp://127.0.0.1/", "", "127.0.0.1:11434",
    "  http://127.0.0.1:11434/v1  ", "HTTP://LOCALHOST", "Http://LocalHost:80", "https://127.0.0.1", "http://127.0.0.1",
    "http://user:pw@127.0.0.1/", "http://127.0.0.1@evil.com/", "http://evil.com@127.0.0.1/", "http://evil.com#@127.0.0.1",
    "http://127.0.0.1?x=1", "http://127.0.0.1#frag", "http://127.0.0.1:99999", "http://127.0.0.1:abc/", "http://:80/",
    "http://", "http:///127.0.0.1", "http:127.0.0.1", "//127.0.0.1", "http//127.0.0.1", "\x00\x01http://127.0.0.1",
    "ht\ttp://loc\nalhost/", "http://local\rhost", "\x1chttp://localhost\x1d", "http://[::1]", "http://[0:0:0:0:0:0:0:1]/",
    "http://[::1%eth0]/", "http://[::1%]/", "http://[::1%a%b]/", "http://[::1/v1", "http://::1]/", "http://[::1]x/",
    "http://[::1]:x/", "http://a[::1]/", "http://[x]@localhost/", "http://[127.0.0.1]/", "http://[v1.x]/", "http://[v1.]/",
    "http://[vz.x]/", "http://[v.x]/", "http://[::ffff:127.0.0.1]/", "http://[::ffff:127.0.0.01]/", "http://[1::2::3]/",
    "http://[:1::2]/", "http://[1::2:]/", "http://[1:2:3:4:5:6:7:8]/", "http://[1:2:3:4:5:6:7]/", "http://[1:2:3:4:5:6:7:8:9]/",
    "http://[1:2:3:4:5:6:7::]/", "http://[::1:2:3:4:5:6:7]/", "http://[1:2:3:4::5:6:7:8]/", "http://[12345::]/",
    "http://[g::]/", "http://[::]/", "http://[]/", "http://[" + "1:" * 30 + "]/", "http://[1:2:3:4:5:6:1.2.3.4]/",
    "http://[1:2:3:4:5:6:7:1.2.3.4]/", "http://[::1.2.3.4]/", "http://[::1.2.3]/", "http://[::256.1.1.1]/",
    "http://[::０]/", "http://ℂ/", "http://a℀b/", "http://ｌｏｃａｌｈｏｓｔ/", "http://localhost．/", "http://K/",
    "http://LOCALHOST.:80", "http://localhost./", "https://[::1]:443/v1/", "file://127.0.0.1/", "1http://127.0.0.1",
    "h-t.t+p://127.0.0.1", "http://127.1/", "http://0x7f.0.0.1/", "http://127.0.0.1:11434/v1/", "http://①.com",
]


def endpoint_cases() -> list:
    out = []
    for url in URLS:
        try:
            got: bool | str = polish.is_local_endpoint(url)
        except ValueError:
            got = "error"
        out.append({"url": url, "out": got})
    return out


class FakeResponse:
    def __init__(self, body: bytes):
        self.body = body

    def __enter__(self) -> FakeResponse:
        return self

    def __exit__(self, *a: object) -> None:
        return None

    def read(self) -> bytes:
        return self.body


def request_json(req) -> list:
    # 実際に要求する URL（full_url は、# の後ろを付け直して返すので使わない）
    return [req.get_method(), vars(req)["_full_url"], [list(h) for h in req.header_items()],
            req.data.decode("utf-8") if req.data is not None else None]


SYSTEMS = [polish.SYSTEM_PROMPTS["ja"], polish.SYSTEM_PROMPTS["en"], "", "引用符\"と\\と\n改行\tタブ\b\f\r\x01\x1f\x7f",
           "絵文字😀と\u2028と\ufeff", "é ñ 中文 한국어"]
ENDPOINTS = ["http://127.0.0.1:11434/v1", " http://localhost:1234/v1/ ", "http://[::1]:8080/v1///",
             "https://127.0.0.1/v1#frag", "http://127.0.0.1/v1#a#b", "http://localhost/ /", "https://api.example.com/v1",
             "http://[::1/v1", "http://localhost?q=1", "HTTP://LOCALHOST:80/V1", "http://127.0.0.1"]


def llm_cases(rng: random.Random) -> list:
    out = []
    for endpoint in ENDPOINTS:
        for model in ["qwen2.5:14b", "  gemma \t", "", "モデル\"名"]:
            version = polish.APP_VERSION
            system, user = rng.choice(SYSTEMS), rng.choice(SYSTEMS[2:] + ["【直す行】\n1｜話者1｜今日は"])
            seen: list = []

            def opener(req, timeout, seen=seen):
                seen.append(req)
                return FakeResponse(b'{"data": [], "choices": [{"message": {"content": "ok"}}]}')

            try:
                llm = polish.LocalLLM(endpoint, model, opener=opener)
            except polish.PolishError as exc:
                out.append({"endpoint": endpoint, "model": model, "out": {"error": "failed", "message": str(exc)}})
                continue
            except ValueError:
                out.append({"endpoint": endpoint, "model": model, "out": {"error": "exception"}})
                continue
            llm.models()
            llm.complete(system, user)
            out.append({"endpoint": endpoint, "model": model, "version": version, "system": system, "user": user,
                        "out": {"endpoint": llm.endpoint, "model": llm.model, "models": request_json(seen[0]),
                                "complete": request_json(seen[1])}})
    return out


MODEL_BODIES = [
    '{"data": [{"id": "qwen2.5:14b"}, {"id": "gemma"}]}', '{"object": "list", "data": []}', "{}", "[]", '"x"', "null",
    '{"data": null}', '{"data": 0}', '{"data": 5}', '{"data": true}', '{"data": 1.5}', '{"data": "abc"}',
    '{"data": {"id": "x"}}', '{"data": [1, "a", null, [], {"id": ""}, {"id": 0}, {"id": null}, {"id": false}]}',
    '{"data": [{"id": 5}, {"id": true}, {"id": 1.0}, {"id": 1e16}, {"id": 1e-5}, {"id": NaN}, {"id": -Infinity}]}',
    '{"data": [{"id": [1, "a\'b", {"k": null}]}, {"id": {"x": "y"}}, {"id": 123456789012345678901234567890}]}',
    '{"data": [{"id": "a"}], "data": [{"id": "b"}]}', '{"data": [{"id": "a", "id": "b"}]}',
    '{"data": [{"name": "noid"}, {"id": "日本語\\u00e9\\ud83d\\ude00"}]}', "", "{broken", '{"data": []} extra',
    "\ufeff{}", "[" * 50 + "]" * 50, '{"data": ' + "[" * 100000 + "]" * 100000 + "}", "  {\"data\":[{\"id\":\"sp\"}]}\n",
]
COMPLETION_BODIES = [
    '{"choices": [{"message": {"content": "1｜直した文。"}}]}', '{"choices": []}', '{"choices": [{}]}',
    '{"choices": [{"message": {}}]}', '{"choices": [{"message": {"content": null}}]}',
    '{"choices": [{"message": {"content": 42}}]}', '{"choices": [{"message": {"content": ["a", 1.5]}}]}',
    '{"choices": "abc"}', '{"choices": {"0": {"message": {"content": "x"}}}}', '{"choices": [["message"]]}',
    '{"choices": [{"message": "content"}]}', '{"choices": [{"message": {"content": "a"}}, {"message": {"content": "b"}}]}',
    "[]", '"choices"', "null", "{}", "", "not json", '{"choices": [{"message": {"content": "\\u3042\\n\\t"}}]}',
    '{"choices": [{"message": {"content": "x", "content": "y"}}]}', '{"choices": [{"message": {"content": 1e400}}]}',
    '{"choices": [{"message": {"content": -0.0}}]}', '{"choices": [{"message": {"content": true}}]}',
]


def reply_body_cases() -> tuple[list, list]:
    models, completions = [], []
    bodies: list[bytes] = [b.encode("utf-8") for b in MODEL_BODIES] + [b"\xff\xfe{}", b'{"data": [{"id": "\xe3\x81"}]}']
    for body in bodies:
        llm = polish.LocalLLM("http://127.0.0.1/v1", "m", opener=lambda req, timeout, body=body: FakeResponse(body))
        try:
            got: object = llm.models()
        except polish.PolishError:
            got = {"error": "failed"}
        except Exception:  # noqa: BLE001 - Python 版で、PolishError 以外の例外が出ることを記録する
            got = {"error": "exception"}
        models.append({"hex": body.hex(), "out": got})
    bodies = [b.encode("utf-8") for b in COMPLETION_BODIES] + [b"\xc3("]
    for body in bodies:
        llm = polish.LocalLLM("http://127.0.0.1/v1", "m", opener=lambda req, timeout, body=body: FakeResponse(body))
        try:
            got = llm.complete("s", "u")
        except polish.PolishError as exc:
            got = {"error": "failed", "message": str(exc)}
        completions.append({"hex": body.hex(), "out": got})
    return models, completions


def paste_cases(rng: random.Random, tmp: Path) -> list:
    out = []
    for k in range(30):
        lines = synthetic_lines(rng, rng.choice([0, 1, 7, 40, 150])) if k % 2 else material(rng)[2]
        lang = rng.choice(["ja", "en", "de"])
        max_chars = rng.choice([1, 20, 100, 5000])
        written = polish.write_paste_set(lines, tmp / f"paste{k}", lang=lang, max_chars=max_chars)
        out.append({"lines": [line_json(ln) for ln in lines], "lang": lang, "max_chars": max_chars,
                    "out": [[p.name, p.read_text(encoding="utf-8")] for p in written]})
    return out


SETTINGS_TEXTS = [
    '{"mode": "local", "endpoint": "http://127.0.0.1:1234/v1", "model": "gemma", "chunk": 2000}',
    '{"mode": "evil", "model": 5}', "{broken", "", "[]", '"paste"', "null", '{"mode": "local"}', '{"chunk": true}',
    '{"chunk": 1.5}', '{"chunk": "2000"}', '{"chunk": 123456789012345678901234567890}', '{"chunk": -3}',
    '{"model": null, "endpoint": ["x"]}', '{"mode": "paste", "mode": "local"}', '{"x": NaN, "mode": "local"}',
    '\ufeff{"mode": "local"}', '{"mode": "LOCAL"}', '{"model": "日本語\\u00e9", "endpoint": ""}',
    '{"mode": ' + "[" * 100000 + "]" * 100000 + "}", '{"chunk": 0}', '{"chunk": false}',
]


def settings_cases(tmp: Path) -> tuple[list, list]:
    loaded, saved = [], []
    os.environ["APPDATA"] = str(tmp / "appdata")
    path = polish._settings_path()
    path.parent.mkdir(parents=True, exist_ok=True)
    for text in SETTINGS_TEXTS:
        path.write_text(text, encoding="utf-8")
        try:
            got = polish.load_settings()
            # chunk は repr（30 桁の整数・True は、serde_json で読むと形が変わる）
            out: object = [got["mode"], got["endpoint"], got["model"], repr(got["chunk"])]
        except RecursionError:
            out = {"error": "exception"}
        loaded.append({"text": text, "out": out})
        if isinstance(out, list):
            polish.save_settings(got)
            saved.append({"settings": out, "out": path.read_text(encoding="utf-8")})
    return loaded, saved


def main() -> int:
    rng = random.Random(20261210)
    parsed, merged = parse_and_merge_cases(rng)
    made, applied = passage_cases(rng)
    with tempfile.TemporaryDirectory() as d:
        tmp = Path(d)
        pastes = paste_cases(rng, tmp)
        loaded, saved = settings_cases(tmp)
    models, completions = reply_body_cases()
    data = {
        "lines_from_passages": made,
        "split_chunks": chunk_cases(rng),
        "parse_response": parsed,
        "acceptable": acceptable_cases(rng),
        "merge_result": merged,
        "polish_local": polish_local_cases(rng),
        "apply_to_passages": applied,
        "is_local_endpoint": endpoint_cases(),
        "local_llm": llm_cases(rng),
        "parse_models": models,
        "parse_completion": completions,
        "paste_set": pastes,
        "guide_links": [{"lang": lang, "out": pairs(polish.guide_links(lang))} for lang in ("ja", "en", "xx", "")],
        "load_settings": loaded,
        "save_settings": saved,
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n",
                   encoding="utf-8")
    print(f"{OUT.relative_to(ROOT)}  {OUT.stat().st_size // 1024} KB")
    for key, value in data.items():
        print(f"  {key}: {len(value)}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
