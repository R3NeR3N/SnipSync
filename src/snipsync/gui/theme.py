"""SnipSync のデザイン値。どの値にも、DESIGN.md §2〜§5 に、理由が書いてある。

値を変えるときは、DESIGN.md も同時に直す。tests/test_design.py が、コントラスト比などの主張を、機械的に確かめる。
"""
from __future__ import annotations

import sys
from pathlib import Path

from PySide6.QtGui import QFont, QFontDatabase

# ── 面: 無彩色のグレー。編集ソフトと同じ系統で、素材の色味を、画面の色が邪魔しない ──
BENCH = "#2a2c30"       # 窓の地
PANEL = "#33363b"       # 設定の欄
WELL = "#1b1c1f"        # 素材やログを見せる、凹んだ面（波形・ログ・字幕の表）
EDGE = "#474b52"        # 1px の区切り線と、静止しているときの縁
RAISED = "#3d4147"      # 中立の操作部品の、マウスを重ねたとき

# ── 文字 ──
CHALK = "#efede8"       # 本文（暗い部屋で、純白より目に優しい、暖かい白）
DUST = "#a6abb3"        # 補助の文字・補足

# ── 信号の色。規則: 黄色 = 押せる・変えられるもの。ほかは、素材の意味 ──
PENCIL = "#f2c230"      # グリースペンシルの黄色: 主な操作・選んだもの・フォーカス
PENCIL_HOVER = "#ffd44f"
PENCIL_INK = "#1b1600"  # 黄色の上の文字
CUT = "#ef5a4f"         # 削除
SPEED = "#5aa9f2"       # 倍速
KEEP = "#c9ced6"        # 残る（波形）
OK = "#62cf8c"
WARN = "#f0a23a"

# 字幕の表の話者の色: 淡い色相。CUT / SPEED / PENCIL から離す
SPEAKERS = ("#7fd1b9", "#d7a6ea", "#f4b183", "#b9c98a")
SPEAKER_TINT = 0.22       # 字幕の表で、話者の色を、行の地に重ねる濃さ（本文との比は 9 以上。DESIGN.md §3.4）

# ── 形: 半径は、役割を表す。大きいものは入れ物、小さいものは操作部品、素材の帯は、角なし ──
R_PANEL = 10
R_CONTROL = 6
R_STRIP = 0

# ── 余白: 4px の格子 ──
S1, S2, S3, S4, S6 = 4, 8, 12, 16, 24

# ── 文字の大きさ（px） ──
SIZE_WORDMARK = 20
SIZE_TITLE = 15
SIZE_BODY = 13
SIZE_CAPTION = 12
SIZE_MONO = 13

# Windows は、同じフォントを、日本語の環境では「BIZ UDPゴシック」、英語の環境では「BIZ UDPGothic」と数えるので、両方の綴りで探す。
UI_NAMES = ("BIZ UDPGothic", "BIZ UDPゴシック")
MONO_NAMES = ("BIZ UDGothic", "BIZ UDゴシック")
# BIZ UD の下線「_」は、行の高さの外に描かれ、切れて空白に見える。ファイル名・保存先・ログは、下線が命なので、
# その表示だけ、OS 標準で下線が出る等幅体にする。
LITERAL_NAMES = ("Consolas", "Cascadia Mono")
FALLBACK_UI = "Segoe UI"
FALLBACK_MONO = "Consolas"
FONT_FILES = ("BIZUDPGothic-Regular.ttf", "BIZUDPGothic-Bold.ttf", "BIZUDGothic-Regular.ttf")


def asset_path(rel: str) -> Path:
    """同梱のファイルの場所（ソースからも、PyInstaller の EXE の中からも）。"""
    try:
        base = Path(sys._MEIPASS)  # type: ignore[attr-defined]
    except AttributeError:
        base = Path(__file__).resolve().parent.parent   # snipsync/（assets/ がある）
    return base / rel


def contrast(fg: str, bg: str) -> float:
    """WCAG 2.x のコントラスト比（#rrggbb 同士）。"""
    def lum(c: str) -> float:
        rgb = [int(c[i:i + 2], 16) / 255 for i in (1, 3, 5)]
        lin = [v / 12.92 if v <= 0.03928 else ((v + 0.055) / 1.055) ** 2.4 for v in rgb]
        return 0.2126 * lin[0] + 0.7152 * lin[1] + 0.0722 * lin[2]
    a, b = lum(fg), lum(bg)
    hi, lo = max(a, b), min(a, b)
    return (hi + 0.05) / (lo + 0.05)


def blend(fg: str, bg: str, alpha: float) -> str:
    """bg の上に、fg を、alpha の濃さで重ねた色（#rrggbb）。"""
    f = [int(fg[i:i + 2], 16) for i in (1, 3, 5)]
    b = [int(bg[i:i + 2], 16) for i in (1, 3, 5)]
    return "#" + "".join(f"{round(x * alpha + y * (1 - alpha)):02x}" for x, y in zip(f, b, strict=True))


