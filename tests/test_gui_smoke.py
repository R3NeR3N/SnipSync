"""Qt 版の画面（波形・作業の欄・字幕の欄・メイン画面・補助の画面）。画面なし（offscreen）で動かす。"""
import os
import sys
import time
from pathlib import Path
from types import SimpleNamespace

import numpy as np
import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
sys.path.insert(0, str(Path(__file__).parent.parent / "src"))

pytest.importorskip("PySide6")

from PySide6.QtCore import QItemSelection, QItemSelectionModel, QPoint, QPointF, Qt  # noqa: E402
from PySide6.QtGui import QShortcut, QWheelEvent  # noqa: E402
from PySide6.QtTest import QTest  # noqa: E402
from PySide6.QtWidgets import QApplication, QFileDialog, QLabel, QMessageBox  # noqa: E402

from snipsync.core.manualcuts import CUT, SPEED, ManualEdit  # noqa: E402
from snipsync.core.subtitles import Cue  # noqa: E402
from snipsync.gui.document import SubtitleDoc  # noqa: E402
from snipsync.gui.project import FileDoc  # noqa: E402

BASE = [[0, 300, 1.0]]


@pytest.fixture(scope="module")
def qapp():
    return QApplication.instance() or QApplication([])


@pytest.fixture
def win(qapp, tmp_path, monkeypatch):
    monkeypatch.setenv("APPDATA", str(tmp_path / "cfg"))          # 設定ファイルは一時フォルダへ
    from snipsync.gui import preview as pv
    from snipsync.gui.app import create_window

    def fake_compute(path, cfg, ae, cache):
        cache["path"], cache["samples"] = path, None
        peaks = np.abs(np.sin(np.linspace(0, 40, 600)))
        return SimpleNamespace(peaks=peaks, regions=[(2.0, 3.0, "cut"), (6.0, 7.0, "speed")], duration=10.0, fps=30.0,
                               stats={"original": 10.0, "result": 8.0, "saved_pct": 20, "cuts": 2}, chunks=[(0, 300, 1.0)])

    monkeypatch.setattr(pv, "compute_preview", fake_compute)
    monkeypatch.setattr(pv, "get_auto_editor_path", lambda log: Path("ae.exe"))
    w = create_window(qapp, "ja")
    w.show()
    pump(qapp)
    yield w
    w.ctx.playback.close()
    w._forced_close = True
    w.close()
    w.deleteLater()
    pump(qapp, 20)


def pump(app, ms: int = 80):
    end = time.time() + ms / 1000
    while time.time() < end:
        app.processEvents()
        time.sleep(0.005)


def load_media(win, qapp, tmp_path, name="talk.wav"):
    f = tmp_path / name
    f.write_bytes(b"")
    assert win.set_files([str(f)])
    for _ in range(100):
        pump(qapp, 30)
        if win.project.current.preview is not None:
            break
    return win.project.current


def timeline(tmp_path, chunks=None, export="resolve"):
    return {"path": str(tmp_path / "talk_snipsynced.fcpxml"), "source": str(tmp_path / "talk.wav"), "tb": 30.0,
            "chunks": chunks or BASE, "base_chunks": BASE, "export": export, "markers": False}


def attach_subs(win, qapp, doc, tmp_path, n=3):
    cues = [Cue(0.0, 2.0, "最初の字幕", 0), Cue(2.0, 4.0, "二つ目", 1), Cue(5.0, 8.0, "あとの字幕", 1)][:n]
    doc.sub = SubtitleDoc(cues=cues, stem="talk", paths={"srt": tmp_path / "talk.srt"}, source=doc.path,
                          settings={"manual": []}, timeline=timeline(tmp_path), pending=True)
    doc.set_status("review")
    doc.changed.emit("subs")
    pump(qapp)
    return doc.sub


# ── 波形 ──────────────────────────────────────────────────────────────────────────────────
def test_the_waveform_zooms_pans_and_follows_the_playhead(win, qapp, tmp_path):
    load_media(win, qapp, tmp_path)
    w = win.work.wave
    assert w.has_data and w.view() == (0.0, 10.0) and not w.zoomed
    w.zoom_time(0.5, 5.0)
    a, b = w.view()
    assert w.zoomed and b - a == pytest.approx(5.0) and a <= 5.0 <= b
    w.pan(1.0)
    assert w.view()[0] == pytest.approx(a + 1.0)
    w.center_on(8.0)
    assert w.view()[1] == pytest.approx(10.0)
    w.zoom_all()
    assert not w.zoomed
    w.zoom_gain(1)
    assert w.gain == 1.5
    w.reset_gain()
    assert w.gain == 1.0
    w.zoom_time(0.5, 2.0)
    w.resume_follow()
    w.follow(9.0)                                                      # 再生位置が外にある: 真ん中に出す
    assert w.view()[0] <= 9.0 <= w.view()[1]
    w.pan(-1.0)                                                         # 利用者が動かした: 次の再生まで、追いかけない
    before = w.view()
    w.follow(9.5)
    assert w.view() == before
    w.resume_follow()
    w.follow(9.5)
    assert w.view() != before


