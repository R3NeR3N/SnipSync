"""Rust 版（rust/）の auto-editor まわりの正解データを、いまの Python 実装から書き出す。

    .venv\\Scripts\\python.exe scripts/golden_autoeditor.py        # → rust/golden/autoeditor.json

対象は core/aebin.py（取得先・置き場・SHA-256。通信は除く）と、core/autoeditor.py のコマンドの組み立て
（probe_* は除く）と、core/pipeline.py の _follow（auto-editor の出力を行に分け、ログの種類を決める）。
乱数の種を固定し、集合（frozenset）は並べ替えてから書くので、PYTHONHASHSEED を変えても同じ内容になる。
突き合わせは rust/crates/snipsync-autoeditor/tests/golden.rs。

表し方: 浮動小数の無限大・非数は、JSON に書けないので文字列 "inf" / "-inf" / "nan" にする。
パスは、Path() に通しても変わらない形（区切りは \\）で作る。出力の読み取り（follow）は、バイト列を 16 進で書く。
"""
from __future__ import annotations

import io
import json
import math
import os
import random
import sys
from pathlib import Path
from unittest import mock

ROOT = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(ROOT / "src"))

from snipsync.core import aebin, autoeditor, pipeline  # noqa: E402

OUT = ROOT / "rust" / "golden" / "autoeditor.json"

AE = ["C:\\Users\\user\\AppData\\Roaming\\SnipSync\\bin\\auto-editor-31.7.2.exe", "auto-editor.exe",
      "D:\\ツール\\auto editor\\auto-editor.exe"]
INPUTS = ["C:\\Users\\user\\Videos\\clip.mp4", "C:\\Users\\user\\Videos\\録画 1.MOV", "clip.wav",
          "Z:\\素材\\声だけ.m4a", "C:\\a\\b.tar.gz", "C:\\a\\.mp4", "C:\\a\\noext", "C:\\a\\x.WeBm", "C:\\a\\y.Flac",
          "C:\\a\\z.opus", "C:\\a\\dots.in.name.Wav", "C:\\a\\q.mkv", "C:\\a\\r.m4v", "C:\\a\\s.wmv", "C:\\a\\t.mp3"]
OUTPUTS = ["C:\\Users\\user\\Videos\\clip_ALTERED.fcpxml", "C:\\Users\\user\\Videos\\clip_ALTERED.xml",
           "C:\\out\\カット済み.mp4", "C:\\out\\cut.MOV", "C:\\out\\cut.mkv", "C:\\out\\cut.m4v", "C:\\out\\cut.webm",
           "C:\\out\\cut.wav", "C:\\out\\cut.flac", "C:\\out\\cut", "cut.Mp4", "C:\\tmp\\sub_audio.wav"]
JSONS = ["C:\\Users\\user\\Videos\\clip_cuts_v1.json", "Z:\\編集 素材\\動画 1_cuts_v1.json",
         "C:\\Users\\user\\Videos\\..\\Music\\x_cuts_v1.json"]
# v1 の出力先だけは resolve() を通るので、Path() で形が変わるもの（"." を含む）も試す
OUT_JSONS = [*JSONS, "Z:\\a\\.\\b\\c.json"]
assert all(str(Path(x)) == x for x in AE + INPUTS + OUTPUTS + JSONS), "Path() で形が変わらないパスだけを使う"
EXPORT_KEYS = ["premiere", "resolve", "final-cut-pro", "v1", "media", "shotcut", "kdenlive"]
MARGINS = [0.0, -0.0, 0.2, 0.1, 0.05, 0.0625, 0.1875, 0.0005, 1.0005, 2.5, 10.0, 1e-7, 123456.789, -0.3, 1e20,
           math.inf, -math.inf, math.nan]
THRESHOLDS = [4.0, 0.0, 0.25, 0.75, 2.25, 0.05, 0.15, 99.95, 100.0, 3.3333, -1.0, 1e16, math.inf, math.nan]
SPEEDS = [None, 0, 0.0, 2, 1.5, 8.0, 0.1, 1e-5, 0.0001, 123456789.0, 1234565.0, 1234575.0, 999999.5, 1e16, 3.0000005,
          0.30000000000000004, 2.5e-05, -2.0, 99999.0, 1e100, math.inf, math.nan]
# 入力の映像のコーデック名（probe_video_codec。PyAV の codec_context.name）。None は「読めなかった」
VIDEO_CODECS = [None, "h264", "hevc", "mpeg4", "vp9", "av1", "prores", "H264", ""]
TBS = [30, 24, 25, 60, 30.0, 29.97, 23.976, 59.94, 30000 / 1001, 24000 / 1001, 60000 / 1001, 2997 / 100, 0.5, 0.1,
       1 / 3, 1e-10, 5e-324, 1e20, 1e300, 1001.0, 1000.5, 1002.5, 119.88, 47.952, 0.0, 12.5, 15.0]


def num(x):
    """JSON に書ける形。無限大・非数は文字列。"""
    if isinstance(x, float) and not math.isfinite(x):
        return "nan" if math.isnan(x) else ("inf" if x > 0 else "-inf")
    return x


