"""編集後の音を、書き出す前に聞くための再生ロジック。画面（Qt）には依存しない。

流れ:
  元の音声 + カット区間（v1 chunks） → EditedAudio（カット後の音。字幕用の音声と同じ組み立て方）
  EditedAudio → Player（再生・一時停止・速度・カット点へジャンプ）

用語:
  編集後の時刻 = カットと倍速を反映した、書き出し後のタイムラインの秒数（速度 1 倍で数える）。
  元の時刻     = 取り込んだ動画の秒数。カットマップの横軸はこちら。
"""
from __future__ import annotations

import bisect
import threading
from dataclasses import dataclass
from fractions import Fraction
from typing import cast

from snipsync.core.audiocut import render_cut_audio
from snipsync.core.autoeditor import CUT_SPEED

PLAY_SR = 16000                       # 聞いて確かめるための音質。解析（VAD）に読んだ音声を、そのまま使い回すので、同じ 16 kHz（話し声には足りる）
RATES = (0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0)
PREV_CUT_GRACE = 0.6                  # カット点の直後（この秒数以内）で「前へ」を押したら、その1つ前へ戻る


class PlayerError(Exception):
    """再生を始められなかった。利用者に見せてよい原因が入っている。"""


def sounddevice_available() -> bool:
    try:
        import sounddevice  # noqa: F401
        return True
    except Exception:       # PortAudio が読み込めない環境も含む
        return False


# ── 編集後の音 ────────────────────────────────────────────────────────────────────────
@dataclass(frozen=True)
class Segment:
    edited_start: float
    edited_end: float
    source_start: float
    source_end: float
    speed: float


def segments_from_chunks(chunks, tb: float) -> list[Segment]:
    """chunks=[(開始フレーム, 終了フレーム, 速度)] から、編集後の時刻 ⇔ 元の時刻の対応（カットした所は除く）を作る。"""
    segments, acc = [], 0.0
    for start, end, speed in chunks:
        if speed >= CUT_SPEED:
            continue
        sp = speed if speed and speed > 0 else 1.0
        frames = (end - start) / sp
        segments.append(Segment(acc / tb, (acc + frames) / tb, start / tb, end / tb, sp))
        acc += frames
    return segments


class EditedAudio:
    """カット後の音声（mono float32）と、編集後の時刻 ⇔ 元の時刻の対応、カット点。"""

    def __init__(self, samples, sr: int, segments: list[Segment]):
        self.samples = samples
        self.sr = sr
        self.segments = segments
        self._edited_starts = [s.edited_start for s in segments]
        self._source_starts = [s.source_start for s in segments]
        self.cut_points = [
            cur.edited_start for prev, cur in zip(segments, segments[1:], strict=False)
            if not (prev.source_end == cur.source_start and prev.speed == cur.speed)    # 実際に切った/速度が変わる所だけ
        ]

    @property
    def duration(self) -> float:
        return len(self.samples) / self.sr

    @classmethod
    def build(cls, source, chunks, tb: float, sr: int = PLAY_SR) -> EditedAudio:
        """source（sr, mono）に chunks=[(開始フレーム, 終了フレーム, 速度)] を適用する。"""
        return cls(render_cut_audio(source, chunks, tb, sr), sr, segments_from_chunks(chunks, tb))

    def edited_to_source(self, t: float) -> float:
        if not self.segments:
            return 0.0
        i = max(0, bisect.bisect_right(self._edited_starts, t) - 1)
        s = self.segments[i]
        return min(s.source_end, s.source_start + max(0.0, t - s.edited_start) * s.speed)

    def source_to_edited(self, t: float) -> float:
        """元の時刻 → 編集後の時刻。切られた所を指していたら、次に残る所の頭へ送る。"""
        for s in self.segments:
            if t < s.source_start:
                return s.edited_start
            if t < s.source_end:
                return s.edited_start + (t - s.source_start) / s.speed
        return self.duration


MAX_TEMPO = 4.0


def _tempo_stages(rate: float) -> list:
    """rate 倍速を、atempo の段に分ける（各段は MAX_TEMPO 以下。例: 16 → [4, 4]、12 → [4, 3]）。"""
    stages = []
    while rate > MAX_TEMPO + 1e-9:
        stages.append(MAX_TEMPO)
        rate /= MAX_TEMPO
    stages.append(rate)
    return stages


