"""Rust 版（rust/）の再生（core/player.py）の正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_player.py      # → rust/golden/player.json と rust/golden/stretch.f32

突き合わせは rust/crates/snipsync-media/tests/golden_player.rs。

- edited_audio: 区間 → 編集後の音の対応（segments・cut_points・duration・時刻の変換）。音の中身は使わないので、長さだけ書く。
- tempo_stages: 倍速を atempo の段に分ける計算。
- stretch_fallback: FFmpeg が使えないときの、音程が変わる単純な伸縮（np.interp）。入力と出力の float32 をそのまま書く。
- player: Player への操作の列（種は固定）。操作ごとに、戻り値と、そのあとの状態（位置・再生中か・速度・変換済みの速度の並び）、
  音声デバイスへ渡した音を書く。倍速の変換は、FFmpeg の版で中身が変わるので、ここでは単純な伸縮（上）に固定する。
  音声デバイスは、時計つきの偽物（tests/test_player.py の ClockStream と同じ）。
- stretch: FFmpeg の atempo で伸縮した結果。PyAV に同梱の FFmpeg と、Rust が組み込む FFmpeg は版が違うので、
  Rust 側は、長さの一致と、中身の差の大きさを確かめる。音は stretch.f32（float32・リトルエンディアン）に並べ、
  player.json の stretch に、どこから何個かを書く。
"""
from __future__ import annotations

import json
import random
import sys
from contextlib import contextmanager
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

import av.filter  # noqa: E402

from snipsync.core import player as pl  # noqa: E402
from snipsync.core.autoeditor import CUT_SPEED  # noqa: E402

OUT = ROOT / "rust" / "golden" / "player.json"
BIN = ROOT / "rust" / "golden" / "stretch.f32"
TBS = [30.0, 30000 / 1001, 25.0, 10.0, 60.0]


def random_chunks(rng: random.Random, max_len: int) -> list[list]:
    """区間の列。長さ 0・速度 0 や負（等速とみなす）・切れ目（次の区間が離れている）も混ぜる。"""
    chunks, frame = [], rng.choice([0, 0, 7])
    for _ in range(rng.randint(1, 8)):
        length = 0 if rng.random() < 0.08 else rng.randint(1, max_len)
        speed = rng.choice([1.0, 1.0, 1.0, 8.0, 2.5, 0.5, 1.5, CUT_SPEED, CUT_SPEED, 0.0, -1.0])
        chunks.append([frame, frame + length, speed])
        frame += length + (rng.randint(1, 9) if rng.random() < 0.15 else 0)
    return chunks


def rendered_length(chunks, tb: float, sr: int) -> int:
    """カット後の音の長さ（サンプル数）。EditedAudio.build と同じ組み立て方で数える。"""
    source = np.zeros(int(round(chunks[-1][1] / tb * sr)) + sr, dtype=np.float32)
    return len(pl.EditedAudio.build(source, [tuple(c) for c in chunks], tb, sr).samples)


def edited_audio_cases(rng: random.Random) -> list:
    cases = []
    for _ in range(300):
        chunks, tb, sr = random_chunks(rng, 400), rng.choice(TBS), rng.choice([16000, 1000, 8000])
        n = rendered_length(chunks, tb, sr)
        a = pl.EditedAudio(np.zeros(n, dtype=np.float32), sr, pl.segments_from_chunks([tuple(c) for c in chunks], tb))
        total = chunks[-1][1] / tb
        edges = [x for s in a.segments for x in (s.edited_start, s.edited_end)]
        src_edges = [x for s in a.segments for x in (s.source_start, s.source_end)]
        points = sorted({0.0, a.duration, *edges, *(round(rng.uniform(-1, a.duration + 1), 4) for _ in range(12))})
        src_points = sorted({0.0, total, *src_edges, *(round(rng.uniform(-1, total + 1), 4) for _ in range(12))})
        cases.append({
            "chunks": chunks, "tb": tb, "sr": sr, "n": n,
            "segments": [[s.edited_start, s.edited_end, s.source_start, s.source_end, s.speed] for s in a.segments],
            "cut_points": a.cut_points, "duration": a.duration,
            "edited_to_source": [[t, a.edited_to_source(t)] for t in points],
            "source_to_edited": [[t, a.source_to_edited(t)] for t in src_points],
        })
    return cases


