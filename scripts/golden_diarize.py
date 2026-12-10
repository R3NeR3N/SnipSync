"""Rust 版（rust/）の声の検出・話者分離の正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_diarize.py            # → rust/golden/diarize.json（計算だけの部分）
    .venv\\Scripts\\python.exe scripts/golden_diarize.py --models   # → rust/golden/diarize_models.json（モデルを使う比較）

突き合わせは rust/crates/snipsync-diarize/tests/golden.rs（ちょうど一致）と tests/models.rs（ignore。許容幅つき）。

diarize.json:
- speech_to_chunks: core/vad.py の speech_to_chunks。
- vad_windows: faster-whisper の get_speech_timestamps を、モデルを差し替えて、決めた確率の並びで走らせた結果。
  余白なし（raw）と余白あり（padded）。Rust は sherpa-onnx の判定を真似て区間を作り、同じ区間に戻せることを確かめる。
  閾値を超える窓は、必ず 2 つ以上続けて置く（sherpa-onnx は 1 窓だけでは声にしない。tests/models.rs の説明）。
  確率は float32 のリトルエンディアンの 16 進。閾値ちょうどの値は置かない（>= と > の違いを見ないため）。
- merge: core/diarize.py の merge_similar_small_labels。声の特徴は k/8 の値だけにして、内積がどの順で足しても
  ちょうど同じになるようにした（numpy は BLAS の順で足す）。
- embed_plan: label_embeddings。sherpa_onnx の抽出器を偽物に差し替え、どの区間を何サンプル渡したか（calls）と、
  結果のベクトル（float32。平均と長さの計算の順が BLAS と違うので、比べるのは 1e-6 の幅）を書く。
- worker_threads: os.cpu_count を差し替えた結果。
- v1: write_v1 が書いた文字列。

diarize_models.json（--models）: Windows の音声合成（pwsh・System.Speech、scripts/speech_samples.ps1）で作った声を
つないだ音声と、それに対する Python 版の結果。音声の作り方（声・文・間）を書き、Rust の試験は同じ手順で作り直して、
decode_mix の結果の FNV-1a が同じことを確かめてから比べる。モデルは %APPDATA%/SnipSync/models/diarization の取得済みのもの。
"""
from __future__ import annotations

import json
import os
import random
import subprocess
import sys
import tempfile
import wave
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import diarize as dz  # noqa: E402
from snipsync.core.vad import SAMPLE_RATE, speech_to_chunks, write_v1  # noqa: E402

OUT = ROOT / "rust" / "golden" / "diarize.json"
OUT_MODELS = ROOT / "rust" / "golden" / "diarize_models.json"
FFMPEG = ROOT / "rust" / ".tools" / "ffmpeg" / "bin" / "ffmpeg.exe"
SPEECH_PS1 = ROOT / "scripts" / "speech_samples.ps1"
FPS = [30.0, 30000 / 1001, 25.0, 24000 / 1001, 60000 / 1001, 60.0, 23.976, 24.0, 1.0, 1000.0]


def f32hex(values) -> str:
    return np.asarray(values, dtype="<f4").tobytes().hex()


def fnv1a(data: bytes) -> str:
    h = 0xCBF29CE484222325
    for b in data:
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"


