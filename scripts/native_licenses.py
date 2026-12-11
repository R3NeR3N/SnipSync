"""Rust 版の製品版 exe に静的にリンクされる、クレートではないネイティブ（C/C++）のライブラリのライセンス一覧を書き出す。

使い方（rust/tools/build-release.ps1 が、exe を作ったあと・インストーラーを作る前に呼ぶ。標準ライブラリだけで動く）:
    .venv\\Scripts\\python.exe scripts/native_licenses.py --messages <cargo の JSON の出力> --out <licenses/THIRD-PARTY-NATIVE.txt>

洗い出しは推測せず、そのビルドの記録から取る:
- `cargo build --message-format=json-render-diagnostics` の出力の build-script-executed から、exe に入るクレート
  （third_party_licenses.exe_crates）のビルドスクリプトがリンクを指示したライブラリと、その置き場を取る。
  置き場がそのクレートの OUT_DIR の中なら、ビルドスクリプトが取得・ビルドしたネイティブのコード（NATIVE の static_libs）。
  OUT_DIR の外にあるもの（FFmpeg・Vulkan の取り込み用ライブラリ）は EXTERNAL_LIBS、置き場に無いものは Windows・MSVC の
  ライブラリ（SYSTEM_LIBS）。
- 同じ出力の compiler-artifact の rlib を開き、Rust のオブジェクト以外（ネイティブのオブジェクト）が入っているかを見る。
  ソースの #[link(kind = "static")] で直接リンクされるもの（webview2-com-sys の WebView2LoaderStatic）は、ここで見つかる。
次のどれかなら終了コード 1 で止まる（依存の版が変わったときに、中身を確かめ直すため）:
NATIVE に無いクレートがネイティブのコードを持つ、NATIVE のクレートの版や静的ライブラリの組が違う、知らないライブラリへの
リンクがある、ライセンス文が見つからない、許容的でないライセンスに受け入れた理由（note）が無い。
ライセンス文は、クレートのソースの中（"crate:"）か、上流の固定した版から写した rust/native-licenses/（"vendored:"）から取る。
"""

import argparse
import json
import re
import sys
from dataclasses import dataclass, field
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import third_party_licenses as tpl  # noqa: E402

ROOT = tpl.ROOT
VENDORED = ROOT / "rust" / "native-licenses"


@dataclass(frozen=True)
class Component:
    name: str
    version: str
    license: str  # SPDX の式
    source: str  # 上流の固定した版
    texts: tuple[str, ...]  # "crate:<クレートの中の相対パス>" か "vendored:<rust/native-licenses からの相対パス>"
    note: str = ""  # 版の根拠や、許容的でないライセンスを受け入れた理由


@dataclass(frozen=True)
class NativeCrate:
    version: str  # クレートの版。変わったら止まる（同梱のライブラリの版も変わるので、確かめ直す）
    how: str  # ネイティブのコードがどこから来るか
    components: tuple[Component, ...]
    static_libs: frozenset[str] = frozenset()  # ビルドスクリプトが OUT_DIR から静的にリンクするもの
    path_marker: str = ""  # 静的ライブラリの置き場のパスに含まれるはずの文字列（取得した包みの名前など）


SHERPA_CMAKE = "versions as pinned by https://github.com/k2-fsa/sherpa-onnx/tree/v2.0.4/cmake"
_KALDI_NOTE = "compiled into the sherpa-onnx static libraries; " + SHERPA_CMAKE

