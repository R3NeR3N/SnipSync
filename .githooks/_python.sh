# pre-commit / pre-push が読み込む。使う Python を決める（.venv があればそれ、なければ PATH の python）。
ROOT=$(git rev-parse --show-toplevel)
if [ -x "$ROOT/.venv/Scripts/python.exe" ]; then
  PY="$ROOT/.venv/Scripts/python.exe"
elif [ -x "$ROOT/.venv/bin/python" ]; then
  PY="$ROOT/.venv/bin/python"
else
  PY=python
fi
cd "$ROOT" || exit 1