# ── speech_to_chunks ──────────────────────────────────────────────────
def chunk_cases(rng: random.Random) -> list:
    out = []
    for n in range(700):
        k = rng.choice([0, 1, 1, 2, 3, 5, 8, 20])
        total = rng.choice([0.0, -1.0, 0.5, 3.0, 60.0, 61.37, 600.0, rng.uniform(0.1, 900)])
        if total <= 0 and n % 5:
            total = rng.uniform(1, 100)
        span = max(total, 1.0)
        ranges = []
        for _ in range(k):
            if rng.random() < 0.5:      # VAD が返すのと同じ、1/16000 の倍数
                s = rng.randint(-200, int(span * SAMPLE_RATE)) / SAMPLE_RATE
                e = s + rng.randint(0, 5 * SAMPLE_RATE) / SAMPLE_RATE
            else:
                s = rng.uniform(-1, span + 1)
                e = s + rng.choice([0.0, rng.uniform(0, 0.3), rng.uniform(0, 10)])
            ranges.append((s, e))
        if rng.random() < 0.2 and ranges:   # 同じ開始の区間（並べ方は終わりで決まる）
            ranges.append((ranges[0][0], ranges[0][1] + rng.uniform(-0.5, 0.5)))
        fps = rng.choice(FPS + [0.0, -30.0] if n % 7 == 0 else FPS)
        margin = rng.choice([0.2, 0.2, 0.0, 0.05, 1.0, rng.uniform(0, 0.5)])
        min_cut = rng.choice([0.2, 0.2, 0.0, 0.5, rng.uniform(0, 1)])
        silent = rng.choice([None, None, 0, 0.0, 2.0, 1.5, 8.0, 4])
        chunks = speech_to_chunks(ranges, total, fps, margin=margin, min_cut=min_cut, silent_speed=silent)
        out.append({"ranges": [list(r) for r in ranges], "total": total, "fps": fps, "margin": margin,
                    "min_cut": min_cut, "silent_speed": silent, "chunks": chunks})
    return out


# ── faster-whisper の区間の決め方（モデルを差し替える）───────────────────────────
class _FakeVad:
    def __init__(self, probs):
        self.probs = probs

    def __call__(self, audio):
        assert len(audio) == 512 * len(self.probs), (len(audio), len(self.probs))
        return self.probs


def _probs(rng: random.Random, n: int, thr: float, start_high: bool, end_high: bool) -> np.ndarray:
    neg = max(thr - 0.15, 0.01)
    low = lambda: rng.uniform(0.0, neg - 0.002)                     # noqa: E731
    mid = lambda: rng.uniform(neg + 0.002, thr - 0.002)              # noqa: E731
    high = lambda: rng.uniform(thr + 0.002, 1.0)                     # noqa: E731
    out: list[float] = []
    speaking = start_high
    while len(out) < n:
        if speaking:
            run = rng.choice([2, 2, 3, 5, 10, 30, 80])
            for i in range(run):
                r = rng.random()
                # 声の途中: 中ぐらいの値や、短い低い値も混ぜる（その次は、また高い値が 2 つ以上）
                if 0 < i < run - 2 and r < 0.15:
                    out.append(mid())
                elif 0 < i < run - 2 and r < 0.22:
                    for _ in range(rng.randint(1, 12)):
                        out.append(low())
                    out.extend([high(), high()])
                else:
                    out.append(high())
        else:
            run = rng.choice([1, 3, 8, 12, 20, 60])
            for _ in range(run):
                out.append(mid() if rng.random() < 0.2 else low())
        speaking = not speaking
    out = out[:n]
    if end_high and n >= 2:
        out[-2:] = [high(), high()]
    # 切り詰めで、末尾に 1 つだけの高い窓が残ったら低くする（1 つだけの高い窓は置かない）
    for i in range(n):
        if out[i] >= thr and (i == 0 or out[i - 1] < thr) and (i + 1 >= n or out[i + 1] < thr):
            out[i] = low()
    return np.asarray(out, dtype=np.float32)


def vad_cases(rng: random.Random) -> list:
    from faster_whisper import vad as fwvad
    real = fwvad.get_vad_model
    out = []
    try:
        for n in range(300):
            thr = rng.choice([0.5, 0.5, 0.5, 0.4, 0.6, 0.3, 0.12])
            ms = rng.choice([300, 300, 300, 100, 500, 1000, 0, 250])
            pad = rng.choice([100, 100, 0, 30, 400, 250])
            if rng.random() < 0.15:                            # 窓が 0〜2 個の端
                audio_len = rng.choice([0, 1, 511, 512, 513, 1024])
            else:
                audio_len = rng.choice([rng.randint(1, 2_000_000), rng.randint(1, 200_000), rng.randint(5_000, 50_000)])
            if n < 6:
                audio_len = [0, 1, 512, 1024, 5120, 16000][n]
            windows = audio_len // 512 + 1                     # faster-whisper は 512 の倍数でも、512 足す
            probs = _probs(rng, windows, thr, start_high=rng.random() < 0.2, end_high=rng.random() < 0.2)
            fwvad.get_vad_model = lambda _p=probs: _FakeVad(_p)
            audio = np.zeros(audio_len, dtype=np.float32)
            raw = fwvad.get_speech_timestamps(audio, fwvad.VadOptions(
                threshold=thr, min_silence_duration_ms=ms, speech_pad_ms=0))
            padded = fwvad.get_speech_timestamps(audio, fwvad.VadOptions(
                threshold=thr, min_silence_duration_ms=ms, speech_pad_ms=pad))
            out.append({"probs": f32hex(probs), "audio_len": audio_len, "threshold": thr, "min_silence_ms": ms,
                        "speech_pad_ms": pad, "raw": [[s["start"], s["end"]] for s in raw],
                        "padded": [[s["start"], s["end"]] for s in padded]})
    finally:
        fwvad.get_vad_model = real
    return out


