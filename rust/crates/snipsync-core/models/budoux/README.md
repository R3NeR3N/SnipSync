# BudouX のモデル（同梱）

日本語・中国語の文節区切りに使う BudouX のモデル。Python 版が使う PyPI の `budoux` 0.9.3 の
`budoux/models/` から、`ja.json`・`zh-hans.json`・`zh-hant.json` を手を加えずに写した。

- 著作権: Copyright 2021 Google LLC
- ライセンス: Apache License 2.0（全文は同じフォルダの `LICENSE`）
- 出典: https://github.com/google/budoux

Python 版と同じ区切りになるよう、Python 版の版を上げたら、ここも同じ版のモデルに差し替え、
`scripts/golden_subtitles.py` で正解データを書き出し直す。