NATIVE: dict[str, NativeCrate] = {
    "sherpa-onnx-sys": NativeCrate(
        version="2.0.4",
        how=(
            "prebuilt static libraries that the build script downloads: "
            "https://github.com/k2-fsa/sherpa-onnx/releases/download/v2.0.4/"
            "sherpa-onnx-v2.0.4-win-x64-static-MT-Release-lib.tar.bz2 (the archive has no license files)"
        ),
        path_marker="sherpa-onnx-v2.0.4-win-x64-static-MT-Release-lib",
        static_libs=frozenset({
            "sherpa-onnx-c-api", "sherpa-onnx-core", "sherpa-onnx-fst", "sherpa-onnx-fstfar",
            "sherpa-onnx-fstlookahead", "sherpa-onnx-fstngram", "sherpa-onnx-kaldifst-core",
            "kaldi-decoder-core", "kaldi-hmm-gmm-core", "kaldi-native-fbank-core", "kaldi-native-io-core",
            "kissfft-float", "onnxruntime", "ssentencepiece_core", "utf8proc",
        }),
        components=(
            Component("sherpa-onnx", "2.0.4", "Apache-2.0",
                      "https://github.com/k2-fsa/sherpa-onnx/tree/v2.0.4", ("vendored:sherpa-onnx/LICENSE",)),
            Component("ONNX Runtime", "1.28.2", "MIT",
                      "https://github.com/microsoft/onnxruntime/tree/v1.28.2",
                      ("vendored:onnxruntime/LICENSE", "vendored:onnxruntime/ThirdPartyNotices.txt"),
                      "onnxruntime.lib; the version string 1.28.2 is in the library. It also contains ONNX, "
                      "Protocol Buffers (lite), Abseil, RE2, cpuinfo, FlatBuffers, Microsoft GSL, SafeInt, date, "
                      "Boost.Mp11, nlohmann/json and Eigen, all listed in ThirdPartyNotices.txt"),
            Component("kaldi-native-fbank", "1.23.3", "Apache-2.0",
                      "https://github.com/csukuangfj/kaldi-native-fbank/tree/v1.23.3",
                      ("vendored:kaldi-native-fbank/LICENSE",), _KALDI_NOTE),
            Component("kaldi-decoder", "0.6.5", "Apache-2.0",
                      "https://github.com/k2-fsa/kaldi-decoder/tree/v0.6.5",
                      ("vendored:kaldi-decoder/LICENSE",), _KALDI_NOTE),
            Component("kaldi-hmm-gmm", "1.4.0", "Apache-2.0",
                      "https://github.com/csukuangfj/kaldi-hmm-gmm/tree/v1.4.0",
                      ("vendored:kaldi-hmm-gmm/LICENSE",), _KALDI_NOTE),
            Component("kaldi_native_io", "1.23.2", "Apache-2.0",
                      "https://github.com/csukuangfj/kaldi_native_io/tree/v1.23.2",
                      ("vendored:kaldi-native-io/LICENSE",), _KALDI_NOTE),
            Component("kaldifst", "1.9.2", "Apache-2.0",
                      "https://github.com/k2-fsa/kaldifst/tree/v1.9.2", ("vendored:kaldifst/LICENSE",), _KALDI_NOTE),
            Component("OpenFst (k2-fsa fork)", "1.8.5-2026-11-21", "Apache-2.0",
                      "https://github.com/csukuangfj/openfst/tree/v1.8.5-2026-11-21",
                      ("vendored:openfst/COPYING",), _KALDI_NOTE),
            Component("KISS FFT", "febd4caeed32e33ad8b2e0bb5ea77542c40f18ec", "BSD-3-Clause",
                      "https://github.com/mborgerding/kissfft/tree/febd4caeed32e33ad8b2e0bb5ea77542c40f18ec",
                      ("vendored:kissfft/COPYING", "vendored:kissfft/BSD-3-Clause"), _KALDI_NOTE),
            Component("simple-sentencepiece", "0.7", "Apache-2.0",
                      "https://github.com/pkufool/simple-sentencepiece/tree/v0.7",
                      ("vendored:simple-sentencepiece/LICENSE",), _KALDI_NOTE),
            Component("utf8proc", "2.12.0", "MIT AND Unicode-DFS-2015",
                      "https://github.com/JuliaStrings/utf8proc/tree/v2.12.0", ("vendored:utf8proc/LICENSE.md",),
                      "the version string 2.12.0 is in the library. The Unicode data license is permissive "
                      "(it asks to keep the notice, which LICENSE.md includes)"),
            Component("nlohmann/json (header-only)", "3.12.0", "MIT",
                      "https://github.com/nlohmann/json/tree/v3.12.0", ("vendored:nlohmann-json/LICENSE.MIT",),
                      SHERPA_CMAKE),
            Component("Eigen (header-only)", "5.0.1", "MPL-2.0",
                      "https://gitlab.com/libeigen/eigen/-/tree/5.0.1",
                      ("vendored:eigen/COPYING.README", "vendored:eigen/COPYING.MPL2", "vendored:eigen/COPYING.BSD",
                       "vendored:eigen/COPYING.APACHE", "vendored:eigen/COPYING.MINPACK"),
                      "MPL-2.0 is file-level copyleft. Eigen is used unmodified (templates compiled into "
                      "onnxruntime, sherpa-onnx and kaldi); its source is available at the link, which is what "
                      "MPL-2.0 section 3.2 asks for when distributing executables. " + SHERPA_CMAKE),
        ),
    ),
    "whisper-rs-sys": NativeCrate(
        version="0.15.0",
        how="whisper.cpp and ggml, built from the source inside the crate by its build script (CMake, Vulkan on)",
        static_libs=frozenset({"whisper", "ggml", "ggml-base", "ggml-cpu", "ggml-vulkan"}),
        components=(
            Component("whisper.cpp (with ggml 0.9.5)", "1.8.3", "MIT",
                      "https://github.com/ggml-org/whisper.cpp/tree/v1.8.3", ("crate:whisper.cpp/LICENSE",)),
            Component("Vulkan-Hpp (header-only, Vulkan SDK 1.4.363.0)", "1.4.363", "Apache-2.0 OR MIT",
                      "https://github.com/KhronosGroup/Vulkan-Hpp/tree/v1.4.363", ("vendored:vulkan-hpp/LICENSE.txt",),
                      "compiled into ggml-vulkan.lib; Copyright 2015-2026 The Khronos Group Inc. "
                      "(the Vulkan SDK has no license file of its own for it)"),
        ),
    ),
    "ring": NativeCrate(
        version="0.17.14",
        how="C and assembly (from BoringSSL and fiat-crypto) inside the crate, compiled by its build script",
        static_libs=frozenset({"ring_core_0_17_14_", "ring_core_0_17_14__test"}),
        components=(
            Component("ring C/assembly (BoringSSL-derived)", "0.17.14", "Apache-2.0 AND ISC",
                      "https://crates.io/crates/ring/0.17.14",
                      ("crate:LICENSE", "crate:LICENSE-BoringSSL", "crate:LICENSE-other-bits")),
            Component("fiat-crypto (generated C inside ring)", "0.17.14", "Apache-2.0",
                      "https://crates.io/crates/ring/0.17.14", ("crate:third_party/fiat/LICENSE",)),
        ),
    ),
    "webview2-com-sys": NativeCrate(
        version="0.39.1",
        how=(
            "WebView2LoaderStatic.lib from the Microsoft.Web.WebView2 1.0.3800.47 NuGet package, shipped inside "
            "the crate and linked by #[link(kind = \"static\")] (same SHA-256 as the NuGet package's "
            "build/native/x64 copy)"
        ),
        components=(
            Component("Microsoft Edge WebView2 SDK loader", "1.0.3800.47", "BSD-3-Clause",
                      "https://www.nuget.org/packages/Microsoft.Web.WebView2/1.0.3800.47",
                      ("vendored:webview2-sdk/LICENSE.txt",),
                      "LICENSE.txt from the NuGet package (BSD-3-Clause wording)"),
        ),
    ),
}