def stretch(samples, sr: int, rate: float):
    """音程を変えずに rate 倍速にする（FFmpeg の atempo。PyAV 同梱）。失敗したら、音程が変わる単純な方法で代える。"""
    import numpy as np
    if abs(rate - 1.0) < 1e-6 or len(samples) == 0:
        return samples
    try:
        # 使う下位モジュール（filter）を、はっきり読み込む
        import av.filter
        graph = av.filter.Graph()
        src = graph.add_abuffer(format="flt", sample_rate=sr, layout="mono", time_base=Fraction(1, sr))
        sink = graph.add("abuffersink")
        prev = src
        for stage in _tempo_stages(rate):      # atempo は、一度に 4 倍まで。それより速いと、ライブラリが、異常終了する（捕まえられない）
            tempo = graph.add("atempo", f"{stage}")
            prev.link_to(tempo)
            prev = tempo
        prev.link_to(sink)
        graph.configure()
        out: list = []

        def drain():
            while True:
                try:
                    out.append(cast(av.AudioFrame, sink.pull()).to_ndarray().reshape(-1))  # abuffersink は音声のフレームを返す
                except (av.error.BlockingIOError, av.error.EOFError):
                    return

        for i in range(0, len(samples), sr):
            frame = av.AudioFrame.from_ndarray(samples[i:i + sr].reshape(1, -1).astype(np.float32),
                                               format="flt", layout="mono")
            frame.sample_rate, frame.pts = sr, i
            src.push(frame)
            drain()
        src.push(None)
        drain()
        if out:
            return np.concatenate(out).astype(np.float32)
    except Exception:
        pass
    n = max(1, int(round(len(samples) / rate)))
    return np.interp(np.linspace(0, len(samples) - 1, n), np.arange(len(samples)), samples).astype(np.float32)


# ── 再生 ──────────────────────────────────────────────────────────────────────────────
def _default_stream_factory(sr, callback, finished):
    import sounddevice as sd

    def wrapped(outdata, frames, time_info, _status):
        if callback(outdata, frames, getattr(time_info, "outputBufferDacTime", None)) is False:
            raise sd.CallbackStop

    try:
        return sd.OutputStream(samplerate=sr, channels=1, dtype="float32", callback=wrapped,
                               finished_callback=finished)
    except Exception as exc:
        raise PlayerError(str(exc)) from exc