# ── merge_similar_small_labels ───────────────────────────────────────────
def merge_cases(rng: random.Random) -> list:
    out = []
    for _ in range(400):
        labels = rng.sample([0, 1, 2, 3, 4, 5, 7, 11, 20], rng.randint(1, 6))
        turns = []
        t = 0.0
        for _ in range(rng.randint(0, 40)):
            d = rng.choice([rng.uniform(0.1, 3), rng.uniform(3, 20), rng.randint(1, 30) * 0.5])
            gap = rng.uniform(0, 2)
            turns.append((t + gap, t + gap + d, rng.choice(labels)))
            t += gap + d
        dim = rng.choice([4, 8, 192])
        vectors = {}
        for k in labels:
            if rng.random() < 0.85:
                vectors[k] = np.asarray([rng.randint(-8, 8) / 8 for _ in range(dim)], dtype=np.float32)
        if rng.random() < 0.3 and len(vectors) >= 2:     # 同じ声（同じ近さの大きなラベルが並ぶ）
            a, b = list(vectors)[:2]
            vectors[b] = vectors[a].copy()
        if rng.random() < 0.5 and len(vectors) >= 2:     # 似た声（1 成分だけ違う）
            a, b = rng.sample(list(vectors), 2)
            near = vectors[a].copy()
            near[rng.randrange(dim)] = rng.randint(-8, 8) / 8
            vectors[b] = near
        min_seconds = rng.choice([30.0, 30.0, 5.0, 0.0, 100.0, 12.5])
        min_sim = rng.choice([0.6, 0.6, 0.5, 0.0, -1.0, 1.0, 2.0, 4.5])
        merged = dz.merge_similar_small_labels(turns, vectors, min_seconds=min_seconds, min_similarity=min_sim)
        out.append({"turns": [list(x) for x in turns],
                    "vectors": [[k, f32hex(v)] for k, v in vectors.items()],
                    "min_seconds": min_seconds, "min_similarity": min_sim,
                    "merged": [list(x) for x in merged]})
    return out


# ── label_embeddings（抽出器を偽物にする）─────────────────────────────────────
EMBED_READY = 4000      # 偽物の抽出器は、これより短い音声では「用意できない」
EMBED_DIM = 16


class _Stream:
    def __init__(self, calls):
        self.calls, self.samples = calls, None

    def accept_waveform(self, sr, samples):
        assert sr == SAMPLE_RATE
        self.samples = np.asarray(samples)
        first = int(self.samples[0]) if len(self.samples) else -1
        self.calls.append([first, len(self.samples)])

    def input_finished(self):
        pass


class _Extractor:
    calls: list = []

    def __init__(self, _config):
        pass

    def create_stream(self):
        return _Stream(_Extractor.calls)

    def is_ready(self, stream):
        return len(stream.samples) >= EMBED_READY

    def compute(self, stream):
        """samples は 0, 1, 2, … なので、先頭の値が開始位置。開始位置と長さから決まるベクトル。"""
        first, n = int(stream.samples[0]), len(stream.samples)
        return [float(((first * 7 + n * 3 + j * 11) % 23 - 11) * 0.25) for j in range(EMBED_DIM)]


