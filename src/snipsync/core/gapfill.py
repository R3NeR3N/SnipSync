"""文字起こしの抜けを埋める（画面を知らない）。

Whisper は、長い音声で、ある区間を、まとめて飛ばすことがある。実測: 日本語の句読点を増やすための見本文
（initial_prompt）を付けたとき、朗読の約 28 秒が、まるごと字幕にならなかった（同じ音声を見本文なしでかけると、
同じ区間が、ふつうに文字になった）。字幕の時刻が、実際の声と合わなくなる原因になる。

声がある（VAD）のに、字幕が無い区間を探し、その区間だけを切り出して、見本文なしで、文字起こしをやり直して足す。
"""
from __future__ import annotations

from dataclasses import dataclass, field

MIN_UNEXPLAINED = 3.0      # 声があるのに字幕が無い時間が、合計でこれ（秒）以上の区間だけ、やり直す
JOIN = 1.5                 # 抜けた区間どうしが、これ（秒）以内なら、ひとつの区間として、まとめてやり直す
PAD_COVER = 0.4            # 字幕の前後これ（秒）は、字幕のある所とみなす（時刻のずれ・語の切れ目で、小さな抜けを作らない）
PAD_WINDOW = 0.3           # やり直す区間の前後に、これ（秒）足す（語の頭・尻が切れないように）
MIN_PROGRESS = 0.5         # 1 回のやり直しで、これ（秒）も進まなかったら、そこで諦める
MIN_REMAIN = 1.5           # 文字になった所の後ろに、声があって字幕が無い時間が、これ（秒）以上あれば、続けてやり直す
MAX_ROUNDS = 12            # 1 つの窓のやり直しは、多くてもこの回数まで
PIECE_MIN = 5.0            # 抜けた区間は、声の切れ目で、この長さ（秒）以上、
PIECE_MAX = 12.0           # この長さ以下の窓に分けて、1 つずつ文字起こしする（長い窓ほど、Whisper が飛ばしやすい）
PIECE_PAD = 0.2            # 窓の前後に足す（語の頭・尻が切れないように）
MAX_NO_SPEECH = 0.6        # やり直しの結果のうち、「声ではない」確率がこれより高く、
MIN_LOGPROB = -1.0         # かつ、文の自信（平均の対数確率）がこれより低い行は、足さない（Whisper 自身の判定と同じ）。
                           # 「声ではない」確率だけでは、捨てない（実測: 正しく文字になった行でも、0.9 になることがある）


@dataclass
class Word:
    start: float
    end: float
    word: str


@dataclass
class Seg:
    """やり直しで得た字幕の 1 行（faster-whisper の Segment と同じ名前の属性を持つ）。"""
    start: float
    end: float
    text: str
    words: list = field(default_factory=list)
    no_speech_prob: float = 0.0
    avg_logprob: float = 0.0


def _not_speech(seg) -> bool:
    """Whisper が、声ではない（雑音・無音への思い込み）と判断した行か。確率が高く、かつ、文の自信が低いときだけ。"""
    return (float(getattr(seg, "no_speech_prob", 0.0) or 0.0) > MAX_NO_SPEECH
            and float(getattr(seg, "avg_logprob", 0.0) or 0.0) < MIN_LOGPROB)


def spoken_end(seg) -> float:
    """行の中で、実際に話した最後の語の終わり（語の時刻が無ければ、行の終わり）。
    Whisper は、1 語だけの行に、区間全体の長さを付けて返すことがある（実測: 「アクション」が 30 秒）ので、行の終わりは、当てにしない。"""
    words = getattr(seg, "words", None)
    return max(w.end for w in words) if words else seg.end


def _merge(intervals):
    out = []
    for a, b in sorted(intervals):
        if out and a <= out[-1][1]:
            out[-1][1] = max(out[-1][1], b)
        else:
            out.append([a, b])
    return out


def uncovered_speech(speech_ranges, segments, pad: float = PAD_COVER) -> list[tuple[float, float]]:
    """声がある区間のうち、字幕（の前後 pad 秒）に覆われていない部分。"""
    covers = _merge([(s.start - pad, s.end + pad) for s in segments])
    pieces = []
    for a, b in speech_ranges:
        cur = a
        for ca, cb in covers:
            if cb <= cur:
                continue
            if ca >= b:
                break
            if ca > cur:
                pieces.append((cur, min(ca, b)))
            cur = max(cur, cb)
            if cur >= b:
                break
        if cur < b:
            pieces.append((cur, b))
    return pieces


