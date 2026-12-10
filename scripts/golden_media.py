"""Rust 版（rust/）の音声の読み込み・波形・字幕用のカット後音声の正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_media.py        # → rust/golden/media.json

対象は core/waveform.py・core/audiocut.py の全部、core/autoeditor.py の PyAV を使う探査（_probe_fps_av・
probe_duration・probe_resolution・probe_video_codec）、core/vad.py の decode_mix。突き合わせは
rust/crates/snipsync-media/tests/golden_media.rs。

表し方:
- float32 の並びは、リトルエンディアンのバイト列の 16 進（NaN も、そのまま運べる）。
- 長い出力は、バイト列の FNV-1a（64bit）と長さだけを書く（ファイルを大きくしないため）。
- synth: 両側で同じ式から作る、試験用の音（[synth] を参照）。
- media: rust/.tools/ffmpeg/bin/ffmpeg.exe で作る試験用の動画・音声。引数（"{out}" が出力先）と、できたファイルの
  FNV-1a を書く。Rust の試験は、同じ引数で作り直し、同じファイルになったことを確かめてから比べる。
  decode_mix の結果は、値 × 32768 の整数（Python 版の値は、すべて 16bit の整数 / 32768 か ±1）。
"""
from __future__ import annotations

import json
import random
import subprocess
import sys
import tempfile
from fractions import Fraction
from pathlib import Path

import numpy as np

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import autoeditor  # noqa: E402
from snipsync.core.audiocut import render_cut_audio, write_wav  # noqa: E402
from snipsync.core.autoeditor import (  # noqa: E402
    CUT_SPEED,
    probe_duration,
    probe_resolution,
    probe_video_codec,
)
from snipsync.core.vad import decode_mix  # noqa: E402
from snipsync.core.waveform import chunk_regions, compute_peaks, preview_stats  # noqa: E402

OUT = ROOT / "rust" / "golden" / "media.json"
FFMPEG = ROOT / "rust" / ".tools" / "ffmpeg" / "bin" / "ffmpeg.exe"
TBS = [30.0, 30000 / 1001, 25.0, 24000 / 1001, 60000 / 1001, 60.0, 23.976]
SRS = [16000, 48000, 44100, 8000]
FULL_LIMIT = 1500          # これより長い出力は、FNV-1a と長さだけ書く


def f32hex(values) -> str:
    return np.asarray(values, dtype="<f4").tobytes().hex()


