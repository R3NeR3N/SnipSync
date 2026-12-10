"""Rust 版のビルドに要る部品を rust/.tools/ に取得する（SHA-256 検証つき。PC 本体には入れない）。

- ffmpeg: FFmpeg の開発用ファイル（include・lib・DLL）。ffmpeg-next が FFMPEG_DIR で探す。
- libclang: C のヘッダーから Rust の宣言を作る bindgen が使う。LIBCLANG_PATH で探す。
- cmake: whisper-rs が whisper.cpp をビルドするのに使う。CMAKE で探す。

置き場は rust/.cargo/config.toml の [env] が指す。消すときは rust/.tools/ を消すだけでよい。

使い方（Rust 版を初めてビルドする前に 1 回）:
    python scripts/fetch_rust_tools.py
"""

import hashlib
import shutil
import sys
import tempfile
import urllib.request
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
TOOLS = ROOT / "rust" / ".tools"

# BtbN の日付つきの版は、しばらくすると消える。消えたら新しい日付の版と SHA-256 に替える。
FFMPEG_URL = (
    "https://github.com/BtbN/FFmpeg-Builds/releases/download/autobuild-2026-12-09-12-43/"
    "ffmpeg-n8.1.4-6-gb017be31ff-win64-lgpl-shared-8.1.zip"
)
FFMPEG_SHA256 = "e049b54216721009e113c226bbe8f9f851fc3110d999cfe35f9dcb8099bcf15b"

LIBCLANG_URL = (
    "https://files.pythonhosted.org/packages/0b/2d/"
    "3f480b1e1d31eb3d6de5e3ef641954e5c67430d5ac93b7fa7e07589576c7/"
    "libclang-18.1.1-py2.py3-none-win_amd64.whl"
)
LIBCLANG_SHA256 = "4dd2d3b82fab35e2bf9ca717d7b63ac990a3519c7e312f19fa8e86dcc712f7fb"

# whisper-rs が whisper.cpp（C++）をビルドするのに使う。持ち運び版の zip（インストールしない）。
CMAKE_URL = "https://github.com/Kitware/CMake/releases/download/v4.5.1/cmake-4.5.1-windows-x86_64.zip"
CMAKE_SHA256 = "bfe6eadb245dc8213e0d3feea316b520cb2aae92f5667ffd76059ba6b05c430c"


def _download(url: str, sha256: str, dest: Path) -> None:
    print(f"取得中: {url}")
    with urllib.request.urlopen(url) as r, dest.open("wb") as f:  # noqa: S310 固定の https の URL
        shutil.copyfileobj(r, f)
    h = hashlib.sha256(dest.read_bytes()).hexdigest()
    if h != sha256:
        raise SystemExit(f"SHA-256 が合わない: {dest.name}（{h}）")


def _fetch_ffmpeg(tmp: Path) -> None:
    dest = TOOLS / "ffmpeg"
    if (dest / "include" / "libavcodec" / "avcodec.h").exists():
        print(f"OK（取得済み）: {dest}")
        return
    archive = tmp / "ffmpeg.zip"
    _download(FFMPEG_URL, FFMPEG_SHA256, archive)
    with zipfile.ZipFile(archive) as z:
        z.extractall(tmp / "ffmpeg")
    (top,) = (tmp / "ffmpeg").iterdir()
    shutil.rmtree(dest, ignore_errors=True)
    shutil.move(str(top), dest)
    print(f"OK: {dest}")


def _fetch_libclang(tmp: Path) -> None:
    dest = TOOLS / "libclang"
    if (dest / "libclang.dll").exists():
        print(f"OK（取得済み）: {dest}")
        return
    archive = tmp / "libclang.whl"
    _download(LIBCLANG_URL, LIBCLANG_SHA256, archive)
    dest.mkdir(parents=True, exist_ok=True)
    with zipfile.ZipFile(archive) as z, z.open("libclang-18.1.1.data/platlib/clang/native/libclang.dll") as src:
        (dest / "libclang.dll").write_bytes(src.read())
    print(f"OK: {dest}")


def _fetch_cmake(tmp: Path) -> None:
    dest = TOOLS / "cmake"
    if (dest / "bin" / "cmake.exe").exists():
        print(f"OK（取得済み）: {dest}")
        return
    archive = tmp / "cmake.zip"
    _download(CMAKE_URL, CMAKE_SHA256, archive)
    with zipfile.ZipFile(archive) as z:
        z.extractall(tmp / "cmake")
    (top,) = (tmp / "cmake").iterdir()
    shutil.rmtree(dest, ignore_errors=True)
    shutil.move(str(top), dest)
    print(f"OK: {dest}")


def main() -> int:
    for stream in (sys.stdout, sys.stderr):
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure:
            reconfigure(encoding="utf-8", errors="replace")
    TOOLS.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as t:
        _fetch_ffmpeg(Path(t))
        _fetch_libclang(Path(t))
        _fetch_cmake(Path(t))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