def embed_cases(rng: random.Random) -> list:
    import sherpa_onnx
    real = (sherpa_onnx.SpeakerEmbeddingExtractor, sherpa_onnx.SpeakerEmbeddingExtractorConfig, dz.ensure_models)
    sherpa_onnx.SpeakerEmbeddingExtractor = _Extractor
    sherpa_onnx.SpeakerEmbeddingExtractorConfig = lambda **_k: None
    dz.ensure_models = lambda on_log=None: (Path("seg.onnx"), Path("emb.onnx"))
    out = []
    try:
        for _ in range(150):
            n = rng.choice([0, 1000, 16000 * 5, 16000 * 60, 16000 * 200, rng.randint(1, 16000 * 120)])
            samples = np.arange(n, dtype=np.float32)
            dur = n / SAMPLE_RATE
            labels = rng.sample([0, 1, 2, 3, 5, 9], rng.randint(1, 4))
            turns = []
            for _ in range(rng.randint(0, 30)):
                s = rng.uniform(-0.5, dur + 2) if rng.random() < 0.1 else rng.uniform(0, max(dur, 1))
                d = rng.choice([rng.uniform(0, 0.8), 0.8, rng.uniform(0.8, 3), 10.0, rng.uniform(5, 25), 2.5])
                turns.append((s, s + d, rng.choice(labels)))
            _Extractor.calls = []
            vecs = dz.label_embeddings(samples, turns)
            out.append({"n": n, "turns": [list(t) for t in turns], "calls": _Extractor.calls,
                        "vectors": [[k, f32hex(v)] for k, v in vecs.items()]})
    finally:
        sherpa_onnx.SpeakerEmbeddingExtractor, sherpa_onnx.SpeakerEmbeddingExtractorConfig, dz.ensure_models = real
    return out


def threads_cases() -> list:
    real = os.cpu_count
    out = []
    try:
        for c in [None, 0, 1, 2, 3, 4, 5, 8, 12, 15, 16, 17, 18, 32, 64, 128]:
            os.cpu_count = lambda _c=c: _c
            out.append({"cpus": c, "threads": dz.worker_threads()})
    finally:
        os.cpu_count = real
    return out


def v1_cases(rng: random.Random, chunk_data: list) -> list:
    sources = ["C:/Users/user/Videos/clip 1.mp4", "D:\\作業\\動画\\テスト（１）.mkv", "C:\\a\\b\\..\\c.mp4",
               "C:/x/./y.wav", "E:\\録画\\会議 2026-12-10 [最終].mov", "C:\\Users\\user\\a'b\\😀.mp4"]
    out = []
    with tempfile.TemporaryDirectory() as tmp:
        for i, src in enumerate(sources * 4):
            chunks = rng.choice([c["chunks"] for c in chunk_data if c["chunks"]] + [[]])
            if i % 5 == 0:
                chunks = [[0, 10, 1.5], [10, 20, 99999.0], [20, 21, 1e16], [21, 30, 0.1], [30, 31, 2.0]]
            p = write_v1(Path(tmp) / f"{i}.json", src, chunks)
            out.append({"source": src, "chunks": chunks, "text": p.read_text(encoding="utf-8")})
    return out


# ── モデルを使う比較（--models）──────────────────────────────────────────────
HARUKA, ICHIRO, SAYAKA, AYUMI = "Microsoft Haruka", "Microsoft Ichiro", "Microsoft Sayaka", "Microsoft Ayumi"
DAVID, ZIRA, MARK = "Microsoft David", "Microsoft Zira", "Microsoft Mark"


def _u(voice, text, gap, rate=0):
    return {"voice": voice, "rate": rate, "text": text, "gap": gap}


