"""Rust 版の配布物に入れる、クレートと画面（npm）の部品のライセンス一覧を書き出す。

使い方（rust/tools/build-release.ps1 が配布物を作るたびに呼ぶ。標準ライブラリだけで動く）:
    .venv\\Scripts\\python.exe scripts/third_party_licenses.py --out <licenses/THIRD-PARTY-RUST-NPM.txt>

対象:
- Rust: 製品版の exe（snipsync-desktop、feature vulkan、Windows x64）に入るクレート。
  `cargo tree -e normal,no-proc-macro` でたどる（ビルド用・テスト用の依存と、コンパイルのときだけ動く
  proc-macro は exe に入らないので外す）。ライセンスと置き場は `cargo metadata` から取る。自分のクレートは外す。
- npm: 画面の製品ビルドに入る部品。package-lock.json の dev でないもの（devDependencies とその依存を外す）。
- Rust の標準ライブラリ（std・core・alloc）: exe に静的に入るが、cargo tree には出ない。ライセンス文は
  rust-lang/rust の固定したタグ（RUST_STD_RELEASE）から rust/native-licenses/rust-std/ に写したもの。
  ビルドに使う rustc の版とコミットがそのタグと違えば止まる（写しを取り直して、固定値を上げる）。
ライセンス文は、各部品の中の LICENSE* などから取る（無ければ一覧に SPDX の名前だけを書く）。

コピーレフト（GPL・AGPL・MPL・LGPL など）やライセンス不明の部品が、下の REVIEWED に無いまま入ると、
終了コード 1 で止まる（依存が変わったときに気づくため）。中身を確かめたら REVIEWED に理由を書いて足す。
"""

import argparse
import json
import re
import subprocess
import sys
from dataclasses import dataclass, field
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
RUST = ROOT / "rust"
DESKTOP = RUST / "apps" / "desktop"
APP_PACKAGE = "snipsync-desktop"
APP_FEATURES = "vulkan"  # build-release.ps1 の $features（製品版。試験用の update-test-server は依存を増やさない）
TARGET = "x86_64-pc-windows-msvc"

# Rust の標準ライブラリのライセンス文の写し（https://github.com/rust-lang/rust/tree/1.100.0 の LICENSE-MIT・
# LICENSE-APACHE。タグ 1.100.0 が指すコミットと、rustc -vV の commit-hash が一致することを確かめた）
RUST_STD_RELEASE = "1.100.0"
RUST_STD_COMMIT = "0ef1bc386059596dada8fb65b50425aab2ea637a"
RUST_STD_LICENSES = RUST / "native-licenses" / "rust-std"

# 確かめて受け入れた、許容的でないライセンスの部品（名前 → 理由。一覧の先頭にも書く）
REVIEWED = {
    "option-ext": (
        "MPL-2.0 (file-level copyleft). Used unmodified via dirs-sys; its source is available at the "
        "crates.io link below, which is what MPL-2.0 section 3.2 asks for when distributing binaries."
    ),
}

# 許容的なライセンス（帰属の表示だけで、配布物のほかの部分の扱いを縛らないもの）
PERMISSIVE = {
    "0BSD", "Apache-2.0", "BSD-2-Clause", "BSD-3-Clause", "BSL-1.0", "bzip2-1.0.6", "CC0-1.0",
    "CDLA-Permissive-2.0", "ISC", "MIT", "MIT-0", "Unicode-3.0", "Unicode-DFS-2016", "Unlicense",
    "WTFPL", "Zlib",
}
WEAK_COPYLEFT = ("LGPL-", "MPL-", "EPL-", "CDDL-")
STRONG_COPYLEFT = ("GPL-", "AGPL-", "SSPL-", "EUPL-", "OSL-")
_RANK = {"ok": 0, "caution": 1, "unknown": 2, "problem": 3}

LICENSE_NAMES = ("license", "licence", "copying", "notice", "unlicense", "copyright")


@dataclass
class Package:
    ecosystem: str  # "rust" か "npm"
    name: str
    version: str
    license: str | None
    url: str
    license_files: list[Path] = field(default_factory=list)
    folder: Path | None = None  # 部品の置き場（ライセンス文の場所を、ここからの相対で示す）


def _leaf(name: str) -> str:
    name = name.removesuffix("+")
    if name in PERMISSIVE:
        return "ok"
    if name.startswith(STRONG_COPYLEFT):
        return "problem"
    if name.startswith(WEAK_COPYLEFT):
        return "caution"
    return "unknown"


