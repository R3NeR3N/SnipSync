"""Claude Code の hook から呼ぶ検査（.claude/settings.json が指定する）。

    python scripts/hooks/agent_check.py pre-edit    書く前: 生成物（dist/・build/ の app.spec 以外）への書き込みを止める
    python scripts/hooks/agent_check.py post-edit   書いた直後: そのファイルに ruff を当てる
    python scripts/hooks/agent_check.py stop        終える直前: リポジトリ全体に ruff、画面以外に ty（型の検査）を当てる

違反があれば終了コード 2 を返し、標準エラーの文面が AI に戻る（AI はそれを読んで直す。pre-edit では書き込み自体が止まる）。
stop は 3 回続けて通らなければ、直すのをやめて報告するよう AI に伝え、4 回目は終わらせる。
ruff の自動修正（--fix）は使わない。F401（未使用の import）の自動修正は、再エクスポートの import を消すので、
pyproject.toml の unfixable でも止めてある。
"""

from __future__ import annotations

import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MAX_ATTEMPTS = 3


def python_exe() -> str:
    for rel in (".venv/Scripts/python.exe", ".venv/bin/python"):
        candidate = ROOT / rel
        if candidate.exists():
            return str(candidate)
    return sys.executable


def ruff(*args: str) -> tuple[int, str]:
    proc = subprocess.run(
        [python_exe(), "-m", "ruff", "check", "--output-format", "concise", *args],
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    return proc.returncode, (proc.stdout + proc.stderr).strip()


def ty() -> tuple[int, str]:
    """型の検査。範囲は pyproject.toml の [tool.ty.src]。終了コードは 0 が合格、1 が指摘あり、2 以上は実行の失敗。"""
    proc = subprocess.run(
        [python_exe(), "-m", "ty", "check", "--output-format", "concise"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    return proc.returncode, (proc.stdout + proc.stderr).strip()


def read_input() -> dict:
    try:
        return json.loads(sys.stdin.buffer.read().decode("utf-8"))
    except (json.JSONDecodeError, UnicodeDecodeError, ValueError):
        return {}


GENERATED = ("dist", "build")  # 生成物の置き場。作り直すと消えるので、中を直接書き換えない（PITFALLS P-7）
TRACKED_IN_BUILD = ("build/app.spec",)


def strip_device_prefix(path: str) -> str:
    """\\\\?\\D:\\... と \\\\.\\D:\\... を D:\\... に、\\\\?\\UNC\\... を \\\\... にする（realpath も、末尾に空白のある名前などで前者を返す）。"""
    for prefix in ("\\\\?\\", "\\\\.\\"):
        if path.startswith(prefix):
            rest = path[4:]
            if rest[:1].isalpha() and rest[1:2] == ":":
                return rest
            if rest[:4].upper() == "UNC\\":
                return "\\\\" + rest[4:]
    return path


def canonical(path: str | Path) -> str:
    """実際の置き場所のパス。ローカルのドライブでは、リンク（ジャンクション）と短い名前（8.3 形式）を解く。
    ネットワークの共有（\\\\server\\share）は、文字の上で整えるだけで、ファイルシステムに触れない
    （realpath が SMB の接続を始め、利用者が書き込みを断っても、資格情報が外に出うるため）。
    abspath は、Windows では文字の上の処理（GetFullPathNameW）で、ディスクにもネットワークにも触れない。"""
    full = strip_device_prefix(os.path.abspath(path))
    if full.startswith("\\\\"):
        return full
    return strip_device_prefix(os.path.realpath(full))


def is_device_path(path: str) -> bool:
    """\\\\?\\Volume{…}\\ や \\\\?\\GLOBALROOT\\… のように、ドライブ文字でも共有でもない装置の名前で書いたパスか。
    どのドライブを指すかは、開いてみないと分からない（ネットワークに出ることもある）ので、判定しない。"""
    return path.startswith(("\\\\?\\", "\\\\.\\"))


def pre_edit(data: dict) -> int:
    """生成物への書き込みを止める。AI がうっかり書くのを防ぐためのもので、わざとの回り道（シェルのコマンドなど）は防がない。"""
    tool_input = data.get("tool_input", {})
    raw = tool_input.get("file_path") or tool_input.get("notebook_path") or ""
    if not raw:
        return 0
    target = canonical(raw)
    if is_device_path(target):
        print(f"{raw} は装置の名前で書いたパスで、生成物の置き場かどうかを判定できない。ドライブ文字の形（D:\\…）で書く。",
              file=sys.stderr)
        return 2
    try:
        rel = os.path.relpath(target, canonical(ROOT)).replace("\\", "/")
    except ValueError:
        return 0  # 別のドライブか、別の共有
    if rel == ".." or rel.startswith("../"):
        return 0  # リポジトリの外（メモや別のフォルダ）は、この検査の対象ではない
    # Windows は名前の末尾の点と空白を捨て（"dist /x" も "dist./x" も dist/ に書く）、大文字小文字を区別しない。
    # resolve() は、まだ無いフォルダの名前を直さないので、ここで同じように揃えてから比べる（normcase は Windows でだけ小文字にする）。
    parts = [part.rstrip(" .") for part in rel.split("/")]
    top = os.path.normcase(parts[0])
    exempt = {os.path.normcase(path) for path in TRACKED_IN_BUILD}
    if top in GENERATED and os.path.normcase("/".join(parts)) not in exempt:
        print(
            f"{rel} は生成物で、作り直すと消える。元を直す（ソースは src/、ビルドの設定は build/app.spec）。",
            file=sys.stderr,
        )
        return 2
    return 0


def post_edit(data: dict) -> int:
    path = Path(data.get("tool_input", {}).get("file_path", ""))
    if path.suffix != ".py" or not path.exists():
        return 0
    try:
        path.resolve().relative_to(ROOT)
    except ValueError:
        return 0
    code, out = ruff("--force-exclude", str(path))
    if code == 0:
        return 0
    if code == 1:
        print(f"ruff の違反がある。次へ進む前に直す:\n{out}", file=sys.stderr)
        return 2
    print(f"ruff を実行できなかった:\n{out}", file=sys.stderr)
    return 1


def counter_file(session_id: str) -> Path:
    safe = re.sub(r"[^A-Za-z0-9_-]", "_", session_id or "nosession")
    return Path(tempfile.gettempdir()) / f"claude-stop-snipsync-{safe}"


def python_files_changed() -> bool:
    proc = subprocess.run(
        ["git", "status", "--porcelain", "--", "*.py"],
        cwd=ROOT,
        capture_output=True,
        text=True,
        encoding="utf-8",
        errors="replace",
    )
    return bool(proc.stdout.strip())


def stop(data: dict) -> int:
    counter = counter_file(data.get("session_id", ""))
    if not python_files_changed():
        counter.unlink(missing_ok=True)
        return 0
    results = {"ruff": ruff("."), "ty": ty()}
    for name, (code, out) in results.items():
        if code not in (0, 1):
            print(f"{name} を実行できなかった:\n{out}", file=sys.stderr)
            return 1
    failed = {name: out for name, (code, out) in results.items() if code == 1}
    if not failed:
        counter.unlink(missing_ok=True)
        return 0
    out = "\n".join(f"[{name}]\n{text}" for name, text in failed.items())
    attempt = int(counter.read_text()) + 1 if counter.exists() else 1
    if attempt > MAX_ATTEMPTS:
        counter.unlink(missing_ok=True)
        return 0
    counter.write_text(str(attempt))
    if attempt < MAX_ATTEMPTS:
        print(f"終える前の検査（{'・'.join(failed)}）が通っていない（{attempt} 回目）。直してから終える:\n{out}", file=sys.stderr)
    else:
        print(
            f"{MAX_ATTEMPTS} 回目も通らない。これ以上直そうとせず、失敗の出力と状況を報告して終える:\n{out}",
            file=sys.stderr,
        )
    return 2


def main() -> int:
    # Windows では標準エラーが UTF-8 以外になり、AI に戻る文面が化けるため固定する。
    sys.stderr.reconfigure(encoding="utf-8")
    mode = sys.argv[1] if len(sys.argv) > 1 else ""
    data = read_input()
    if mode == "pre-edit":
        return pre_edit(data)
    if mode == "post-edit":
        return post_edit(data)
    if mode == "stop":
        return stop(data)
    print(f"使い方: agent_check.py post-edit|stop（受け取った値: {mode!r}）", file=sys.stderr)
    return 1


if __name__ == "__main__":
    sys.exit(main())