SCENARIOS = [
    {"name": "ja_two", "speakers": 2, "tail": 1.0, "tracks": [[
        _u(HARUKA, "こんにちは。今日は、動画の無音を自動で切る方法について話します。", 0.8),
        _u(ICHIRO, "よろしくお願いします。まず、どんな動画で使うことが多いですか。", 0.9),
        _u(HARUKA, "講義の録画や、打ち合わせの記録が多いですね。話していない時間が、意外と長いんです。", 0.6),
        _u(ICHIRO, "なるほど。切りすぎて、言葉の頭が欠けることはありませんか。", 1.2),
        _u(HARUKA, "前後に少し余白を残すので、たいていは大丈夫です。", 0.5),
        _u(ICHIRO, "字幕も、切ったあとの音声に合わせて作るんですよね。", 1.5),
        _u(HARUKA, "はい。だから、字幕の時刻がずれません。", 0.4),
        _u(ICHIRO, "それは便利ですね。ありがとうございました。", 0.7),
    ]]},
    {"name": "en_two", "speakers": 2, "tail": 0.8, "tracks": [[
        _u(DAVID, "Good morning. Today we will look at how the silence remover works.", 0.6),
        _u(ZIRA, "Thanks. Could you start with the voice activity detector?", 1.0),
        _u(DAVID, "Sure. It looks at short windows of audio and decides whether someone is speaking.", 0.5),
        _u(ZIRA, "And what happens with very short pauses between words?", 0.9),
        _u(DAVID, "Pauses shorter than a fraction of a second are kept, so the speech does not sound choppy.", 1.3),
        _u(ZIRA, "That makes sense. Thank you for explaining.", 0.6),
    ]]},
    {"name": "mixed_three", "speakers": 3, "tail": 1.2, "tracks": [[
        _u(SAYAKA, "それでは、三人で進め方を確認しましょう。", 0.5),
        _u(MARK, "Sounds good. I will share the latest numbers first.", 0.7),
        _u(AYUMI, "お願いします。先月より、処理の時間は短くなりましたか。", 0.15),
        _u(MARK, "Yes, about thirty percent faster on long recordings.", 1.1),
        _u(SAYAKA, "いいですね。話者の分け方は、どうでしたか。", 0.6),
        _u(AYUMI, "声の近い人が、ときどき同じ人として扱われます。", 0.2),
        _u(MARK, "We can merge small labels into a similar large one, but only when the voices are close.", 0.9),
        _u(SAYAKA, "わかりました。次回までに、もう少し試してみます。", 1.4),
        _u(AYUMI, "では、今日はここまでにしましょう。", 0.5),
    ]]},
    {"name": "two_tracks", "speakers": 2, "tail": 1.0, "tracks": [
        [_u(ICHIRO, "こちらは一本目のマイクです。少し長めに話してみます。", 0.5),
         _u(ICHIRO, "別々のトラックに録った声も、ちゃんと拾えるでしょうか。", 4.0),
         _u(ICHIRO, "最後に、もう一度だけ話します。", 3.5)],
        [_u(ZIRA, "This is the second microphone, recorded on its own track.", 4.2),
         _u(ZIRA, "Both tracks are mixed before the detector looks at them.", 4.5)],
    ]},
    {"name": "short_words", "speakers": 2, "tail": 0.6, "tracks": [[
        _u(HARUKA, "はい。", 0.7), _u(DAVID, "Yes.", 0.35), _u(HARUKA, "ええ。", 0.25), _u(DAVID, "OK.", 1.0),
        _u(HARUKA, "そうですね。", 0.12), _u(DAVID, "Right.", 0.5), _u(HARUKA, "うん。", 2.0),
        _u(DAVID, "Sure, no problem at all.", 0.3), _u(HARUKA, "ありがとうございます。", 0.6),
    ]]},
]


def _read_wav(path: Path) -> np.ndarray:
    with wave.open(str(path)) as w:
        assert w.getframerate() == SAMPLE_RATE and w.getnchannels() == 1 and w.getsampwidth() == 2
        return np.frombuffer(w.readframes(w.getnframes()), dtype="<i2")


def _write_wav(path: Path, samples: np.ndarray) -> None:
    with wave.open(str(path), "wb") as w:
        w.setnchannels(1)
        w.setsampwidth(2)
        w.setframerate(SAMPLE_RATE)
        w.writeframes(np.asarray(samples, dtype="<i2").tobytes())


