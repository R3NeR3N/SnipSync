"""編集後の音を聞く（再生・一時停止・前後のカットへ・速度）。音の中身は snipsync.core.player。

位置は、音声デバイスの時計から、なめらかに推定している（Player.position）。画面への知らせは、約 60 回/秒。
"""
from __future__ import annotations

from PySide6.QtCore import QObject, QTimer, Signal

from snipsync.core.player import (
    PLAY_SR,
    RATES,
    EditedAudio,
    Player,
    PlayerError,
    sounddevice_available,
)
from snipsync.gui.tasks import GuiCall, run_background

TICK_MS = 16


class PlaybackController(QObject):
    stateChanged = Signal()                # 再生・停止・読み込み中・準備できた/できない
    positionChanged = Signal(float, float)   # (元の時刻, 編集後の時刻)
    errorOccurred = Signal(str)
    rateChanged = Signal(float)            # 再生の速さが変わった（L・J のキー、速さの選択欄）。選択欄の表示を合わせる
    jumped = Signal()                      # 位置を指定して移った（字幕の時刻を押した・波形を押した）。波形は、その位置を、また追いかける

    def __init__(self, project, preview, gui: GuiCall):
        super().__init__()
        self.project, self.preview, self.gui = project, preview, gui
        self.player = Player() if sounddevice_available() else None
        self.rate = 1.0
        self.loading = False
        self._rate_busy = False
        self._then = None
        self._timer = QTimer(self)
        self._timer.setInterval(TICK_MS)
        self._timer.timeout.connect(self._tick)
        project.currentChanged.connect(lambda _d: self.reset())
        preview.updated.connect(lambda _d: self.reset())          # 新しい結果の区間で、次の再生時に組み立て直す
        preview.stateChanged.connect(self._on_preview_state)

    # ── 状態 ──
    @property
    def available(self) -> bool:
        return self.player is not None

    @property
    def ready(self) -> bool:
        """いま、再生の操作ができるか（結果が出ていて、古くなく、音を準備している最中でもない）。"""
        doc = self.project.current
        return (self.player is not None and doc is not None and doc.preview is not None
                and not self.preview.stale and not self.preview.busy and not self.loading)

    @property
    def playing(self) -> bool:
        return bool(self.player and self.player.playing)

    @property
    def loaded(self) -> bool:
        return bool(self.player and self.player.loaded)

    @property
    def position(self) -> float:
        return self.player.position if self.loaded else 0.0

    @property
    def source_position(self) -> float | None:
        return self.player.source_position if self.loaded else None

    def _on_preview_state(self) -> None:
        if self.player is not None and self.player.playing and (self.preview.stale or self.preview.busy):
            self.player.pause()            # 設定が変わった: 古い設定の音を流し続けない
            self._timer.stop()
        self.stateChanged.emit()

    def reset(self) -> None:
        if self.player is not None:
            self.player.unload()
        self._timer.stop()
        self.stateChanged.emit()

    def close(self) -> None:
        if self.player is not None:
            self.player.close()
        self._timer.stop()

    # ── 操作 ──
    def _with_player(self, action) -> None:
        """音の準備ができていれば action を実行する。まだなら、元の音を読み込み、編集後の音を組み立ててから実行する。"""
        if not self.ready:
            return
        if self.player.loaded:
            self._run(action)
            return
        doc = self.project.current
        result = doc.preview
        self.loading = True
        self.stateChanged.emit()

        def work():
            return EditedAudio.build(self.preview.samples_for(doc), result.chunks, result.fps, PLAY_SR)     # 解析した音声を、使い回す

        def done(audio, error):
            self.loading = False
            if error is not None:
                self.errorOccurred.emit(error)
            elif doc is self.project.current and result is doc.preview:     # 準備中に設定が変わっていなければ
                self.player.load(audio, self.rate)
                self._run(action)
                return
            self.stateChanged.emit()

        run_background(self.gui, work, done)

    def _run(self, action) -> None:
        try:
            action()
        except PlayerError as exc:
            self.errorOccurred.emit(str(exc))
        if self.player.playing:
            self._timer.start()
        self.stateChanged.emit()
        self._emit_position()

    def _emit_position(self) -> None:
        if self.loaded:
            self.positionChanged.emit(self.player.source_position, self.player.position)

    def _tick(self) -> None:
        self._emit_position()
        if not self.player.playing:                    # 末尾まで再生した
            self._timer.stop()
            self.stateChanged.emit()

    def toggle(self) -> None:
        if not self.playing:
            self.jumped.emit()                         # 再生を始める（または、再開する）: 波形は、再生位置を追いかける
        self._with_player(self.player.toggle)

    def faster(self) -> None:
        """L: 止まっているときは、1 倍速にして再生を始める。再生中は、押すたびに、ひとつ速い段階へ（Resolve の L と同じ使い方）。"""
        if not self.playing:
            self.set_rate(1.0, then=self.toggle)
            return
        later = [r for r in RATES if r > self.rate + 1e-9]
        if later:
            self.set_rate(later[0])

    def slower(self) -> None:
        """J: 再生中は、押すたびに、ひとつ遅い段階へ。止まっているときは、何もしない。"""
        if not self.playing:
            return
        earlier = [r for r in RATES if r < self.rate - 1e-9]
        if earlier:
            self.set_rate(earlier[-1])

    def pause(self) -> None:
        """再生中なら、止める（DaVinci Resolve の K）。"""
        if self.playing:
            self.toggle()

    def next_cut(self) -> None:
        self.jumped.emit()
        self._with_player(self.player.next_cut)

    def prev_cut(self) -> None:
        self.jumped.emit()
        self._with_player(self.player.prev_cut)

    def seek_source(self, source_sec: float) -> None:
        """元の時刻へ移る（再生は始めない）。"""
        self.jumped.emit()
        self._with_player(lambda: self.player.seek_source(source_sec))

    def play_from_source(self, source_sec: float) -> None:
        """元の時刻から、再生を始める（字幕の時刻を押したとき）。"""
        def go():
            self.player.seek_source(source_sec)
            self.player.play()
        self.jumped.emit()
        self._with_player(go)

    def play_from_edited(self, edited_sec: float) -> None:
        """編集後（カットしたあと）の時刻から、再生を始める（字幕のタイムラインが無いとき）。"""
        def go():
            self.player.seek(edited_sec)
            self.player.play()
        self.jumped.emit()
        self._with_player(go)

    def set_rate(self, rate: float, then=None) -> None:
        """再生の速さを変える。then は、変え終わってから呼ぶ関数（変換に数秒かかることがあるので）。
        変換中にまた変えたら、最後に指定した速さに、続けて変える（途中の速さは、飛ばす）。"""
        self.rate = float(rate)
        self.rateChanged.emit(self.rate)
        if then is not None:
            self._then = then
        if self.player is None or not self.player.loaded:
            self._finish_rate()
        elif not self._rate_busy:
            self._apply_rate()

    def _apply_rate(self) -> None:
        self._rate_busy = True
        self.loading = True                # 変換中は操作を止める（長い音声では数秒かかる）
        self.stateChanged.emit()
        target = self.rate

        def work():
            self.player.set_rate(target)

        def done(_result, _error):
            self._rate_busy = False
            if self.rate != target:        # 変換している間に、また変えた
                self._apply_rate()
                return
            self.loading = False
            self.stateChanged.emit()
            self._emit_position()
            self._finish_rate()

        run_background(self.gui, work, done)

    def _finish_rate(self) -> None:
        then, self._then = self._then, None
        if then is not None:
            then()
