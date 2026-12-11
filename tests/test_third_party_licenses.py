"""scripts/third_party_licenses.py（Rust 版の配布物に入れる、クレートと npm の部品のライセンス一覧）の判定。"""

import importlib.util
import json
from pathlib import Path

import pytest

_PATH = Path(__file__).resolve().parent.parent / "scripts" / "third_party_licenses.py"
_spec = importlib.util.spec_from_file_location("third_party_licenses", _PATH)
assert _spec is not None and _spec.loader is not None
tpl = importlib.util.module_from_spec(_spec)
_spec.loader.exec_module(tpl)


@pytest.mark.parametrize(
    ("expr", "verdict"),
    [
        ("MIT", "ok"),
        ("MIT OR Apache-2.0", "ok"),
        ("MIT/Apache-2.0", "ok"),  # 古い Cargo.toml の書き方
        ("(MIT OR Apache-2.0) AND Unicode-3.0", "ok"),
        ("Apache-2.0 WITH LLVM-exception", "ok"),
        ("MPL-2.0", "caution"),
        ("MIT AND MPL-2.0", "caution"),
        ("MIT OR GPL-3.0-only", "ok"),  # どちらかを選べるなら、許容的な方を選ぶ
        ("GPL-3.0-or-later", "problem"),
        ("MIT AND AGPL-3.0", "problem"),
        ("LGPL-2.1-or-later", "caution"),
        ("SomethingNew-1.0", "unknown"),
        ("", "unknown"),
        (None, "unknown"),
    ],
)
def test_license_verdict(expr, verdict):
    assert tpl.verdict(expr) == verdict


def test_npm_packages_skip_dev_dependencies(tmp_path):
    lock = {
        "lockfileVersion": 3,
        "packages": {
            "": {"name": "app", "dependencies": {"react": "1.0.0"}, "devDependencies": {"vite": "1"}},
            "node_modules/react": {"version": "1.0.0", "license": "MIT"},
            "node_modules/vite": {"version": "1.0.0", "license": "MIT", "dev": True},
            "node_modules/both": {"version": "1.0.0", "license": "MIT", "devOptional": True},
        },
    }
    (tmp_path / "package-lock.json").write_text(json.dumps(lock), encoding="utf-8")
    pkg = tmp_path / "node_modules" / "react"
    pkg.mkdir(parents=True)
    (pkg / "package.json").write_text(
        json.dumps({"name": "react", "version": "1.0.0", "license": "MIT"}), encoding="utf-8"
    )
    (pkg / "LICENSE").write_text("MIT License\n", encoding="utf-8")

    found = tpl.npm_packages(tmp_path)

    assert [(p.name, p.version, p.license) for p in found] == [("react", "1.0.0", "MIT")]
    assert [f.name for f in found[0].license_files] == ["LICENSE"]


def test_npm_packages_stop_when_node_modules_is_out_of_date(tmp_path):
    lock = {"packages": {"node_modules/react": {"version": "2.0.0", "license": "MIT"}}}
    (tmp_path / "package-lock.json").write_text(json.dumps(lock), encoding="utf-8")
    pkg = tmp_path / "node_modules" / "react"
    pkg.mkdir(parents=True)
    (pkg / "package.json").write_text(json.dumps({"version": "1.0.0"}), encoding="utf-8")

    with pytest.raises(SystemExit, match="npm ci"):
        tpl.npm_packages(tmp_path)


def test_unreviewed_copyleft_stops_the_build_but_reviewed_ones_pass():
    mpl = tpl.Package("rust", "option-ext", "0.2.0", "MPL-2.0", "", [])
    gpl = tpl.Package("rust", "new-gpl", "1.0.0", "GPL-3.0-only", "", [])
    mit = tpl.Package("rust", "serde", "1.0.0", "MIT", "", [])

    assert tpl.unreviewed([mit, mpl], {"option-ext": "reason"}) == []
    assert tpl.unreviewed([mit, mpl, gpl], {"option-ext": "reason"}) == [gpl]


def test_rustc_version_is_read_from_the_verbose_output():
    out = (
        "rustc 1.100.0 (0ef1bc386 2026-11-09)\nbinary: rustc\n"
        "commit-hash: 0ef1bc386059596dada8fb65b50425aab2ea637a\ncommit-date: 2026-11-09\n"
        "host: x86_64-pc-windows-msvc\nrelease: 1.100.0\nLLVM version: 23.1.5\n"
    )
    assert tpl.parse_rustc_version(out) == ("1.100.0", "0ef1bc386059596dada8fb65b50425aab2ea637a")


def test_rust_standard_library_is_listed_with_its_license_texts():
    std = tpl.std_package(tpl.RUST_STD_RELEASE, tpl.RUST_STD_COMMIT)

    assert (std.ecosystem, std.version, std.license) == ("rust", "1.100.0", "MIT OR Apache-2.0")
    assert tpl.verdict(std.license) == "ok"
    assert "std" in std.name and "core" in std.name and "alloc" in std.name
    assert std.url == "https://github.com/rust-lang/rust/tree/1.100.0/library"
    assert [f.name for f in std.license_files] == ["LICENSE-APACHE", "LICENSE-MIT"]
    texts = [tpl._read(f) for f in std.license_files]
    assert texts[0].lstrip().startswith("Apache License")
    assert texts[1].startswith("Copyright (c) The Rust Project Contributors")

    text = tpl.render("0.1.0", [], [], [std])
    assert "== Rust standard library (1) ==" in text
    assert f"{std.name} 1.100.0  MIT OR Apache-2.0  {std.url}" in text
    assert f"{std.name} 1.100.0 (LICENSE-MIT)" in text


def test_a_different_rust_toolchain_stops_the_build():
    with pytest.raises(SystemExit, match=tpl.RUST_STD_RELEASE):
        tpl.std_package("1.101.0", "f" * 40)
    with pytest.raises(SystemExit, match="commit"):
        tpl.std_package(tpl.RUST_STD_RELEASE, "f" * 40)