# OUT_DIR の外から取るライブラリ（名前 → (置き場のパスに合うはずの正規表現, 説明)）。コードは exe に入らない。
EXTERNAL_LIBS: dict[str, tuple[str, str]] = {
    **{
        lib: (
            r"[\\/]\.tools[\\/]ffmpeg[\\/]lib$",
            "FFmpeg import library; the FFmpeg DLLs are shipped next to SnipSync.exe (see THIRD-PARTY-NOTICES.txt)",
        )
        for lib in ("avcodec", "avdevice", "avfilter", "avformat", "avutil", "swresample", "swscale")
    },
    "vulkan-1": (
        r"VulkanSDK[\\/]1\.4\.363\.\d+[\\/]Lib$",
        "Vulkan loader import library from the Vulkan SDK 1.4.363; vulkan-1.dll comes with the PC's graphics "
        "driver and is delay-loaded, it is not shipped",
    ),
}
# 置き場に無く、Windows SDK・MSVC から取るライブラリ
SYSTEM_LIBS = {"advapi32", "ole32", "oleaut32", "user32", "kernel32", "shell32", "ws2_32", "bcrypt", "ntdll"}


@dataclass
class Unit:
    """cargo の出力の、ひとつのパッケージ分（同じパッケージのビルドスクリプトが複数回走ることがある）。"""
    name: str
    version: str
    manifest_dir: Path | None = None
    rlibs: list[Path] = field(default_factory=list)
    scripts: list[dict] = field(default_factory=list)


