# -*- mode: python ; coding: utf-8 -*-
# SnipSync - PyInstaller Spec File
# --onefile モード: FFmpeg内蔵の auto-editor.exe と faster-whisper をバンドル
# 事前に `python scripts/fetch_auto_editor.py` で auto-editor を build/vendor/ へ取得しておく（SHA-256 検証つき）。

import os
import subprocess
import sys
import sysconfig
from pathlib import Path
from PyInstaller.utils.hooks import collect_all

# ── パス定義
WORK_DIR = Path(SPECPATH).parent.resolve()
# いま PyInstaller を動かしているインタプリタの site-packages を使う（.venv / venv / CI のどれでも動く）。
SITE     = Path(sysconfig.get_paths()['purelib'])
# auto-editor は PyPI の版が古い（29.3.1 止まり）ため、公式リリースを固定版で取得して同梱する。
AE_BIN   = WORK_DIR / 'build' / 'vendor' / 'auto-editor.exe'

if not AE_BIN.exists():
    raise SystemExit(f"auto-editor が見つかりません: {AE_BIN}\n先に `python scripts/fetch_auto_editor.py` を実行してください。")

# ── 開発用の印（読み込んだ EXE が最新のソースからかを、ヘッダーの ID で確かめる）。GitHub Actions の配布版には入れない。
subprocess.run([sys.executable, str(WORK_DIR / 'scripts' / 'dev_stamp.py'), '--local'], check=False)
STAMP = WORK_DIR / 'src' / 'snipsync' / 'build_info.py'

# ── 依存関係の収集 (faster-whisper)
fw_datas, fw_binaries, fw_hiddenimports = collect_all('faster_whisper')
ct_datas, ct_binaries, ct_hiddenimports = collect_all('ctranslate2')
tk_datas, tk_binaries, tk_hiddenimports = collect_all('tokenizers')
av_datas, av_binaries, av_hiddenimports = collect_all('av')
tr_datas, tr_binaries, tr_hiddenimports = collect_all('transformers')
# 日本語字幕の文節改行（BudouX のモデル JSON）と話者分離（sherpa-onnx のネイティブ DLL）
bx_datas, bx_binaries, bx_hiddenimports = collect_all('budoux')
sh_datas, sh_binaries, sh_hiddenimports = collect_all('sherpa_onnx')
# 編集後の音の再生（PortAudio の DLL は _sounddevice_data に入っている）
sd_datas, sd_binaries, sd_hiddenimports = collect_all('sounddevice')
sdd_datas, sdd_binaries, sdd_hiddenimports = collect_all('_sounddevice_data')

all_datas = [
    # 同梱フォント（BIZ UD ゴシック, SIL OFL）とアイコン。gui.theme.asset_path() が sys._MEIPASS/assets/fonts から読む。
    (str(WORK_DIR / 'src' / 'snipsync' / 'assets'), 'assets'),
] + fw_datas + ct_datas + tk_datas + av_datas + tr_datas + bx_datas + sh_datas + sd_datas + sdd_datas

all_binaries = [
    (str(AE_BIN), '.'),
] + fw_binaries + ct_binaries + tk_binaries + av_binaries + tr_binaries + bx_binaries + sh_binaries + sd_binaries + sdd_binaries

# src/snipsync の全モジュールを、ソースの置き場から作る（追加しても、ここを直さずに済む）
_PKG = WORK_DIR / 'src'
SNIPSYNC_MODULES = sorted(
    '.'.join(p.relative_to(_PKG).with_suffix('').parts).removesuffix('.__init__')
    for p in (_PKG / 'snipsync').rglob('*.py')
    if p.stem not in ('build_info', '__main__')
)

all_hiddenimports = [
    'packaging',
    'packaging.version',
    'packaging.specifiers',
    'packaging.requirements',
    'filelock',
    'fsspec',
    'huggingface_hub',
    'tqdm',
    'numpy',
    # 起動時に静的には見つからない（関数内で読み込む）ものを含め、パッケージの全モジュールを明示する
] + SNIPSYNC_MODULES + (['snipsync.build_info'] if STAMP.exists() and not os.environ.get('GITHUB_ACTIONS') else []) + (fw_hiddenimports + ct_hiddenimports + tk_hiddenimports + av_hiddenimports + tr_hiddenimports
      + bx_hiddenimports + sh_hiddenimports + sd_hiddenimports + sdd_hiddenimports)

a = Analysis(
    [str(WORK_DIR / 'src' / 'snipsync' / '__main__.py')],
    pathex=[str(WORK_DIR / 'src')],
    binaries=all_binaries,
    datas=all_datas,
    hiddenimports=list(set(all_hiddenimports)), # 重複排除
    hookspath=[str(WORK_DIR / 'build' / 'build_hooks')],
    hooksconfig={},
    runtime_hooks=[],
    # 画面は Qt（QtCore / QtGui / QtWidgets）だけを使う。Tk と、使わない Qt の部品は入れない（大きさと起動時間のため）
    excludes=['tkinter', '_tkinter', 'customtkinter', 'tkinterdnd2',
              'PySide6.QtNetwork', 'PySide6.QtQml', 'PySide6.QtQuick', 'PySide6.QtPdf', 'PySide6.QtSvg',
              'PySide6.QtOpenGL', 'PySide6.QtDBus', 'PySide6.QtConcurrent', 'PySide6.QtTest'],
    noarchive=False,
    optimize=0,
)

pyz = PYZ(a.pure)

exe = EXE(
    pyz,
    a.scripts,
    a.binaries,
    a.datas,
    [],
    name='SnipSync',
    icon=str(WORK_DIR / 'src' / 'snipsync' / 'assets' / 'icon' / 'snipsync.ico'),     # エクスプローラー・タスクバーのアイコン
    debug=False,
    bootloader_ignore_signals=False,
    strip=False,
    upx=True,
    upx_exclude=[],
    runtime_tmpdir=None,
    console=False,          # GUIアプリなのでコンソール非表示
    disable_windowed_traceback=False,
    argv_emulation=False,
    target_arch=None,
    codesign_identity=None,
    entitlements_file=None,
)