def tempo_cases(rng: random.Random) -> list:
    rates = [*pl.RATES, 4.0 + 1e-10, 4.000001, 64.0, 100.0, 0.3, 17.5]
    rates += [round(rng.uniform(0.5, 64.0), rng.choice([1, 2, 6])) for _ in range(60)]
    return [{"rate": r, "out": pl._tempo_stages(r)} for r in rates]


class _NoFilter:
    """av.filter.Graph の代わり。作ろうとすると失敗し、stretch は単純な伸縮へ代わる。"""

    def __init__(self):
        raise RuntimeError("no filter")


@contextmanager
def no_filter():
    """この中では、倍速の変換が FFmpeg を使えず、単純な伸縮（np.interp）になる。"""
    real = av.filter.Graph
    av.filter.Graph = _NoFilter
    try:
        yield
    finally:
        av.filter.Graph = real


def floats(a) -> list:
    return [float(x) for x in np.asarray(a, dtype=np.float32)]


def fallback_cases(rng: random.Random) -> list:
    cases = []
    lengths = [0, 1, 2, 3, 5, 17, 60, 241]
    rates = [*pl.RATES, 1.0000001, 0.999, 3.3]
    for n in lengths:
        for rate in rates:
            x = np.array([rng.uniform(-1, 1) for _ in range(n)], dtype=np.float32)
            with no_filter():
                y = pl.stretch(x, 1000, rate)
            cases.append({"rate": rate, "in": floats(x), "out": floats(y)})
    return cases


class ClockStream:
    """時計つきの偽のストリーム（tests/test_player.py と同じ）。"""

    def __init__(self, sr, callback, finished):
        self.sr, self.callback, self.finished = sr, callback, finished
        self.clock = 0.0

    @property
    def time(self):
        return self.clock

    def start(self):
        pass

    def stop(self):
        pass

    def close(self):
        pass

    def pull(self, frames, dac):
        out = np.zeros((frames, 1), dtype=np.float32)
        more = self.callback(out, frames, dac)
        return out[:, 0], more


def player_audios(rng: random.Random) -> list:
    """再生する音。中身は 0, 1, 2, ..（どこを鳴らしたか、値で分かる）。"""
    audios = []
    for _ in range(8):
        chunks, tb = random_chunks(rng, 30), rng.choice([10.0, 25.0, 30000 / 1001])
        audios.append({"chunks": chunks, "tb": tb, "sr": 1000, "n": rendered_length(chunks, tb, 1000)})
    return audios


def make_audio(spec) -> pl.EditedAudio:
    segments = pl.segments_from_chunks([tuple(c) for c in spec["chunks"]], spec["tb"])
    return pl.EditedAudio(np.arange(spec["n"], dtype=np.float32), spec["sr"], segments)


OPS = ["load", "unload", "play", "pause", "toggle", "close", "seek", "seek_source", "next_cut", "prev_cut",
       "set_rate", "pull", "pull", "pull", "pull", "clock", "clock"]


