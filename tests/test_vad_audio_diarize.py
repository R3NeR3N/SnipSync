"""VAD のカット区間生成・カット後音声の組み立て・波形統計・話者分離の周辺処理。"""
import hashlib
import json
import re
import sys
import wave
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).parent.parent / "src"))

np = pytest.importorskip("numpy")

from snipsync.core import diarize  # noqa: E402
from snipsync.core.audiocut import render_cut_audio, write_wav  # noqa: E402
from snipsync.core.autoeditor import CUT_SPEED  # noqa: E402
from snipsync.core.vad import read_v1_chunks, speech_to_chunks, write_v1  # noqa: E402
from snipsync.core.waveform import chunk_regions, compute_peaks, preview_stats  # noqa: E402

# ── speech_to_chunks ───────────────────────────────────────────────────────────


def test_chunks_cover_whole_timeline_without_gaps_and_alternate_keep_cut():
    chunks = speech_to_chunks([(1.0, 2.0), (5.0, 6.0)], total_sec=10.0, fps=30, margin=0.2)
    assert chunks[0][0] == 0 and chunks[-1][1] == 300
    for a, b in zip(chunks, chunks[1:], strict=False):
        assert a[1] == b[0]                      # 隙間なし
    kinds = [c[2] for c in chunks]
    assert kinds == [CUT_SPEED, 1.0, CUT_SPEED, 1.0, CUT_SPEED]
    assert chunks[1][:2] == [24, 66]             # 1.0-0.2=0.8s -> 24f, 2.0+0.2=2.2s -> 66f


def test_chunks_merge_gaps_shorter_than_min_cut():
    chunks = speech_to_chunks([(1.0, 2.0), (2.3, 3.0)], 10.0, 30, margin=0.0, min_cut=0.5)
    assert [c[2] for c in chunks] == [CUT_SPEED, 1.0, CUT_SPEED]   # 0.3s の隙間は切らず1つに結合


def test_chunks_silent_speed_replaces_cut():
    chunks = speech_to_chunks([(2.0, 3.0)], 6.0, 30, margin=0.0, silent_speed=8)
    assert [c[2] for c in chunks] == [8.0, 1.0, 8.0]


def test_chunks_empty_when_no_speech_or_bad_args():
    assert speech_to_chunks([], 10.0, 30) == []
    assert speech_to_chunks([(1, 2)], 0, 30) == []
    assert speech_to_chunks([(1, 2)], 10.0, 0) == []


def test_chunks_clamp_margin_to_timeline_edges():
    chunks = speech_to_chunks([(0.05, 9.95)], 10.0, 30, margin=0.5)
    assert chunks == [[0, 300, 1.0]]


def test_write_and_read_v1_roundtrip(tmp_path):
    src = tmp_path / "in.mp4"
    src.write_bytes(b"x")
    p = write_v1(tmp_path / "c.json", src, [[0, 30, 1.0], [30, 60, CUT_SPEED]])
    data = json.loads(p.read_text(encoding="utf-8"))
    assert data["version"] == "1" and Path(data["source"]).is_absolute()
    assert read_v1_chunks(p) == [(0, 30, 1.0), (30, 60, CUT_SPEED)]
    assert read_v1_chunks(tmp_path / "missing.json") == []


# ── render_cut_audio / write_wav ───────────────────────────────────────────────

def test_render_cut_audio_concatenates_kept_ranges():
    sr = 1000
    samples = np.arange(10 * sr, dtype=np.float32) / (10 * sr)       # 0..1 の傾き（位置が判別できる）
    out = render_cut_audio(samples, [(0, 10, 1.0), (10, 20, CUT_SPEED), (20, 30, 1.0)], tb=10, sr=sr)
    assert len(out) == 2 * sr                                         # 1s残す + 1s除去 + 1s残す
    assert out[0] == samples[0] and out[sr] == samples[2 * sr]        # 2つ目は元の2.0s位置


def test_render_cut_audio_speeds_up_silent_chunk_length():
    sr = 1000
    samples = np.zeros(10 * sr, dtype=np.float32)
    out = render_cut_audio(samples, [(0, 10, 1.0), (10, 90, 8.0)], tb=10, sr=sr)
    assert len(out) == sr + (8 * sr) // 8                             # 80f=8s を8倍速 -> 1s


def test_render_cut_audio_pads_with_silence_beyond_the_source_end_and_handles_all_cut():
    samples = np.ones(1000, dtype=np.float32)
    out = render_cut_audio(samples, [(0, 100, 1.0)], tb=10, sr=1000)
    # 元音声（1s）より長い区間（10s）: 引き伸ばさず無音で埋める（以降の字幕の時刻を保つ）
    assert len(out) == 10000 and out[:1000].min() == 1.0 and out[1000:].max() == 0.0
    assert len(render_cut_audio(samples, [(0, 10, CUT_SPEED)], tb=10, sr=1000)) == 0