def verdict(expr: str | None) -> str:
    """SPDX の式を ok / caution（弱いコピーレフト）/ unknown / problem（強いコピーレフト）に分ける。

    OR は選べるので良い方、AND は両方に従うので悪い方を取る。古い Cargo.toml の「MIT/Apache-2.0」は OR。
    """
    if not expr or not expr.strip():
        return "unknown"
    tokens = re.findall(r"\(|\)|[^\s()]+", expr.replace("/", " OR "))
    pos = 0

    def peek() -> str | None:
        return tokens[pos] if pos < len(tokens) else None

    def take() -> str:
        nonlocal pos
        pos += 1
        return tokens[pos - 1]

    def factor() -> int:
        if peek() == "(":
            take()
            v = disjunction()
            if take() != ")":
                raise ValueError(expr)
            return v
        tok = take()
        if tok in ("AND", "OR", "WITH", ")"):
            raise ValueError(expr)
        if peek() == "WITH":  # 例外の付け足し（LLVM-exception など）は、元のライセンスより縛りを緩めるだけ
            take()
            take()
        return _RANK[_leaf(tok)]

    def conjunction() -> int:
        v = factor()
        while peek() == "AND":
            take()
            v = max(v, factor())
        return v

    def disjunction() -> int:
        v = conjunction()
        while peek() == "OR":
            take()
            v = min(v, conjunction())
        return v

    try:
        rank = disjunction()
        if pos != len(tokens):
            raise ValueError(expr)
    except (ValueError, IndexError):
        return "unknown"
    return next(k for k, v in _RANK.items() if v == rank)


def unreviewed(packages: list[Package], reviewed: dict[str, str]) -> list[Package]:
    return [p for p in packages if verdict(p.license) != "ok" and p.name not in reviewed]


def _license_files(folder: Path, depth: int = 3) -> list[Path]:
    """部品のフォルダーの LICENSE* など。上に無ければ、同梱のソース（whisper.cpp など）の中を浅く探す。"""
    def is_license(p: Path) -> bool:
        return p.is_file() and p.name.lower().startswith(LICENSE_NAMES)

    top = sorted(p for p in folder.iterdir() if is_license(p))
    if top or depth == 0:
        return top
    found: list[Path] = []
    for sub in sorted(p for p in folder.iterdir() if p.is_dir()):
        if sub.name in ("node_modules", "target", ".git"):
            continue
        found += _license_files(sub, depth - 1)
    return found


def _run(cmd: list[str], cwd: Path) -> str:
    done = subprocess.run(
        cmd, cwd=cwd, capture_output=True, text=True, encoding="utf-8", errors="replace"
    )
    if done.returncode:
        raise SystemExit(f"{' '.join(cmd)} が失敗した（終了コード {done.returncode}）:\n{done.stderr}")
    return done.stdout


def exe_crates(rust_dir: Path = RUST) -> set[tuple[str, str]]:
    """製品版の exe にリンクされるクレート（自分のクレートを含む）の (名前, 版)。"""
    tree = _run(
        [
            "cargo", "tree", "--locked", "-p", APP_PACKAGE, "--features", APP_FEATURES,
            "--target", TARGET, "-e", "normal,no-proc-macro", "--prefix", "none", "--format", "{p}",
        ],
        rust_dir,
    )
    found = set()
    for line in tree.splitlines():
        m = re.match(r"(\S+) v(\S+)", line.strip())
        if m:
            found.add((m.group(1), m.group(2)))
    return found


def rust_packages(rust_dir: Path = RUST) -> list[Package]:
    in_exe = exe_crates(rust_dir)

    meta = json.loads(
        _run(
            [
                "cargo", "metadata", "--locked", "--format-version", "1", "--filter-platform", TARGET,
                "--features", f"{APP_PACKAGE}/{APP_FEATURES}",
            ],
            rust_dir,
        )
    )
    members = set(meta["workspace_members"])
    found = []
    for pkg in meta["packages"]:
        key = (pkg["name"], pkg["version"])
        if key not in in_exe:
            continue
        in_exe.discard(key)
        if pkg["id"] in members:
            continue
        folder = Path(pkg["manifest_path"]).parent
        files = _license_files(folder)
        if pkg.get("license_file"):
            extra = folder / pkg["license_file"]
            files = [extra, *(f for f in files if f.resolve() != extra.resolve())]
        url = f"https://crates.io/crates/{pkg['name']}/{pkg['version']}"
        found.append(
            Package("rust", pkg["name"], pkg["version"], pkg.get("license"), url, files, folder)
        )
    if in_exe:
        raise SystemExit(f"cargo tree にあって cargo metadata に無いクレート: {sorted(in_exe)}")
    return sorted(found, key=lambda p: (p.name, p.version))


def parse_rustc_version(verbose: str) -> tuple[str, str]:
    """`rustc -vV` の出力から (release, commit-hash)。"""
    fields = dict(line.split(": ", 1) for line in verbose.splitlines() if ": " in line)
    return fields.get("release", ""), fields.get("commit-hash", "")


