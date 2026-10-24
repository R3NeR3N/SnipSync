# ARCHITECTURE.md — 構造と処理フロー

> ディレクトリ構造と、処理パイプラインを定義する。
> 構造を変えたら必ず更新。

---

## 1. ディレクトリ構造

```
SnipSync/
├── src/
│   └── snipsync/                 # パッケージ（`python -m snipsync` で起動）
│       ├── __init__.py           # __version__（version.APP_VERSION から）
│       ├── __main__.py           # 入口（PyInstaller の起動スクリプトも、これ）
│       ├── version.py            # APP_VERSION（バージョンの唯一の定義）
│       ├── buildinfo.py          # 開発用の印（ソースの中身から計算した ID。ヘッダーに「v版 · dev ID」を出す。配布版には出ない）
│       ├── i18n.py / i18n_tips.py / i18n_gui.py  # 文言の辞書（ja / en）、簡易ヘルプの文言、Qt の画面で足した文言（i18n.py が合流させる）
│       ├── presets.py            # 設定の保存・呼び出し
│       ├── assets/               # 同梱フォント（BIZ UD ゴシック, SIL OFL）・アイコン（.ico / .png。scripts/make_icon.py で生成）
│       ├── core/                 # 画面に依存しない処理（gui を import しない）
│       │   ├── pipeline.py       # 処理全体のオーケストレーション（run_pipeline）
│       │   ├── aebin.py          # auto-editor 31.x バイナリの取得・SHA-256 検証・同梱版の解決
│       │   ├── autoeditor.py     # auto-editor コマンド組み立て / fps・長さ・解像度の取得（PyAV 代替あり）
│       │   ├── mixedlang.py      # 言語が混ざった録音: 発言のまとまりごとに、言語を判定して文字にする（「言語が混ざっている録音」の設定）
│       │   ├── gapfill.py        # 文字起こしの抜けを埋める（Whisper が飛ばした区間を、声の切れ目の短い窓で、見本文なしにやり直す）
│       │   ├── subtitles.py      # 字幕: 境界計算・文節改行・話者付与・時刻補正・Cue/SRT
│       │   ├── subtitle_edit.py  # 字幕の編集ロジック（CueEditor・話者の統合・状態の保存と復元・書き出し文字列の生成）
│       │   ├── session.py        # 編集セッション（<名前>.snipsync.json）の保存・復元。壊れたファイルは SessionError
│       │   ├── manualcuts.py     # 手動のカット・倍速を、自動の区間（chunks）に重ねる。プレビューと処理で同じものを使う
│       │   ├── timemap.py        # 編集後の時刻 ⇔ 元の動画の時刻の対応と、カット後の字幕の付け直し（Retimer・manual_retime。字幕を消すと同時にカットする機能と、本体の手動の区間の反映の土台）
│       │   ├── polish.py         # 文字起こしの清書（PC 上の LLM〔127.0.0.1 のみ〕／貼り付け用ファイル）。返事は検査して、合わない行は元のまま
│       │   ├── punctuation.py    # 句読点（見本文・語の時刻からの補い・字幕 .srt から除く）。日本語のみ
│       │   ├── speaker_cleanup.py  # 話者ラベルの自動整理の計画（小さな話者・挟まれた短い発言）
│       │   ├── transcript.py     # .txt / .md 生成・SRT 読み込み
│       │   ├── vad.py            # 音声読み込み（全トラック加算）・VAD・v1 chunks 生成
│       │   ├── audiocut.py       # chunks から字幕用のカット後音声を自前で組み立てる
│       │   ├── diarize.py        # 話者分離（sherpa-onnx・モデル取得と SHA-256 検証）
│       │   ├── models.py         # Whisper モデル登録（kotoba の alignment_heads 補正を含む）
│       │   ├── markers.py        # マーカー（FCPXML / xmeml へ挿入。Resolve 向けは .edl に書く）
│       │   ├── safexml.py        # XML を defusedxml で読む（DOCTYPE・エンティティを拒否）
│       │   ├── waveform.py       # 波形ピーク・カット統計（描画は gui/widgets/waveform.py）
│       │   ├── preview.py        # カットマップ用の計算（auto-editor の区間を取得）
│       │   ├── player.py         # 編集後の音の再生（EditedAudio・倍速変換・Player。位置は、デバイスの時計から推定する）
│       │   ├── cudalibs.py       # GPU 用の NVIDIA ライブラリ（cuBLAS・cuDNN）の取得（版・SHA-256 固定）
│       │   └── updater.py        # 本体の更新（GitHub の最新版の確認・SHA-256 照合つき取得・動作中の exe の差し替え）。モデルの更新確認は models.py
│       └── gui/                  # 画面（Qt / PySide6。core を使う。窓は一つ）
│           ├── app.py            # 起動（フォント・スタイルシートの適用、更新の自動確認）
│           ├── main_window.py    # 窓の骨組み（ツールバー・3 分割・状態欄・ログの開閉・ドラッグ＆ドロップ・終了時の確認）
│           ├── work_panel.py     # 中央の上: 波形・再生・拡大・手動のカット／倍速
│           ├── review_panel.py   # 中央の下: 字幕の表・編集欄・話者・書き出しの確認・保存
│           ├── settings_panel.py # 右: カット／字幕／書き出しの設定とプリセット
│           ├── side_panels.py    # 左のファイル一覧、下のログ
│           ├── dialogs.py        # 手動の区間の一覧・清書・更新の確認
│           ├── widgets/          # 部品（controls.py: ボタン・スイッチ・切り替え・スライダー、waveform.py: 波形）
│           ├── theme.py          # デザイントークン（色・書体・角丸・間隔）とスタイルシート（理由は DESIGN.md）
│           │   ── 画面に依存しない部分（Qt の窓を作らずに試験できる） ──
│           ├── settings.py       # 設定の値・範囲の丸め・処理への引数（SettingsModel）
│           ├── project.py        # ファイルごとの文書（FileDoc: 手動の区間・プレビュー・字幕・状態）
│           ├── document.py       # 字幕の文書（SubtitleDoc: 手動の区間の反映・保存先・セッション）
│           ├── runner.py         # 処理の実行（JobQueue = 1 本の背景スレッド・RunController）
│           ├── saver.py          # 保存（字幕・文字起こし・マーカー・タイムラインの書き直し）
│           ├── preview.py / playback.py  # カットマップの計算（待ってから再計算）と、編集後の音の再生
│           ├── export.py / update_logic.py / tasks.py / context.py / translator.py / fmt.py
├── tests/                  # pytest（subprocess / transcribe はモック）
├── build/app.spec          # PyInstaller（budoux / sherpa_onnx を collect_all、auto-editor は build/vendor、フォントは src/snipsync/assets から同梱）
├── scripts/fetch_auto_editor.py  # 同梱用の auto-editor を取得（SHA-256 検証）
├── scripts/make_icon.py    # アプリアイコンの生成（Pillow。実行時は不要）
├── pyproject.toml          # 直接依存の単一ソース
└── requirements.txt        # 再現用フルフリーズ
```