def package_name_version(package_id: str) -> tuple[str, str]:
    """cargo のパッケージ ID（例 registry+https://...#ring@0.17.14、path+file:///C:/x/snipsync-core#0.1.0）。"""
    url, _, frag = package_id.rpartition("#")
    if "@" in frag:
        name, _, version = frag.rpartition("@")
        return name, version
    return url.rstrip("/").rsplit("/", 1)[-1], frag


def read_messages(path: Path) -> dict[tuple[str, str], Unit]:
    units: dict[tuple[str, str], Unit] = {}
    for line in path.read_text(encoding="utf-8", errors="replace").splitlines():
        if not line.startswith("{"):
            continue  # npm などのふつうの出力
        try:
            msg = json.loads(line)
        except json.JSONDecodeError:
            continue
        reason = msg.get("reason")
        if reason not in ("compiler-artifact", "build-script-executed"):
            continue
        key = package_name_version(msg["package_id"])
        unit = units.setdefault(key, Unit(*key))
        if reason == "build-script-executed":
            unit.scripts.append(msg)
            continue
        unit.manifest_dir = Path(msg["manifest_path"]).parent
        if any(k in ("lib", "rlib") for k in msg["target"]["kind"]):
            unit.rlibs += [Path(f) for f in msg["filenames"] if f.endswith(".rlib")]
    return units


# COFF の短い取り込みの印（DLL の関数への参照だけで、コードを持たない）。先頭の 4 バイトは /bigobj のオブジェクトと
# 同じなので、続く版（0）まで見る。
IMPORT_STUB = b"\x00\x00\xff\xff\x00\x00"


def is_import_data(head: bytes) -> bool:
    """DLL からの取り込みだけを表す COFF（短い形式の印か、節が .idata$ だけのオブジェクト）か。"""
    if head[:6] == IMPORT_STUB:
        return True
    if len(head) < 20:
        return False
    sections = int.from_bytes(head[2:4], "little")
    table = 20 + int.from_bytes(head[16:18], "little")
    names = [head[table + 40 * i: table + 40 * i + 8] for i in range(sections)]
    return 0 < sections <= 8 and all(n.startswith(b".idata$") for n in names)


def archive_members(path: Path, *, with_head: bool = False) -> list:
    """ar 形式（rlib・MSVC の .lib）の中のファイル名（with_head なら (名前, 中身の先頭 512 バイト)）。"""
    names: list = []
    with path.open("rb") as f:
        if f.read(8) != b"!<arch>\n":
            raise SystemExit(f"ar 形式でない: {path}")
        longnames = b""
        while len(header := f.read(60)) == 60:
            name = header[:16].decode("latin-1").rstrip()
            size = int(header[48:58].decode("ascii").strip())
            start = f.tell()
            member = None
            if name == "//":
                longnames = f.read(size)
            elif re.fullmatch(r"/\d+", name):
                offset = int(name[1:])
                end = min(i for i in (longnames.find(b"\0", offset), longnames.find(b"\n", offset), len(longnames))
                          if i >= 0)
                member = longnames[offset:end].decode("latin-1").rstrip("/")
            elif name not in ("/", "/<ECSYMBOLS>/", "/<HYBRIDMAP>/"):
                member = name.rstrip("/")
            if member is not None:
                names.append((member, f.read(min(size, 512))) if with_head else member)
            f.seek(start + size + (size & 1))
    return names


