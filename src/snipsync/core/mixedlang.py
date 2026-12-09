"""言語が混ざった録音を文字にする（日本語と英語が交互に出る、など）。画面に依存しない。

Whisper は、30 秒の窓ごとに言語を 1 つ決める（faster-whisper の multilingual も、窓ごと）。録音の言語が 1 つだけなら問題ないが、
発言ごとに言語が変わると、別の言語の発言が、落ちたり、その言語に訳されたりする（実測: 言語を日本語に決めると、英語の発言が
字幕にならなかった）。

そこで、声の区間（VAD）を、間の長さで、発言のまとまりに分け、まとまりごとに、言語を判定して、その言語で文字にする。
文字起こしの呼び出しが、判定も兼ねる（言語を決めずに呼ぶと、そのまとまりから、言語を判定して、文字にする）ので、
まとまりの数だけの呼び出しで済む。
"""
from __future__ import annotations

import dataclasses
from collections import Counter
from types import SimpleNamespace

SAMPLE_RATE = 16000
GAP = 0.35               # この秒数以上の無音で、発言のまとまりを区切る。カットしたあとの音声では、切った無音が、余白 2 つぶん（既定 0.4 秒）の間になる
MAX_CHUNK = 15.0         # 1 つのまとまりの長さの上限。長いと、別の言語の発言が入り込む（Whisper の窓は 30 秒）
PAD = 0.2                # まとまりの前後に足す余白（語頭・語尾を切らないため）
MAIN_SHARE = 0.1         # 録音全体の、これ以上の長さ（割合）を占める言語を、「この録音の言語」とみなす
SETTLE = 20.0            # 「この録音の言語」を決めるのに要る、話された長さ（秒）。これまでは、判定のままにする


def chunk_ranges(speech, total: float, *, gap: float = GAP, longest: float = MAX_CHUNK) -> list[tuple[float, float]]:
    """声の区間 [(開始秒, 終了秒)] を、発言のまとまりにする。近い区間はつなげ、longest を超えるときは、そこで区切る。"""
    out: list[list[float]] = []
    for s, e in sorted(speech):
        if out and s - out[-1][1] < gap and e - out[-1][0] <= longest:
            out[-1][1] = max(out[-1][1], e)
        else:
            out.append([s, e])
    return [(max(0.0, s - PAD), min(total, e + PAD)) for s, e in out]


def _copy(obj, **changes):
    if dataclasses.is_dataclass(obj):
        return dataclasses.replace(obj, **changes)
    return obj._replace(**changes)


def _not_before(seg, lead: float):
    """最初の語が、まとまりの頭（時刻 0）に置かれることがある（実測: 長さ 0 の語）。声は、lead 秒のあとから始まるので、そこへ寄せる。
    寄せないと、カットの継ぎ目の手前に、1 語だけの字幕ができる。"""
    words = getattr(seg, "words", None)
    if not words or words[0].start >= lead:
        return seg
    first = _copy(words[0], start=lead, end=max(words[0].end, lead))
    return _copy(seg, start=max(seg.start, lead), words=[first, *words[1:]])


def _shift(seg, offset: float):
    """文字起こしの 1 区間の時刻を、offset 秒ずらす（まとまりの中の時刻 → 録音全体の時刻）。
    faster-whisper の Segment・Word は dataclass（版によっては NamedTuple）なので、どちらでも写せるようにする。"""
    words = getattr(seg, "words", None)
    if words:
        words = [_copy(w, start=w.start + offset, end=w.end + offset) for w in words]
        return _copy(seg, start=seg.start + offset, end=seg.end + offset, words=words)
    return _copy(seg, start=seg.start + offset, end=seg.end + offset)


def main_languages(spoken: Counter) -> set:
    """ここまでの録音で、ある程度の長さ話された言語（全体の MAIN_SHARE 以上）。話された長さが足りないうちは、空（制限しない）。"""
    total = sum(spoken.values())
    if total < SETTLE:
        return set()
    return {lang for lang, sec in spoken.items() if sec >= total * MAIN_SHARE}


def transcribe_mixed(model, samples, speech, kwargs: dict, *, should_stop=None):
    """(区間を 1 つずつ出す生成器, 情報) を返す。情報の language は、生成器を使い切ったとき、いちばん長く話された言語になる。

    まとまりごとの判定は、短い発言や雑音で、思いがけない言語（実測: インドネシア語）になる。かといって、判定を、前の言語に
    寄せると、短い英語の返事が、日本語に訳されて出る（実測）。そこで、この録音で、ある程度話された言語（日本語と英語、など）の
    中から、判定の確からしさが、いちばん高いものを選ぶ。判定が、その外の言語になったときだけ、選び直して、やり直す。

    kwargs: 文字起こしの引数（language・initial_prompt は無視する。句読点の見本文は、言語が分かる前に付けられないので使わない）。"""
    total = len(samples) / SAMPLE_RATE
    info = SimpleNamespace(duration=total, language=None, language_probability=0.0)
    base = {k: v for k, v in kwargs.items() if k not in ("language", "initial_prompt", "multilingual")}
    base["condition_on_previous_text"] = False         # 前のまとまり（別の言語かもしれない）の文を、引き継がない

    def run():
        seen: Counter[str | None] = Counter()
        for a, b in chunk_ranges(speech, total):
            if should_stop is not None and should_stop():
                return
            audio = samples[int(a * SAMPLE_RATE):int(b * SAMPLE_RATE)]
            if len(audio) < SAMPLE_RATE * 0.3:
                continue
            segs, cinfo = model.transcribe(audio, language=None, **base)
            lang = getattr(cinfo, "language", None)
            allowed = main_languages(seen)
            if allowed and lang not in allowed:
                probs = dict(getattr(cinfo, "all_language_probs", None) or [])
                best = max(allowed, key=lambda x: probs.get(x, 0.0))
                segs, cinfo = model.transcribe(audio, language=best, **base)       # この録音の言語の外: 中から選び直す
                lang = best
            segs = list(segs)
            lead = PAD if a > 0 else min(PAD, speech[0][0])               # まとまりの頭から、声が始まるまでの秒数
            for n, seg in enumerate(segs):
                seen[lang] += max(0.0, seg.end - seg.start)  # ty: ignore[invalid-assignment]  秒（小数）を数える。Counter の型の定義は整数だけを認める
                yield _shift(_not_before(seg, lead) if n == 0 else seg, a)
        if seen:
            info.language = seen.most_common(1)[0][0]
            info.language_probability = 1.0

    return run(), info