def test_write_wav_is_16bit_mono_with_expected_length(tmp_path):
    p = write_wav(tmp_path / "a.wav", np.array([0.0, 0.5, -0.5, 2.0], dtype=np.float32), 16000)
    with wave.open(str(p)) as w:
        assert (w.getnchannels(), w.getsampwidth(), w.getframerate(), w.getnframes()) == (1, 2, 16000, 4)
        pcm = np.frombuffer(w.readframes(4), dtype=np.int16)
    assert pcm[3] == 32767                                             # クリップされる


# ── waveform ───────────────────────────────────────────────────────────────────

def test_compute_peaks_takes_max_abs_per_bin():
    samples = np.array([0.1, -0.9, 0.2, 0.3, -0.4, 0.5], dtype=np.float32)
    assert compute_peaks(samples, 3).tolist() == pytest.approx([0.9, 0.3, 0.5])
    assert len(compute_peaks(np.zeros(0, dtype=np.float32), 10)) == 0
    assert len(compute_peaks(samples, 100)) == 6                       # bins は標本数を超えない


def test_chunk_regions_and_stats():
    chunks = [(0, 30, 1.0), (30, 90, CUT_SPEED), (90, 330, 8.0), (330, 360, 1.0)]
    assert [r[2] for r in chunk_regions(chunks, 30)] == ["keep", "cut", "speed", "keep"]
    st = preview_stats(chunks, 30)
    assert st["original"] == pytest.approx(12.0)
    assert st["result"] == pytest.approx(1.0 + 1.0 + 1.0)              # 1s + 8s/8 + 1s
    assert st["cuts"] == 1 and st["saved_pct"] == pytest.approx(75.0)


# ── diarize（モデル無しで検証できる部分）────────────────────────────────────────

def test_diarize_pinned_hashes_are_sha256_hex():
    for h in (diarize.EMB_SHA256, diarize.SEG_SHA256):
        assert len(h) == 64 and int(h, 16) >= 0
    # GitHub のリリースの同名ファイルは 2026-11-19 に差し替わり、ハッシュが合わなくなった。版を固定できる所から取る
    assert re.fullmatch(r"https://huggingface\.co/csukuangfj/speaker-embedding-models/resolve/[0-9a-f]{40}/"
                        r"3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced\.onnx", diarize.EMB_URL)
    assert diarize.SEG_MEMBER.endswith("model.onnx")


def test_models_ready_reflects_files(tmp_path, monkeypatch):
    monkeypatch.setenv("APPDATA", str(tmp_path))
    assert diarize.models_ready() is False
    d = diarize.diarization_dir()
    d.mkdir(parents=True)
    (d / diarize.SEG_FILE).write_bytes(b"x")
    (d / diarize.EMB_FILE).write_bytes(b"x")
    assert diarize.models_ready() is True


def test_ensure_models_downloads_and_verifies_hash(tmp_path, monkeypatch):
    monkeypatch.setenv("APPDATA", str(tmp_path))
    emb_bytes = b"embedding-model"
    monkeypatch.setattr(diarize, "EMB_SHA256", hashlib.sha256(emb_bytes).hexdigest())
    seg_bytes = b"segmentation-model"
    monkeypatch.setattr(diarize, "SEG_SHA256", hashlib.sha256(seg_bytes).hexdigest())

    import io
    import tarfile

    def fake_download(url, dest):
        if url == diarize.EMB_URL:
            Path(dest).write_bytes(emb_bytes)
        else:
            buf = io.BytesIO()
            with tarfile.open(fileobj=buf, mode="w:bz2") as tf:
                info = tarfile.TarInfo(diarize.SEG_MEMBER)
                info.size = len(seg_bytes)
                tf.addfile(info, io.BytesIO(seg_bytes))
            Path(dest).write_bytes(buf.getvalue())

    monkeypatch.setattr(diarize, "_download", fake_download)
    seg, emb = diarize.ensure_models()
    assert seg.read_bytes() == seg_bytes and emb.read_bytes() == emb_bytes
    assert not (seg.parent / "segmentation.tar.bz2").exists()          # アーカイブは残さない


def test_ensure_models_rejects_tampered_download(tmp_path, monkeypatch):
    monkeypatch.setenv("APPDATA", str(tmp_path))
    monkeypatch.setattr(diarize, "_download", lambda url, dest: Path(dest).write_bytes(b"tampered"))
    with pytest.raises(RuntimeError, match="ハッシュ"):
        diarize.ensure_models()
    assert not (diarize.diarization_dir() / diarize.EMB_FILE).exists()  # 不一致のファイルは消す