def native_objects(rlib: Path) -> list[str]:
    """rlib の中の、Rust が作ったもの以外。Rust のオブジェクト（*.rcgu.o）・メタデータ（lib.rmeta*）と、
    raw-dylib で rustc が作るシステムの DLL への取り込みの印（windows・windows-sys など。名前は kernel32.dll など）は除く。"""
    return [
        n for n, head in archive_members(rlib, with_head=True)
        if not (n.endswith(".rcgu.o") or n.startswith("lib.rmeta") or is_import_data(head))
    ]


def _search_dir(entry: str) -> Path:
    return Path(re.sub(r"^(native|crate|dependency|framework|all)=", "", entry))


def _lib_name(entry: str) -> str:
    name = entry.split("=", 1)[1] if "=" in entry else entry
    return name.split(":", 1)[0]


def _inside(path: Path, folder: Path) -> bool:
    try:
        path.resolve().relative_to(folder.resolve())
    except ValueError:
        return False
    return True


@dataclass
class Found:
    crates: dict[str, tuple[NativeCrate, list[str]]] = field(default_factory=dict)  # 名前 → (NATIVE, 静的ライブラリ)
    external: dict[str, str] = field(default_factory=dict)  # ライブラリ名 → 説明
    system: set[str] = field(default_factory=set)
    errors: list[str] = field(default_factory=list)

    @property
    def components(self) -> list[tuple[str, Component]]:
        return [(name, c) for name, (spec, _) in self.crates.items() for c in spec.components]


def inspect(units: dict[tuple[str, str], Unit], in_exe: set[tuple[str, str]],
            native: dict[str, NativeCrate] = NATIVE) -> Found:
    found = Found()
    for key in sorted(in_exe):
        unit = units.get(key)
        if unit is None:
            continue  # ビルドスクリプトも rlib も無い（自分の exe など）か、出力に無い
        name, version = key
        built: set[str] = set()
        for script in unit.scripts:
            out_dir = Path(script["out_dir"])
            dirs = [_search_dir(p) for p in script["linked_paths"]]
            for entry in script["linked_libs"]:
                lib = _lib_name(entry)
                where = next((d for d in dirs if (d / f"{lib}.lib").is_file()), None)
                if where is not None and _inside(where, out_dir):
                    built.add(lib)
                    spec = native.get(name)
                    if spec and spec.path_marker and spec.path_marker not in str(where):
                        found.errors.append(f"{name}: {lib}.lib の置き場に {spec.path_marker} が無い: {where}")
                elif where is not None:
                    rule = EXTERNAL_LIBS.get(lib)
                    if rule is None or not re.search(rule[0], str(where)):
                        found.errors.append(f"{name}: 知らない置き場のライブラリ {lib}.lib: {where}")
                    else:
                        found.external[lib] = rule[1]
                elif lib.lower() in SYSTEM_LIBS:
                    found.system.add(lib.lower())
                else:
                    found.errors.append(f"{name}: 置き場の分からないライブラリ {lib}（SYSTEM_LIBS に無い）")
        has_objects = any(native_objects(r) for r in unit.rlibs)
        if not built and not has_objects:
            continue
        spec = native.get(name)
        if spec is None:
            found.errors.append(
                f"{name} {version} がネイティブのコードを exe に入れるが、NATIVE に無い"
                f"（静的ライブラリ: {sorted(built) or 'なし'}、rlib のネイティブのオブジェクト: {has_objects}）"
            )
            continue
        if spec.version != version:
            found.errors.append(f"{name} の版が {version}（NATIVE は {spec.version}）。同梱のライブラリと版を確かめ直す")
        if built != spec.static_libs:
            found.errors.append(
                f"{name} の静的ライブラリが NATIVE と違う: 増えた {sorted(built - spec.static_libs)}、"
                f"消えた {sorted(spec.static_libs - built)}"
            )
        if not has_objects:
            found.errors.append(f"{name} の rlib にネイティブのオブジェクトが無い（NATIVE が古い？）")
        found.crates[name] = (spec, sorted(built))
    for name in sorted(set(native) - set(found.crates)):
        found.errors.append(f"NATIVE の {name} が、このビルドで見つからない（NATIVE が古い？）")
    return found


