"""字幕（Cue 列）を編集するためのロジック。画面（Qt）には依存しない。

編集の単位は「字幕1件」。時刻は読み取り専用（字幕とカットの同期を壊さない）。変更できるのは
テキストと話者で、件の分割・結合・削除もできる。分割した時刻は、カーソル位置の文字数に比例して決める。

どの操作も「元に戻す／やり直す」できる（状態ごと保存する）。各件は、元の字幕のどれに由来するか（ids）を持ち、
結合や分割のあとでも「この字幕を元に戻す」で元の字幕へ戻せる。話者名は番号とは別に付けられる。
"""
from __future__ import annotations

import itertools
from dataclasses import dataclass
from pathlib import Path

from snipsync.core.subtitles import Cue, format_srt
from snipsync.core.transcript import cues_to_md, cues_to_txt, join_text

MIN_CUE_LENGTH = 0.05      # 付け直したあと、これより短くなった字幕は、消す（もともと短い字幕は、カットに触れていなければ残す）


def survives_retime(old_length: float, new_length: float) -> bool:
    """付け直したあとも、字幕として残すか。カットで短くなって、短すぎるものだけを消す。"""
    return new_length >= MIN_CUE_LENGTH or new_length >= old_length - 1e-6


FORMATS = ("txt", "md", "srt")
MAX_HISTORY = 200

_TICKS = itertools.count(1)


def next_tick() -> int:
    """操作の順番を表す番号（増えていく）。字幕の編集と、手動のカット・倍速の、どちらが新しいかを比べるのに使う。"""
    return next(_TICKS)


@dataclass(frozen=True)
class SpeakerStat:
    speaker: int
    seconds: float       # 発話時間の合計
    cues: int            # 字幕の件数
    longest: int         # いちばん長い字幕の番号（聞いて、誰かを確かめる用）


@dataclass
class _Item:
    cue: Cue
    ids: tuple          # 元の字幕の番号。結合した件は複数、分割した件は同じ番号を共有する
    src: tuple | None = None    # 元の動画の秒（開始, 終了）。手動のカット・倍速を変えるとき、ここから時刻を計算し直す
    len0: float = 0.0           # src を決めたときの、字幕の長さ（短くなりすぎたかの判定に使う）