def find_gaps(speech_ranges, segments, total: float, *, min_unexplained: float = MIN_UNEXPLAINED,
              join: float = JOIN, pad: float = PAD_WINDOW) -> list[tuple[float, float]]:
    """字幕が抜けた疑いのある区間 [(開始秒, 終了秒)]。声のあるのに字幕の無い時間が、合計で min_unexplained 以上のもの。"""
    groups: list[list] = []                   # [開始, 終了, 字幕の無い時間の合計]
    for a, b in uncovered_speech(speech_ranges, segments):
        if groups and a - groups[-1][1] <= join:
            groups[-1][1] = b
            groups[-1][2] += b - a
        else:
            groups.append([a, b, b - a])
    return [(max(0.0, a - pad), min(total, b + pad)) for a, b, length in groups if length >= min_unexplained]


def _speech_length(speech_ranges, a: float, b: float, segments) -> float:
    """区間 [a, b] のうち、声があって、字幕が無い時間の合計（秒）。"""
    clipped = [(max(x, a), min(y, b)) for x, y in speech_ranges if y > a and x < b]
    return sum(y - x for x, y in uncovered_speech(clipped, segments))


def split_pieces(a: float, b: float, speech_ranges) -> list[tuple[float, float]]:
    """区間 [a, b] を、声の切れ目で、PIECE_MIN〜PIECE_MAX 秒ほどの窓に分ける。声が無ければ、そのまま 1 つ。"""
    inside = [(max(x, a), min(y, b)) for x, y in speech_ranges if y > a and x < b]
    if not inside:
        return [(a, b)]
    pieces, start, end = [], inside[0][0], inside[0][1]
    for x, y in inside[1:]:
        if y - start > PIECE_MAX and end - start >= PIECE_MIN:      # この声を足すと長すぎる: ここまでで 1 つの窓にする
            pieces.append((start, end))
            start = x
        end = y
    pieces.append((start, end))
    return [(max(a, p - PIECE_PAD), min(b, q + PIECE_PAD)) for p, q in pieces]


def fill_gaps(segments, speech_ranges, total: float, transcribe_window):
    """segments の抜けを、transcribe_window(開始秒, 終了秒) でやり直して足す。(新しい segments, 足した行数, 足した秒数) を返す。

    transcribe_window は、その区間の音声だけを文字起こしし、区間の頭を 0 秒とした segments（start, end, text, words,
    no_speech_prob, avg_logprob）を返す関数。

    抜けた区間は、声の切れ目で、短い窓に分けて、1 つずつ文字起こしする（長い窓だと、やり直しでも、Whisper が、最初の
    短い 1 行だけを出して、残りを飛ばすことがあるため）。それでも、窓の終わりまで文字にならなかったときは、窓の先頭を、
    直前に実際に話した最後の語の後ろへ進めて、残りが無くなるまで繰り返す。"""
    segments = list(segments)
    added: list = []
    for gap_a, gap_b in find_gaps(speech_ranges, segments, total):
        for a, b in split_pieces(gap_a, gap_b, speech_ranges):
            start = a
            for _ in range(MAX_ROUNDS):
                raw = list(transcribe_window(start, b))
                if not raw:
                    break
                for s in raw:
                    text = (s.text or "").strip()
                    if not text or _not_speech(s):
                        continue
                    seg_start, seg_end = start + s.start, min(b, start + spoken_end(s))
                    mid = (seg_start + seg_end) / 2
                    if any(o.start <= mid <= o.end for o in (*segments, *added)):      # すでに字幕のある所は、足さない
                        continue
                    words = [Word(start + w.start, start + w.end, w.word) for w in (getattr(s, "words", None) or [])]
                    added.append(Seg(seg_start, seg_end, s.text, words, float(getattr(s, "no_speech_prob", 0.0) or 0.0),
                                     float(getattr(s, "avg_logprob", 0.0) or 0.0)))
                last_end = start + max(spoken_end(s) for s in raw)
                if last_end - start < MIN_PROGRESS or _speech_length(speech_ranges, last_end, b, [*segments, *added]) < MIN_REMAIN:
                    break
                start = last_end
    if not added:
        return segments, 0, 0.0
    merged = sorted([*segments, *added], key=lambda s: s.start)
    return merged, len(added), sum(s.end - s.start for s in added)