class Player:
    """EditedAudio を鳴らす。

    位置は、デバイスへ渡したサンプル数（_pos）を土台にする。ただし、デバイスへは、数十〜百数十ミリ秒ぶんを、まとめて先に渡すので、
    そのまま見せると、画面の再生位置が、(1) その単位で、階段状に進み、(2) 実際に聞こえている音より、先へ進んで見える。
    そこで、音声デバイスの時計（コールバックで渡される、各ブロックの再生予定時刻と、いまのストリームの時刻）から、
    いま聞こえている位置を、サンプル単位でなめらかに推定する（時計が使えないときは、_pos のまま）。"""

    def __init__(self, stream_factory=None):
        self._factory = stream_factory or _default_stream_factory
        self.audio: EditedAudio | None = None
        self.rate = 1.0
        self._buf = None                  # 現在の速度に変換した音
        self._pos = 0                     # _buf 上の位置（サンプル）
        self._cache: dict = {}            # 速度 -> 変換済みの音（同じ速度へ戻すとき再計算しない）
        self._lock = threading.Lock()
        self._stream = None
        self.playing = False
        self._block: tuple[int, float | None] | None = None   # 最後に渡したブロックの、(先頭のサンプル位置, デバイスで鳴り始める時刻)
        self._origin = 0                               # 再生・移動を始めた位置（これより前は、見せない）
        self._reported = 0                             # 見せた位置（戻らないようにする）

    # ── 読み込み ──
    @property
    def loaded(self) -> bool:
        return self.audio is not None

    def load(self, audio: EditedAudio, rate: float = 1.0):
        self.close()
        buf = audio.samples if rate == 1.0 else stretch(audio.samples, audio.sr, rate)
        with self._lock:                   # set_rate が「同じファイルか」を確かめてから音を差し替えるまでの間に、割り込まない
            self.audio, self.rate = audio, rate
            self._cache = {1.0: audio.samples}
            self._buf = buf
            self._remember(rate, buf)
            self._pos = self._origin = self._reported = 0
            self._block = None

    def unload(self):
        self.close()
        with self._lock:
            self.audio, self._buf, self._cache, self._pos = None, None, {}, 0
            self._origin = self._reported = 0
            self._block = None

    def _buffer_for(self, rate: float):
        audio, cache = self.audio, self._cache
        assert audio is not None                           # 読み込んだあとにだけ呼ぶ
        buf = cache.get(rate)
        if buf is None:
            buf = stretch(audio.samples, audio.sr, rate)
        return buf

    def _remember(self, rate: float, buf) -> None:
        if rate not in self._cache and len(self._cache) > 3:      # 1.0 以外は直近だけ残す
            for k in [k for k in self._cache if k != 1.0][:1]:
                del self._cache[k]
        self._cache[rate] = buf

    # ── 位置 ──
    @property
    def position(self) -> float:
        """編集後の時刻（速度 1 倍で数えた秒）。"""
        audio = self.audio
        if audio is None:
            return 0.0
        return min(self._audible() / audio.sr * self.rate, audio.duration)

    def _audible(self) -> int:
        """いま聞こえている位置（_buf 上のサンプル）。再生中は、デバイスの時計から推定し、渡した位置を超えず、戻らない。"""
        pos = self._pos
        block, stream, audio = self._block, self._stream, self.audio
        if not self.playing or block is None or block[1] is None or stream is None or audio is None:
            return pos
        try:
            now = float(stream.time)
        except Exception:
            return pos
        est = block[0] + int(round((now - block[1]) * audio.sr))
        est = min(max(est, self._origin, self._reported), pos)
        self._reported = est
        return est

    @property
    def source_position(self) -> float:
        audio = self.audio
        return audio.edited_to_source(self.position) if audio is not None else 0.0

    @property
    def at_end(self) -> bool:
        return self.loaded and self._buf is not None and self._pos >= len(self._buf)

    def seek(self, edited_sec: float):
        audio = self.audio
        if audio is None:
            return
        with self._lock:
            buf = self._buf
            assert buf is not None                         # 読み込み済みなら、ある
            n = len(buf)
            self._pos = min(n, max(0, int(round(edited_sec / self.rate * audio.sr))))
            self._origin = self._reported = self._pos      # 先に渡してある音は、聞こえ終わるが、位置は、すぐ、ここへ

    def seek_source(self, source_sec: float):
        audio = self.audio
        if audio is not None:
            self.seek(audio.source_to_edited(source_sec))

    def next_cut(self) -> float | None:
        """次のカット点へ。無ければ末尾（再生は止まる）。移動先の編集後の時刻を返す。"""
        audio = self.audio
        if audio is None:
            return None
        pos = self.position
        later = [t for t in audio.cut_points if t > pos + 0.05]
        target = later[0] if later else audio.duration
        self.seek(target)
        return target

    def prev_cut(self) -> float | None:
        """前のカット点へ。カット点の直後なら、その1つ前へ。無ければ先頭。"""
        audio = self.audio
        if audio is None:
            return None
        pos = self.position
        earlier = [t for t in audio.cut_points if t < pos - PREV_CUT_GRACE]
        target = earlier[-1] if earlier else 0.0
        self.seek(target)
        return target

    # ── 速度 ──
    def set_rate(self, rate: float):
        """再生中でも切り替えられる。位置は、切り替えた瞬間の編集後の時刻に合わせ直す。"""
        audio = self.audio
        if audio is None or rate == self.rate:
            self.rate = rate
            return
        buf = self._buffer_for(rate)               # 重い処理は、ロックの外で（この間も再生は進む）
        with self._lock:
            if self.audio is not audio:            # 変換の間に、別のファイルへ替わった（外された）。古い音を混ぜない
                return
            self._remember(rate, buf)
            edited = self._pos / audio.sr * self.rate
            self.rate, self._buf = rate, buf
            self._pos = min(len(buf), int(round(edited / rate * audio.sr)))
            self._origin = self._reported = self._pos

    # ── 再生・停止 ──
    def play(self):
        audio = self.audio
        if audio is None or self.playing:
            return
        self._drop_stream()                # 末尾で止まったまま残っているストリームがあれば閉じる
        with self._lock:
            buf = self._buf
            assert buf is not None                         # 読み込み済みなら、ある
            if self._pos >= len(buf):
                self._pos = 0
            self._origin = self._reported = self._pos
            self._block = None
        self._stream = self._factory(audio.sr, self._callback, self._finished)
        self.playing = True
        try:
            self._stream.start()
        except Exception as exc:
            self.playing = False
            self._drop_stream()
            raise PlayerError(str(exc)) from exc

    def pause(self):
        self.playing = False
        self._drop_stream()

    def toggle(self):
        self.pause() if self.playing else self.play()

    def close(self):
        self.pause()

    def _drop_stream(self):
        s, self._stream = self._stream, None
        if s is not None:
            try:
                s.stop()
                s.close()
            except Exception:
                pass

    def _callback(self, outdata, frames, dac_time=None):
        with self._lock:
            buf, a = self._buf, self._pos
            assert buf is not None                         # ストリームは、読み込み済みのときだけ動く
            b = min(a + frames, len(buf))
            n = b - a
            outdata[:n, 0] = buf[a:b]
            outdata[n:, 0] = 0
            self._pos = b
            self._block = (a, dac_time)
            if b >= len(buf):
                self.playing = False
                return False          # 末尾まで来た: ストリームを止める
        return True

    def _finished(self):
        # 音声スレッドから呼ばれる。ここでストリームは閉じず、画面側の定期確認（playing が False）に任せる。
        self.playing = False
