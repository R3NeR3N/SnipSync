"""設定の欄（カット・字幕・書き出し・プリセット）。設定モデル（SettingsModel）と、双方向に結びつく。"""
from __future__ import annotations

import os
from pathlib import Path

from PySide6.QtCore import Qt, Signal
from PySide6.QtWidgets import (
    QComboBox,
    QFileDialog,
    QHBoxLayout,
    QInputDialog,
    QLineEdit,
    QScrollArea,
    QStackedWidget,
    QVBoxLayout,
    QWidget,
)

from snipsync.core import cudalibs
from snipsync.core.models import model_folder, models_dir
from snipsync.gui import theme as T
from snipsync.gui.settings import LANGUAGE_FIXED_MODELS, LANGUAGES, SPEAKER_COUNTS
from snipsync.gui.widgets.controls import (
    Field,
    Segmented,
    SliderRow,
    Switch,
    button,
    label,
)
from snipsync.presets import delete_preset, load_store, save_store, upsert_preset


def open_nearest(target: Path, fallback: Path) -> None:
    """フォルダを開く。まだ無ければ、いちばん近い既存のフォルダ。"""
    if not target.exists():
        target = next((q for q in target.parents if q.exists()), None)
        if target is None or target == Path(target.anchor):
            target = fallback
            target.mkdir(parents=True, exist_ok=True)
    os.startfile(str(target))