class CueEditor:
    """字幕の編集セッション。`cues` が現在の内容、`dirty` が未保存の変更の有無。"""

    def __init__(self, cues=()):
        self._orig = [Cue(c.start, c.end, c.text, c.speaker) for c in cues]
        self._items = [_Item(Cue(c.start, c.end, c.text, c.speaker), (i,)) for i, c in enumerate(self._orig)]
        self.names: dict[int, str] = {}                 # 話者番号 -> 表示名（無ければ「話者N」）
        self._cuts: list[tuple[float, float]] = []      # 字幕を消すと同時に、映像・音声もカットする区間（元の動画の秒）。保存で反映する
        self._undo: list = []
        self._redo: list = []
        self._undo_ticks: list = []                      # _undo と同じ並びの、操作の順番
        self._redo_ticks: list = []
        self._dropped: list = []                         # 手動のカットに飲まれて消えた字幕。カットを外すと、戻ってくる
        self._orig_src: list = []                        # _orig の、元の動画の秒（開始, 終了）。_orig と同じ並び（まだ決めていなければ空）
        self._last_key = None                            # 直前の操作の種類（文字入力をひとまとめにするため）
        self._saved = self._state()
        self._force_dirty = False

    # ── 状態の保存・復元 ──
    def _state(self):
        return (tuple((i.cue.start, i.cue.end, i.cue.text, i.cue.speaker, i.ids) for i in self._items),
                tuple(sorted(self.names.items())), tuple(self._cuts))

    def _snapshot(self):
        """元に戻す・やり直す用。_state() に、字幕ごとの元の動画の秒（src・len0）を足したもの。
        src を捨てると、あとで手動のカットを外しても、短くなった字幕が元の長さに戻らない。"""
        return (tuple((i.cue.start, i.cue.end, i.cue.text, i.cue.speaker, i.ids, i.src, i.len0) for i in self._items),
                tuple(sorted(self.names.items())), tuple(self._cuts))

    def _restore(self, snapshot):
        items, names, cuts = snapshot
        self._items = [_Item(Cue(s, e, t, sp), ids, src, len0) for s, e, t, sp, ids, src, len0 in items]
        self.names = dict(names)
        self._cuts = list(cuts)

    def _push(self, key=None):
        """変更の直前に呼ぶ。key が前回と同じ（同じ件の文字入力が続いている）ときは、まとめて1回分にする。"""
        if key is not None and key == self._last_key:
            return
        self._undo.append(self._snapshot())
        self._undo_ticks.append(next_tick())
        del self._undo[:-MAX_HISTORY]
        del self._undo_ticks[:-MAX_HISTORY]
        self._redo.clear()
        self._redo_ticks.clear()
        self._last_key = key

    def _break(self):
        self._last_key = None

    def end_typing(self) -> None:
        """文字入力のまとまりをここで区切る（次の入力は、元に戻すで別の1回分になる）。"""
        self._last_key = None

    # ── 保存と復元（セッション） ──
    def export_state(self) -> dict:
        """いまの内容を、JSON にできる形で返す（元の字幕、現在の字幕と出どころ、話者名）。"""
        return {
            "original": [[c.start, c.end, c.text, c.speaker] for c in self._orig],
            "items": [self._row(i) for i in self._items],
            "item_src": [self._src(i) for i in self._items],         # 字幕ごとの、元の動画の秒（無ければ None）。items と同じ並び
            "dropped": [self._row(i) for i in self._dropped],       # 手動のカットに飲まれて消えている字幕（カットを外すと戻る）
            "dropped_src": [self._src(i) for i in self._dropped],
            "original_src": [list(s) for s in self._orig_src],
            "names": {str(k): v for k, v in self.names.items()},
            "cuts": [[a, b] for a, b in self._cuts],
        }

    @staticmethod
    def _row(i: _Item) -> list:
        return [i.cue.start, i.cue.end, i.cue.text, i.cue.speaker, list(i.ids)]

    @staticmethod
    def _src(i: _Item):
        return [i.src[0], i.src[1], i.len0] if i.src else None

    @staticmethod
    def _zip(rows, srcs):
        srcs = list(srcs) if isinstance(srcs, list) and len(srcs) == len(rows) else [None] * len(rows)
        return list(zip(rows, srcs, strict=True))

    @staticmethod
    def _item(row, src=None) -> _Item:
        s, e, t, sp, ids = row
        if src:
            return _Item(Cue(s, e, t, sp), tuple(ids), (float(src[0]), float(src[1])), float(src[2]))
        return _Item(Cue(s, e, t, sp), tuple(ids))

    @classmethod
    def from_state(cls, state: dict) -> CueEditor:
        """export_state の結果から、編集セッションを作る。復元した直後は「未保存の変更なし」。"""
        ed = cls()
        ed._orig = [Cue(s, e, t, sp) for s, e, t, sp in state["original"]]
        ed._items = [cls._item(row, src) for row, src in cls._zip(state["items"], state.get("item_src"))]
        ed._dropped = [cls._item(row, src) for row, src in cls._zip(state.get("dropped", []), state.get("dropped_src"))]
        ed._orig_src = [(float(a), float(b)) for a, b in state.get("original_src", [])]
        ed.names = {int(k): v for k, v in state.get("names", {}).items()}
        ed._cuts = [(float(a), float(b)) for a, b in state.get("cuts", [])]
        ed._saved = ed._state()
        return ed

    # ── 参照 ──
    def __len__(self) -> int:
        return len(self._items)

    @property
    def cues(self) -> list[Cue]:
        return [Cue(i.cue.start, i.cue.end, i.cue.text, i.cue.speaker) for i in self._items]

    def cue(self, index: int) -> Cue:
        return self._items[index].cue

    def is_changed(self, index: int) -> bool:
        """元の字幕と違うか（文・話者・時刻、結合や分割も含む）。"""
        item = self._items[index]
        if len(item.ids) != 1:
            return True
        o, c = self._orig[item.ids[0]], item.cue
        return (c.text, c.speaker, c.start, c.end) != (o.text, o.speaker, o.start, o.end)

    def speakers(self) -> list[int]:
        return sorted({i.cue.speaker for i in self._items if i.cue.speaker is not None})

    def speaker_name(self, speaker: int | None, default: str) -> str:
        return self.names.get(speaker, default) if speaker is not None else ""

    def speaker_stats(self) -> list[SpeakerStat]:
        """話者ごとの発話時間・件数。発話時間の長い順。"""
        acc: dict[int, list] = {}                       # 話者 -> [秒, 件数, 最長の長さ, 最長の番号]
        for idx, item in enumerate(self._items):
            c = item.cue
            if c.speaker is None:
                continue
            span = max(0.0, c.end - c.start)
            row = acc.setdefault(c.speaker, [0.0, 0, -1.0, idx])
            row[0] += span
            row[1] += 1
            if span > row[2]:
                row[2], row[3] = span, idx
        return sorted((SpeakerStat(s, r[0], r[1], r[3]) for s, r in acc.items()),
                      key=lambda x: (-x.seconds, x.speaker))

    @property
    def dirty(self) -> bool:
        return self._force_dirty or self._state() != self._saved

    @dirty.setter
    def dirty(self, value: bool) -> None:
        if value:
            self._force_dirty = True
        else:
            self.mark_saved()

    def mark_saved(self) -> None:
        self._saved = self._state()
        self._force_dirty = False

    # ── 元に戻す・やり直す ──
    @property
    def can_undo(self) -> bool:
        return bool(self._undo)

    @property
    def can_redo(self) -> bool:
        return bool(self._redo)

    @property
    def undo_tick(self) -> int:
        """次に元に戻す操作の順番（無ければ 0）。"""
        return self._undo_ticks[-1] if self._undo_ticks else 0

    @property
    def redo_tick(self) -> int:
        return self._redo_ticks[-1] if self._redo_ticks else 0

    def undo(self) -> bool:
        if not self._undo:
            return False
        self._redo.append(self._snapshot())
        self._redo_ticks.append(self._undo_ticks.pop())
        self._restore(self._undo.pop())
        self._break()
        return True

    def redo(self) -> bool:
        if not self._redo:
            return False
        self._undo.append(self._snapshot())
        self._undo_ticks.append(self._redo_ticks.pop())
        self._restore(self._redo.pop())
        self._break()
        return True

    # ── 編集 ──
    def set_text(self, index: int, text: str) -> bool:
        """テキストを置き換える。変わったら True。同じ件への続けての入力は、元に戻すとき1回分になる。"""
        item = self._items[index]
        if text == item.cue.text:
            return False
        self._push(("text", item.ids, index))
        item.cue.text = text
        return True

    def set_speaker(self, index: int, speaker: int | None) -> bool:
        return self.set_speakers([index], speaker)

    def set_speakers(self, indices, speaker: int | None) -> bool:
        """複数の件の話者をまとめて変える（元に戻すは1回分）。1件でも変わったら True。"""
        targets = [i for i in indices if self._items[i].cue.speaker != speaker]
        if not targets:
            return False
        self._push()
        for i in targets:
            self._items[i].cue.speaker = speaker
        self._break()
        return True

    def reassign(self, mapping: dict) -> bool:
        """{字幕の番号: 話者} をまとめて適用する（元に戻すは 1 回分）。1 件でも変わったら True。"""
        targets = {i: s for i, s in mapping.items() if 0 <= i < len(self._items) and self._items[i].cue.speaker != s}
        if not targets:
            return False
        self._push()
        for i, s in targets.items():
            self._items[i].cue.speaker = s
        self._break()
        return True

    def merge_speakers(self, sources, target: int) -> bool:
        """sources の話者の字幕を、すべて target の話者にする。sources の名前は捨て、target の名前を残す。"""
        src = {s for s in sources if s != target}
        if not src or not any(i.cue.speaker in src for i in self._items):
            return False
        self._push()
        for item in self._items:
            if item.cue.speaker in src:
                item.cue.speaker = target
        for s in src:
            self.names.pop(s, None)
        self._break()
        return True

    def renumber_speakers(self) -> bool:
        """話者の番号を、発話時間の長い順に 0, 1, 2.. へ振り直す（名前も付いて行く）。"""
        order = [st.speaker for st in self.speaker_stats()]
        mapping = {old: new for new, old in enumerate(order)}
        if all(old == new for old, new in mapping.items()):
            return False
        self._push()
        for item in self._items:
            if item.cue.speaker is not None:
                item.cue.speaker = mapping[item.cue.speaker]
        self.names = {mapping[s]: n for s, n in self.names.items() if s in mapping}
        self._break()
        return True

    def rename_speaker(self, speaker: int, name: str) -> bool:
        """話者の表示名を付ける（その話者のすべての字幕に効く）。空にすると「話者N」に戻る。"""
        name = name.strip()
        if name == self.names.get(speaker, ""):
            return False
        self._push()
        if name:
            self.names[speaker] = name
        else:
            self.names.pop(speaker, None)
        self._break()
        return True

    def revert(self, index: int) -> bool:
        """この字幕を、取り込んだときの状態に戻す。結合・分割したものは、元の字幕へ戻す。"""
        if not self.is_changed(index):
            return False
        ids = set(self._items[index].ids)
        lo = hi = index
        while lo > 0 and ids & set(self._items[lo - 1].ids):          # 同じ元の字幕に由来する、つながった範囲
            lo -= 1
        while hi < len(self._items) - 1 and ids & set(self._items[hi + 1].ids):
            hi += 1
        for k in range(lo, hi + 1):
            ids |= set(self._items[k].ids)
        self._push()
        known = len(self._orig_src) == len(self._orig)            # 手動のカットで付け直したあとは、元の字幕の元の動画の秒が分かる
        restored = [_Item(Cue(o.start, o.end, o.text, o.speaker), (n,),
                          self._orig_src[n] if known else None, o.end - o.start if known else 0.0)
                    for n in sorted(ids) for o in [self._orig[n]]]
        self._items[lo:hi + 1] = restored
        self._break()
        return True

    def delete(self, index: int) -> None:
        self._push()
        del self._items[index]
        self._break()

    @property
    def cuts(self) -> list[tuple[float, float]]:
        """保存で、映像・音声からカットする区間（元の動画の秒）。"""
        return list(self._cuts)

    def delete_and_cut(self, index: int, source_range: tuple[float, float]) -> None:
        """字幕を消し、その区間（元の動画の秒）を、映像・音声からもカットする印を付ける（元に戻せる）。実際のカットは、保存のとき。"""
        self._push()
        del self._items[index]
        self._cuts.append((round(float(source_range[0]), 3), round(float(source_range[1]), 3)))
        self._break()

    def delete_many(self, indices, source_ranges=()) -> bool:
        """選んだ字幕をまとめて消す（元に戻すは1回分）。source_ranges があれば、その区間（元の動画の秒）に、カットの印も付ける。"""
        picked = sorted({i for i in indices if 0 <= i < len(self._items)}, reverse=True)
        if not picked:
            return False
        self._push()
        for i in picked:
            del self._items[i]
        for a, b in source_ranges:
            self._cuts.append((round(float(a), 3), round(float(b), 3)))
        self._break()
        return True

    def retime_lossless(self, retimer, keep_cuts: bool = True) -> None:
        """手動のカット・倍速で、区間が変わったとき、字幕の時刻を付け直す。retimer は、古い区間（old）と新しい区間（new）を持つ。

        retime と違って、元に戻せる。字幕ごとに、元の動画の秒を覚えておき、時刻は、いつも、そこから計算する。
        だから、カットに飲まれて消えた字幕は、手動のカットを外すと戻り、短くなった字幕は、元の長さに戻る。
        消えた字幕は、_dropped に取っておく。元に戻す・やり直すの履歴は、時間軸が変わるので、捨てる。"""
        if not keep_cuts:
            self._cuts = []
        old, new = retimer.old, retimer.new
        if len(self._orig_src) != len(self._orig):
            self._orig_src = [(old.edited_to_source(c.start), old.edited_to_source(c.end, end=True)) for c in self._orig]
        visible = []
        dropped = []
        for item in [*self._items, *self._dropped]:
            c = item.cue
            if item.src is None:
                item.src = (old.edited_to_source(c.start), old.edited_to_source(c.end, end=True))
                item.len0 = c.end - c.start
            s, e = round(new.source_to_edited(item.src[0]), 3), round(new.source_to_edited(item.src[1]), 3)
            if survives_retime(item.len0, e - s):
                c.start, c.end = s, e
                visible.append(item)
            else:
                dropped.append(item)
        visible.sort(key=lambda it: it.cue.start)               # 戻ってきた字幕は、時刻の順に、入れ直す（同じ時刻なら、前からの並びのまま）
        self._items, self._dropped = visible, dropped
        self._orig = [Cue(round(new.source_to_edited(a), 3), round(new.source_to_edited(b), 3), o.text, o.speaker)
                      for (a, b), o in zip(self._orig_src, self._orig, strict=True)]
        self._undo.clear()
        self._redo.clear()
        self._undo_ticks.clear()
        self._redo_ticks.clear()
        self._break()

    def retime(self, fn, keep_cuts: bool = False, end_fn=None) -> None:
        """すべての字幕の時刻を、fn(秒) -> 秒 で付け直す（カットを反映して、時間軸が変わったとき）。
        短くなりすぎた字幕は、消える（戻らない。手動のカット・倍速には、retime_lossless を使う）。
        カットの印は、反映したので空になる（keep_cuts=True なら、残す。印は、元の動画の秒なので、
        時間軸が変わっても、そのまま使える）。元に戻す・やり直すの履歴は、捨てる。
        end_fn: 字幕の「終わり」の時刻に使う関数（省略すると、fn）。"""
        end_fn = end_fn or fn
        if not keep_cuts:
            self._cuts = []
        self._dropped, self._orig_src = [], []
        kept = []
        for item in self._items:
            old_length = item.cue.end - item.cue.start
            item.cue.start, item.cue.end = round(fn(item.cue.start), 3), round(end_fn(item.cue.end), 3)
            if survives_retime(old_length, item.cue.end - item.cue.start):
                kept.append(item)
        self._items = kept
        self._orig = [Cue(round(fn(c.start), 3), round(end_fn(c.end), 3), c.text, c.speaker) for c in self._orig]
        self._undo.clear()
        self._redo.clear()
        self._undo_ticks.clear()
        self._redo_ticks.clear()
        self._break()

    def _join_next(self, index: int) -> None:
        a, b = self._items[index], self._items[index + 1]
        a.cue.text = join_text(a.cue.text, b.cue.text)
        a.cue.end = b.cue.end
        a.src = None                                  # 時刻が変わったので、元の動画の秒は、次に付け直すとき、決め直す
        a.ids = tuple(sorted(set(a.ids) | set(b.ids)))
        del self._items[index + 1]

    def merge_next(self, index: int) -> bool:
        """index と次の字幕を1件にする。最後の字幕では何もしない。"""
        if index < 0 or index >= len(self._items) - 1:
            return False
        self._push()
        self._join_next(index)
        self._break()
        return True

    def merge_runs(self, indices) -> bool:
        """選んだ字幕のうち、番号が続いているものを、続きごとに1件にする（元に戻すは1回分）。続いているものが無ければ False。"""
        picked = sorted({i for i in indices if 0 <= i < len(self._items)})
        runs: list[list[int]] = []
        for i in picked:
            if runs and i == runs[-1][-1] + 1:
                runs[-1].append(i)
            else:
                runs.append([i])
        runs = [r for r in runs if len(r) > 1]
        if not runs:
            return False
        self._push()
        for run in reversed(runs):                     # うしろから結合すると、前の番号がずれない
            for _ in range(len(run) - 1):
                self._join_next(run[0])
        self._break()
        return True

    def split(self, index: int, offset: int) -> bool:
        """テキストの offset 文字目で2件に分ける。時刻は文字数に比例して配分する。"""
        item = self._items[index]
        text = item.cue.text
        left, right = text[:offset].rstrip(), text[offset:].lstrip()
        if not left or not right:
            return False
        c = item.cue
        total = len(left) + len(right)
        t = round(c.start + (c.end - c.start) * len(left) / total, 3)
        if not (c.start < t < c.end):
            return False
        self._push()
        first = _Item(Cue(c.start, t, left, c.speaker), item.ids)
        second = _Item(Cue(t, c.end, right, c.speaker), item.ids)
        self._items[index:index + 1] = [first, second]
        self._break()
        return True


