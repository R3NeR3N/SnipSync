"""画面の各部が共有する、状態と制御の一式（窓は一つなので、これも一つ）。"""
from __future__ import annotations

from dataclasses import dataclass

from snipsync.gui.history import HistoryController
from snipsync.gui.playback import PlaybackController
from snipsync.gui.preview import PreviewController
from snipsync.gui.project import Project
from snipsync.gui.runner import JobQueue, RunController
from snipsync.gui.saver import SaveService
from snipsync.gui.settings import SettingsModel
from snipsync.gui.tasks import GuiCall, LogHub
from snipsync.gui.translator import Translator


@dataclass
class Context:
    tr: Translator
    gui: GuiCall
    log: LogHub
    settings: SettingsModel
    project: Project
    jobs: JobQueue
    preview: PreviewController
    playback: PlaybackController
    run: RunController
    saver: SaveService
    history: HistoryController


def build_context(lang: str = "ja", capabilities: dict | None = None, confirm_gpu=lambda: False) -> Context:
    """設定・ファイル一覧・プレビュー・再生・処理・保存を、つなげて作る。"""
    tr = Translator(lang)
    gui = GuiCall()
    log = LogHub()
    settings = SettingsModel(capabilities)
    project = Project()
    jobs = JobQueue(gui)
    preview = PreviewController(project, settings, gui, log)
    playback = PlaybackController(project, preview, gui)
    run = RunController(tr, project, settings, jobs, gui, log, confirm_gpu)
    saver = SaveService(tr, project, settings, jobs, log)
    run.samples_of = preview.samples.get                 # プレビューが読み込んだ音声を、処理でも使い回す
    history = HistoryController(project)
    return Context(tr, gui, log, settings, project, jobs, preview, playback, run, saver, history)