def random_tb(rng: random.Random):
    kind = rng.random()
    if kind < 0.3:
        return rng.choice(TBS)
    if kind < 0.6:
        return rng.randint(1, 3000) / rng.randint(1, 3000)
    if kind < 0.8:
        return rng.uniform(0.01, 300.0)
    return rng.randint(1, 240)


def random_float(rng: random.Random, pool):
    return rng.choice(pool) if rng.random() < 0.5 else round(rng.uniform(0, 3), rng.randint(0, 6))


def random_speed(rng: random.Random):
    return rng.choice(SPEEDS) if rng.random() < 0.7 else rng.uniform(0.05, 20.0)


def sha_blob(n: int, seed: int) -> bytes:
    """Rust 側でも同じ式で作れるバイト列（正解データに中身を書かずに済む）。"""
    return bytes((i * 31 + seed * 7 + (i >> 8)) % 256 for i in range(n))


# auto-editor の出力のかけら。ログの種類の判定・改行（\r\n・\r・\n）・壊れた UTF-8・空白の扱いを確かめる。
FRAGMENTS = [b"Error", b"ERROR: something", b"failed", b"Exception", b"warning", b"WARN", b"Warn me", b"info",
             b"Information", b"terror", b"forewarned", b"exceptional", b"  indented", b"\t", b"   ", b"",
             "日本語の行".encode(), "エラー".encode(), "ＥＲＲＯＲ".encode(), "\u3000全角空白\u3000".encode(),
             "a\x85b".encode(), "c\u2028d".encode(), b"\x1c\x1d\x1e\x1f", "\xa0".encode(), b"\x0b\x0c",
             b"\xff", b"\xe3\x81", b"\xc0\xaf", b"\xed\xa0\x80", b"\xf0\x9f\x98", "😀".encode(), b"\x00",
             "İSTANBUL ERROR".encode(), "Kelvin \u212a".encode(), "ΣΑΣ WARNING".encode()]
NEWLINES = [b"\n", b"\r\n", b"\r", b"\n\n", b"\r\r\n", b""]


def follow_case(data: bytes, rc: int) -> list:
    """本物の pipeline._follow に、Popen(text=True, encoding="utf-8", errors="replace") と同じ読み方の stdout を渡す。"""
    logs: list = []

    class FakeProc:
        stdout = io.TextIOWrapper(io.BytesIO(data), encoding="utf-8", errors="replace")

        def poll(self):
            return rc

        def wait(self):
            return rc

    got_rc, stopped = pipeline._follow(FakeProc(), on_log=lambda line, level=None: logs.append([line, level]),
                                       should_stop=lambda: False)
    assert (got_rc, stopped) == (rc, False)
    return [data.hex(), rc, logs]


