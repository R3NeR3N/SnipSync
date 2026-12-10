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