def test_clicking_the_waveform_seeks_and_dragging_selects_a_section(win, qapp, tmp_path):
    load_media(win, qapp, tmp_path)
    w = win.work.wave
    seeks, sels = [], []
    w.seekRequested.connect(seeks.append)
    w.selectionChanged.connect(sels.append)
    y = w.height() // 2
    QTest.mouseClick(w, Qt.LeftButton, Qt.NoModifier, QPoint(w.width() // 2, y))
    assert seeks and seeks[0] == pytest.approx(5.0, abs=0.1)
    QTest.mousePress(w, Qt.LeftButton, Qt.NoModifier, QPoint(int(w.width() * 0.2), y))
    QTest.mouseMove(w, QPoint(int(w.width() * 0.5), y))
    QTest.mouseRelease(w, Qt.LeftButton, Qt.NoModifier, QPoint(int(w.width() * 0.5), y))
    assert sels and sels[-1][0] == pytest.approx(2.0, abs=0.1) and sels[-1][1] == pytest.approx(5.0, abs=0.1)
    assert len(seeks) == 1                                              # ドラッグは、移動ではない


def test_the_wheel_zooms_time_and_ctrl_wheel_changes_the_waveform_size(win, qapp, tmp_path):
    load_media(win, qapp, tmp_path)
    w = win.work.wave

    def wheel(mods, delta=120):
        w.wheelEvent(QWheelEvent(QPointF(w.width() / 2, 50), QPointF(0, 0), QPoint(0, 0), QPoint(0, delta), Qt.NoButton, mods,
                                 Qt.NoScrollPhase, False))

    wheel(Qt.NoModifier)
    assert w.zoomed
    gain = w.gain
    wheel(Qt.ControlModifier)
    assert w.gain > gain


def test_subtitle_bands_on_the_waveform_select_the_row_when_clicked(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)
    w = win.work.wave
    assert len(w._cues) == 3
    y0, y1 = w._cue_band_y()
    x = w._x_of(6.0)
    QTest.mouseClick(w, Qt.LeftButton, Qt.NoModifier, QPoint(x, (y0 + y1) // 2))
    pump(qapp)
    assert win.review._sels == [2]


# ── 作業の欄: 手動のカット・倍速 ─────────────────────────────────────────────────────────
def test_a_selected_section_becomes_a_manual_cut_or_speed_up(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    work = win.work
    work.wave.set_selection((1.0, 2.5))
    work._update_manual()
    assert work.btn_man_cut.isVisibleTo(work) and not work.manual_hint.isVisibleTo(work)
    work.add_manual(CUT)
    assert [(e.start, e.end, e.action) for e in doc.manual] == [(1.0, 2.5, CUT)]
    assert work.wave.selection is None and work.btn_man_list.isVisibleTo(work)
    assert win.ctx.preview.stale                                        # 古い: 少し待って、計算し直す
    work.wave.set_selection((6.0, 7.0))
    work.add_manual(SPEED)
    assert len(doc.manual) == 2 and doc.manual[1].action == SPEED
    work.remove_manual(doc.manual[0])
    assert len(doc.manual) == 1
    work.clear_manual()
    assert doc.manual == [] and not work.btn_man_list.isVisibleTo(work)


def test_numeric_entries_are_checked_and_a_bad_value_goes_back(win, qapp, tmp_path):
    load_media(win, qapp, tmp_path)
    work = win.work
    work._numeric_start()
    assert work.wave.selection is not None
    work.man_start.setText("1:00")
    work.man_end.setText("1:05")
    work._commit_entries()
    assert work.wave.selection[0] == pytest.approx(0.0, abs=5.1)          # 動画の長さ（10 秒）をこえる開始: 直前の区間に戻る
    work.man_start.setText("2")
    work.man_end.setText("4.5")
    work._commit_entries()
    assert work.wave.selection == (2.0, 4.5)
    work._clear_selection()
    assert work.wave.selection is None


def test_a_manual_cut_in_the_work_panel_moves_the_subtitle_times_in_the_same_window(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    assert (sub.editor.cue(2).start, sub.editor.cue(2).end) == (5.0, 8.0)
    win.work.wave.set_selection((2.0, 4.0))
    win.work.add_manual(CUT)
    pump(qapp)
    assert (sub.editor.cue(len(sub.editor) - 1).start, sub.editor.cue(len(sub.editor) - 1).end) == (3.0, 6.0)
    assert sub.retimed and win.review.dirty_lbl.text()                   # 未保存の印
    assert "付け直し" in win.review.status.text()
    first_band = win.work.wave._cues[-1]
    assert (round(first_band[0], 1), round(first_band[1], 1)) == (5.0, 8.0)       # 波形の帯は、元の動画の時刻で、動かない
    win.work.clear_manual()
    pump(qapp)
    assert (sub.editor.cue(len(sub.editor) - 1).start) == 5.0


# ── 字幕の欄 ──────────────────────────────────────────────────────────────────────────────
def test_the_review_panel_lists_the_subtitles_and_edits_the_selected_one(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    assert rv.model.rowCount() == 3 and rv.model.data(rv.model.index(1, 2)) == "二つ目"
    assert rv.model.data(rv.model.index(0, 1)) == "話者1"
    rv.select_row(1)
    assert rv._sel == 1 and rv.text.toPlainText() == "二つ目"
    rv.text.setPlainText("直した字幕")
    assert sub.editor.cue(1).text == "直した字幕" and sub.editor.is_changed(1)
    assert rv.model.data(rv.model.index(1, 2), Qt.ForegroundRole) is not None     # 直した行に、黄色の印
    assert rv.dirty_lbl.text()
    rv.undo()
    assert sub.editor.cue(1).text == "二つ目"
    rv.redo()
    assert sub.editor.cue(1).text == "直した字幕"


def test_split_merge_delete_and_revert(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    rv.select_row(0)
    cur = rv.text.textCursor()
    cur.setPosition(2)
    rv.text.setTextCursor(cur)
    rv.split()
    assert len(sub.editor) == 4 and rv._sel == 1
    rv.select_row(0)
    rv.merge()
    assert len(sub.editor) == 3 and sub.editor.cue(0).text == "最初の字幕"
    rv.select_row(1)
    rv.delete()
    assert len(sub.editor) == 2
    rv.select_row(0)
    rv.text.setPlainText("x")
    rv.revert()
    assert sub.editor.cue(0).text == "最初の字幕"


def test_speakers_can_be_changed_for_many_rows_and_renamed(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    rv.table.selectAll()
    pump(qapp)
    assert rv._sels == [0, 1, 2] and rv.speaker_combo.currentIndex() == -1          # 混在
    rv._set_speaker_key(2)                                                          # Ctrl+2: 話者 2 に
    assert {c.speaker for c in sub.editor.cues} == {1}
    rv.select_row(0)
    rv.name_edit.setText("山田")
    rv._on_rename()
    assert sub.editor.names == {1: "山田"} and rv.model.data(rv.model.index(0, 1)) == "山田"
    rv._set_speaker_key(0)
    assert sub.editor.cue(0).speaker is None


def test_the_speakers_tab_lists_merges_and_renumbers(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    rv.tabs.set_key("speakers")
    rv._on_tab("speakers")
    assert rv.spk_model.rowCount() == 2 and rv.stack.currentIndex() == 1
    assert rv.spk_target.count() == 2
    rv.spk_table.selectRow(1)
    pump(qapp)
    assert rv.btn_spk_merge.isEnabled()
    rv._spk_merge()
    assert len(sub.editor.speakers()) == 1
    rv.spk_table.selectRow(0)
    rv.spk_name.setText("佐藤")
    rv._spk_rename()
    assert list(sub.editor.names.values()) == ["佐藤"]


def test_the_export_preview_shows_what_will_be_written(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    rv.tabs.set_key("text")
    rv._on_tab("text")
    rv.fmt.set_key("srt")
    rv._show_text_view()
    assert "最初の字幕" in rv.preview_text.toPlainText() and "-->" in rv.preview_text.toPlainText()
    rv.sw_sp.setChecked(False)
    pump(qapp, 150)
    assert "話者" not in rv.preview_text.toPlainText()
    rv.fmt.set_key("md")
    rv._show_text_view()
    assert "最初の字幕" in rv.preview_text.toPlainText()


def test_save_writes_the_files_and_the_panel_shows_it_is_saved(win, qapp, tmp_path, monkeypatch):
    from snipsync.gui import saver as sv
    monkeypatch.setattr(sv, "rewrite_timeline", lambda **kw: (True, "x", None))
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    assert rv.btn_save.isEnabled() and rv.dirty_lbl.text()
    assert rv.save() is True
    pump(qapp)
    assert (tmp_path / "talk.srt").exists() and not sub.unsaved and not rv.dirty_lbl.text() and doc.status == "saved"
    assert win.files.model.item(0).data(Qt.UserRole) == "saved"


def test_save_as_asks_for_a_place(win, qapp, tmp_path, monkeypatch):
    from snipsync.gui import review_panel as rp
    from snipsync.gui import saver as sv
    monkeypatch.setattr(sv, "rewrite_timeline", lambda **kw: (True, "x", None))
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path).paths.clear()
    monkeypatch.setattr(rp.QFileDialog, "getSaveFileName", staticmethod(lambda *a, **k: (str(tmp_path / "chosen.srt"), "")))
    assert win.review.save() is True                                    # 宛先が無い: 「名前を付けて保存」になる
    assert (tmp_path / "chosen.srt").exists()
    monkeypatch.setattr(rp.QFileDialog, "getSaveFileName", staticmethod(lambda *a, **k: ("", "")))
    assert win.review.save_as() is False


def test_clicking_a_time_plays_from_the_cue_in_the_source_not_the_previews_time(win, qapp, tmp_path, monkeypatch):
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)
    win.work.wave.set_selection((2.0, 4.0))
    win.work.add_manual(CUT)                                             # 字幕の時刻は、付け直される
    pump(qapp)
    calls, notes = [], []
    pb = win.ctx.playback
    monkeypatch.setattr(type(pb), "available", property(lambda s: True))
    monkeypatch.setattr(type(pb), "ready", property(lambda s: True))
    monkeypatch.setattr(pb, "play_from_source", lambda sec: calls.append(sec))
    monkeypatch.setattr(win.review, "flash", notes.append)
    n = len(win.review.sub.editor)
    win.review._play_cue(n - 1)                                          # あとの字幕: 編集後 3.0 秒 = 元の 5.0 秒
    assert calls == [pytest.approx(5.0)]
    monkeypatch.setattr(type(pb), "ready", property(lambda s: False))
    win.review._play_cue(0)
    assert notes and notes[-1] == win.tr_("ed_play_not_ready")


def test_deleting_with_the_cut_switch_marks_the_cut_on_the_waveform_preview(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    rv.cut_switch.setChecked(True)
    rv.select_row(2)
    rv.delete()
    assert sub.editor.cuts and doc.subtitle_cuts == [pytest.approx(sub.editor.cuts[0], abs=1e-6)] or doc.subtitle_cuts
    assert win.ctx.preview.stale
    assert "1" in rv.cut_info.text()
    rv.undo()
    assert not sub.editor.cuts and doc.subtitle_cuts == []


# ── メイン画面 ───────────────────────────────────────────────────────────────────────────
def test_the_main_window_shows_everything_in_one_window_and_switches_language(win, qapp):
    assert win.windowTitle() == win.tr_("title") and win.btn_start.text() == win.tr_("btn_start")
    assert not win.btn_start.isEnabled()                                  # ファイルが無いうちは、始められない
    win.tr_.set_lang("en")
    pump(qapp)
    assert win.btn_start.text() == win.tr_("btn_start") and win.windowTitle() == win.tr_("title")
    assert win.review.tabs._buttons["edit"].text() == win.tr_("rv_tab_subs")
    assert win.settings_panel.tabs._buttons["cut"].text() == win.tr_("tab_cut")


def test_the_start_button_follows_the_files_and_the_run_state(win, qapp, tmp_path):
    load_media(win, qapp, tmp_path)
    assert win.btn_start.isEnabled() and not win.btn_stop.isEnabled()
    win.run.running = True
    win._update_state()
    assert not win.btn_start.isEnabled() and win.btn_stop.isEnabled() and win.state_lbl.text() == win.tr_("state_running", 1, 0)
    win.run.stop_requested = True
    win._update_state()
    assert win.state_lbl.text() == win.tr_("state_stopping")
    win.run.running = win.run.stop_requested = False
    win._update_state()


def test_starting_without_files_or_with_missing_files_explains(win, qapp, tmp_path):
    assert win.run.start() == "warn_no_file"
    win.project.files = [FileDoc(str(tmp_path / "gone.wav"))]
    assert win.run.start() == "err_not_found"


def test_dropping_files_replaces_the_list_and_dropping_a_subtitle_opens_it(win, qapp, tmp_path, monkeypatch):
    f = tmp_path / "talk.wav"
    f.write_bytes(b"")
    srt = tmp_path / "x.srt"
    srt.write_text("1\n00:00:00,000 --> 00:00:01,000\nこんにちは\n", encoding="utf-8")
    from PySide6.QtCore import QMimeData, QUrl

    def drop(paths):
        mime = QMimeData()
        mime.setUrls([QUrl.fromLocalFile(str(p)) for p in paths])
        win.dropEvent(SimpleNamespace(mimeData=lambda: mime))

    drop([f])
    assert [d.name for d in win.project.files] == ["talk.wav"]
    drop([srt])
    pump(qapp)
    assert win.project.current.sub is not None and win.project.current.sub.editor.cue(0).text == "こんにちは"


def test_reopening_an_srt_without_its_video_goes_to_its_own_entry(win, qapp, tmp_path):
    """元の動画が無い .srt を開き直したら、その .srt の欄に載せる（いま選んでいる別のファイルを上書きしない）。"""
    srt = tmp_path / "solo.srt"
    srt.write_text("1\n00:00:00,000 --> 00:00:01,000\nこんにちは\n", encoding="utf-8")
    assert win.open_subtitle_path(srt)
    pump(qapp)
    (tmp_path / "other.wav").write_bytes(b"")
    win.project.add_files([str(tmp_path / "other.wav")])                    # 一覧に足す（選び直さない）
    win.project.select(win.project.index_of(str(tmp_path / "other.wav")))
    pump(qapp)
    other = win.project.current
    assert other.name == "other.wav" and len(win.project.files) == 2
    assert win.open_subtitle_path(srt)
    pump(qapp)
    assert other.sub is None
    solo = win.project.doc_for(str(srt))
    assert solo is not None and solo.sub is not None and win.project.current is solo


def test_opening_a_session_restores_the_source_the_manual_cuts_and_the_subtitles(win, qapp, tmp_path):
    media = tmp_path / "talk.wav"
    media.write_bytes(b"")
    sub = SubtitleDoc(cues=[Cue(0.0, 2.0, "a", 0), Cue(5.0, 8.0, "b", 1)], stem="talk", paths={"srt": tmp_path / "talk.srt"},
                      source=str(media), settings={"margin": 0.7, "manual": [[2.0, 4.0, "cut", 8.0]]},
                      timeline=timeline(tmp_path, chunks=[[0, 60, 1.0], [120, 300, 1.0]]))
    (tmp_path / "talk.srt").write_text("x", encoding="utf-8")
    sub.write_session(lambda *a: None, lambda *a: "")
    assert win.open_subtitle_path(tmp_path / "talk.snipsync.json")
    pump(qapp)
    doc = win.project.current
    assert doc.name == "talk.wav" and doc.sub.editor.cue(1).text == "b"
    assert [(e.start, e.end) for e in doc.manual] == [(2.0, 4.0)] and win.settings.margin == 0.7
    assert doc.status == "saved"


def test_closing_with_unsaved_subtitles_asks_and_can_be_cancelled(win, qapp, tmp_path, monkeypatch):
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)

    class FakeBox:
        answer = "cancel"

        def __init__(self, *a):
            self._btn = {}

        def setWindowTitle(self, *_): ...
        def setText(self, *_): ...

        def addButton(self, text, role):
            self._btn[role] = object()
            return self._btn[role]

        def exec(self):
            return 0

        def clickedButton(self):
            return {"cancel": self._btn[QMessageBox.RejectRole], "discard": self._btn[QMessageBox.DestructiveRole]}[self.answer]

    from snipsync.gui import main_window as mw
    monkeypatch.setattr(mw, "QMessageBox", type("Q", (FakeBox,), {"AcceptRole": QMessageBox.AcceptRole,
                                                                 "DestructiveRole": QMessageBox.DestructiveRole,
                                                                 "RejectRole": QMessageBox.RejectRole}))
    assert win.confirm_unsaved() is False
    mw.QMessageBox.answer = "discard"
    assert win.confirm_unsaved() is True


def test_closing_while_processing_asks_and_stops_auto_editor(win, qapp, monkeypatch):
    """処理中に窓を閉じると、確かめる。閉じるなら、止めて、動いている auto-editor を残さず終わらせる。"""
    from PySide6.QtGui import QCloseEvent

    from snipsync.gui import main_window as mw

    class FakeBox:
        answer = "cancel"

        def __init__(self, *a):
            self._btn = {}

        def setWindowTitle(self, *_): ...
        def setText(self, *_): ...

        def addButton(self, text, role):
            self._btn[role] = object()
            return self._btn[role]

        def exec(self):
            return 0

        def clickedButton(self):
            return {"cancel": self._btn[QMessageBox.RejectRole], "close": self._btn[QMessageBox.DestructiveRole]}[self.answer]

    killed = []
    monkeypatch.setattr(mw, "kill_running_children", lambda: killed.append(True))
    monkeypatch.setattr(mw, "QMessageBox", type("Q", (FakeBox,), {"DestructiveRole": QMessageBox.DestructiveRole,
                                                                 "RejectRole": QMessageBox.RejectRole}))
    monkeypatch.setattr(win, "exit_now", lambda: None)
    win.run.running = True
    try:
        ev = QCloseEvent()
        win.closeEvent(ev)
        assert not ev.isAccepted() and not win.run.stop_requested and not killed       # やめた: 処理を続ける
        mw.QMessageBox.answer = "close"
        ev = QCloseEvent()
        ev.ignore()
        win.closeEvent(ev)
        assert ev.isAccepted() and win.run.stop_requested and killed
    finally:
        win.run.running = False


def test_the_log_panel_colors_counts_saves_and_clears(win, qapp, tmp_path, monkeypatch):
    lp = win.log_panel
    win.ctx.log("hello", "info")
    win.ctx.log("oops", "error")
    pump(qapp)
    assert "hello" in lp.plain() and "oops" in lp.plain() and lp.error_count == 1
    from snipsync.gui import side_panels as sp
    monkeypatch.setattr(sp.QFileDialog, "getSaveFileName", staticmethod(lambda *a, **k: (str(tmp_path / "log.txt"), "")))
    lp.save()
    text = (tmp_path / "log.txt").read_text(encoding="utf-8-sig")
    assert text.startswith("SnipSync") and "hello" in text
    lp.clear()
    assert lp.plain() == "" and lp.error_count == 0


def test_the_log_can_be_hidden_and_shows_the_number_of_warnings_while_hidden(win, qapp):
    win.outer_split.setSizes([600, 100])
    win.toggle_log()
    assert win.outer_split.sizes()[1] == 0
    win.ctx.log("warn!", "warn")
    pump(qapp)
    assert "(" in win.btn_log.text()
    win.toggle_log()
    assert win.outer_split.sizes()[1] > 0


# ── 設定の欄 ──────────────────────────────────────────────────────────────────────────────
def test_settings_widgets_and_the_model_follow_each_other(win, qapp):
    sp, m = win.settings_panel, win.settings
    sp.threshold.slider.setValue(30)                                      # 0〜50 を 100 等分: 15.0
    assert m.threshold == pytest.approx(15.0)
    m.set(margin=1.0)
    assert sp.margin.value() == pytest.approx(1.0)
    sp.method.set_key("vad")
    sp.method.changed.emit("vad")
    assert m.cut_mode == "vad" and not sp.threshold.isEnabled()           # 声で判定: しきい値は使わない
    sp.speed_edit.setText("12")
    sp._commit_speed()
    assert m.speed == 12.0
    sp.silence.changed.emit("speed")
    assert m.silence == "speed" and sp.speed_edit.isEnabled()
    sp.export.changed.emit("media")
    assert m.export == "media" and not sp.extras["markers"].isEnabled()
    sp.srt.setChecked(False)
    assert not m.srt and not sp.model_combo.isEnabled() and not sp.extras["txt"].isEnabled()
    sp.hotwords.setText("山田, 佐藤")
    sp.hotwords.editingFinished.emit()
    assert m.hotwords == "山田, 佐藤"


def test_settings_changes_that_affect_the_cuts_make_the_preview_stale(win, qapp, tmp_path):
    load_media(win, qapp, tmp_path)
    assert not win.ctx.preview.stale
    win.settings.set(txt=True)
    assert not win.ctx.preview.stale
    win.settings.set(threshold=12.0)
    assert win.ctx.preview.stale


def test_presets_are_saved_applied_and_deleted(win, qapp, monkeypatch):
    from snipsync.gui import settings_panel as sp_mod
    sp = win.settings_panel
    monkeypatch.setattr(sp_mod.QInputDialog, "getText", staticmethod(lambda *a, **k: ("速い設定", True)))
    win.settings.set(threshold=20.0, model="tiny")
    sp._on_preset_save()
    assert sp.preset_combo.findText("速い設定") >= 0
    win.settings.set(threshold=3.0, model="small")
    sp._on_preset_select(sp.preset_combo.findText("速い設定"))
    assert win.settings.threshold == 20.0 and win.settings.model == "tiny"
    sp._on_preset_delete()
    assert sp.preset_combo.findText("速い設定") < 0


def test_settings_are_remembered_at_exit(win, qapp):
    from snipsync.presets import load_store
    win.settings.set(margin=1.3)
    win.exit_now()
    assert load_store()["last_used"]["margin"] == 1.3


# ── 補助の画面 ────────────────────────────────────────────────────────────────────────────
def test_the_manual_list_dialog_lists_and_removes_sections(win, qapp, tmp_path):
    from snipsync.gui.dialogs import open_manual_list
    doc = load_media(win, qapp, tmp_path)
    doc.manual = [ManualEdit(1.0, 2.0, CUT), ManualEdit(3.0, 5.0, SPEED, 4.0)]
    open_manual_list(win)
    dlg = win._manual_dlg
    assert dlg.btn_all.isEnabled() and "×" in dlg.describe(doc.manual[1]) or "4" in dlg.describe(doc.manual[1])
    win.work.remove_manual(doc.manual[0])
    pump(qapp)
    assert len(doc.manual) == 1
    dlg.close()


def test_the_polish_dialog_makes_the_paste_files(win, qapp, tmp_path):
    from snipsync.gui.dialogs import PolishDialog
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    dlg = PolishDialog(win, sub)
    dlg.mode.set_key("paste")
    dlg._show_mode()
    dlg._run()
    pump(qapp)
    assert dlg.out_dir is not None and dlg.out_dir.exists() and any(dlg.out_dir.iterdir())
    dlg.close()


def test_the_update_dialog_shows_findings_and_lets_one_skip(win, qapp, monkeypatch):
    from snipsync.core import updater
    from snipsync.gui import dialogs
    from snipsync.gui.update_logic import Findings
    monkeypatch.setattr(updater, "save_state", lambda s: None)
    monkeypatch.setattr(updater, "load_state", lambda: {"check_enabled": True, "skip_version": "", "skip_models": {}, "last_check": 0})
    release = updater.Release("9.9.9", "v9.9.9", "## 日本語\n新機能", "https://example.com", "", 0, "")
    dlg = dialogs.UpdateDialog(win, Findings(release=release, latest="9.9.9"))
    assert dlg.findings.release.version == "9.9.9" and dlg.btn_check.isEnabled()
    dlg._skip_app()
    assert dlg.prefs["skip_version"] == "9.9.9"
    dlg2 = dialogs.UpdateDialog(win, Findings(app_error="boom"))
    assert dlg2.findings.app_error == "boom"
    dlg2.close()


def test_files_panel_cannot_remove_while_running(win, qapp, tmp_path):
    load_media(win, qapp, tmp_path)
    win.run.running = True
    win.files.btn_remove.click()
    assert len(win.project.files) == 1
    win.run.running = False
    win.files.btn_remove.click()
    assert win.project.files == []


def test_removing_files_with_unsaved_subtitles_asks_first(win, qapp, tmp_path, monkeypatch):
    """一覧から外すと、そのファイルの字幕は消える。保存していなければ、外す前に確かめる。"""
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)
    asked, answer = [], {"ok": False}
    monkeypatch.setattr(win, "confirm_unsaved", lambda docs=None: asked.append(list(docs or [])) or answer["ok"])
    win.files.btn_remove.click()
    assert asked == [[doc]] and win.project.files == [doc]                      # やめた: 外さない
    answer["ok"] = True
    win.files.btn_remove.click()
    assert win.project.files == []


# ── 利用者の指摘（2026-10-25）への修正 ─────────────────────────────────────────────────────
def test_the_waveform_follows_the_playhead_again_after_the_user_zoomed(win, qapp, tmp_path):
    """拡大・移動を操作すると、追いかけを止める。再生を始める・位置を指定する（jumped）たびに、また追いかける。"""
    load_media(win, qapp, tmp_path)
    w = win.work.wave
    w.zoom_time(0.25, 1.0)
    w.pan(0.5)                                   # 利用者の操作
    before = w.view()[0]
    w.follow(8.0)
    assert w.view()[0] == before                 # 操作のあとは、動かさない
    win.playback.jumped.emit()                   # 再生の開始・字幕の時刻を押した
    w.follow(8.0)
    a, b = w.view()
    assert a < 8.0 < b and a != before and (a + b) / 2 == pytest.approx(8.0, abs=0.2)     # 真ん中に来る


def test_every_way_of_moving_the_playhead_tells_the_waveform(win, qapp, tmp_path, monkeypatch):
    load_media(win, qapp, tmp_path)
    pb, seen = win.playback, []
    pb.jumped.connect(lambda: seen.append(1))
    monkeypatch.setattr(pb, "_with_player", lambda action: None)
    pb.play_from_source(3.0)
    pb.play_from_edited(3.0)
    pb.seek_source(3.0)
    pb.next_cut()
    pb.prev_cut()
    assert len(seen) == 5


def test_a_stopped_playhead_clicked_inside_the_view_does_not_scroll_the_waveform(win, qapp, tmp_path):
    load_media(win, qapp, tmp_path)
    w = win.work.wave
    w.zoom_time(0.5, 5.0)
    w.resume_follow()
    a = w.view()[0]
    win.work._on_position(w.view()[1] - 0.2, 0.0)          # 見える範囲の右寄りを、停止中に押した
    assert w.view()[0] == a


def test_playback_speed_goes_up_to_16x():
    import numpy as np

    from snipsync.core.player import RATES, stretch
    assert RATES[-1] == 16.0 and RATES == tuple(sorted(RATES)) and 1.0 in RATES
    out = stretch(np.sin(np.linspace(0, 400, 48000)).astype(np.float32), 24000, 16.0)
    assert 0.5 * 48000 / 16 < len(out) < 1.5 * 48000 / 16


def test_ctrl_enter_splits_in_the_subtitle_area_and_starts_processing_elsewhere(win, qapp, tmp_path, monkeypatch):
    """同じキーを 2 つの動作に割り当てると、Qt は、どちらも実行しなかった（曖昧なキー）。1 つにまとめて、場所で分ける。"""
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)
    calls = []
    monkeypatch.setattr(type(win), "start_run", lambda self: calls.append("start"))
    monkeypatch.setattr(type(win.review), "split", lambda self: calls.append("split"))
    win.show()
    for target, expect in ((win.review.table, "split"), (win.review.text, "split"), (win.files, "start"), (win.settings_panel, "start")):
        target.setFocus()
        pump(qapp)
        calls.clear()
        QTest.keyClick(qapp.focusWidget() or win, Qt.Key_Return, Qt.ControlModifier)
        assert calls == [expect], (type(target).__name__, calls)
    calls.clear()
    win.files.setFocus()
    pump(qapp)
    QTest.keyClick(qapp.focusWidget() or win, Qt.Key_Enter, Qt.ControlModifier)       # テンキーの Enter
    assert calls == ["start"]


def test_starting_asks_first_when_subtitles_are_unsaved(win, qapp, tmp_path, monkeypatch):
    """処理を始めると、いまの字幕は作り直される。保存していない字幕を、黙って捨てない。"""
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)
    started = []
    monkeypatch.setattr(win.run, "start", lambda docs=None: started.append(1))
    monkeypatch.setattr(win, "confirm_unsaved", lambda docs=None: False)
    win.start_run()
    assert not started
    monkeypatch.setattr(win, "confirm_unsaved", lambda docs=None: True)
    win.start_run()
    assert started == [1]


def test_add_keeps_the_list_and_takes_subtitles_and_sessions_too(win, qapp, tmp_path, monkeypatch):
    load_media(win, qapp, tmp_path, "a.wav")
    b = tmp_path / "b.wav"
    b.write_bytes(b"")
    srt = tmp_path / "c.srt"
    srt.write_text("1\n00:00:00,000 --> 00:00:02,000\nこんにちは\n", encoding="utf-8")
    monkeypatch.setattr(QMessageBox, "question", lambda *a, **k: QMessageBox.No)
    win.add_paths([str(b), str(srt)])
    names = [d.name for d in win.project.files]
    assert names[:2] == ["a.wav", "b.wav"] and len(names) == 3 and "c.srt" in names[2]


def test_dropping_and_opening_both_add_to_the_list_and_never_remove_files(win, qapp, tmp_path, monkeypatch):
    """「開く」と「追加」は、1 つにまとめた。どちらも足すだけ。一覧を空にするのは、「すべて選ぶ」→「外す」。"""
    load_media(win, qapp, tmp_path, "a.wav")
    b, c = tmp_path / "b.wav", tmp_path / "c.wav"
    b.write_bytes(b"")
    c.write_bytes(b"")
    from PySide6.QtCore import QMimeData, QUrl
    mime = QMimeData()
    mime.setUrls([QUrl.fromLocalFile(str(b))])

    class Drop:
        def mimeData(self):
            return mime
    win.dropEvent(Drop())
    assert [d.name for d in win.project.files] == ["a.wav", "b.wav"]
    monkeypatch.setattr(QFileDialog, "getOpenFileNames", lambda *a, **k: ([str(c)], ""))
    win.open_media()                                                 # 「開く…」
    assert [d.name for d in win.project.files] == ["a.wav", "b.wav", "c.wav"]
    monkeypatch.setattr(QFileDialog, "getExistingDirectory", lambda *a, **k: str(tmp_path))
    win.open_folder()                                                # 重なるものは、足さない
    assert [d.name for d in win.project.files] == ["a.wav", "b.wav", "c.wav"]
    win.files.btn_all.click()
    win.files.btn_remove.click()                                     # すべて選ぶ → 外す
    assert win.project.files == []


def test_start_processes_only_the_selected_files(win, qapp, tmp_path, monkeypatch):
    for n in ("a.wav", "b.wav", "c.wav"):
        (tmp_path / n).write_bytes(b"")
    assert win.set_files([str(tmp_path / n) for n in ("a.wav", "b.wav", "c.wav")])
    pump(qapp)
    got = []
    monkeypatch.setattr(win.run, "start", lambda docs=None: got.append([d.name for d in docs]))
    win.start_run()                                                  # 選びを変えていない: いま見ている 1 件だけ
    assert got[-1] == ["a.wav"] and win.btn_start.text() == win.tr_("btn_start")
    win.files.view.selectionModel().select(win.files.model.index(2, 0), QItemSelectionModel.Select)    # Ctrl で、3 つ目を足す
    pump(qapp)
    assert [d.name for d in win.files.selected_docs()] == ["a.wav", "c.wav"]
    assert win.btn_start.text() == win.tr_("btn_start_n", 2)
    win.start_run()
    assert got[-1] == ["a.wav", "c.wav"]                             # 上から順だが、選んだものだけ
    win.project.select(1)                                            # 選びの外のファイルを見る: そのファイルだけの選びになる
    pump(qapp)
    assert [d.name for d in win.files.selected_docs()] == ["b.wav"]
    win.files.btn_all.click()
    pump(qapp)
    win.start_run()
    assert got[-1] == ["a.wav", "b.wav", "c.wav"]


def test_a_run_changes_only_the_files_it_was_given(win, qapp, tmp_path, monkeypatch):
    for n in ("a.wav", "b.wav"):
        (tmp_path / n).write_bytes(b"")
    win.set_files([str(tmp_path / "a.wav"), str(tmp_path / "b.wav")])
    pump(qapp)
    a, b = win.project.files
    keep = object()
    b.sub = keep
    monkeypatch.setattr(win.run.jobs, "submit", lambda *args, **kw: None)         # 処理は、動かさない
    assert win.run.start([a]) is None
    assert a.sub is None and a.status == "queued" and b.sub is keep and b.status != "queued"
    assert win.run.total == 1


def test_the_selection_survives_status_changes_and_removing_keeps_the_rest(win, qapp, tmp_path):
    for n in ("a.wav", "b.wav", "c.wav", "d.wav"):
        (tmp_path / n).write_bytes(b"")
    win.set_files([str(tmp_path / n) for n in ("a.wav", "b.wav", "c.wav", "d.wav")])
    pump(qapp)
    sm = win.files.view.selectionModel()
    for r in (1, 3):
        sm.select(win.files.model.index(r, 0), QItemSelectionModel.Select)
    pump(qapp)
    assert [d.name for d in win.files.selected_docs()] == ["a.wav", "b.wav", "d.wav"]
    win.project.files[2].set_status("processing")                    # 状態が変わって、一覧が作り直されても、選びは残る
    pump(qapp)
    assert [d.name for d in win.files.selected_docs()] == ["a.wav", "b.wav", "d.wav"]
    win.files.btn_remove.click()
    assert [d.name for d in win.project.files] == ["c.wav"]


def test_the_empty_message_follows_the_language(win, qapp, tmp_path):
    load_media(win, qapp, tmp_path)
    ja = win.review.empty_lbl.text()
    assert "処理" in ja
    win.tr_.set_lang("en")
    win.relabel()
    assert "processed" in win.review.empty_lbl.text()
    win.tr_.set_lang("ja")
    win.relabel()
    assert win.review.empty_lbl.text() == ja


def test_changing_a_subtitle_setting_after_processing_says_it_is_not_reflected_yet(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    sub.settings = {**win.settings.to_dict(), "manual": []}
    win.review._update_stale()
    assert win.review.stale_lbl.isHidden()
    win.settings.set(speakers="3")
    pump(qapp)
    assert not win.review.stale_lbl.isHidden() and "話者の人数" in win.review.stale_lbl.text()
    win.settings.set(speakers="auto")
    pump(qapp)
    assert win.review.stale_lbl.isHidden()
    win.settings.set(margin=0.5)                               # カットの設定は、字幕には効かない
    pump(qapp)
    assert win.review.stale_lbl.isHidden()


def test_the_table_marks_the_row_being_played_and_tints_rows_by_speaker(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)
    m = win.review.model
    assert [m.row_at_source(t) for t in (1.0, 4.5, 6.0, 9.0)] == [0, -1, 2, -1]
    m.set_playing(2)
    assert m.playing == 2
    m.set_playing(-1)
    from PySide6.QtCore import Qt as _Qt
    bg0, bg1 = (m.data(m.index(r, 0), _Qt.BackgroundRole).color().name() for r in (0, 1))
    assert bg0 != bg1 and bg0 != "#1b1c1f"                    # 話者ごとに、違う色で染まる（地とも違う）
    assert m.data(m.index(0, 1), _Qt.ForegroundRole) is not None     # 話者の列の文字も、話者の色


# ── 手動のカット・倍速を、元に戻す。カットで消えた字幕は、カットを外すと戻る ─────────────────────────────────
def _cut(win, a, b, action="cut"):
    win.work.wave.set_selection((a, b))
    win.work.add_manual(action)
    pump(QApplication.instance())


def test_ctrl_z_undoes_a_manual_edit_wherever_the_focus_is_and_ctrl_y_redoes_it(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    assert not win.btn_undo.isEnabled()
    _cut(win, 1.0, 3.0)
    _cut(win, 6.0, 7.0, "speed")
    assert len(doc.manual) == 2 and win.btn_undo.isEnabled() and not win.btn_redo.isEnabled()
    win.files.setFocus()
    pump(qapp)
    QTest.keyClick(qapp.focusWidget() or win, Qt.Key_Z, Qt.ControlModifier)
    assert len(doc.manual) == 1 and win.btn_redo.isEnabled()
    QTest.keyClick(qapp.focusWidget() or win, Qt.Key_Z, Qt.ControlModifier)
    assert doc.manual == [] and not win.btn_undo.isEnabled()
    QTest.keyClick(qapp.focusWidget() or win, Qt.Key_Y, Qt.ControlModifier)
    assert len(doc.manual) == 1 and doc.manual[0].action == "cut"
    _cut(win, 8.0, 9.0)                                           # 戻したあとに、別の操作をすると、やり直せなくなる
    assert not win.btn_redo.isEnabled()
    win.btn_undo.click()                                          # ボタンでも、同じ
    assert len(doc.manual) == 1


def test_subtitles_swallowed_by_a_manual_cut_come_back_when_the_cut_is_removed_or_undone(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    assert [c.text for c in sub.editor.cues] == ["最初の字幕", "二つ目", "あとの字幕"]
    _cut(win, 1.9, 4.1)                                            # 1 つ目の後ろ・2 つ目の全部を切る
    assert [c.text for c in sub.editor.cues] == ["最初の字幕", "あとの字幕"]
    edit = doc.manual[0]
    win.work.remove_manual(edit)                                   # 手動の区間を外す
    pump(qapp)
    assert [(c.text, c.start, c.end) for c in sub.editor.cues] == [("最初の字幕", 0.0, 2.0), ("二つ目", 2.0, 4.0), ("あとの字幕", 5.0, 8.0)]
    win.ctx.history.undo()                                         # 外したのを、元に戻す: また消える
    pump(qapp)
    assert [c.text for c in sub.editor.cues] == ["最初の字幕", "あとの字幕"]
    win.ctx.history.undo()                                         # カットそのものを、元に戻す: 戻る
    pump(qapp)
    assert [c.text for c in sub.editor.cues] == ["最初の字幕", "二つ目", "あとの字幕"] and doc.manual == []


def test_undo_takes_back_the_newest_operation_first_whether_it_was_a_subtitle_edit_or_a_manual_cut(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    _cut(win, 6.0, 7.0, "speed")                                   # 1: 手動の編集
    win.review.table.selectRow(0)
    sub.editor.set_text(0, "直した")                                # 2: 字幕の編集（画面を通さず、履歴だけを作る）
    win.review._update_chrome()
    assert win.btn_undo.isEnabled()
    win.ctx.history.undo()                                         # 先に、字幕の編集が戻る
    assert sub.editor.cue(0).text == "最初の字幕" and len(doc.manual) == 1
    win.ctx.history.undo()                                         # 次に、手動の編集が戻る
    pump(qapp)
    assert doc.manual == []
    win.ctx.history.redo()
    pump(qapp)
    assert len(doc.manual) == 1


def test_undo_and_redo_are_per_file(win, qapp, tmp_path):
    a = load_media(win, qapp, tmp_path, "a.wav")
    _cut(win, 1.0, 2.0)
    (tmp_path / "b.wav").write_bytes(b"")
    win.project.add_files([str(tmp_path / "b.wav")])
    win.project.select(1)
    pump(qapp)
    assert not win.btn_undo.isEnabled()                            # b.wav には、戻す操作が無い
    win.project.select(0)
    pump(qapp)
    assert win.btn_undo.isEnabled() and len(a.manual) == 1


def test_the_speaker_table_shows_the_selected_speaker_like_the_subtitle_table(win, qapp, tmp_path):
    from snipsync.gui.review_panel import CueDelegate
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    rv.tabs.set_key("speakers")
    rv.tabs.changed.emit("speakers")
    pump(qapp)
    assert isinstance(rv.spk_table.itemDelegate(), CueDelegate)
    m = rv.spk_model
    assert m.rowCount() >= 2
    assert m.data(m.index(0, 0), Qt.UserRole) != m.data(m.index(1, 0), Qt.UserRole)      # 話者ごとに、違う色の帯
    rv.spk_table.selectRow(1)
    pump(qapp)
    pix = rv.spk_table.viewport().grab().toImage()
    row = rv.spk_table.visualRect(m.index(1, 0))
    other = rv.spk_table.visualRect(m.index(0, 0))
    sel = pix.pixelColor(row.left() + 200, row.center().y()).name()
    plain = pix.pixelColor(other.left() + 200, other.center().y()).name()
    assert sel != plain and sel == T_SELECT()                                            # 選んだ行は、選択の地の色


def T_SELECT():
    from snipsync.gui import theme as T
    return T.SELECT


def test_the_whisper_model_is_kept_for_the_next_run_and_let_go_when_another_model_is_chosen(win, qapp, tmp_path, monkeypatch):
    f = tmp_path / "a.wav"
    f.write_bytes(b"")
    win.set_files([str(f)])
    pump(qapp)
    run = win.run
    run.model_cache[("small", "cuda", "float16")] = object()
    monkeypatch.setattr(run.jobs, "submit", lambda *a, **k: None)              # 処理は、動かさない
    assert run.start() is None                                                   # 同じモデル: 手放さない
    assert ("small", "cuda", "float16") in run.model_cache and not run._release_timer.isActive()
    run.running = False
    win.settings.set(model="tiny")
    assert run.start() is None                                                   # 別のモデル: 前のを手放す
    assert run.model_cache == {}
    run.running = False
    run.model_cache["x"] = object()
    run._all_done((1, 1), None)                                                  # 終わったら、しばらくしてから手放す
    assert run._release_timer.isActive() and run.model_cache
    run.release_models()
    assert run.model_cache == {}


def test_the_gpu_caption_names_the_detected_gpu_and_says_when_it_is_unsupported(win, qapp):
    sp = win.settings_panel
    win.settings.caps.update({"gpu_status": "unsupported", "gpu_name": "AMD Radeon RX 7800 XT", "cuda": False})
    sp.relabel()
    text = sp.gpu_field.cap.text()
    assert "AMD Radeon RX 7800 XT" in text and "NVIDIA" in text and not sp.gpu.isEnabled()
    win.settings.caps.update({"gpu_status": "cuda", "gpu_name": "NVIDIA GeForce RTX 5070", "cuda": True})
    sp.relabel()
    assert "NVIDIA GeForce RTX 5070" in sp.gpu_field.cap.text() and sp.gpu.isEnabled()


# ── 複数選択での結合・削除と、DaVinci Resolve に合わせたキー ─────────────────────────────────────────────
def _key(qapp, widget, key, mods=Qt.NoModifier):
    widget.setFocus()
    pump(qapp, 20)
    QTest.keyClick(qapp.focusWidget() or widget, key, mods)
    for mod_key in (Qt.Key_Control, Qt.Key_Shift, Qt.Key_Alt):          # QTest は修飾キーを離さない。残ると、次の選択が「追加」になる
        QTest.keyRelease(widget, mod_key, Qt.NoModifier)
    pump(qapp, 20)


def test_ctrl_j_and_ctrl_d_work_on_several_selected_subtitles(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    rv.table.selectAll()
    pump(qapp)
    assert len(rv._sels) == 3 and rv._sel is None
    assert rv.btn_merge.isEnabled() and rv.btn_delete.isEnabled() and not rv.btn_split.isEnabled()
    _key(qapp, rv.table, Qt.Key_J, Qt.ControlModifier)                 # 続いた 3 件を、1 件に
    assert len(sub.editor) == 1 and sub.editor.cue(0).end == 8.0
    rv.table.selectAll()
    pump(qapp)
    win.ctx.history.undo()
    pump(qapp)
    assert len(sub.editor) == 3
    picked = QItemSelection(rv.model.index(0, 0), rv.model.index(0, 0))          # 0 番と 2 番（離れた 2 件）
    picked.select(rv.model.index(2, 0), rv.model.index(2, 0))
    rv.table.selectionModel().select(picked, QItemSelectionModel.ClearAndSelect | QItemSelectionModel.Rows)
    pump(qapp)
    assert rv._sels == [0, 2]
    _key(qapp, rv.table, Qt.Key_J, Qt.ControlModifier)                 # 離れているので、何も起きない
    assert len(sub.editor) == 3
    _key(qapp, rv.table, Qt.Key_D, Qt.ControlModifier)                 # 選んだ 2 件を、まとめて消す
    assert [c.text for c in sub.editor.cues] == ["二つ目"]
    win.ctx.history.undo()
    pump(qapp)
    assert len(sub.editor) == 3


def test_delete_key_removes_subtitles_but_not_while_typing_in_the_text_box(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    QTest.keyRelease(win, Qt.Key_Control, Qt.NoModifier)
    rv.select_row(1)
    pump(qapp)
    rv._focus_text("end")
    QTest.keyClick(rv.text, Qt.Key_Backspace)                              # 入力欄では、文字を消すだけ
    pump(qapp, 40)
    assert len(sub.editor) == 3 and sub.editor.cue(1).text == "二つ"
    _key(qapp, rv.table, Qt.Key_Delete)                                # 表では、字幕を消す
    assert len(sub.editor) == 2


def test_playback_keys_follow_resolve_and_up_down_leave_tables_alone(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    attach_subs(win, qapp, doc, tmp_path)
    win.review.select_row(0)
    pump(qapp)
    jumps = []
    win.playback.jumped.connect(lambda: jumps.append(1))
    anchor = win.btn_undo                                              # 矢印キーを使わない部品
    _key(qapp, anchor, Qt.Key_Down)                                    # 次のカット点
    _key(qapp, anchor, Qt.Key_Up)                                      # 前のカット点
    assert len(jumps) == 2
    _key(qapp, anchor, Qt.Key_L)                                       # 再生
    _key(qapp, anchor, Qt.Key_Space)                                   # 再生・一時停止
    assert len(jumps) == 4
    _key(qapp, anchor, Qt.Key_K)                                       # 再生中でなければ、何もしない
    assert len(jumps) == 4
    before = len(jumps)
    _key(qapp, win.review.text, Qt.Key_Up)                             # 入力欄の中の移動に使われる
    _key(qapp, win.review.table, Qt.Key_Down)                          # 表の中の移動に使われる
    assert len(jumps) == before


def test_ctrl_backslash_splits_at_the_cursor_and_the_key_list_names_the_new_keys(win, qapp, tmp_path):
    doc = load_media(win, qapp, tmp_path)
    sub = attach_subs(win, qapp, doc, tmp_path)
    rv = win.review
    rv.select_row(0)
    cur = rv.text.textCursor()
    cur.setPosition(2)
    rv.text.setTextCursor(cur)
    _key(qapp, rv.text, Qt.Key_Backslash, Qt.ControlModifier)
    assert len(sub.editor) == 4
    keys = {s.key().toString() for s in win.findChildren(QShortcut)}
    assert {"Ctrl+Shift+Z", "Ctrl+I", "L", "J", "K", "Up", "Down"} <= keys
    for key in ("sc_play_toggle", "sc_faster", "sc_slower", "sc_pause", "sc_cut_prev", "sc_cut_next", "sc_open", "sc_note"):
        assert win.tr_(key) != key


def test_l_and_j_step_the_playback_speed_and_l_after_a_stop_starts_again_at_1x(win, qapp, monkeypatch):
    from types import SimpleNamespace
    if not hasattr(win.work, "rate"):
        pytest.skip("音声を再生する部品（sounddevice）が無い環境")
    pb = win.playback
    monkeypatch.setattr(pb, "player", SimpleNamespace(playing=True, loaded=False, close=lambda: None, unload=lambda: None))
    seen = []
    pb.rateChanged.connect(seen.append)
    pb.faster()
    pb.faster()
    assert pb.rate == 1.5 and seen == [1.25, 1.5] and win.work.rate.currentText() == "1.5×"      # 選択欄も、合わせて変わる
    pb.slower()
    assert pb.rate == 1.25 and win.work.rate.currentText() == "1.25×"
    for _ in range(20):
        pb.faster()
    assert pb.rate == 16.0                                                    # 最大で止まる
    for _ in range(20):
        pb.slower()
    assert pb.rate == 0.5                                                     # 最小で止まる
    toggled = []
    monkeypatch.setattr(pb, "toggle", lambda: toggled.append(1))
    pb.player.playing = False
    pb.set_rate(4.0)
    pb.slower()                                                               # 止まっているときの J は、何もしない
    assert pb.rate == 4.0 and not toggled
    pb.faster()                                                               # 止めたあとの L: 1 倍速に戻って、再生を始める
    assert pb.rate == 1.0 and toggled == [1] and win.work.rate.currentText() == "1×"
    pb.set_rate(3.0)
    pb.toggle()                                                               # Space は、速度を変えない（ここでは差し替えた toggle）
    assert pb.rate == 3.0


def test_the_shortcut_list_shows_every_key_as_a_key_cap_next_to_its_meaning(win, qapp):
    from snipsync.gui.dialogs import SHORTCUTS, ShortcutsDialog
    dlg = ShortcutsDialog(win)
    caps = {lb.text() for lb in dlg.findChildren(QLabel) if lb.property("role") == "keycap"}
    wanted = {k for _title, items in SHORTCUTS for keys, _text in items for k in keys}
    assert caps == wanted and {"L", "J", "K", "Space", "Ctrl+\\"} <= caps
    texts = {lb.text() for lb in dlg.findChildren(QLabel)}
    for title, items in SHORTCUTS:
        assert win.tr_(title) in texts
        assert all(win.tr_(text) in texts for _keys, text in items)
    dlg.deleteLater()