def render(cues, fmt: str, *, timestamps: bool = True, line_chars: int = 0, ui_lang: str = "ja",
           title: str = "", names: dict | None = None, show_speakers: bool = True, reading: bool = False) -> str:
    """現在の字幕を txt / md / srt の文字列にする（プレビューと保存で同じ関数を使う）。"""
    cues = [c for c in cues if c.text.strip()]
    speakers = show_speakers and any(c.speaker is not None for c in cues)
    if fmt == "srt":
        return format_srt(cues, max_chars=line_chars, speaker_labels=speakers, ui_lang=ui_lang, names=names,
                          strip_punct=True)
    if fmt == "md":
        return cues_to_md(cues, title=title or "subtitles", timestamps=timestamps, speakers=speakers,
                          ui_lang=ui_lang, names=names, reading=reading)
    if fmt == "txt":
        return cues_to_txt(cues, timestamps=timestamps, speakers=speakers, ui_lang=ui_lang, names=names,
                           reading=reading)
    raise ValueError(f"unknown format: {fmt}")


def format_for_path(path) -> str:
    """保存先の拡張子から形式を決める。未知の拡張子は srt。"""
    ext = Path(path).suffix.lower().lstrip(".")
    return ext if ext in FORMATS else "srt"


def save(cues, path, *, timestamps: bool = True, line_chars: int = 0, ui_lang: str = "ja",
         names: dict | None = None, show_speakers: bool = True, reading: bool = False) -> str:
    """拡張子に合わせた形式で path に書く。書いた形式を返す。"""
    fmt = format_for_path(path)
    text = render(cues, fmt, timestamps=timestamps, line_chars=line_chars, ui_lang=ui_lang,
                  title=Path(path).stem, names=names, show_speakers=show_speakers, reading=reading)
    Path(path).write_text(text, encoding="utf-8")
    return fmt