def fnv1a(data: bytes) -> str:
    h = 0xCBF29CE484222325
    for b in data:
        h = ((h ^ b) * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"


def synth(n: int, seed: int) -> np.ndarray:
    """試験用の音。i 番目は ((i * 2654435761 + seed * 40503) mod 2^32 の上位 16bit - 32768) / 32768 に、
    ゆっくり変わる音量（(i mod 4096) / 4096）を掛けたもの（float32 で計算）。"""
    i = np.arange(n, dtype=np.uint64)
    x = (i * np.uint64(2654435761) + np.uint64(seed * 40503)) % np.uint64(2**32)
    v = ((x >> np.uint64(16)).astype(np.int64) - 32768).astype(np.float32) / np.float32(32768)
    env = (i % np.uint64(4096)).astype(np.float32) / np.float32(4096)
    return (v * env).astype(np.float32)


def samples_case(rng: random.Random, n: int):
    """入力の音。短いものは乱数で作って中身を書き、長いものは synth の種を書く。"""
    if n <= 1500 and rng.random() < 0.6:
        arr = np.array([rng.uniform(-1.2, 1.2) for _ in range(n)], dtype=np.float32)
        return {"hex": f32hex(arr)}, arr
    seed = rng.randint(0, 10_000)
    return {"synth": [n, seed]}, synth(n, seed)


def output(arr) -> dict:
    data = np.asarray(arr, dtype="<f4").tobytes()
    if len(arr) <= FULL_LIMIT:
        return {"hex": data.hex()}
    return {"len": len(arr), "fnv": fnv1a(data)}


# ── fps の決め方（_probe_fps_av を、av.open を差し替えて、そのまま走らせる）────────────────
class _Stream:
    def __init__(self, avg, guessed):
        # PyAV の avrational_to_fraction: 分子か分母が 0 なら None。
        self.average_rate = Fraction(*avg) if avg[0] and avg[1] else None
        self.guessed_rate = Fraction(*guessed) if guessed[0] and guessed[1] else None


class _Container:
    def __init__(self, stream):
        self.streams = type("S", (), {"video": [stream]})()

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        return False


def fps_cases(rng: random.Random) -> list:
    import av
    fixed = [(30000, 1001), (24000, 1001), (60000, 1001), (30, 1), (25, 1), (0, 1), (0, 0), (1, 0), (-30, 1),
             (30, -1), (2997, 100), (90000, 3001), (2147483647, 1), (1, 2147483647), (120, 1)]
    pairs = [(a, g) for a in fixed for g in fixed]
    pairs += [((rng.randint(-5, 100000), rng.randint(-2, 5000)), (rng.randint(0, 100000), rng.randint(0, 5000)))
              for _ in range(200)]
    real_open, out = av.open, []
    try:
        for avg, guessed in pairs:
            stream = _Stream(avg, guessed)
            av.open = lambda *_a, _s=stream, **_k: _Container(_s)
            out.append({"avg": list(avg), "guessed": list(guessed), "fps": autoeditor._probe_fps_av("x.mp4")})
    finally:
        av.open = real_open
    return out


# ── 波形 ──────────────────────────────────────────────────────────────
def peaks_cases(rng: random.Random) -> list:
    out = []
    for n, bins in [(0, 10), (5, 0), (1, 1200), (7, 3), (10, 10), (11, 10), (1199, 1200), (1200, 1200),
                    (1201, 1200), (100_003, 1200), (1_000_000, 1200), (3_000_017, 997), (48_000 * 61, 1200)]:
        seed = rng.randint(0, 10_000)
        out.append({"samples": {"synth": [n, seed]}, "bins": bins,
                    "peaks": f32hex(compute_peaks(synth(n, seed), bins))})
    for _ in range(60):
        n, bins = rng.randint(1, 1000), rng.choice([1, 2, 3, 7, 100, 1200, 5000])
        spec, arr = samples_case(rng, n)
        out.append({"samples": spec, "bins": bins, "peaks": f32hex(compute_peaks(arr, bins))})
    arr = np.array([0.1, float("nan"), -0.5, 0.2, -0.0, 0.0], dtype=np.float32)   # NaN は、その区間の値になる
    out.append({"samples": {"hex": f32hex(arr)}, "bins": 3, "peaks": f32hex(compute_peaks(arr, 3))})
    return out


def random_chunks(rng: random.Random, tb: float, *, weird: bool) -> list[list]:
    speeds = [1.0, 1.0, 1.0, 2.0, 1.5, 0.5, 4.0, 16.0, 1.25, CUT_SPEED, CUT_SPEED, 100000.0]
    if weird:
        speeds += [0.0, -1.0, 99998.9]
    chunks, frame = [], rng.choice([0, 0, 0, 7, -5])
    for _ in range(rng.randint(0, 9)):
        length = rng.randint(0, int(tb * 6))
        if weird and rng.random() < 0.1:
            length = -rng.randint(1, 10)
        chunks.append([frame, frame + length, rng.choice(speeds)])
        frame += max(length, 0) + rng.choice([0, 0, 0, 3])
    return chunks


def region_cases(rng: random.Random) -> list:
    out = []
    for _ in range(300):
        fps = rng.choice(TBS)
        chunks = random_chunks(rng, fps, weird=True)
        stats = preview_stats(chunks, fps)
        out.append({"chunks": chunks, "fps": fps,
                    "regions": [list(r) for r in chunk_regions(chunks, fps)],
                    "stats": [stats["original"], stats["result"], stats["cuts"], stats["saved_pct"]]})
    return out


# ── カット後の音声 ──────────────────────────────────────────────────────
def render_cases(rng: random.Random) -> list:
    out = []
    for k in range(260):
        tb, sr = rng.choice(TBS), rng.choice(SRS if k % 3 else [100, 1000, 8000])
        chunks = random_chunks(rng, tb, weird=k % 5 == 0)
        total = max([c[1] for c in chunks] + [1])
        n = max(0, int(total / tb * sr) + rng.choice([-sr, -50, 0, 0, 0, 3, sr // 2]))
        if k % 4 == 0:
            n = min(n, 1500)
        spec, arr = samples_case(rng, n)
        out.append({"samples": spec, "chunks": chunks, "tb": tb, "sr": sr,
                    "out": output(render_cut_audio(arr, chunks, tb, sr))})
    return out


def wav_cases() -> list:
    out = []
    cases = [([], 16000), ([0.0, 1.0, -1.0, 0.5, -0.5, 1.5, -2.0, 1e-5, -1e-5, 0.99999, 3.0517578e-05], 48000),
             ([0.1 * i for i in range(-12, 13)], 44100)]
    with tempfile.TemporaryDirectory() as tmp:
        for i, (vals, sr) in enumerate(cases + [(synth(1000, 7) * 1.3, 8000)]):
            arr = np.asarray(vals, dtype=np.float32)
            path = write_wav(Path(tmp) / f"{i}.wav", arr, sr)
            out.append({"samples": f32hex(arr), "sr": sr, "bytes": path.read_bytes().hex()})
    return out


# ── 試験用の動画・音声 ───────────────────────────────────────────────────
BITEXACT = ["-fflags", "+bitexact", "-flags:v", "+bitexact", "-flags:a", "+bitexact", "-map_metadata", "-1",
            "-threads", "1"]
D = "0.3"


def sine(rate: int, exprs: str) -> list[str]:
    return ["-f", "lavfi", "-i", f"aevalsrc=exprs={exprs}:s={rate}:d={D}"]


MEDIA = [
    ("mono16k.wav", sine(16000, "0.6*sin(2*PI*440*t)") + ["-c:a", "pcm_s16le"]),
    ("stereo48k.wav", sine(48000, "0.5*sin(2*PI*440*t)|0.4*sin(2*PI*1000*t)") + ["-c:a", "pcm_s16le"]),
    ("float44k.wav", sine(44100, "0.95*sin(2*PI*300*t)|0.9*sin(2*PI*310*t)") + ["-c:a", "pcm_f32le"]),
    ("three_tracks.mkv",
     sine(48000, "0.8*sin(2*PI*200*t)")
     + ["-f", "lavfi", "-i", "aevalsrc=exprs=0.7*sin(2*PI*250*t)|0.6*sin(2*PI*90*t):s=44100:d=0.25"]
     + ["-f", "lavfi", "-i", "aevalsrc=exprs=0.5*sin(2*PI*700*t):s=16000:d=0.2"]
     + ["-map", "0", "-map", "1", "-map", "2", "-c:a:0", "pcm_s16le", "-c:a:1", "flac", "-c:a:2", "pcm_s16le"]),
    ("video_aac.mp4",
     ["-f", "lavfi", "-i", f"testsrc2=s=64x36:r=30000/1001:d={D}"]
     + sine(48000, "0.5*sin(2*PI*440*t)|0.5*sin(2*PI*550*t)") + sine(44100, "0.3*sin(2*PI*880*t)")
     + ["-map", "0", "-map", "1", "-map", "2", "-c:v", "libopenh264", "-c:a", "aac", "-b:a", "96k"]),
    ("lame.mp3", sine(44100, "0.7*sin(2*PI*523*t)") + ["-c:a", "libmp3lame", "-b:a", "64k"]),
    ("opus.ogg", sine(48000, "0.6*sin(2*PI*330*t)|0.6*sin(2*PI*495*t)") + ["-c:a", "libopus", "-b:a", "64k"]),
    ("hires.flac", sine(96000, "0.9*sin(2*PI*1234*t)|0.2*sin(2*PI*60*t)")
     + ["-c:a", "flac", "-sample_fmt", "s32"]),
    ("surround.mkv", sine(48000, "|".join(f"0.3*sin(2*PI*{100 * (k + 1)}*t)" for k in range(6)))
     + ["-channel_layout", "5.1", "-c:a", "ac3"]),
    ("interlaced.mpg",
     ["-f", "lavfi", "-i", f"testsrc2=s=64x48:r=25:d={D}"] + sine(48000, "0.5*sin(2*PI*440*t)|0.5*sin(2*PI*440*t)")
     + ["-c:v", "mpeg2video", "-flags:v", "+ilme+ildct", "-top", "1", "-c:a", "mp2"]),
    ("raw.h264", ["-f", "lavfi", "-i", f"testsrc2=s=64x36:r=24000/1001:d={D}", "-c:v", "libopenh264",
                  "-f", "h264"]),
    ("video_only.avi", ["-f", "lavfi", "-i", f"testsrc2=s=80x60:r=50:d={D}", "-c:v", "mpeg4"]),
    ("silent_video.mkv", ["-f", "lavfi", "-i", f"testsrc2=s=64x36:r=60000/1001:d={D}"]
     + sine(8000, "0") + ["-c:v", "mpeg4", "-c:a", "pcm_s16le"]),
    # カバー画像つきの mp3。画像は平均の fps が無く、推定の fps（av_guess_frame_rate）の経路を通る。
    ("cover.mp3", sine(44100, "0.5*sin(2*PI*440*t)") + ["-f", "lavfi", "-i", "testsrc2=s=32x32:d=0.04"]
     + ["-map", "0", "-map", "1", "-frames:v", "1", "-c:a", "libmp3lame", "-c:v", "png",
        "-disposition:v", "attached_pic"]),
    # 映像のコーデック名（probe_video_codec）を確かめる。HEVC は LGPL 版にある libkvazaar（x265 は無い）。
    # この版の kvazaar は AVX2 の処理で落ちる（0xC0000005）ので、cpuid=0 で SIMD を使わない
    ("hevc.mp4", ["-f", "lavfi", "-i", f"testsrc2=s=64x48:r=30:d={D}", "-c:v", "libkvazaar",
                  "-kvazaar-params", "cpuid=0"]),
    ("vp9.webm", ["-f", "lavfi", "-i", f"testsrc2=s=64x48:r=30:d={D}", "-c:v", "libvpx-vp9", "-threads", "1"]),
    ("av1.mkv", ["-f", "lavfi", "-i", f"testsrc2=s=64x48:r=30:d={D}", "-c:v", "libaom-av1", "-cpu-used", "8",
                 "-threads", "1"]),
    ("prores.mov", ["-f", "lavfi", "-i", f"testsrc2=s=64x48:r=30:d={D}", "-c:v", "prores_ks"]),
]


def make_media(tmp: Path, name: str, args: list[str]) -> Path:
    out = tmp / name
    cmd = [str(FFMPEG), "-hide_banner", "-loglevel", "error", "-y", *args, *BITEXACT, str(out)]
    subprocess.run(cmd, check=True)
    return out


def media_cases() -> list:
    import av
    out = []
    with tempfile.TemporaryDirectory() as tmp:
        for name, args in MEDIA:
            path = make_media(Path(tmp), name, args)
            first = path.read_bytes()
            again = make_media(Path(tmp), f"again-{name}", args)    # 同じ引数で同じファイルになるか
            assert again.read_bytes() == first, f"{name}: ffmpeg の出力が毎回違う"
            with av.open(str(path)) as c:
                count = len(c.streams.audio)
            case = {"name": name, "args": [*args, *BITEXACT], "fnv": fnv1a(first), "audio_streams": count,
                    "fps": autoeditor._probe_fps_av(path), "duration": probe_duration(path),
                    "resolution": list(probe_resolution(path) or []) or None,
                    "video_codec": probe_video_codec(path)}
            rates = [16000] + ([48000, 44100] if name in ("stereo48k.wav", "video_aac.mp4") else [])
            case["mix"] = {str(sr): [int(v) for v in np.round(decode_mix(path, sr).astype(np.float64) * 32768)]
                           for sr in rates}
            out.append(case)
    return out


def main() -> None:
    if not FFMPEG.is_file():
        sys.exit(f"{FFMPEG} が無い（scripts/fetch_rust_tools.py で取得する）")
    rng = random.Random(20261210)
    data = {
        "fps": fps_cases(rng),
        "peaks": peaks_cases(rng),
        "regions": region_cases(rng),
        "render": render_cases(rng),
        "wav": wav_cases(),
        "media": media_cases(),
    }
    OUT.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":"), allow_nan=False) + "\n",
                   encoding="utf-8")
    counts = {k: len(v) for k, v in data.items()}
    print(f"{OUT.relative_to(ROOT)}: {counts}（計 {sum(counts.values())} 件）")


if __name__ == "__main__":
    main()
