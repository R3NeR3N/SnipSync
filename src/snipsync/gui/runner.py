"""処理の実行（無音のカット・字幕・書き出し）と、書き直しの仕事の順番待ち。

処理は、背景のスレッドで、ファイルを順に進める。字幕ができても、確認のために止まらない（画面の中で、いつでも、確認・保存できる）。
タイムラインの書き直しも、同じ列に並べるので、処理と同時には動かない。
"""
from __future__ import annotations

import dataclasses
import queue
import threading
import time
from collections.abc import Callable
from datetime import datetime
from pathlib import Path

from PySide6.QtCore import QObject, QTimer, Signal

from snipsync.core import cudalibs
from snipsync.core.aebin import get_auto_editor_path
from snipsync.core.manualcuts import from_json as manual_from_json
from snipsync.core.manualcuts import to_json as manual_to_json
from snipsync.core.pipeline import run_folder_name, run_pipeline
from snipsync.core.subtitles import cuda_available, cuda_libs_ready
from snipsync.core.timemap import srt_placement_lines
from snipsync.gui.document import SubtitleDoc
from snipsync.gui.export import timeline_info, write_run_session
from snipsync.gui.project import FAILED, IDLE, PROCESSING, QUEUED, REVIEW, SAVED
from snipsync.gui.tasks import GuiCall


class JobQueue(QObject):
    """仕事（処理・書き直し）を、1 つずつ、順に、背景のスレッドで動かす。"""

    busyChanged = Signal(bool)

    def __init__(self, gui: GuiCall):
        super().__init__()
        self.gui = gui
        self._q: queue.Queue = queue.Queue()
        self._pending = 0
        self._thread: threading.Thread | None = None

    @property
    def busy(self) -> bool:
        return self._pending > 0

    def submit(self, work: Callable[[], object], done: Callable[[object, str | None], None] | None = None) -> None:
        was_idle = self._pending == 0
        self._pending += 1
        self._q.put((work, done))
        if self._thread is None:
            self._thread = threading.Thread(target=self._loop, daemon=True)
            self._thread.start()
        if was_idle:
            self.busyChanged.emit(True)

    def _loop(self) -> None:
        while True:
            work, done = self._q.get()
            try:
                result, error = work(), None
            except Exception as exc:
                result, error = None, str(exc) or type(exc).__name__
            self.gui.post(lambda r=result, e=error, d=done: self._finish(d, r, e))

    def _finish(self, done, result, error) -> None:
        self._pending -= 1
        try:
            if done is not None:
                done(result, error)
        finally:
            if self._pending == 0:
                self.busyChanged.emit(False)


MODEL_IDLE_MS = 10 * 60 * 1000       # 処理が終わってから、モデルを手放すまで


def batch_out_stems(inputs: list[Path], shared_out: Path | None) -> list[str | None]:
    """一括処理の、ファイルごとの出力名の幹。同じ出力先で幹がぶつかるファイルだけ「幹_番号」にする（それ以外は None）。
    出力先を指定しないときは、入力のフォルダーが出力先なので、フォルダーごとに比べる。"""
    keys = [(shared_out or p.parent, p.stem) for p in inputs]
    return [f"{p.stem}_{i}" if keys.count(k) > 1 else None for i, (p, k) in enumerate(zip(inputs, keys, strict=True), start=1)]