### 残っている課題
1. auto-editor は 31.7.2 に固定（`aebin.AE_VERSION`）。ライセンスキー無しではレンダリングが 3200×1800 に縮小される（タイムライン出力は無制限）。版を上げるときは SHA-256・フラグ・カット結果・NLE 出力を再検証する。

---

## 2. 構造の方針

- **依存の向きは `gui → core` だけ。** `core` は `gui`（画面）を import しない。`gui` の中も、画面に依存しない部分（`settings`・`project`・`document`・`runner`・`saver`・`preview`・`playback`）は、窓の部品を import しない。`tests/test_architecture.py` が検査する。
- **import は、パッケージの絶対パスで書く**（`from snipsync.core import vad`）。相対 import は使わない。PyInstaller と、試験の `monkeypatch`（`"snipsync.core.pipeline.xxx"`）の指定を、単純に保つため。
- **起動は `python -m snipsync`**（`pip install -e .` のあと）。PyInstaller は `src/snipsync/__main__.py` を起動スクリプトにする。起動時に静的には見つからない import（関数の中で読み込むもの）は、`build/app.spec` の `hiddenimports` に、モジュール名を足す。
- **アセットは `snipsync/assets/`。** `gui/theme.asset_path()` が、開発時は `snipsync/` の直下、EXE では `sys._MEIPASS` から探す。アセットを足したら、`build/app.spec` の `datas` と、`pyproject.toml` の `package-data` を確認する。
- **当初の目標案との違い**: `config.py`（定数の集約）は作っていない。定数は、使う側（`gui/settings.py` の `EXPORT_KEYS`、`pipeline` の出力の拡張子）にあり、共有の必要が出たら集約する。`core/` には、案の 3 モジュールのほか、画面に依存しない処理をすべて置いた。`tests/fixtures/` は作っていない。再現用のフルフリーズは、`requirements.txt` のまま。