SELECT = blend(PENCIL, WELL, 0.42)      # 選んでいる字幕の行の地（CHALK との比 5 以上）。左の黄色い線と太字も付けるので、フォーカスが外れても分かる


class Fonts:
    ui = FALLBACK_UI
    mono = FALLBACK_MONO
    literal = FALLBACK_MONO


def load_fonts() -> type[Fonts]:
    """同梱のフォントを、このプロセスだけに登録して、使える書体名を決める。見つからなければ、OS の書体。"""
    for name in FONT_FILES:
        path = asset_path(f"assets/fonts/{name}")
        if path.exists():
            QFontDatabase.addApplicationFont(str(path))
    families = set(QFontDatabase.families())
    Fonts.ui = next((n for n in UI_NAMES if n in families), FALLBACK_UI)
    Fonts.mono = next((n for n in MONO_NAMES if n in families), FALLBACK_MONO)
    Fonts.literal = next((n for n in LITERAL_NAMES if n in families), Fonts.mono)
    return Fonts


def app_font() -> QFont:
    f = QFont(Fonts.ui)
    f.setPixelSize(SIZE_BODY)
    return f


def qss() -> str:
    ui, mono, literal = Fonts.ui, Fonts.mono, Fonts.literal
    return f"""
    QWidget {{ color: {CHALK}; font-family: "{ui}", "Yu Gothic UI", "Segoe UI"; font-size: {SIZE_BODY}px; }}
    #root, QMainWindow {{ background: {BENCH}; }}
    QDialog {{ background: {PANEL}; }}
    QLabel {{ background: transparent; }}
    QLabel[role="dust"], QLabel[role="caption"] {{ color: {DUST}; font-size: {SIZE_CAPTION}px; }}
    QLabel[role="title"] {{ font-size: {SIZE_TITLE}px; font-weight: bold; }}
    QLabel[role="warn"] {{ color: {WARN}; font-weight: bold; }}
    QLabel[role="mono"] {{ font-family: "{mono}", "{FALLBACK_MONO}"; }}
    QLabel[role="literal"] {{ font-family: "{literal}", "{FALLBACK_MONO}"; }}
    QLabel[role="keycap"] {{ background: {WELL}; border: 1px solid {EDGE}; border-radius: {R_CONTROL}px; padding: 2px 8px; font-family: "{mono}", "{FALLBACK_MONO}"; }}
    #well {{ background: {WELL}; border-radius: {R_PANEL}px; }}
    #panel {{ background: {PANEL}; border-radius: {R_PANEL}px; }}
    #sidebar {{ background: {PANEL}; border-radius: {R_PANEL}px; }}

    QPushButton {{ background: {EDGE}; border: 0; border-radius: {R_CONTROL}px; padding: 6px 12px; font-weight: bold; }}
    QPushButton:hover {{ background: {RAISED}; }}
    QScrollArea, QScrollArea > QWidget > QWidget {{ background: transparent; }}
    QPushButton:disabled {{ background: transparent; color: {EDGE}; border: 1px solid {EDGE}; }}
    QPushButton[kind="primary"] {{ background: {PENCIL}; color: {PENCIL_INK}; padding: 9px 28px; }}
    QPushButton[kind="primary"]:hover {{ background: {PENCIL_HOVER}; }}
    QPushButton[kind="primary"]:disabled {{ background: {EDGE}; color: {DUST}; border: 0; }}
    QPushButton[kind="danger"] {{ background: transparent; color: {CUT}; border: 1px solid {CUT}; }}
    QPushButton[kind="danger"]:hover {{ background: {blend(CUT, PANEL, 0.18)}; }}
    QPushButton[kind="danger"]:disabled {{ color: {EDGE}; border-color: {EDGE}; }}
    QPushButton[kind="ghost"] {{ background: transparent; color: {DUST}; }}
    QPushButton[kind="ghost"]:hover {{ background: {RAISED}; color: {CHALK}; }}
    QPushButton[kind="ghost"]:disabled {{ color: {EDGE}; border: 0; }}
    QPushButton[kind="seg"] {{ background: {WELL}; padding: 5px 14px; border-radius: 0; }}
    QPushButton[kind="seg"][pos="first"] {{ border-top-left-radius: {R_CONTROL}px; border-bottom-left-radius: {R_CONTROL}px; }}
    QPushButton[kind="seg"][pos="only"] {{ border-radius: {R_CONTROL}px; }}
    QPushButton[kind="seg"][pos="last"] {{ border-top-right-radius: {R_CONTROL}px; border-bottom-right-radius: {R_CONTROL}px; }}
    QPushButton[kind="seg"]:hover {{ background: {RAISED}; }}
    QPushButton[kind="seg"]:checked {{ background: {PENCIL}; color: {PENCIL_INK}; }}
    QPushButton[kind="seg"]:disabled {{ background: {WELL}; color: {EDGE}; border: 0; }}

    QLineEdit, QSpinBox, QDoubleSpinBox {{ background: {WELL}; border: 1px solid {EDGE}; border-radius: {R_CONTROL}px;
                                           padding: 4px 8px; selection-background-color: {PENCIL}; selection-color: {PENCIL_INK}; }}
    QLineEdit:focus, QSpinBox:focus, QDoubleSpinBox:focus {{ border-color: {PENCIL}; }}
    QLineEdit:disabled {{ color: {EDGE}; }}
    QPlainTextEdit, QTextEdit {{ background: {WELL}; border: 1px solid {EDGE}; border-radius: {R_CONTROL}px; padding: 6px;
                                 selection-background-color: {PENCIL}; selection-color: {PENCIL_INK}; }}
    QPlainTextEdit:focus, QTextEdit:focus {{ border-color: {PENCIL}; }}
    #log {{ background: {WELL}; border: 0; border-radius: {R_PANEL}px; padding: 8px; font-family: "{literal}", "{FALLBACK_MONO}"; font-size: {SIZE_CAPTION}px; }}

    QComboBox {{ background: {WELL}; border: 1px solid {EDGE}; border-radius: {R_CONTROL}px; padding: 4px 10px; min-height: 20px; }}
    QComboBox:hover {{ border-color: {DUST}; }}
    QComboBox:focus {{ border-color: {PENCIL}; }}
    QComboBox:disabled {{ color: {EDGE}; }}
    QComboBox::drop-down {{ border: 0; width: 22px; }}
    QComboBox QAbstractItemView {{ background: {WELL}; border: 1px solid {EDGE}; selection-background-color: {blend(PENCIL, WELL, 0.28)};
                                   selection-color: {CHALK}; outline: 0; }}

    QSlider::groove:horizontal {{ height: 4px; background: {EDGE}; border-radius: 2px; }}
    QSlider::sub-page:horizontal {{ background: {PENCIL}; border-radius: 2px; }}
    QSlider::handle:horizontal {{ background: {PENCIL}; width: 14px; height: 14px; margin: -5px 0; border-radius: 7px; }}
    QSlider::handle:horizontal:hover {{ background: {PENCIL_HOVER}; }}
    QSlider::groove:horizontal:disabled, QSlider::sub-page:horizontal:disabled {{ background: {EDGE}; }}
    QSlider::handle:horizontal:disabled {{ background: {DUST}; }}

    QProgressBar {{ background: {EDGE}; border: 0; max-height: 4px; min-height: 4px; }}
    QProgressBar::chunk {{ background: {PENCIL}; }}

    QSplitter::handle {{ background: {BENCH}; }}
    QSplitter::handle:hover {{ background: {EDGE}; }}
    QSplitter::handle:horizontal {{ width: 8px; }}
    QSplitter::handle:vertical {{ height: 8px; }}
    QScrollArea {{ border: 0; background: transparent; }}

    QScrollBar:vertical {{ background: transparent; width: 12px; margin: 2px; }}
    QScrollBar::handle:vertical {{ background: {EDGE}; border-radius: 4px; min-height: 28px; }}
    QScrollBar::handle:vertical:hover {{ background: {DUST}; }}
    QScrollBar:horizontal {{ background: transparent; height: 12px; margin: 2px; }}
    QScrollBar::handle:horizontal {{ background: {EDGE}; border-radius: 4px; min-width: 28px; }}
    QScrollBar::handle:horizontal:hover {{ background: {DUST}; }}
    QScrollBar::add-line, QScrollBar::sub-line, QScrollBar::add-page, QScrollBar::sub-page {{ height: 0; width: 0; background: none; }}

    QTableView, QListView {{ background: {WELL}; border: 0; border-radius: {R_PANEL}px; gridline-color: transparent; outline: 0;
                             selection-background-color: {blend(PENCIL, WELL, 0.28)}; selection-color: {CHALK}; }}
    QTableView::item {{ padding: 4px 8px; border: 0; }}
    QHeaderView::section {{ background: {PANEL}; color: {DUST}; border: 0; padding: 6px 10px; font-weight: bold; }}
    QTableCornerButton::section {{ background: {PANEL}; border: 0; }}

    QCheckBox {{ spacing: 8px; }}
    QCheckBox::indicator {{ width: 16px; height: 16px; border-radius: 4px; border: 1px solid {EDGE}; background: {WELL}; }}
    QCheckBox::indicator:checked {{ background: {PENCIL}; border-color: {PENCIL}; }}
    QCheckBox:disabled {{ color: {EDGE}; }}

    QToolTip {{ background: {RAISED}; color: {CHALK}; border: 1px solid {EDGE}; padding: 6px 8px; }}
    QMenu {{ background: {PANEL}; border: 1px solid {EDGE}; padding: 4px; }}
    QMenu::item {{ padding: 6px 18px; border-radius: 4px; }}
    QMenu::item:selected {{ background: {RAISED}; }}
    QMenu::item:disabled {{ color: {EDGE}; }}
    QMenu::separator {{ height: 1px; background: {EDGE}; margin: 4px 8px; }}
    QMessageBox {{ background: {PANEL}; }}
    """
