"""Qt 用のテーマ。色・寸法の値は、snipsync.ui.theme（DESIGN.md の根拠つき）から使う。ここは、Qt の書き方（スタイルシート・書体）にするだけ。"""
from __future__ import annotations

from PySide6.QtGui import QFont, QFontDatabase

from snipsync.ui import theme as T

# 色・寸法は、そのまま使う
BENCH, PANEL, WELL, EDGE, RAISED = T.BENCH, T.PANEL, T.WELL, T.EDGE, T.RAISED
CHALK, DUST = T.CHALK, T.DUST
PENCIL, PENCIL_HOVER, PENCIL_INK = T.PENCIL, T.PENCIL_HOVER, T.PENCIL_INK
CUT, SPEED, KEEP, OK, WARN = T.CUT, T.SPEED, T.KEEP, T.OK, T.WARN
SPEAKERS = T.SPEAKERS
R_PANEL, R_CONTROL = T.R_PANEL, T.R_CONTROL
blend = T.blend
asset_path = T.asset_path

FONT_FILES = ("BIZUDPGothic-Regular.ttf", "BIZUDPGothic-Bold.ttf", "BIZUDGothic-Regular.ttf")
UI_NAMES = ("BIZ UDPGothic", "BIZ UDPゴシック")
MONO_NAMES = ("BIZ UDGothic", "BIZ UDゴシック")
LITERAL_NAMES = ("Consolas", "Cascadia Mono")
SIZE_BODY, SIZE_CAPTION, SIZE_TITLE = 13, 12, 15


class Fonts:
    ui = "Segoe UI"
    mono = "Consolas"
    literal = "Consolas"


def load_fonts() -> Fonts:
    """同梱のフォントを、このプロセスだけに登録して、使える書体名を決める。見つからなければ、OS の書体。"""
    for name in FONT_FILES:
        path = T.asset_path(f"assets/fonts/{name}")
        if path.exists():
            QFontDatabase.addApplicationFont(str(path))
    families = set(QFontDatabase.families())
    Fonts.ui = next((n for n in UI_NAMES if n in families), "Segoe UI")
    Fonts.mono = next((n for n in MONO_NAMES if n in families), "Consolas")
    Fonts.literal = next((n for n in LITERAL_NAMES if n in families), Fonts.mono)
    return Fonts


def app_font() -> QFont:
    f = QFont(Fonts.ui)
    f.setPixelSize(SIZE_BODY)
    return f


def qss() -> str:
    ui, mono = Fonts.ui, Fonts.literal
    return f"""
    QWidget {{ color: {CHALK}; font-family: "{ui}", "Yu Gothic UI", "Segoe UI"; font-size: {SIZE_BODY}px; }}
    #root, QMainWindow {{ background: {BENCH}; }}
    QDialog {{ background: {PANEL}; }}
    QLabel {{ background: transparent; }}
    QLabel[role="dust"], QLabel[role="caption"] {{ color: {DUST}; font-size: {SIZE_CAPTION}px; }}
    QLabel[role="title"] {{ font-size: {SIZE_TITLE}px; font-weight: bold; }}
    QLabel[role="warn"] {{ color: {WARN}; font-weight: bold; }}
    QLabel[role="mono"] {{ font-family: "{Fonts.mono}", "{mono}"; }}
    #well {{ background: {WELL}; border-radius: {R_PANEL}px; }}
    #panel {{ background: {PANEL}; border-radius: {R_PANEL}px; }}
    #sidebar {{ background: {PANEL}; border-radius: {R_PANEL}px; }}

    QPushButton {{ background: {EDGE}; border: 0; border-radius: {R_CONTROL}px; padding: 6px 12px; font-weight: bold; }}
    QPushButton:hover {{ background: {RAISED}; }}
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
    QPushButton[kind="tab"] {{ background: transparent; color: {DUST}; border-radius: 0; padding: 7px 14px;
                               border-bottom: 2px solid transparent; }}
    QPushButton[kind="tab"]:hover {{ color: {CHALK}; }}
    QPushButton[kind="tab"]:checked {{ color: {CHALK}; border-bottom: 2px solid {PENCIL}; }}

    QLineEdit, QSpinBox, QDoubleSpinBox {{ background: {WELL}; border: 1px solid {EDGE}; border-radius: {R_CONTROL}px;
                                           padding: 4px 8px; selection-background-color: {PENCIL}; selection-color: {PENCIL_INK}; }}
    QLineEdit:focus, QSpinBox:focus, QDoubleSpinBox:focus {{ border-color: {PENCIL}; }}
    QLineEdit:disabled {{ color: {EDGE}; }}
    QPlainTextEdit, QTextEdit {{ background: {WELL}; border: 1px solid {EDGE}; border-radius: {R_CONTROL}px; padding: 6px;
                                 selection-background-color: {PENCIL}; selection-color: {PENCIL_INK}; }}
    QPlainTextEdit:focus, QTextEdit:focus {{ border-color: {PENCIL}; }}
    #log {{ background: {WELL}; border: 0; border-radius: {R_PANEL}px; padding: 8px; font-family: "{mono}", "{Fonts.mono}"; font-size: {SIZE_CAPTION}px; }}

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
    QStatusBar {{ background: {BENCH}; }}
    """
