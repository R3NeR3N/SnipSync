"""過去に踏んだ失敗を、文章の注意書きではなく検査で止める試験。

PITFALLS.md の「検査にしたもの」の表が、ここのテスト名を指す。
"""
import ast
import re
import subprocess
from pathlib import Path

import pytest

ROOT = Path(__file__).resolve().parent.parent
PKG = ROOT / "src" / "snipsync"
JAPANESE = re.compile("[぀-ヿ一-鿿]")

# 画面のコードに日本語をそのまま書いてよい所。どれも、言語を切り替えても変わってはいけない文字列。
JAPANESE_ALLOWED_IN_GUI = {
    ("theme.py", "BIZ UDPゴシック"),   # フォントの名前
    ("theme.py", "BIZ UDゴシック"),
    ("translator.py", "日本語"),        # 言語の選択肢は、その言語自身の名前で出す
    ("update_logic.py", "## 日本語"),   # 更新の説明（リリースノート）から日本語の節を探す見出し
}


def _docstring_ids(tree):
    ids = set()
    for node in ast.walk(tree):
        if isinstance(node, (ast.Module, ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)) and node.body:
            first = node.body[0]
            if isinstance(first, ast.Expr) and isinstance(first.value, ast.Constant):
                ids.add(id(first.value))
    return ids


def test_gui_strings_go_through_i18n():
    """画面の文言は i18n を通す。直書きすると、言語を切り替えても英語にならない（PITFALLS P-1）。"""
    files = sorted(f for f in (PKG / "gui").glob("*.py") if not f.name.startswith("i18n"))
    assert files
    found = set()
    for f in files:
        tree = ast.parse(f.read_text(encoding="utf-8"))
        docs = _docstring_ids(tree)
        for node in ast.walk(tree):
            if (isinstance(node, ast.Constant) and isinstance(node.value, str)
                    and id(node) not in docs and JAPANESE.search(node.value)):
                found.add((f.name, node.value))
    assert found - JAPANESE_ALLOWED_IN_GUI == set(), "i18n にキーを足し、tr() で引く"


def _is_true(node):
    return isinstance(node, ast.Constant) and node.value is True


def test_subprocess_text_mode_always_names_utf8_and_replace():
    """文字列で受け取る subprocess は encoding="utf-8" と errors="replace" を付ける。
    付けないと、Windows の既定（cp932）で日本語のログやパスが化けるか、例外で落ちる（PITFALLS P-6）。"""
    files = sorted([*PKG.rglob("*.py"), *(ROOT / "scripts").rglob("*.py")])
    assert files
    bad = []
    for f in files:
        for node in ast.walk(ast.parse(f.read_text(encoding="utf-8"))):
            if not (isinstance(node, ast.Call) and isinstance(node.func, ast.Attribute)
                    and isinstance(node.func.value, ast.Name) and node.func.value.id == "subprocess"
                    and node.func.attr in {"run", "Popen", "check_output", "call", "check_call"}):
                continue
            kw = {k.arg: k.value for k in node.keywords if k.arg}
            if not (_is_true(kw.get("text")) or _is_true(kw.get("universal_newlines"))):
                continue
            enc, err = kw.get("encoding"), kw.get("errors")
            if not (isinstance(enc, ast.Constant) and enc.value == "utf-8"
                    and isinstance(err, ast.Constant) and err.value == "replace"):
                bad.append(f"{f.relative_to(ROOT)}:{node.lineno}")
    assert not bad, bad


def test_build_settings_are_tracked_not_ignored():
    """build/ は生成物の置き場だが、PyInstaller の設定 app.spec は git に入れる。
    以前は .gitignore の build/ が app.spec まで外し、手元では動くのに CI がビルドできなかった（PITFALLS 2026-10-03）。"""
    probe = subprocess.run(["git", "rev-parse", "--is-inside-work-tree"], cwd=ROOT,
                           capture_output=True)
    if probe.returncode != 0:
        pytest.skip("git の作業ツリーではない")
    ignored = subprocess.run(["git", "check-ignore", "-q", "build/app.spec"], cwd=ROOT)
    assert ignored.returncode == 1, ".gitignore が build/app.spec を外している"