def player_case(rng: random.Random, audios: list) -> dict:
    streams: list[ClockStream] = []

    def factory(sr, cb, fin):
        s = ClockStream(sr, cb, fin)
        streams.append(s)
        return s

    p = pl.Player(factory)
    now = 0.0
    steps = []
    for _ in range(rng.randint(5, 45)):
        name = rng.choice(OPS) if p.loaded else rng.choice(["load", "load", "play", "seek", "set_rate", "next_cut"])
        op: list = [name]
        ret = block = more = None
        stream = p._stream
        duration = p.audio.duration if p.audio is not None else 5.0
        if name == "load":
            op += [rng.randrange(len(audios)), rng.choice([1.0, 1.0, 2.0, 0.5, 16.0, 1.25])]
            p.load(make_audio(audios[op[1]]), op[2])
        elif name == "unload":
            p.unload()
        elif name in ("play", "pause", "toggle", "close"):
            getattr(p, name)()
        elif name == "seek":
            op.append(round(rng.uniform(-1, duration + 1), 3))
            p.seek(op[1])
        elif name == "seek_source":
            op.append(round(rng.uniform(-1, duration * 2 + 1), 3))
            p.seek_source(op[1])
        elif name in ("next_cut", "prev_cut"):
            ret = getattr(p, name)()
        elif name == "set_rate":
            op.append(rng.choice(pl.RATES))
            p.set_rate(op[1])
        elif name == "pull":
            if stream is None:                  # 閉じたストリームは、音声デバイスから呼ばれない
                continue
            frames = rng.randint(1, 200)
            dac = None if rng.random() < 0.3 else round(stream.clock + rng.uniform(0, 0.15), 4)
            op += [frames, dac]
            out, more = stream.pull(frames, dac)
            block = floats(out)
        elif name == "clock":
            if stream is None:
                continue
            now += rng.uniform(-0.01, 0.12)       # わずかに戻ることもある
            op.append(round(now, 4))
            stream.clock = op[1]
        state = [p.position, p.source_position, p.playing, p.at_end, p.loaded, p.rate, list(p._cache), len(streams)]
        steps.append({"op": op, "ret": ret, "block": block, "more": more, "state": state})
    p.close()
    return {"steps": steps}


def player_cases(rng: random.Random) -> dict:
    audios = player_audios(rng)
    with no_filter():                             # 倍速の変換を、単純な伸縮に固定する
        cases = [player_case(rng, audios) for _ in range(150)]
    return {"audios": audios, "cases": cases}


def stretch_cases() -> tuple[dict, np.ndarray]:
    """FFmpeg の atempo で伸縮した結果。入力は 1 秒（16 kHz）の、声に似せた音（倍音・高さの変化・雑音）。"""
    sr = pl.PLAY_SR
    t = np.arange(sr) / sr
    f0 = 140 + 60 * np.sin(2 * np.pi * 1.5 * t)
    phase = 2 * np.pi * np.cumsum(f0) / sr
    voice = sum(np.sin(k * phase) / k for k in range(1, 8)) * (0.5 + 0.5 * np.sin(2 * np.pi * 3 * t) ** 2)
    noise = np.random.default_rng(20261210).normal(0, 0.02, sr)
    x = (0.25 * voice + noise).astype(np.float32)
    parts, index, offset = [x], [], len(x)
    for rate in [r for r in pl.RATES if r != 1.0]:
        y = np.asarray(pl.stretch(x, sr, rate), dtype=np.float32)
        index.append({"rate": rate, "offset": offset, "len": len(y)})
        parts.append(y)
        offset += len(y)
    meta = {"sr": sr, "input": {"offset": 0, "len": len(x)}, "outputs": index,
            "ffmpeg_libavfilter": ".".join(map(str, av.library_versions["libavfilter"]))}
    return meta, np.concatenate(parts).astype("<f4")


def main() -> int:
    rng = random.Random(20261210)
    meta, samples = stretch_cases()
    data = {
        "edited_audio": edited_audio_cases(rng),
        "tempo_stages": tempo_cases(rng),
        "stretch_fallback": fallback_cases(rng),
        "player": player_cases(rng),
        "stretch": meta,
    }
    OUT.parent.mkdir(parents=True, exist_ok=True)
    OUT.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n",
                   encoding="utf-8")
    BIN.write_bytes(samples.tobytes())
    print(f"{OUT.relative_to(ROOT)}  {OUT.stat().st_size // 1024} KB")
    print(f"{BIN.relative_to(ROOT)}  {BIN.stat().st_size // 1024} KB")
    steps = sum(len(c["steps"]) for c in data["player"]["cases"])
    print(f"  edited_audio: {len(data['edited_audio'])}  tempo_stages: {len(data['tempo_stages'])}  "
          f"stretch_fallback: {len(data['stretch_fallback'])}  player: {len(data['player']['cases'])}（操作 {steps}）  "
          f"stretch: {len(meta['outputs'])}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