def text_path(ref: str, crate_dir: Path | None, vendored: Path = VENDORED) -> Path:
    kind, _, rel = ref.partition(":")
    if kind == "vendored":
        return vendored / rel
    if kind == "crate" and crate_dir is not None:
        return crate_dir / rel
    raise SystemExit(f"ライセンス文の置き場の書き方が違う: {ref}")


def check_licenses(found: Found) -> None:
    for crate, c in found.components:
        if tpl.verdict(c.license) != "ok" and not c.note:
            found.errors.append(f"{c.name}（{crate}）の {c.license} は許容的でない。確かめて note に理由を書く")


def render(version: str, found: Found, units: dict[tuple[str, str], Unit],
           vendored: Path = VENDORED) -> str:
    crate_dirs = {name: u.manifest_dir for (name, _), u in units.items() if u.manifest_dir}
    out = [
        f"SnipSync {version} - native (C/C++) libraries statically linked into SnipSync.exe",
        "",
        "These are not Rust crates, so THIRD-PARTY-RUST-NPM.txt does not list them. They were found from this",
        "build's own records: the static libraries each crate's build script told the linker to use, and the",
        "native object files inside each crate's compiled library.",
        "",
    ]
    flagged = [(crate, c) for crate, c in found.components if tpl.verdict(c.license) != "ok"]
    if flagged:
        out.append("Licenses that are not plainly permissive (reviewed):")
        out += [f"  {c.name} {c.version}: {c.license}. {c.note}" for _, c in flagged]
        out.append("")
    for crate, (spec, static_libs) in found.crates.items():
        libs = ", ".join(f"{lib}.lib" for lib in static_libs)
        out += [f"== via the Rust crate {crate} {spec.version}: {spec.how}"]
        if libs:
            out.append(f"   static libraries: {libs}")
        for c in spec.components:
            out.append(f"  {c.name} {c.version}  {c.license}  {c.source}")
            if c.note:
                out.append(f"    ({c.note})")
        out.append("")
    out.append("== Linked, but no code from them is in SnipSync.exe ==")
    out += [f"  {lib}.lib: {why}" for lib, why in sorted(found.external.items())]
    out.append("  Windows system import libraries: " + ", ".join(sorted(found.system)))
    out.append("")
    texts: dict[str, list[str]] = {}
    for crate, c in found.components:
        for ref in c.texts:
            path = text_path(ref, crate_dirs.get(crate), vendored)
            if not path.is_file():
                raise SystemExit(f"ライセンス文が無い: {c.name}: {path}")
            texts.setdefault(tpl._read(path), []).append(f"{c.name} {c.version} ({ref.partition(':')[2]})")
    out.append(f"== License texts ({len(texts)}) ==")
    for text, users in texts.items():
        out += ["", "-" * 78, "Used by: " + ", ".join(users), "-" * 78, text]
    return "\n".join(out) + "\n"


def main(argv: list[str] | None = None) -> int:
    for stream in (sys.stdout, sys.stderr):  # Windows の端末（cp932）でも日本語のログで落ちないように
        reconfigure = getattr(stream, "reconfigure", None)
        if reconfigure:
            reconfigure(encoding="utf-8", errors="replace")
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--messages", type=Path, required=True)
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args(argv)

    units = read_messages(args.messages)
    if not any(u.scripts for u in units.values()):
        raise SystemExit(f"cargo の出力に build-script-executed が無い: {args.messages}")
    found = inspect(units, tpl.exe_crates())
    check_licenses(found)
    if found.errors:
        for e in found.errors:
            print(e, file=sys.stderr)
        print("scripts/native_licenses.py の NATIVE などを、中身を確かめてから直す", file=sys.stderr)
        return 1
    version = json.loads((tpl.DESKTOP / "package.json").read_text(encoding="utf-8"))["version"]
    args.out.write_text(render(version, found, units), encoding="utf-8", newline="\n")
    print(
        f"OK: {args.out}  [部品 {len(found.components)}・静的ライブラリ "
        f"{sum(len(libs) for _, libs in found.crates.values())}・クレート {', '.join(found.crates)}]"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