def std_package(release: str, commit: str) -> Package:
    """Rust の標準ライブラリ（std・core・alloc）の項目。写したライセンス文の版でなければ止まる。"""
    if release != RUST_STD_RELEASE or commit != RUST_STD_COMMIT:
        raise SystemExit(
            f"rustc {release}（commit {commit}）は、標準ライブラリのライセンス文の写し（{RUST_STD_RELEASE}、"
            f"commit {RUST_STD_COMMIT}）と合わない。https://github.com/rust-lang/rust/tree/<版> の LICENSE-MIT・"
            "LICENSE-APACHE を rust/native-licenses/rust-std/ に写し直し、RUST_STD_RELEASE・RUST_STD_COMMIT を上げる"
        )
    files = [RUST_STD_LICENSES / "LICENSE-APACHE", RUST_STD_LICENSES / "LICENSE-MIT"]
    url = f"https://github.com/rust-lang/rust/tree/{release}/library"
    return Package(
        "rust", "Rust standard library (std, core, alloc)", release, "MIT OR Apache-2.0", url, files,
        RUST_STD_LICENSES,
    )


def npm_packages(desktop_dir: Path = DESKTOP) -> list[Package]:
    lock = json.loads((desktop_dir / "package-lock.json").read_text(encoding="utf-8"))
    found = []
    for key, entry in lock["packages"].items():
        if not key or entry.get("dev") or entry.get("devOptional"):
            continue
        folder = desktop_dir / key
        manifest = folder / "package.json"
        pkg = json.loads(manifest.read_text(encoding="utf-8")) if manifest.exists() else {}
        if pkg.get("version") != entry.get("version"):
            raise SystemExit(
                f"{key} が package-lock.json（{entry.get('version')}）と合わない"
                f"（{pkg.get('version', '無い')}）。rust/apps/desktop で npm ci を流す"
            )
        lic = pkg.get("license", entry.get("license"))
        if isinstance(lic, dict):
            lic = lic.get("type")
        name = key.rsplit("node_modules/", 1)[-1]
        url = f"https://www.npmjs.com/package/{name}/v/{entry['version']}"
        files = _license_files(folder, depth=0)
        found.append(Package("npm", name, entry["version"], lic, url, files, folder))
    return sorted(found, key=lambda p: (p.name, p.version))


def _read(path: Path) -> str:
    text = path.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n")
    return "\n".join(line.rstrip() for line in text.strip("\n﻿").split("\n"))


def render(version: str, rust: list[Package], npm: list[Package], std: list[Package]) -> str:
    texts: dict[str, list[str]] = {}  # 同じ文面はまとめる（MIT・Apache-2.0 の本文が多く重なる）
    for p in std + rust + npm:
        for f in p.license_files:
            where = f.relative_to(p.folder).as_posix() if p.folder else f.name
            texts.setdefault(_read(f), []).append(f"{p.name} {p.version} ({where})")

    out = [
        f"SnipSync {version} - Rust crates and npm packages compiled into SnipSync.exe",
        "",
        "Rust crates: everything SnipSync.exe links (cargo tree -e normal,no-proc-macro "
        f"--features {APP_FEATURES} --target {TARGET}, from rust/Cargo.lock).",
        "npm packages: the dependencies of the bundled user interface (package-lock.json, without devDependencies).",
        "Rust standard library: std, core and alloc of the Rust toolchain that built SnipSync.exe.",
        "Each package's license text follows the lists. Source code for each version is at the link shown.",
        "",
    ]
    flagged = [p for p in rust + npm if verdict(p.license) != "ok"]
    if flagged:
        out.append("Licenses that are not permissive (reviewed):")
        for p in flagged:
            out.append(f"  {p.name} {p.version}: {p.license}. {REVIEWED.get(p.name, 'NOT REVIEWED')}")
        out.append("")
    for title, pkgs in (("Rust standard library", std), ("Rust crates", rust), ("npm packages", npm)):
        out.append(f"== {title} ({len(pkgs)}) ==")
        for p in pkgs:
            note = "" if p.license_files else "  [no license file in the package]"
            out.append(f"{p.name} {p.version}  {p.license or 'UNKNOWN'}  {p.url}{note}")
        out.append("")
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
    ap.add_argument("--out", type=Path, required=True)
    args = ap.parse_args(argv)

    std = [std_package(*parse_rustc_version(_run(["rustc", "-vV"], RUST)))]
    rust = rust_packages()
    npm = npm_packages()
    version = json.loads((DESKTOP / "package.json").read_text(encoding="utf-8"))["version"]
    args.out.write_text(render(version, rust, npm, std), encoding="utf-8", newline="\n")
    missing = [p for p in rust + npm if not p.license_files]
    print(
        f"OK: {args.out}  [Rust {len(rust)}・npm {len(npm)}。ライセンス文の無い部品 {len(missing)}: "
        + ", ".join(f"{p.name} {p.version}" for p in missing) + "]"
    )
    bad = unreviewed(rust + npm, REVIEWED)
    if bad:
        for p in bad:
            print(f"未確認のライセンス（{verdict(p.license)}）: {p.name} {p.version}: {p.license}", file=sys.stderr)
        print("中身を確かめてから、scripts/third_party_licenses.py の REVIEWED に理由を書いて足す", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
