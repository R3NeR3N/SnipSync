"""文言の切り替え。言語が変わると changed を出すので、画面の各部は、それを受けて文言を付け直す。"""
from __future__ import annotations

from PySide6.QtCore import QObject, Signal

from snipsync.i18n import I18N

LANGS = {"ja": "日本語", "en": "English"}


class Translator(QObject):
    changed = Signal()

    def __init__(self, lang: str = "ja"):
        super().__init__()
        self._lang = lang if lang in I18N else "ja"

    @property
    def lang(self) -> str:
        return self._lang

    def set_lang(self, lang: str) -> None:
        if lang in I18N and lang != self._lang:
            self._lang = lang
            self.changed.emit()

    def __call__(self, key: str, *args) -> str:
        s = I18N[self._lang].get(key, key)
        return s.format(*args) if args else s

    def options(self, key: str) -> dict:
        """選択肢の一覧（キー -> 表示名）。例: model_options。"""
        value = I18N[self._lang].get(key, {})
        return dict(value) if isinstance(value, dict) else {}