def test_ensure_models_refuses_an_oversized_member_before_reading_it(tmp_path, monkeypatch):
    monkeypatch.setenv("APPDATA", str(tmp_path))
    monkeypatch.setattr(diarize, "EMB_SHA256", hashlib.sha256(b"emb").hexdigest())
    monkeypatch.setattr(diarize, "MAX_SEG_BYTES", 8)                    # 上限を小さくして、大きすぎる部品を再現する
    import io
    import tarfile

    def fake_download(url, dest):
        if url == diarize.EMB_URL:
            Path(dest).write_bytes(b"emb")
            return
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w:bz2") as tf:
            info = tarfile.TarInfo(diarize.SEG_MEMBER)
            info.size = 64
            tf.addfile(info, io.BytesIO(b"x" * 64))
        Path(dest).write_bytes(buf.getvalue())

    monkeypatch.setattr(diarize, "_download", fake_download)
    with pytest.raises(RuntimeError, match="大きすぎ"):
        diarize.ensure_models()
    assert not (diarize.diarization_dir() / diarize.SEG_FILE).exists()      # 書き出さない
    assert not (diarize.diarization_dir() / "segmentation.tar.bz2").exists()  # アーカイブも残さない


def test_ensure_models_refuses_a_member_that_is_not_a_file(tmp_path, monkeypatch):
    """取り出す部品がファイルでない（フォルダなど）アーカイブは、理由の分かる例外で止める。"""
    monkeypatch.setenv("APPDATA", str(tmp_path))
    monkeypatch.setattr(diarize, "EMB_SHA256", hashlib.sha256(b"emb").hexdigest())
    import io
    import tarfile

    def fake_download(url, dest):
        if url == diarize.EMB_URL:
            Path(dest).write_bytes(b"emb")
            return
        buf = io.BytesIO()
        with tarfile.open(fileobj=buf, mode="w:bz2") as tf:
            info = tarfile.TarInfo(diarize.SEG_MEMBER)
            info.type = tarfile.DIRTYPE
            tf.addfile(info)
        Path(dest).write_bytes(buf.getvalue())

    monkeypatch.setattr(diarize, "_download", fake_download)
    with pytest.raises(RuntimeError, match="ファイルとして読めません"):
        diarize.ensure_models()
    assert not (diarize.diarization_dir() / diarize.SEG_FILE).exists()
    assert not (diarize.diarization_dir() / "segmentation.tar.bz2").exists()


def test_render_cut_audio_places_sped_chunks_by_cumulative_frames():
    sr = 3000
    samples = np.zeros(10 * sr, dtype=np.float32)
    # 29f を 8倍速 = 3.625f、2f を 8倍速 = 0.25f、30f 等速: 合計 33.875f = 1.12917s
    out = render_cut_audio(samples, [(0, 29, 8.0), (29, 31, 8.0), (31, 61, 1.0)], tb=30, sr=sr)
    assert len(out) == round(33.875 / 30 * sr)


# ── 多トラックの音声を、トラックごとに別のプロセスで読む（長い収録の取り込みを速くする）──────────────────
def _two_track_file(path, seconds=3, sr=16000):
    import av
    with av.open(str(path), "w", format="matroska") as out:
        streams = [out.add_stream("pcm_s16le", rate=sr, layout="mono") for _ in range(2)]
        for k, s in enumerate(streams):
            t = np.arange(sr * seconds) / sr
            wave_ = (0.2 * np.sin(2 * np.pi * (300 + 200 * k) * t) * 32767).astype(np.int16)
            for i in range(0, len(wave_), 1024):
                frame = av.AudioFrame.from_ndarray(wave_[i:i + 1024].reshape(1, -1), format="s16", layout="mono")
                frame.sample_rate, frame.pts = sr, i
                for pkt in s.encode(frame):
                    out.mux(pkt)
        for s in streams:
            for pkt in s.encode(None):
                out.mux(pkt)


def test_parallel_decode_gives_the_same_mix_as_decoding_the_tracks_one_by_one(tmp_path):
    from snipsync.core.vad import decode_mix
    f = tmp_path / "two.mkv"
    _two_track_file(f)
    serial = decode_mix(f, 16000, parallel_min=1e12)
    parallel = decode_mix(f, 16000, parallel_min=0)
    assert len(serial) == pytest.approx(3 * 16000, abs=2048)
    assert serial.shape == parallel.shape and np.allclose(serial, parallel, atol=1e-6)
    assert float(np.abs(serial).max()) > 0.3                      # 2 つのトラックが、足されている（1 つなら 0.2 まで）


def test_decode_falls_back_to_one_by_one_when_a_process_pool_cannot_start(tmp_path, monkeypatch):
    import concurrent.futures as cf

    from snipsync.core.vad import decode_mix
    f = tmp_path / "two.mkv"
    _two_track_file(f, seconds=1)

    class Broken:
        def __init__(self, *a, **k):
            raise OSError("no processes")
    monkeypatch.setattr(cf, "ProcessPoolExecutor", Broken)
    out = decode_mix(f, 16000, parallel_min=0)
    assert len(out) > 0 and float(np.abs(out).max()) > 0.3