def build_scenario(sc: dict, tmp: Path) -> Path:
    """音声合成 → トラックごとに（間の無音＋声）をつなぐ → 1 トラックは .wav、複数は .mka（pcm_s16le）。"""
    spec, files = [], []
    for ti, track in enumerate(sc["tracks"]):
        for ui, u in enumerate(track):
            out = tmp / f"{sc['name']}_{ti}_{ui}.wav"
            spec.append({"out": str(out), "voice": u["voice"], "rate": u["rate"], "text": u["text"]})
            files.append(out)
    spec_path = tmp / f"{sc['name']}_spec.json"
    spec_path.write_text(json.dumps(spec, ensure_ascii=False), encoding="utf-8")
    subprocess.run(["pwsh", "-NoProfile", "-File", str(SPEECH_PS1), str(spec_path)], check=True)
    track_paths = []
    it = iter(files)
    for ti, track in enumerate(sc["tracks"]):
        parts = []
        for u in track:
            parts.append(np.zeros(round(u["gap"] * SAMPLE_RATE), dtype="<i2"))
            parts.append(_read_wav(next(it)))
        parts.append(np.zeros(round(sc["tail"] * SAMPLE_RATE), dtype="<i2"))
        p = tmp / f"{sc['name']}_track{ti}.wav"
        _write_wav(p, np.concatenate(parts))
        track_paths.append(p)
    if len(track_paths) == 1:
        return track_paths[0]
    out = tmp / f"{sc['name']}.mka"
    cmd = [str(FFMPEG), "-v", "error", "-y"]
    for p in track_paths:
        cmd += ["-i", str(p)]
    for i in range(len(track_paths)):
        cmd += ["-map", str(i)]
    cmd += ["-c:a", "pcm_s16le", "-fflags", "+bitexact", str(out)]
    subprocess.run(cmd, check=True)
    return out


def model_data() -> dict:
    import time

    from snipsync.core.vad import decode_mix, detect_speech
    out = []
    with tempfile.TemporaryDirectory() as tmp:
        for sc in SCENARIOS:
            path = build_scenario(sc, Path(tmp))
            samples = decode_mix(path)
            t0 = time.perf_counter()
            speech = detect_speech(samples, SAMPLE_RATE)
            t1 = time.perf_counter()
            chunks = speech_to_chunks(speech, len(samples) / SAMPLE_RATE, 30.0, margin=0.2)
            turns_auto = dz.diarize(samples)
            t2 = time.perf_counter()
            turns_n = dz.diarize(samples, num_speakers=sc["speakers"])
            vecs = dz.label_embeddings(samples, turns_auto)
            merged = dz.merge_similar_small_labels(turns_auto, vecs)
            print(f"{sc['name']}: {len(samples) / SAMPLE_RATE:.1f} 秒, 声 {len(speech)} 区間, 話者 "
                  f"{len({t[2] for t in turns_auto})} 人（自動）, VAD {t1 - t0:.2f} 秒, 話者分離 {t2 - t1:.2f} 秒")
            out.append({**sc, "kind": path.suffix[1:], "samples_len": len(samples),
                        "samples_fnv": fnv1a(np.asarray(samples, dtype="<f4").tobytes()),
                        "python": {"speech": [list(r) for r in speech], "chunks": chunks,
                                   "turns_auto": [list(t) for t in turns_auto],
                                   "turns_n": [list(t) for t in turns_n],
                                   "embeddings": [[k, f32hex(v)] for k, v in vecs.items()],
                                   "merged": [list(t) for t in merged]}})
    import faster_whisper
    import sherpa_onnx
    return {"python": {"faster_whisper": faster_whisper.__version__, "sherpa_onnx": sherpa_onnx.__version__},
            "scenarios": out}


def main() -> None:
    if "--models" in sys.argv[1:]:
        data = model_data()
        OUT_MODELS.write_text(json.dumps(data, ensure_ascii=False, indent=1), encoding="utf-8")
        print(f"{OUT_MODELS}: {len(data['scenarios'])} 件")
        return
    rng = random.Random(20261210)
    chunks = chunk_cases(rng)
    data = {
        "speech_to_chunks": chunks,
        "vad_windows": vad_cases(rng),
        "merge": merge_cases(rng),
        "embed_plan": embed_cases(rng),
        "embed_ready": EMBED_READY,
        "embed_dim": EMBED_DIM,
        "worker_threads": threads_cases(),
        "v1": v1_cases(rng, chunks),
    }
    OUT.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")
    counts = {k: len(v) for k, v in data.items() if isinstance(v, list)}
    print(f"{OUT}: {counts}（計 {sum(counts.values())} 件）")


if __name__ == "__main__":
    main()