class SettingsPanel(QWidget):
    presetApplied = Signal(str)

    def __init__(self, tr, model, log):
        super().__init__()
        self.tr_, self.model, self.log = tr, model, log
        self._texts: list = []             # (設定する関数, 文言のキー, 引数): 言語を切り替えたときに、文言を付け直す
        self._tips: list = []              # (部品, キー)
        self._fields: list = []            # (項目, 見出しのキー, 補足のキー)
        self._building = True
        root = QVBoxLayout(self)
        root.setContentsMargins(0, 0, 0, 0)
        root.setSpacing(8)
        root.addLayout(self._preset_row())
        self.tabs = Segmented(self._tab_options())
        self.tabs.changed.connect(lambda k: self.stack.setCurrentIndex(("cut", "subs", "export").index(k)))
        root.addWidget(self.tabs)
        self.stack = QStackedWidget()
        for build in (self._tab_cut, self._tab_subs, self._tab_export):
            page = QWidget()
            lay = QVBoxLayout(page)
            lay.setContentsMargins(0, 4, 0, 0)
            lay.setSpacing(16)
            build(lay)
            lay.addStretch(1)
            self.stack.addWidget(page)
        scroll = QScrollArea()
        scroll.setWidgetResizable(True)
        scroll.setFrameShape(QScrollArea.NoFrame)
        scroll.setStyleSheet("QScrollArea, QScrollArea > QWidget > QWidget { background: transparent; }")
        scroll.setWidget(self.stack)
        scroll.setHorizontalScrollBarPolicy(Qt.ScrollBarAlwaysOff)
        root.addWidget(scroll, 1)
        self._building = False
        self.model.changed.connect(lambda _n: self.sync())
        self.sync()
        self.relabel()

    # ── 小物 ──
    @staticmethod
    def _narrow(combo: QComboBox) -> None:
        """選択肢の一番長い文字列に、幅を合わせない（欄の幅より広がって、右が切れるため）。"""
        combo.setSizeAdjustPolicy(QComboBox.AdjustToMinimumContentsLengthWithIcon)
        combo.setMinimumContentsLength(8)
    def _t(self, widget_setter, key: str, *args):
        self._texts.append((widget_setter, key, args))
        widget_setter(self.tr_(key, *args))

    def _tip(self, widget, key: str):
        self._tips.append((widget, key))
        widget.setToolTip(self.tr_(key))

    def _field(self, title_key, body, cap_key=None, tip=None):
        f = Field(self.tr_(title_key) if title_key else "", body, self.tr_(cap_key) if cap_key else None)
        self._fields.append((f, title_key, cap_key))
        if tip:
            self._tip(f, tip)
        return f

    def _tab_options(self) -> dict:
        return {"cut": self.tr_("tab_cut"), "subs": self.tr_("tab_subs"), "export": self.tr_("tab_export")}

    # ── プリセット ──
    def _preset_row(self):
        row = QHBoxLayout()
        row.setSpacing(6)
        self.preset_lbl = label("", "dust")
        row.addWidget(self.preset_lbl)
        self.preset_combo = QComboBox()
        self._narrow(self.preset_combo)
        self.preset_combo.setMinimumWidth(120)
        self.preset_combo.activated.connect(self._on_preset_select)
        row.addWidget(self.preset_combo, 1)
        self.btn_preset_save = button("", "")
        self.btn_preset_save.clicked.connect(self._on_preset_save)
        self.btn_preset_delete = button("", "ghost")
        self.btn_preset_delete.clicked.connect(self._on_preset_delete)
        row.addWidget(self.btn_preset_save)
        row.addWidget(self.btn_preset_delete)
        self._tip(self.preset_combo, "tip_preset")
        self._tip(self.btn_preset_save, "tip_preset_save")
        self._tip(self.btn_preset_delete, "tip_preset_delete")
        return row

    def _update_preset_menu(self) -> None:
        presets = load_store().get("presets", {})
        none = self.tr_("preset_none")
        current = self.preset_combo.currentText()
        self.preset_combo.blockSignals(True)
        self.preset_combo.clear()
        self.preset_combo.addItems([none, *presets])
        idx = self.preset_combo.findText(current)
        self.preset_combo.setCurrentIndex(idx if idx >= 0 else 0)
        self.preset_combo.blockSignals(False)

    def _on_preset_select(self, index: int) -> None:
        name = self.preset_combo.itemText(index)
        presets = load_store().get("presets", {})
        if name in presets:
            self.model.apply_dict(presets[name])
            self.presetApplied.emit(name)

    def _on_preset_save(self) -> None:
        name, ok = QInputDialog.getText(self, self.tr_("preset_save"), self.tr_("preset_name_prompt"))
        name = (name or "").strip()
        if not ok or not name:
            return
        store = load_store()
        upsert_preset(store, name, self.model.to_dict())
        save_store(store)
        self.log(self.tr_("log_preset_saved", name), "success")
        self._update_preset_menu()
        self.preset_combo.setCurrentIndex(self.preset_combo.findText(name))

    def _on_preset_delete(self) -> None:
        name = self.preset_combo.currentText()
        store = load_store()
        if name in store.get("presets", {}):
            delete_preset(store, name)
            save_store(store)
            self.log(self.tr_("log_preset_deleted", name), "muted")
        self._update_preset_menu()

    # ── カット ──
    def _tab_cut(self, lay):
        self.method = Segmented(self.tr_.options("method_options"))
        self.method.changed.connect(lambda k: self.model.set(cut_mode=k))
        lay.addWidget(self._field("f_method", self.method, "cap_method", "tip_method"))

        row = QWidget()
        rl = QHBoxLayout(row)
        rl.setContentsMargins(0, 0, 0, 0)
        self.silence = Segmented(self.tr_.options("silence_options"))
        self.silence.changed.connect(lambda k: self.model.set(silence=k))
        rl.addWidget(self.silence)
        self.speed_prefix = label("", "dust")
        rl.addWidget(self.speed_prefix)
        self.speed_edit = QLineEdit()
        self.speed_edit.setFixedWidth(56)
        self.speed_edit.setAlignment(Qt.AlignCenter)
        self.speed_edit.editingFinished.connect(self._commit_speed)
        rl.addWidget(self.speed_edit)
        rl.addStretch(1)
        lay.addWidget(self._field("f_silence", row, "cap_silence", "tip_silence"))

        self.threshold = SliderRow(0.0, 50.0, 100, lambda v: f"{v:.1f} {self.tr_('unit_pct')}")
        self.threshold.valueChanged.connect(lambda v: self.model.set(threshold=round(v, 1)))
        lay.addWidget(self._field("f_threshold", self.threshold, "cap_threshold", "tip_threshold"))
        self.margin = SliderRow(0.0, 2.0, 40, lambda v: f"{v:.2f} {self.tr_('unit_sec')}")
        self.margin.valueChanged.connect(lambda v: self.model.set(margin=round(v, 2)))
        lay.addWidget(self._field("f_margin", self.margin, "cap_margin", "tip_margin"))

    def _commit_speed(self) -> None:
        try:
            self.model.set(speed=float(self.speed_edit.text()))
        except ValueError:
            pass
        self.speed_edit.setText(f"{self.model.speed:g}")

    # ── 字幕 ──
    def _tab_subs(self, lay):
        self.srt = Switch()
        self.srt.toggled.connect(lambda v: self.model.set(srt=v))
        lay.addWidget(self._field(None, self.srt, None, "tip_srt"))
        self._texts.append((self.srt.setText, "f_srt", ()))

        row = QWidget()
        rl = QHBoxLayout(row)
        rl.setContentsMargins(0, 0, 0, 0)
        self.model_combo = QComboBox()
        self._narrow(self.model_combo)
        self.model_combo.activated.connect(self._on_model)
        rl.addWidget(self.model_combo, 1)
        self.btn_model_folder = button("", "")
        self.btn_model_folder.clicked.connect(lambda: open_nearest(model_folder(self.model.model), models_dir()))
        rl.addWidget(self.btn_model_folder)
        self._tip(self.btn_model_folder, "tip_model_folder")
        lay.addWidget(self._field("f_model", row, "cap_model", "tip_model"))

        self.language_combo = QComboBox()
        self._narrow(self.language_combo)
        self.language_combo.activated.connect(lambda i: self.model.set(language=self.language_combo.itemData(i)))
        lay.addWidget(self._field("f_language", self.language_combo, "cap_language", "tip_language"))

        self.multilingual = Switch()
        self.multilingual.toggled.connect(lambda v: self.model.set(multilingual=v))
        lay.addWidget(self._field(None, self.multilingual, "cap_multilingual", "tip_multilingual"))
        self._texts.append((self.multilingual.setText, "f_multilingual", ()))

        row = QWidget()
        rl = QHBoxLayout(row)
        rl.setContentsMargins(0, 0, 0, 0)
        self.gpu = Switch()
        self.gpu.toggled.connect(lambda v: self.model.set(gpu=v))
        rl.addWidget(self.gpu)
        self._texts.append((self.gpu.setText, "f_gpu", ()))
        self.btn_gpu_folder = button("", "ghost")
        self.btn_gpu_folder.clicked.connect(lambda: open_nearest(cudalibs.cuda_dir(), cudalibs.cuda_dir().parent))
        rl.addWidget(self.btn_gpu_folder)
        self._tip(self.btn_gpu_folder, "tip_gpu_folder")
        rl.addStretch(1)
        self.gpu_field = self._field(None, row, "gpu_cap_none", "tip_gpu")
        lay.addWidget(self.gpu_field)

        self.hotwords = QLineEdit()
        self.hotwords.editingFinished.connect(lambda: self.model.set(hotwords=self.hotwords.text()))
        lay.addWidget(self._field("f_glossary", self.hotwords, None, "tip_glossary"))

        self.review = Switch()
        self.review.toggled.connect(lambda v: self.model.set(review=v))
        lay.addWidget(self._field(None, self.review, "cap_review", "tip_review"))
        self._texts.append((self.review.setText, "f_review", ()))

        self.snap = Switch()
        self.snap.toggled.connect(lambda v: self.model.set(snap_srt=v))
        lay.addWidget(self._field(None, self.snap, "cap_snap", "tip_snap"))
        self._texts.append((self.snap.setText, "f_snap", ()))

        self.chars = SliderRow(0, 40, 40, lambda v: self.tr_("chars_off") if int(v) == 0 else f"{int(v)} {self.tr_('unit_chars')}")
        self.chars.valueChanged.connect(lambda v: self.model.set(line_chars=int(v)))
        lay.addWidget(self._field("f_chars", self.chars, "cap_chars", "tip_chars"))

        row = QWidget()
        rl = QHBoxLayout(row)
        rl.setContentsMargins(0, 0, 0, 0)
        self.diarize = Switch()
        self.diarize.toggled.connect(lambda v: self.model.set(diarize=v))
        rl.addWidget(self.diarize)
        self._texts.append((self.diarize.setText, "f_speakers", ()))
        self.speakers_lbl = label("", "dust")
        rl.addWidget(self.speakers_lbl)
        self.speakers_combo = QComboBox()
        self._narrow(self.speakers_combo)
        self.speakers_combo.activated.connect(self._on_speakers)
        rl.addWidget(self.speakers_combo)
        rl.addStretch(1)
        lay.addWidget(self._field(None, row, "cap_speakers", "tip_speakers"))

    def _on_model(self, index: int) -> None:
        self.model.set(model=self.model_combo.itemData(index))

    def _on_speakers(self, index: int) -> None:
        self.model.set(speakers=self.speakers_combo.itemData(index))

    # ── 書き出し ──
    def _tab_export(self, lay):
        self.export = Segmented(self.tr_.options("export_options"), vertical=True)
        self.export.changed.connect(lambda k: self.model.set(export=k))
        lay.addWidget(self._field("f_export", self.export, "cap_export_resolve", "tip_export"))
        self.export_field = lay.itemAt(lay.count() - 1).widget()

        col = QWidget()
        cl = QVBoxLayout(col)
        cl.setContentsMargins(0, 0, 0, 0)
        row = QHBoxLayout()
        self.folder_lbl = label("", "literal")
        self.folder_lbl.setWordWrap(True)
        row.addWidget(self.folder_lbl, 1)
        self.btn_change = button("", "")
        self.btn_change.clicked.connect(self._browse_outdir)
        row.addWidget(self.btn_change)
        cl.addLayout(row)
        self.run_folder = Switch()
        self.run_folder.toggled.connect(lambda v: self.model.set(run_folder=v))
        cl.addWidget(self.run_folder)
        self._texts.append((self.run_folder.setText, "f_run_folder", ()))
        self._tip(self.run_folder, "tip_run_folder")
        lay.addWidget(self._field("f_folder", col, None, "tip_folder"))

        col = QWidget()
        cl = QVBoxLayout(col)
        cl.setContentsMargins(0, 0, 0, 0)
        cl.setSpacing(8)
        self.extras = {}
        for name, key, tip in (("txt", "extra_txt", "tip_txt"), ("md", "extra_md", "tip_md"),
                               ("reading", "extra_reading", "tip_reading"), ("punctuate", "extra_punct", "tip_punct"),
                               ("markers", "extra_markers", "tip_markers")):
            sw = Switch()
            sw.toggled.connect(lambda v, n=name: self.model.set(**{n: v}))
            self._texts.append((sw.setText, key, ()))
            self._tip(sw, tip)
            cl.addWidget(sw)
            self.extras[name] = sw
        lay.addWidget(self._field("f_extra", col, None))

    def _browse_outdir(self) -> None:
        path = QFileDialog.getExistingDirectory(self, self.tr_("dir_dialog"))
        if path:
            self.model.set(output_dir=path)
            self.log(self.tr_("log_outdir", path), "muted")

    # ── 設定 → 部品 ──
    def sync(self) -> None:
        """設定モデルの値を、部品へ写す（部品の信号は、出さない）。使えない項目は、無効にする。"""
        s, caps = self.model.values, self.model.caps
        widgets = [self.method, self.silence, self.threshold, self.margin, self.srt, self.model_combo, self.language_combo, self.multilingual, self.gpu,
                   self.hotwords, self.review, self.snap, self.chars, self.diarize, self.speakers_combo, self.export,
                   self.run_folder, self.speed_edit, *self.extras.values()]
        for w in widgets:
            w.blockSignals(True)
        self.method.set_key(s.cut_mode)
        self.silence.set_key(s.silence)
        self.speed_edit.setText(f"{s.speed:g}")
        self.threshold.set_value(s.threshold)
        self.margin.set_value(s.margin)
        self.srt.setChecked(s.srt)
        idx = self.model_combo.findData(s.model)
        if idx >= 0:
            self.model_combo.setCurrentIndex(idx)
        idx = self.language_combo.findData(s.language)
        if idx >= 0:
            self.language_combo.setCurrentIndex(idx)
        self.multilingual.setChecked(s.multilingual)
        self.gpu.setChecked(s.gpu)
        if self.hotwords.text() != s.hotwords:
            self.hotwords.setText(s.hotwords)
        self.review.setChecked(s.review)
        self.snap.setChecked(s.snap_srt)
        self.chars.set_value(s.line_chars)
        self.diarize.setChecked(s.diarize)
        idx = self.speakers_combo.findData(s.speakers)
        if idx >= 0:
            self.speakers_combo.setCurrentIndex(idx)
        self.export.set_key(s.export)
        self.run_folder.setChecked(s.run_folder)
        for name, sw in self.extras.items():
            sw.setChecked(getattr(s, name))
        for w in widgets:
            w.blockSignals(False)
        self.threshold.refresh_text()
        self.margin.refresh_text()
        self.chars.refresh_text()
        self._update_folder_label()
        self._update_export_caption()
        # 組み合わせで、使えない項目
        srt_on = s.srt and caps["whisper"]
        self.srt.setEnabled(caps["whisper"])
        fixed = s.model in LANGUAGE_FIXED_MODELS                       # 言語が決まっているモデル（kotoba・英語専用）では、言語を選べない
        self.language_combo.setEnabled(srt_on and not s.multilingual and not fixed)
        self.multilingual.setEnabled(srt_on and not fixed)
        for w in (self.model_combo, self.snap, self.hotwords, self.chars, self.review, self.extras["txt"], self.extras["md"],
                  self.extras["punctuate"], self.extras["reading"]):
            w.setEnabled(srt_on)
        self.gpu.setEnabled(srt_on and caps["cuda"])
        self.diarize.setEnabled(srt_on and caps["sherpa"])
        self.speakers_combo.setEnabled(srt_on and s.diarize and caps["sherpa"])
        self.extras["markers"].setEnabled(s.export != "media")
        self.threshold.setEnabled(s.cut_mode != "vad")
        self.speed_edit.setEnabled(s.silence == "speed")
        self.speed_prefix.setStyleSheet(f"color: {T.DUST if s.silence == 'cut' else T.CHALK};")

    def _update_folder_label(self) -> None:
        out = self.model.output_dir
        self.folder_lbl.setText(out or self.tr_("folder_default"))
        self.folder_lbl.setStyleSheet(f"color: {T.CHALK if out else T.DUST};")

    def _update_export_caption(self) -> None:
        self.export_field.retitle(self.tr_("f_export"), self.tr_(f"cap_export_{self.model.export}"))

    # ── 言語 ──
    def relabel(self) -> None:
        tr = self.tr_
        for setter, key, args in self._texts:
            setter(tr(key, *args))
        self.tabs.setToolTip(tr("tip_tabs"))
        for f, title_key, cap_key in self._fields:
            f.retitle(tr(title_key) if title_key else "", tr(cap_key) if cap_key else None)
        caps = self.model.caps
        self.gpu_field.retitle("", tr("gpu_cap_" + caps.get("gpu_status", "none"), caps.get("gpu_name", "")))
        self.tabs.relabel(self._tab_options())
        self.method.relabel(tr.options("method_options"))
        self.silence.relabel(tr.options("silence_options"))
        self.export.relabel(tr.options("export_options"))
        self.preset_lbl.setText(tr("preset_label"))
        self.btn_preset_save.setText(tr("preset_save"))
        self.btn_preset_delete.setText(tr("preset_delete"))
        self.btn_model_folder.setText(tr("btn_model_folder"))
        self.btn_gpu_folder.setText(tr("btn_gpu_folder"))
        self.btn_change.setText(tr("btn_change"))
        self.speed_prefix.setText(tr("speed_prefix"))
        self.speakers_lbl.setText(tr("speakers_count"))
        self.hotwords.setPlaceholderText(tr("glossary_hint"))
        for widget, key in self._tips:
            widget.setToolTip(tr(key))
        for combo, items in ((self.model_combo, list(tr.options("model_options").items())),
                             (self.language_combo, [(k, tr("language_auto") if k == "auto" else tr.options("language_names")[k]) for k in LANGUAGES]),
                             (self.speakers_combo, [(k, tr("speakers_auto") if k == "auto" else k) for k in SPEAKER_COUNTS])):
            combo.blockSignals(True)
            combo.clear()
            for key, text in items:
                combo.addItem(text, key)
            combo.blockSignals(False)
        self._update_preset_menu()
        self.sync()
