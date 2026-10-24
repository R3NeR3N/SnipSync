"""切れる場所の確認（カットマップ）の計算。設定や手動の区間が変わったら、少し待って、自動でやり直す。

実際の処理と同じ判定（auto-editor / Silero VAD）を使うので、見えているものと出てくるものは食い違わない。
"""
from __future__ import annotations

from pathlib import Path

from PySide6.QtCore import QObject, QTimer, Signal

from snipsync.core.aebin import get_auto_editor_path
from snipsync.core.preview import CutSettings, compute_preview
from snipsync.core.vad import SAMPLE_RATE, decode_mix
from snipsync.gui.tasks import GuiCall, run_background

DEBOUNCE_MS = 700        # 設定を変えてから、計算し直すまで（スライダーを動かすたびに、重い処理を走らせない）


class PreviewController(QObject):
    stateChanged = Signal()        # 計算中・古い・結果が変わった（いま見せているファイルについて）
    updated = Signal(object)       # 新しい結果が出た（FileDoc）

    def __init__(self, project, settings, gui: GuiCall, log):
        super().__init__()
        self.project, self.settings, self.gui, self.log = project, settings, gui, log
        self.cache: dict = {}              # compute_preview の、音声の入れ物（設定だけ変えた再計算を速くする）
        self.gen = 0                       # ファイルを切り替えたら増やす（計算中の結果を捨てる）
        self.busy = False
        self.again = False
        self.stale = False
        self._timer = QTimer(self)
        self._timer.setSingleShot(True)
        self._timer.timeout.connect(self.run)
        project.currentChanged.connect(self._on_current)
        settings.changed.connect(self._on_settings)

    # ── 入口 ──
    @property
    def doc(self):
        return self.project.current

    def _cfg(self, doc) -> CutSettings:
        s = self.settings.values
        return CutSettings(s.margin, s.threshold, s.cut_mode, s.speed if s.silence == "speed" else None, doc.all_manual())

    def _on_current(self, doc) -> None:
        self.gen += 1                      # 計算中の確認は破棄する
        self._timer.stop()
        self.stale = False
        if doc is None:
            self.busy = False
            self.stateChanged.emit()
            return
        if doc.preview is not None and getattr(doc, "preview_cfg", None) == self._cfg(doc):
            self._ensure_samples(doc)      # すでに計算してある（設定も同じ）: すぐ出す
            self.stateChanged.emit()
            self.updated.emit(doc)
        else:
            doc.preview = None
            self.stateChanged.emit()
            self.run()

    def _on_settings(self, names) -> None:
        if self.settings.cut_changed(names):
            self.mark_stale()

    def mark_stale(self) -> None:
        """設定・手動の区間が変わった。結果が出ているなら、少し待って、自動で更新する。"""
        doc = self.doc
        if doc is None:
            return
        if doc.preview is not None:
            self.stale = True
            self.stateChanged.emit()
            self._timer.start(DEBOUNCE_MS)

    # ── 計算 ──
    def run(self) -> None:
        doc = self.doc
        if doc is None or not Path(doc.path).exists():
            return
        if self.busy:
            self.again = True              # 実行中なら、終わってから、最新の設定でやり直す
            return
        self.busy, self.again = True, False
        gen, cfg, path = self.gen, self._cfg(doc), doc.path
        self.stateChanged.emit()

        def work():
            ae = get_auto_editor_path(self.log) if cfg.cut_mode == "threshold" else None
            return compute_preview(path, cfg, ae, self.cache)

        run_background(self.gui, work, lambda result, error: self._done(gen, doc, cfg, result, error))

    def _done(self, gen, doc, cfg, result, error) -> None:
        self.busy = False
        current = gen == self.gen and doc is self.doc
        if current:
            self.stale = False
            doc.preview, doc.preview_error = result, error
            doc.preview_cfg = cfg if error is None else None
            self.stateChanged.emit()
            self.updated.emit(doc)
        else:
            self.stateChanged.emit()
        if self.again or not current:
            if self.doc is not None and (self.again or self.doc.preview is None):
                self.run()

    # ── 拡大したときの、細かい波形 ──
    def _ensure_samples(self, doc) -> None:
        if self.cache.get("path") == doc.path:
            return
        path = doc.path

        def work():
            return decode_mix(path, SAMPLE_RATE)

        def done(samples, error):
            if error is None and doc is self.doc and self.cache.get("path") != path:
                self.cache.clear()
                self.cache["path"], self.cache["samples"] = path, samples
                self.updated.emit(doc)

        run_background(self.gui, work, done)

    def detail(self, start: float, end: float, bins: int):
        """拡大したときの、細かい波形（横 1 ピクセルごとの、波形の大きさ）。元の音声が手元に無ければ None。"""
        import numpy as np
        doc = self.doc
        samples = self.cache.get("samples")
        if samples is None or doc is None or self.cache.get("path") != doc.path:
            return None
        seg = np.abs(samples[int(start * SAMPLE_RATE):int(end * SAMPLE_RATE)])
        n = len(seg)
        if n == 0 or bins <= 0:
            return None
        if n < bins:
            return seg[np.linspace(0, n - 1, bins).astype(int)]
        m = n // bins * bins
        return seg[:m].reshape(bins, -1).max(axis=1)