class RunController(QObject):
    stateChanged = Signal()                 # 処理中かどうか・何件目か
    detail = Signal(str, float)             # 進み具合の文言と、割合（0〜1。分からなければ -1。文言が空なら、表示を消す）
    fileFinished = Signal(object)           # FileDoc（字幕・タイムラインができた）
    finished = Signal(int, int)             # (完了したファイル数, 全ファイル数)

    def __init__(self, tr, project, settings, jobs: JobQueue, gui: GuiCall, log, confirm_gpu):
        super().__init__()
        self.tr_, self.project, self.settings, self.jobs, self.gui, self.log = tr, project, settings, jobs, gui, log
        self.model_cache: dict = {}         # 読み込んだ Whisper モデル。次の処理でも使い回す（読み込みは、大きいモデルで数秒〜数十秒）。使わないまま MODEL_IDLE_MS たったら、手放す
        self._release_timer = QTimer(self)
        self._release_timer.setSingleShot(True)
        self._release_timer.timeout.connect(self.release_models)
        self.samples_of = None              # (パス) -> 読み込み済みの音声。無ければ None（context で、プレビューのものを渡す）
        self.confirm_gpu = confirm_gpu      # () -> True（取得する）/ False（CPU で）/ None（開始しない）
        self.running = False
        self.stop_requested = False
        self.index = 0
        self.total = 0
        self.last_out_dir: Path | None = None
        self._dl_samples: list = []

    # ── 開始 ──
    def start(self, docs=None) -> str | None:
        """処理を始める。始められなければ、理由の文言のキーを返す。docs は、処理するファイル（なければ、一覧の全部）。"""
        if self.running or self.jobs.busy:
            return "busy_running"
        docs = list(self.project.files if docs is None else docs)
        if not docs:
            return "warn_no_file"
        if any(not Path(d.path).exists() for d in docs):
            return "err_not_found"
        lang = self.tr_.lang
        base = self.settings.build_params(lang)
        fetch_gpu = False
        if base.do_srt and base.use_gpu and cuda_available() and not cuda_libs_ready():
            answer = self.confirm_gpu()         # GPU の部品が無いと、GPU を選んでも CPU に切り替わる。取得してよいか、先に聞く
            if answer is None:
                return ""
            fetch_gpu = bool(answer)
            if not answer:
                base = dataclasses.replace(base, use_gpu=False)
        self._release_timer.stop()
        if any(k[0] != base.model_size for k in self.model_cache):          # 別のモデルを選んだ: 前のモデルは、手放す（GPU のメモリを空ける）
            self.release_models()
        files = [(d, Path(d.path).resolve(), d.all_manual(), manual_to_json(d.manual)) for d in docs]
        settings_snapshot = self.settings.to_dict()
        run_folder = self.settings.run_folder
        output_dir = self.settings.output_dir
        self.log("", "")
        self.log(self.tr_("log_start"), "info")
        self.running, self.stop_requested = True, False
        self.index, self.total = 0, len(files)
        for d in docs:
            d.sub = None
            d.set_status(QUEUED)
        self.stateChanged.emit()
        self.jobs.submit(lambda: self._work(files, base, fetch_gpu, run_folder, output_dir, settings_snapshot), self._all_done)
        return None

    def stop(self) -> None:
        if not self.running:
            return
        self.stop_requested = True
        self.log(self.tr_("log_stop_requested"), "warn")
        self.detail.emit(self.tr_("stopping"), -1.0)
        self.stateChanged.emit()

    # ── 背景のスレッド ──
    def _post(self, fn) -> None:
        self.gui.post(fn)

    def _work(self, files, params, fetch_gpu, run_folder, output_dir, snapshot) -> tuple[int, int]:
        tr, log = self.tr_, self.log
        if fetch_gpu:
            params = self._fetch_gpu_libs(params)
            if self.stop_requested:
                return 0, len(files)
        try:
            ae_path = get_auto_editor_path(log)        # 初回のみ公式リリースから取得（SHA-256 検証）
        except Exception as exc:
            log(tr("log_ae_download_failed", exc), "error")
            for d, *_ in files:
                self._post(lambda d=d: d.set_status(FAILED))
            return 0, len(files)
        shared_out = Path(output_dir).resolve() if output_dir else None
        run_name = run_folder_name(params.model_size, datetime.now(), with_model=params.do_srt) if run_folder else None
        stems = batch_out_stems([p for _d, p, _m, _j in files], shared_out)
        model_cache = self.model_cache                  # バッチ中も、次の処理でも、Whisper モデルを読み込み直さない
        finished = 0
        total = len(files)
        for idx, (doc, inp, edits, manual_json) in enumerate(files, start=1):
            if self.stop_requested:
                break
            self.index = idx
            self._post(lambda doc=doc: (doc.set_status(PROCESSING), self.stateChanged.emit()))
            file_params = dataclasses.replace(params, manual_edits=tuple(edits))
            out_dir = shared_out or inp.parent
            if run_name:                               # 1 回の処理（一括も）は、同じフォルダーへ。前の結果は、上書きしない
                out_dir = out_dir / run_name
                try:
                    out_dir.mkdir(parents=True, exist_ok=True)
                except OSError as exc:
                    log(tr("log_run_folder_failed", out_dir, exc), "error")
                    self._post(lambda doc=doc: doc.set_status(FAILED))
                    continue
                log(tr("log_outdir", out_dir), "muted")
            stem = stems[idx - 1]
            log(tr("log_batch_item", idx, total, inp.name) if total > 1 else tr("log_input", inp.name), "info")
            result = run_pipeline(ae_path, inp, out_dir, dataclasses.replace(file_params, out_stem=stem),
                                  on_log=log, should_stop=lambda: self.stop_requested, tr=tr,
                                  model_cache=model_cache, on_progress=self._on_progress_threadsafe,
                                  audio_samples=self.samples_of(inp) if self.samples_of else None)
            if not (result.ok and not result.stopped):
                self._post(lambda doc=doc, ok=result.ok: doc.set_status(FAILED if not ok else IDLE))
                continue
            finished += 1
            self.last_out_dir = out_dir
            timeline = timeline_info(result, inp, params)
            settings = {**snapshot, "manual": manual_json}
            sub = self._make_sub(result, inp, stem, settings, timeline, params)
            self._post(lambda doc=doc, sub=sub, result=result: self._file_done(doc, sub, result))
        return finished, total

    def _make_sub(self, result, inp: Path, stem, settings: dict, timeline: dict, params):
        """処理の結果から、字幕の文書を作る。字幕が無い処理（字幕をオフにした）は、None。"""
        if not result.cues:
            return None
        title = inp.stem if stem is None else stem
        cues, doc_timeline = self._start_point(result, timeline)
        if result.pending_paths and not result.stopped:             # 保存前の確認（既定）: 字幕ファイルは、まだ無い
            sub = SubtitleDoc(cues=cues, stem=title, paths=result.pending_paths, source=str(inp), settings=settings,
                              timeline=doc_timeline, result=result, pending=True,
                              names=getattr(result, "speaker_names", None))
            self._adopt(sub, result, timeline, settings)
            return sub
        paths = {}
        if result.srt_path:
            paths["srt"] = result.srt_path
        for p in result.extra_paths:
            paths[p.suffix.lstrip(".")] = p
        sub = SubtitleDoc(cues=cues, stem=Path(result.timeline_path).stem if result.timeline_path else title,
                          paths=paths, source=str(inp), settings=settings, timeline=doc_timeline, result=result,
                          names=getattr(result, "speaker_names", None))
        self._adopt(sub, result, timeline, settings)
        if result.srt_path:
            for line in srt_placement_lines(min(c.start for c in result.cues), timeline.get("tb"), self.tr_):
                self.log(line, "info")
            try:
                write_run_session(result.srt_path, title=result.srt_path.stem, source=str(inp), settings=settings,
                                  cues=result.cues, timeline=sub.timeline, state=sub.editor.export_state())
            except OSError as exc:
                self.log(self.tr_("log_session_failed", exc), "warn")
        return sub

    @staticmethod
    def _start_point(result, timeline: dict):
        """文書の、はじめの字幕と区間。手動のカット・倍速を重ねる前のもの（あれば）。重ねる前の字幕から始めて、あとで重ねると、
        手動のカットに飲まれた字幕も、取っておける。"""
        base_cues, base = getattr(result, "base_cues", None), timeline.get("base_chunks")
        if base_cues and base:
            return base_cues, {**timeline, "chunks": [list(c) for c in base]}
        return result.cues, timeline

    @staticmethod
    def _adopt(sub, result, timeline: dict, settings: dict) -> None:
        if getattr(result, "base_cues", None) and timeline.get("base_chunks"):
            sub.adopt_manual(manual_from_json(settings.get("manual")), timeline["chunks"])

    def _file_done(self, doc, sub, result) -> None:
        doc.sub = sub
        doc.set_status(REVIEW if sub is not None and sub.pending else SAVED)
        doc.changed.emit("subs")
        self.fileFinished.emit(doc)

    def _all_done(self, result, error) -> None:
        finished, total = result if result else (0, self.total)
        self.running = False
        if error:
            self.log(error, "error")
        for d in self.project.files:
            if d.status in (QUEUED, PROCESSING):
                d.set_status(IDLE)
        if finished and not self.stop_requested:
            self.log(self.tr_("log_batch_done", finished) if total > 1 else self.tr_("log_done_all"), "success")
        self.detail.emit("", -1.0)
        if self.model_cache:
            self._release_timer.start(MODEL_IDLE_MS)
        self.stateChanged.emit()
        self.finished.emit(finished, total)

    def release_models(self) -> None:
        """読み込んだ Whisper モデルを手放す（GPU のメモリを空ける）。処理中は、何もしない。"""
        if self.running:
            return
        self.model_cache.clear()
        import gc
        gc.collect()

    # ── 進み具合（モデルの取得・読み込み・文字起こし） ──
    def _on_progress_threadsafe(self, kind, done, total) -> None:
        self.gui.post(lambda: self._on_progress(kind, done, total))

    def _on_progress(self, kind, done, total) -> None:
        """kind: "model"=AI モデルの取得（バイト）/ "gpu"=GPU の部品 / "load"=モデルの読み込み / "transcribe"=文字起こし（秒）。
        done=None は、その段階の終わり。"""
        from snipsync.gui.fmt import fmt_time
        tr = self.tr_
        if done is None:
            self._dl_samples = []
            self.detail.emit("", -1.0)
            return
        if kind == "load":
            self.detail.emit(tr("model_loading"), -1.0)
            return
        if kind == "transcribe":
            frac = min(1.0, done / total) if total else 0.0
            self.detail.emit(tr("transcribe_progress", fmt_time(done), fmt_time(total), done / total * 100 if total else 0), frac)
            return
        now = time.monotonic()
        self._dl_samples = [x for x in [*self._dl_samples, (now, done)] if now - x[0] <= 4.0]
        t0, b0 = self._dl_samples[0]
        speed = (done - b0) / (now - t0) / 1e6 if now - t0 > 0.5 else 0.0
        if total:
            text = tr("gpu_progress" if kind == "gpu" else "model_progress", done / 1e6, total / 1e6, done / total * 100, speed)
            self.detail.emit(text, min(1.0, done / total))
        else:
            self.detail.emit(tr("model_progress_wait"), -1.0)

    def _fetch_gpu_libs(self, params):
        """GPU 用の部品を取得する。失敗したら、その旨を知らせて CPU で続ける（params を返す）。"""
        self.log(self.tr_("log_gpu_libs_download"), "info")
        try:
            cudalibs.download_libs(on_progress=lambda d, t: self._on_progress_threadsafe("gpu", d, t),
                                   should_stop=lambda: self.stop_requested)
            self.log(self.tr_("log_gpu_libs_done"), "success")
        except cudalibs.CudaLibsCancelled:
            self.log(self.tr_("log_stopped"), "warn")
        except cudalibs.CudaLibsFailed as exc:
            self.log(self.tr_("log_gpu_libs_failed", exc), "error")
            params = dataclasses.replace(params, use_gpu=False)
        return params