def main() -> int:
    rng = random.Random(20261210)
    data: dict = {}

    data["constants"] = {
        "ae_version": aebin.AE_VERSION,
        "release": aebin._RELEASE,
        "assets": {k: list(v) for k, v in sorted(aebin._ASSETS.items())},
        "bundled_name": aebin.BUNDLED_NAME,
        "audio_exts": sorted(autoeditor.AUDIO_EXTS),
        "video_exts": sorted(autoeditor.VIDEO_EXTS),
        "media_exts": sorted(autoeditor.MEDIA_EXTS),
        "audio_render_exts": sorted(autoeditor.AUDIO_RENDER_EXTS),
        "unlicensed_render_max": list(autoeditor.UNLICENSED_RENDER_MAX),
        "export_media": autoeditor.EXPORT_MEDIA,
        "audio_only_timebase": autoeditor.AUDIO_ONLY_TIMEBASE,
        "cut_speed": autoeditor.CUT_SPEED,
        "create_no_window": 0x08000000,                # Windows で作るので、autoeditor.CREATE_NO_WINDOW と同じ
        "create_new_process_group": 0x00000200,
        "video_profile_exts": list(autoeditor.VIDEO_PROFILE_EXTS),
    }
    assert autoeditor.CREATE_NO_WINDOW == 0x08000000 and pipeline.CREATE_NEW_PROCESS_GROUP == 0x00000200

    machines = ["AMD64", "x86_64", "ARM64", "arm64", "aarch64", "AARCH64", "x86", "", "IA64", "ARM", "Arm64 "]
    data["arch"] = []
    for m in machines:
        with mock.patch("platform.machine", return_value=m):
            data["arch"].append([m, aebin._arch(), list(aebin.asset())])

    data["bin_dir"] = []
    for appdata in [None, "", "C:\\Users\\user\\AppData\\Roaming", "D:\\設定 置き場"]:
        for home in ["C:\\Users\\user", "C:\\Users\\山田 太郎"]:
            env = {k: v for k, v in os.environ.items() if k != "APPDATA"}
            if appdata is not None:
                env["APPDATA"] = appdata
            with mock.patch.dict(os.environ, env, clear=True), mock.patch.object(Path, "home", return_value=Path(home)):
                data["bin_dir"].append([appdata, home, str(aebin.bin_dir()), str(aebin.cached_path())])

    data["sha256"] = []
    tmp = ROOT / "rust" / "target" / "golden_autoeditor_sha.bin"
    tmp.parent.mkdir(parents=True, exist_ok=True)
    for n, seed in [(0, 0), (1, 1), (55, 2), (56, 3), (63, 4), (64, 5), (65, 6), (1000, 7), (1 << 20, 8),
                    ((1 << 20) + 1, 9), (3 * (1 << 20) + 17, 10)]:
        tmp.write_bytes(sha_blob(n, seed))
        data["sha256"].append([n, seed, aebin.sha256_of(tmp)])
    tmp.unlink()

    data["is_audio_only"] = [[p, autoeditor.is_audio_only(Path(p))] for p in INPUTS + OUTPUTS + JSONS]

    tbs = TBS + [random_tb(rng) for _ in range(400)]
    data["format_timebase"] = [[num(tb), autoeditor.format_timebase(tb)] for tb in tbs]

    data["edit_args"] = []
    for _ in range(300):
        m, t, s = random_float(rng, MARGINS), random_float(rng, THRESHOLDS), random_speed(rng)
        data["edit_args"].append([num(m), num(t), num(s), autoeditor._edit_args(m, t, s)])
    for s in SPEEDS:
        data["edit_args"].append([0.2, 4.0, num(s), autoeditor._edit_args(0.2, 4.0, s)])

    data["media_video_args"] = [[o, c, autoeditor._media_video_args(Path(o), c)]
                                for o in OUTPUTS + INPUTS for c in VIDEO_CODECS]
    data["tail"] = [[o, autoeditor._tail(Path(o))] for o in OUTPUTS]

    data["cut_cmd"], data["extract_wav_cmd"], data["v1_export_cmd"] = [], [], []
    data["cut_cmd_from_chunks"], data["extract_wav_cmd_from_chunks"] = [], []
    # コーデックは別の乱数で選ぶ（ほかの値の並びを、足す前と同じに保つ）。書き出しの組を多めに混ぜる
    codec_rng = random.Random(20261211)
    for _ in range(300):
        ae, inp, out = rng.choice(AE), rng.choice(INPUTS), rng.choice(OUTPUTS)
        m, t, s, key = random_float(rng, MARGINS), random_float(rng, THRESHOLDS), random_speed(rng), rng.choice(EXPORT_KEYS)
        js, out_js = rng.choice(JSONS), rng.choice(OUT_JSONS)
        tb = random_tb(rng)
        tb_opt = rng.choice([None, 0, 0.0, tb, tb])
        codec = codec_rng.choice(VIDEO_CODECS)
        data["cut_cmd"].append([ae, inp, num(m), num(t), key, out, num(s), codec,
                                autoeditor.build_cut_cmd(Path(ae), Path(inp), m, t, key, Path(out), silent_speed=s,
                                                         video_codec=codec)])
        data["extract_wav_cmd"].append([ae, inp, num(m), num(t), out, num(s), autoeditor.build_extract_wav_cmd(
            Path(ae), Path(inp), m, t, Path(out), silent_speed=s)])
        data["v1_export_cmd"].append([ae, inp, num(m), num(t), out_js, num(tb), num(s),
                                      autoeditor.build_v1_export_cmd(Path(ae), Path(inp), m, t, Path(out_js), tb,
                                                                     silent_speed=s)])
        data["cut_cmd_from_chunks"].append([ae, js, key, out, num(tb_opt), codec, autoeditor.build_cut_cmd_from_chunks(
            Path(ae), Path(js), key, Path(out), tb=tb_opt, video_codec=codec)])
        data["extract_wav_cmd_from_chunks"].append([ae, js, out, num(tb_opt),
                                                    autoeditor.build_extract_wav_cmd_from_chunks(
                                                        Path(ae), Path(js), Path(out), tb=tb_opt)])

    resolutions = [None, (0, 0), (3200, 1800), (3201, 1800), (3200, 1801), (3840, 2160), (1920, 1080), (1800, 3200),
                   (4096, 1), (1, 4096), (6400, 900)]
    data["render_limit"] = [[list(r) if r else None, autoeditor.exceeds_unlicensed_render_limit(r)]
                            for r in resolutions]

    data["follow"] = []
    for _ in range(400):
        parts = []
        for _ in range(rng.randint(0, 10)):
            parts.append(rng.choice(FRAGMENTS))
            if rng.random() < 0.5:
                parts.append(rng.choice(FRAGMENTS))
            parts.append(rng.choice(NEWLINES))
        data["follow"].append(follow_case(b"".join(parts), rng.choice([0, 0, 1, 2, 3221225786])))

    OUT.write_text(json.dumps(data, ensure_ascii=False, indent=0) + "\n", encoding="utf-8", newline="\n")
    counts = {k: len(v) for k, v in data.items() if isinstance(v, list)}
    print(f"{OUT}: {sum(counts.values())} 件 {counts}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