---

## 3. 処理パイプライン（現状の実データフロー）

`pipeline.run_pipeline`。音量方式の例（VAD 方式は 0 で区間を自前生成し、以降の auto-editor 呼び出しへ v1 JSON として渡す）。

```
[入力 動画/音声]
   │ 0. （VAD 方式のみ）decode_mix → Silero VAD → v1 chunks JSON（全体を隙間なく覆う区間）
   │ 1. auto-editor でカット → NLE タイムライン（.fcpxml / .xml）またはカット済みメディア
   │      ・fcpxml は _tracks を移動して参照を書換え、音声トラック順を Resolve 向けに整列
   │      ・メディア書き出しは auto-editor のレンダリング。音声のみ入力は wav/flac/ogg/opus、それ以外は WAV
   ▼
[成果物①]
   │ 2a. chunks（auto-editor の v1 export、または VAD 区間）→ カット後音声を自前で組み立て（16kHz mono）
   │     組み立てられなければ従来どおり auto-editor で WAV を書き出す
   │ 2b. faster-whisper（単語時刻つき）。モデルは model_cache で使い回し。用語辞書は hotwords
   │ 2b'. （任意）sherpa-onnx で話者分離（カット後音声＝タイムライン基準）
   │ 2d. 字幕整形: カット境界 ∪ 文境界 ∪ 話者交代で分割 → BudouX 文節改行 → SRT
   │ 2e. 字幕の時刻補正: カット後音声の VAD（Silero）で、遅い開始・短い終わりを声の区間に合わせる（subtitles.refine_cue_times）
   ▼
[成果物② .srt]（+ 任意で .txt / .md）
   │ 4. （任意）カット点・話者交代のマーカー。Premiere / FCP は xmeml / FCPXML へ追加。
   │    Resolve は .fcpxml のマーカーを読まないので、<名前>_markers.edl に書く（字幕の保存後に、話者交代を足して書き直す）
```

### 設計上の要点
- **同期の肝**: タイムラインも字幕用音声もマーカーも**同じ chunks** から作る。以前は auto-editor を別々に3回走らせて margin / threshold を揃えていた（P-2）。
- **チャンクの正準ソース**: auto-editor は v1 JSON を**入力**として受け取れる。直接実行と同じ出力になる（31.7.2 は全形式・複数トラック・29.97fps で完全一致を実測）。FCPXML のトラック順は `_reorder_fcpxml_tracks` で Resolve 向けに整列する。
- **スレッド分離**: 処理とタイムラインの書き直しは、`JobQueue` の 1 本の背景スレッドで順に行う（同時に走らない）。画面への通知は、Qt の信号（`GuiCall`・`LogHub`）で画面のスレッドへ渡す。
- **出力先**: 既定で、保存先の中に、1 回の処理ごとの `日時_モデル名` フォルダーを作る（`gui/runner.py` が作り、pipeline には、そのフォルダーを `out_dir` として渡す）。`.fcpxml` が音声（`_tracks`）を絶対パスで参照するため、処理後に出力を移すと参照が切れる。それを避けるための決めごと。
- **停止**: `Popen` + `taskkill /F /T` で即時 kill。バッチは次のファイルへ進まない。

---

## 4. 技術的 TODO（優先度順）

1. **Whisper の言語を、画面から指定できるようにする** — いまは自動判定のみ（`language=None`）。判定を外したいときの逃げ道がない。
2. **定数の集約（`config.py`）** — `EXPORT_KEYS` などが、`gui/settings.py` と `pipeline` に分かれている。共有の必要が出たら、1 か所にまとめる。
