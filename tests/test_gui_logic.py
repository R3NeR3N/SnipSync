"""Qt 版の、画面に依存しない部分（設定・ファイル一覧・字幕の文書・保存・仕事の順番待ち・プレビューの計算）。"""
import json
import os
import sys
import time
from pathlib import Path
from types import SimpleNamespace

import pytest

os.environ.setdefault("QT_QPA_PLATFORM", "offscreen")
sys.path.insert(0, str(Path(__file__).parent.parent / "src"))

pytest.importorskip("PySide6")

from PySide6.QtCore import QCoreApplication  # noqa: E402
from PySide6.QtWidgets import QApplication  # noqa: E402

from snipsync.core.autoeditor import CUT_SPEED  # noqa: E402
from snipsync.core.manualcuts import CUT, ManualEdit  # noqa: E402
from snipsync.core.subtitles import Cue  # noqa: E402
from snipsync.gui.document import SubtitleDoc, ViewOptions  # noqa: E402
from snipsync.gui.export import add_speaker_markers, stem_of_timeline, timeline_info  # noqa: E402
from snipsync.gui.project import FileDoc, Project  # noqa: E402
from snipsync.gui.runner import JobQueue  # noqa: E402
from snipsync.gui.settings import SettingsModel  # noqa: E402
from snipsync.gui.tasks import GuiCall  # noqa: E402
from snipsync.gui.translator import Translator  # noqa: E402
from snipsync.i18n import I18N  # noqa: E402


@pytest.fixture(scope="module")
def qapp():
    app = QApplication.instance() or QApplication([])
    yield app


def pump(app, ms: int = 60):
    end = time.time() + ms / 1000
    while time.time() < end:
        app.processEvents()
        time.sleep(0.005)


# ── 文言 ─────────────────────────────────────────────────────────────────────────────
def test_every_string_exists_in_both_languages():
    assert set(I18N["ja"]) == set(I18N["en"])


def test_the_translator_switches_language_and_tells_everyone(qapp):
    tr = Translator("ja")
    seen = []
    tr.changed.connect(lambda: seen.append(tr.lang))
    assert tr("btn_start") == I18N["ja"]["btn_start"]
    tr.set_lang("en")
    tr.set_lang("en")                                              # 同じ言語へは、知らせない
    assert seen == ["en"] and tr("btn_start") == I18N["en"]["btn_start"]
    assert tr("ed_count", 3) == I18N["en"]["ed_count"].format(3)
    assert "small" in tr.options("model_options")
    tr.set_lang("xx")
    assert tr.lang == "en"


# ── 設定 ─────────────────────────────────────────────────────────────────────────────
def test_settings_are_clamped_and_changes_are_announced(qapp):
    m = SettingsModel({"cuda": False, "sherpa": True, "whisper": True})
    seen = []
    m.changed.connect(seen.append)
    assert m.set(margin=5.0, threshold=-3, speed=0.2, line_chars=99) == {"margin", "threshold", "speed", "line_chars"}
    assert (m.margin, m.threshold, m.speed, m.line_chars) == (2.0, 0.0, 1.1, 60)
    assert m.set(margin=2.0) == set() and len(seen) == 1            # 変わらなければ、知らせない
    m.set(export="unknown", cut_mode="bad", silence="bad", model="not-a-model", speakers="99")
    assert (m.export, m.cut_mode, m.silence, m.speakers) == ("resolve", "threshold", "cut", "auto")
    assert m.model == "small"
    assert m.cut_changed({"threshold"}) and not m.cut_changed({"txt"})


def test_settings_that_the_pc_cannot_use_are_switched_off(qapp):
    m = SettingsModel({"cuda": False, "sherpa": False, "whisper": False})
    m.set(gpu=True, diarize=True, srt=True)
    assert (m.gpu, m.diarize, m.srt) == (False, False, False)
    assert m.apply_dict({"margin": 0.5, "nonsense": 1}) == {"margin"}


def test_settings_become_pipeline_parameters(qapp):
    m = SettingsModel({"cuda": True, "sherpa": True, "whisper": True})
    m.set(silence="speed", speed=6, speakers="3", diarize=True, markers=True, export="media", review=True, txt=True)
    p = m.build_params("en", [ManualEdit(1.0, 2.0, CUT)])
    assert p.silent_speed == 6 and p.num_speakers == 3 and p.diarize and p.ui_lang == "en"
    assert p.markers is False                                         # 動画・音声そのものを書き出すときは、マーカーを付けない
    assert p.hold_subtitles is True and p.txt and len(p.manual_edits) == 1
    m.set(silence="cut", speakers="auto", review=False)
    p = m.build_params("ja")
    assert p.silent_speed is None and p.num_speakers == -1 and p.hold_subtitles is False


# ── ファイル一覧 ───────────────────────────────────────────────────────────────────────
def test_the_project_keeps_media_only_and_tracks_the_current_file(qapp, tmp_path):
    for n in ("a.wav", "b.mp4", "notes.txt"):
        (tmp_path / n).write_bytes(b"")
    proj = Project()
    got = []
    proj.currentChanged.connect(lambda d: got.append(d.name if d else None))
    assert proj.set_files([str(tmp_path)]) is True                     # フォルダ: 対応する拡張子だけ
    assert [d.name for d in proj.files] == ["a.wav", "b.mp4"] and got == ["a.wav"]
    assert proj.select(1) and proj.current.name == "b.mp4" and proj.select(1) is False
    assert proj.add_files([str(tmp_path / "a.wav")]) == 0              # すでに有る
    assert proj.index_of(str(tmp_path / "b.mp4")) == 1 and proj.doc_for(str(tmp_path / "zzz.wav")) is None
    proj.remove(1)
    assert [d.name for d in proj.files] == ["a.wav"] and proj.current.name == "a.wav"
    proj.clear()
    assert proj.current is None and got[-1] is None
    assert proj.set_files([str(tmp_path / "notes.txt")]) is True or proj.files == []


def test_pending_subtitle_cuts_are_part_of_a_files_manual_sections(qapp):
    doc = FileDoc("x.wav")
    doc.manual = [ManualEdit(1.0, 2.0, CUT)]
    doc.subtitle_cuts = [(5.0, 6.0)]
    assert [(e.start, e.end) for e in doc.all_manual()] == [(1.0, 2.0), (5.0, 6.0)]


# ── 字幕の文書 ───────────────────────────────────────────────────────────────────────────
TB = 30.0
BASE = [[0, 300, 1.0]]                       # 30fps で 10 秒、ぜんぶ残す


def timeline(tmp_path, chunks=None, export="resolve", base=True):
    tl = {"path": str(tmp_path / "talk_snipsynced.fcpxml"), "source": str(tmp_path / "talk.mp4"), "tb": TB,
          "chunks": chunks or BASE, "export": export, "markers": False}
    if base:
        tl["base_chunks"] = BASE
    return tl


def sub_doc(tmp_path, **kw):
    cues = [Cue(0.0, 2.0, "最初", 0), Cue(5.0, 8.0, "あとの字幕", 1)]
    kw.setdefault("timeline", timeline(tmp_path))
    return SubtitleDoc(cues=cues, stem="talk", paths={"srt": tmp_path / "talk.srt"}, source=str(tmp_path / "talk.mp4"),
                       settings={"manual": []}, pending=True, **kw)


def test_a_manual_cut_moves_the_subtitles_and_can_be_taken_back(qapp, tmp_path):
    sub = sub_doc(tmp_path)
    out = sub.manual_changed([ManualEdit(2.0, 4.0, CUT)])
    assert out.applied and out.dropped == 0
    assert [(c.start, c.end) for c in sub.editor.cues] == [(0.0, 2.0), (3.0, 6.0)]
    assert sub.retimed and sub.editor.dirty and sub.settings["manual"][0][2] == "cut"
    assert not sub.timeline.get("export_pending")                      # まだ一度も保存していない: 保存で、書き直す
    assert sub.needs_rewrite
    sub.manual_changed([])
    assert [(c.start, c.end) for c in sub.editor.cues] == [(0.0, 2.0), (5.0, 8.0)] and sub.settings["manual"] == []


def test_saving_a_subtitle_cut_keeps_the_subtitles_a_manual_cut_swallowed(qapp, tmp_path):
    """字幕を消すと同時にカットした印を保存で反映しても、手動のカットに飲まれた字幕は、カットを外すと戻る。"""
    sub = sub_doc(tmp_path)
    sub.manual_changed([ManualEdit(4.5, 8.5, CUT)])                   # 「あとの字幕」は、手動のカットに飲まれる
    assert [c.text for c in sub.editor.cues] == ["最初"]
    sub.editor.delete_and_cut(0, sub.cut_range(0, 0.1))
    plan = sub.plan_cuts(overwrite=True)
    edits = sub.commit_cuts(plan)
    sub.manual_changed(list(edits))                                    # 手動のカット（4.5〜8.5）だけを外す
    assert [c.text for c in sub.editor.cues] == ["あとの字幕"]


def test_a_manual_cut_over_a_subtitle_drops_it_and_counts(qapp, tmp_path):
    sub = sub_doc(tmp_path)
    out = sub.manual_changed([ManualEdit(4.5, 8.5, CUT)])
    assert out.applied and out.dropped == 1 and [c.text for c in sub.editor.cues] == ["最初"]


def test_manual_changes_cannot_reach_cut_media_or_old_sessions(qapp, tmp_path):
    for kw, key in (({"timeline": timeline(tmp_path, export="media")}, "ed_manual_media"),
                    ({"timeline": timeline(tmp_path, base=False)}, "ed_manual_old")):
        sub = sub_doc(tmp_path, **kw)
        out = sub.manual_changed([ManualEdit(2.0, 4.0, CUT)])
        assert not out.applied and out.reason == key and not sub.retimed
    sub = SubtitleDoc(cues=[Cue(0.0, 1.0, "a", 0)])                     # 字幕だけ: タイムラインが無い
    assert sub.manual_changed([ManualEdit(2.0, 4.0, CUT)]).reason is None
    assert sub.source_of(1.0) is None and sub.source_bands() == []


def test_subtitle_times_map_to_the_source_and_to_bands_for_the_waveform(qapp, tmp_path):
    sub = sub_doc(tmp_path)
    sub.manual_changed([ManualEdit(2.0, 4.0, CUT)])
    assert sub.source_of(3.0) == pytest.approx(5.0)
    bands = sub.source_bands(selected=[1])
    assert [(round(a, 2), round(b, 2), sel) for a, b, _c, sel in bands] == [(0.0, 2.0, False), (5.0, 8.0, True)]


def test_deleting_a_subtitle_with_a_cut_mark_is_planned_and_committed(qapp, tmp_path):
    sub = sub_doc(tmp_path)
    rng = sub.cut_range(1, 0.1)
    assert rng == pytest.approx((4.9, 8.1))
    sub.editor.delete_and_cut(1, rng)
    plan = sub.plan_cuts(overwrite=True)
    assert plan["count"] == 1 and plan["saved"] == pytest.approx(3.2, abs=0.05) and plan["name"] == "talk_snipsynced.fcpxml"
    assert [c.text for c in plan["editor"].cues] == ["最初"]
    edits = sub.commit_cuts(plan)
    assert [(e.start, e.end) for e in edits] == [(4.9, 8.1)] and sub.timeline["export_pending"] and sub.settings["manual"]
    assert SubtitleDoc(cues=[Cue(0.0, 1.0, "a")]).plan_cuts(overwrite=True) is None


def test_the_document_renders_and_writes_the_chosen_formats(qapp, tmp_path):
    sub = sub_doc(tmp_path)
    opts = ViewOptions(timestamps=True, reading=True, speaker_names=False)
    text = sub.render("srt", opts, 20, "ja")
    assert "最初" in text and "話者" not in text
    out = sub.write_files(sub.editor.cues, [tmp_path / "talk.srt", tmp_path / "talk.txt"], opts, 20, "ja")
    assert out == ["talk.srt", "talk.txt"] and (tmp_path / "talk.txt").exists()
    assert sub.unsaved is True
    sub.mark_saved()
    assert sub.unsaved is False and sub.saved_cues is not None and not sub.pending


def test_a_session_comes_back_with_names_source_and_timeline(qapp, tmp_path):
    sub = sub_doc(tmp_path)
    sub.editor.rename_speaker(1, "山田")
    sub.manual_changed([ManualEdit(2.0, 4.0, CUT)])
    sub.write_session(lambda *a: None, lambda *a: "")
    assert (tmp_path / "talk.snipsync.json").exists()
    back = SubtitleDoc.from_session_file(tmp_path / "talk.snipsync.json")
    assert back.editor.names == {1: "山田"} and back.source == sub.source and back.timeline["chunks"] == sub.timeline["chunks"]
    assert SubtitleDoc.classify(tmp_path / "talk.snipsync.json") == "session"
    assert SubtitleDoc.sibling_session(tmp_path / "talk.srt") == tmp_path / "talk.snipsync.json"
    (tmp_path / "plain.srt").write_text("1\n00:00:00,000 --> 00:00:01,000\n話者1：こんにちは\n", encoding="utf-8")
    plain = SubtitleDoc.from_srt_file(tmp_path / "plain.srt")
    assert plain.editor.cue(0).text == "こんにちは" and plain.editor.cue(0).speaker == 0 and plain.stem == "plain"


# ── 書き出しまわり ───────────────────────────────────────────────────────────────────────
def test_timeline_helpers():
    assert stem_of_timeline("C:/out/talk_snipsynced.fcpxml") == "talk"
    assert stem_of_timeline("talk.xml") == "talk"
    res = SimpleNamespace(ok=True, chunks=[[0, 30, 1.0]], chunks_tb=30.0, timeline_path=Path("t.fcpxml"), base_chunks=[])
    info = timeline_info(res, "a.mp4", SimpleNamespace(export_key="resolve", markers=True))
    assert info["base_chunks"] == [[0, 30, 1.0]] and info["export"] == "resolve" and info["markers"] is True
    assert timeline_info(SimpleNamespace(ok=False), "a.mp4", None) == {}


def test_speaker_markers_are_added_from_the_saved_subtitles(qapp, tmp_path):
    from snipsync.core.pipeline import PipelineResult
    xml = tmp_path / "talk_snipsynced.xml"
    xml.write_text('<?xml version="1.0"?><xmeml version="5"><sequence><name>s</name><duration>300</duration>'
                   '<rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate><media><video/></media></sequence></xmeml>',
                   encoding="utf-8")
    result = PipelineResult(ok=True, stopped=False, timeline_path=xml, srt_path=None, speaker_markers_pending=True)
    tr = Translator("ja")
    saved = [Cue(0.0, 2.0, "a", 1), Cue(2.0, 4.0, "b", 0)]
    assert add_speaker_markers(result, True, saved, {1: "山田"}, "ja", tr) == 2
    text = xml.read_text(encoding="utf-8")
    assert text.count("<marker>") == 2 and "山田" in text and result.speaker_markers_pending is False
    result.speaker_markers_pending = True
    assert add_speaker_markers(result, False, None, {}, "ja", tr) == 0      # 保存しなかった: 入れない


# ── 仕事の順番待ち ───────────────────────────────────────────────────────────────────────
def test_jobs_run_one_after_another_and_report_back_on_the_gui_thread(qapp):
    gui = GuiCall()
    jobs = JobQueue(gui)
    busy, order, done = [], [], []
    jobs.busyChanged.connect(busy.append)
    jobs.submit(lambda: (time.sleep(0.05), order.append(1))[1] or 1, lambda r, e: done.append((r, e)))
    jobs.submit(lambda: order.append(2) or 2, lambda r, e: done.append((r, e)))
    jobs.submit(lambda: 1 / 0, lambda r, e: done.append((r, e)))
    assert jobs.busy
    for _ in range(100):
        pump(qapp, 20)
        if not jobs.busy:
            break
    assert order == [1, 2] and done[0] == (1, None) and done[1] == (2, None)
    assert done[2][0] is None and "division" in done[2][1]
    assert busy == [True, False] and not jobs.busy


# ── プレビューの計算 ─────────────────────────────────────────────────────────────────────
def test_the_preview_is_computed_again_after_a_pause_when_settings_change(qapp, tmp_path, monkeypatch):
    from snipsync.gui import preview as pv
    calls = []

    def fake_compute(path, cfg, ae, cache):
        calls.append((path, cfg.threshold, cfg.manual))
        cache["path"], cache["samples"] = path, None
        return SimpleNamespace(peaks=[0.1], regions=[], stats={"original": 1, "result": 1, "saved_pct": 0, "cuts": 0},
                               duration=1.0, chunks=[], fps=30.0)

    monkeypatch.setattr(pv, "compute_preview", fake_compute)
    monkeypatch.setattr(pv, "get_auto_editor_path", lambda log: Path("ae.exe"))
    monkeypatch.setattr(pv, "DEBOUNCE_MS", 40)
    f = tmp_path / "a.wav"
    f.write_bytes(b"")
    gui, proj, settings = GuiCall(), Project(), SettingsModel()
    pc = pv.PreviewController(proj, settings, gui, lambda *a: None)
    proj.set_files([str(f)])
    for _ in range(100):
        pump(qapp, 20)
        if proj.current.preview is not None and not pc.busy:
            break
    assert len(calls) == 1 and proj.current.preview is not None and not pc.stale
    settings.set(threshold=9.0)
    assert pc.stale                                                     # 設定が変わった: 古い、の印
    settings.set(txt=True)                                              # 波形に関係の無い設定では、計算し直さない
    for _ in range(100):
        pump(qapp, 20)
        if len(calls) == 2 and not pc.busy:
            break
    assert [c[1] for c in calls] == [4.0, 9.0] and not pc.stale
    proj.current.manual = [ManualEdit(1.0, 2.0, CUT)]
    pc.mark_stale()
    for _ in range(100):
        pump(qapp, 20)
        if len(calls) == 3 and not pc.busy:
            break
    assert calls[-1][2] == (ManualEdit(1.0, 2.0, CUT),)                  # 手動の区間も、計算に重なる


# ── 保存 ──────────────────────────────────────────────────────────────────────────────────
def build_saver(tmp_path, monkeypatch):
    from snipsync.gui import saver as sv
    tr = Translator("ja")
    gui, proj, settings, log_lines = GuiCall(), Project(), SettingsModel(), []
    jobs = JobQueue(gui)
    rewrites = []

    def fake_rewrite(**kw):
        rewrites.append(kw)
        return True, "talk_snipsynced.fcpxml", SimpleNamespace(markers_added=0, marker_cuts=[], marker_edl_path=None)

    monkeypatch.setattr(sv, "rewrite_timeline", fake_rewrite)
    saver = sv.SaveService(tr, proj, settings, jobs, lambda m, t="": log_lines.append(m))
    doc = FileDoc(str(tmp_path / "talk.mp4"))
    proj.files, proj.index = [doc], 0
    return saver, doc, jobs, rewrites, log_lines


def test_the_first_save_writes_the_files_the_session_and_marks_everything_saved(qapp, tmp_path, monkeypatch):
    saver, doc, jobs, rewrites, _ = build_saver(tmp_path, monkeypatch)
    doc.sub = sub_doc(tmp_path)
    msgs, changes = [], []
    saver.message.connect(msgs.append)
    doc.changed.connect(changes.append)
    assert saver.save(doc, lambda plan: True) is True
    assert (tmp_path / "talk.srt").exists() and (tmp_path / "talk.snipsync.json").exists()
    assert doc.status == "saved" and not doc.sub.unsaved and "saved" in changes and msgs
    assert rewrites == []                                               # 手動の区間は変わっていない: タイムラインは、そのまま


def test_saving_after_a_manual_cut_rewrites_the_timeline_in_the_background(qapp, tmp_path, monkeypatch):
    saver, doc, jobs, rewrites, _ = build_saver(tmp_path, monkeypatch)
    doc.sub = sub_doc(tmp_path)
    doc.sub.manual_changed([ManualEdit(2.0, 4.0, CUT)])
    assert saver.save(doc, lambda plan: True)
    for _ in range(100):
        pump(qapp, 20)
        if not jobs.busy:
            break
    assert len(rewrites) == 1 and rewrites[0]["stem"] == "talk" and rewrites[0]["settings"]["manual"]
    assert doc.sub.timeline["export_pending"] is False                  # 書き直せた: 印を外す
    assert not doc.sub.retimed


def test_saving_with_cut_marks_asks_first_and_folds_them_into_the_manual_sections(qapp, tmp_path, monkeypatch):
    saver, doc, jobs, rewrites, _ = build_saver(tmp_path, monkeypatch)
    doc.sub = sub_doc(tmp_path)
    doc.sub.editor.delete_and_cut(1, doc.sub.cut_range(1, 0.1))
    asked = []
    assert saver.save(doc, lambda plan: asked.append(plan) or False) is False        # やめた: 何も書かない
    assert asked and not (tmp_path / "talk.srt").exists()
    assert saver.save(doc, lambda plan: True) is True
    assert [(round(e.start, 1), round(e.end, 1)) for e in doc.manual] == [(4.9, 8.1)] and doc.subtitle_cuts == []
    for _ in range(100):
        pump(qapp, 20)
        if not jobs.busy:
            break
    assert len(rewrites) == 1
    assert "最初" in (tmp_path / "talk.srt").read_text(encoding="utf-8") and "あとの" not in (tmp_path / "talk.srt").read_text(encoding="utf-8")


def test_save_as_with_cut_marks_keeps_the_timeline_extension(qapp, tmp_path, monkeypatch):
    """別名保存で、字幕を消すと同時にカットした印を反映するとき、タイムラインの名前に、字幕の拡張子（.srt）を使わない。"""
    saver, doc, jobs, rewrites, _ = build_saver(tmp_path, monkeypatch)
    doc.sub = sub_doc(tmp_path)
    doc.sub.editor.delete_and_cut(1, doc.sub.cut_range(1, 0.1))
    assert saver.save_as(doc, tmp_path / "other.srt", lambda plan: True)
    for _ in range(100):
        pump(qapp, 20)
        if not jobs.busy:
            break
    assert doc.sub.timeline["path"] == str(tmp_path / "other_snipsynced.fcpxml")
    assert rewrites and rewrites[0]["timeline"]["path"] == str(tmp_path / "other_snipsynced.fcpxml")


def test_save_as_writes_one_format_to_the_chosen_place(qapp, tmp_path, monkeypatch):
    saver, doc, jobs, rewrites, _ = build_saver(tmp_path, monkeypatch)
    doc.sub = sub_doc(tmp_path)
    assert saver.save_as(doc, tmp_path / "other.md", lambda plan: True)
    assert (tmp_path / "other.md").exists() and doc.sub.stem == "other" and list(doc.sub.paths) == ["md"]
    assert saver.save(SimpleNamespace(sub=None), lambda p: True) is False
    nopath = FileDoc("x.wav")
    nopath.sub = SubtitleDoc(cues=[Cue(0.0, 1.0, "a")])
    assert saver.save(nopath, lambda p: True) is False                  # 宛先が決まっていない: 「名前を付けて保存」へ


def test_a_failed_write_is_reported_and_nothing_is_marked_saved(qapp, tmp_path, monkeypatch):
    saver, doc, jobs, rewrites, log_lines = build_saver(tmp_path, monkeypatch)
    doc.sub = sub_doc(tmp_path)
    doc.sub.paths = {"srt": tmp_path / "missing_dir" / "talk.srt"}
    msgs = []
    saver.message.connect(msgs.append)
    assert saver.save(doc, lambda plan: True) is False
    assert msgs and doc.sub.unsaved and doc.status != "saved"


def test_the_session_file_is_valid_json(qapp, tmp_path):
    sub = sub_doc(tmp_path)
    sub.write_session(lambda *a: None, lambda *a: "")
    data = json.loads((tmp_path / "talk.snipsync.json").read_text(encoding="utf-8"))
    assert data["source"].endswith("talk.mp4") and data["timeline"]["chunks"] == BASE


def test_cut_speed_constant_is_what_the_timeline_treats_as_removed():
    assert CUT_SPEED > 1000
    _ = QCoreApplication


# ── 処理の直後の文書: 手動の区間を重ねる前の字幕から始めて、取っておける形で重ねる ──────────────────────────
def test_a_document_started_from_the_cues_before_the_manual_edits_keeps_the_swallowed_ones():
    from snipsync.core.manualcuts import CUT, ManualEdit
    from snipsync.core.subtitles import Cue
    from snipsync.gui.document import SubtitleDoc
    base = [[0, 300, 1.0]]
    final = [[0, 60, 1.0], [60, 90, 99999.0], [90, 300, 1.0]]                       # 2〜3 秒を、手動で切る
    cues = [Cue(0.5, 1.5, "前", 0), Cue(2.2, 2.8, "カットの中", 0), Cue(4.0, 5.0, "あと", 1)]
    sub = SubtitleDoc(cues=cues, stem="t", source="x", settings={"manual": []},
                      timeline={"chunks": base, "base_chunks": base, "tb": 30.0, "export": "resolve"})
    sub.adopt_manual([ManualEdit(2.0, 3.0, CUT)], final)
    assert [c.text for c in sub.editor.cues] == ["前", "あと"] and sub.timeline["chunks"] == final
    assert not sub.editor.dirty and not sub.unsaved                               # 処理がすでに書いたとおり。「未保存」にしない
    assert sub.editor.cues[1].start == pytest.approx(3.0)                         # 切った 1 秒ぶん、早くなる
    out = sub.manual_changed([])                                                  # 手動の区間を外す
    assert out.applied and [c.text for c in sub.editor.cues] == ["前", "カットの中", "あと"]


def test_the_sample_store_keeps_recent_files_within_its_budget_and_finds_a_file_by_any_spelling(tmp_path):
    import numpy as np

    from snipsync.gui.preview import SampleStore
    store = SampleStore(budget=3000)
    a, b, c = (np.zeros(300, dtype=np.float32) for _ in range(3))             # 1 つ 1200 バイト
    store.put(tmp_path / "a.wav", a)
    store.put(tmp_path / "b.wav", b)
    assert store.get(tmp_path / "a.wav") is a                                  # 使ったので、a は「新しい」ほうになる
    store.put(tmp_path / "c.wav", c)                                           # 上限（3000）を超える: 使っていない b を捨てる
    assert store.get(tmp_path / "b.wav") is None and store.get(tmp_path / "c.wav") is c and store.get(tmp_path / "a.wav") is a
    assert store.get(tmp_path / "." / "a.wav") is a                            # 書き方が違っても、同じファイル
    store.put(tmp_path / "big.wav", np.zeros(5000, dtype=np.float32))          # 上限を超える 1 本だけでも、残す
    assert store.get(tmp_path / "big.wav") is not None
    store.forget(tmp_path / "big.wav")
    assert store.get(tmp_path / "big.wav") is None


# ── GPU の検出（core/gpu.py）──────────────────────────────────────────────────────────────────
def test_the_vendor_is_read_from_the_pci_id_and_software_adapters_are_ignored():
    from snipsync.core.gpu import Gpu, parse_adapters, summarize, vendor_of
    assert vendor_of(r"PCI\VEN_10DE&DEV_2F04&SUBSYS_1") == "nvidia" and vendor_of(r"pci\ven_1002&dev_744c") == "amd"
    assert vendor_of(r"PCI\VEN_8086&DEV_9A49") == "intel" and vendor_of(r"ROOT\BASICDISPLAY") == "other"
    found = parse_adapters([("NVIDIA GeForce RTX 5070", r"PCI\VEN_10DE&DEV_2F04"), ("Microsoft Basic Display Adapter", r"ROOT\X"),
                            ("NVIDIA GeForce RTX 5070", r"PCI\VEN_10DE&DEV_2F04"), ("AMD Radeon(TM) Graphics", r"PCI\VEN_1002&DEV_164E")])
    assert found == [Gpu("NVIDIA GeForce RTX 5070", "nvidia"), Gpu("AMD Radeon(TM) Graphics", "amd")]      # 重ならない・ソフトウェアは除く
    assert summarize(found, True) == ("cuda", "NVIDIA GeForce RTX 5070")
    assert summarize(found, False) == ("nvidia_unavailable", "NVIDIA GeForce RTX 5070")
    amd_only = [g for g in found if g.vendor == "amd"]
    assert summarize(amd_only, False) == ("unsupported", "AMD Radeon(TM) Graphics")
    assert summarize([], False) == ("none", "")


def test_batch_output_names_are_unique_per_output_folder(tmp_path):
    """同じフォルダーの clip.mp4 と clip.wav は、出力先を指定しなくても、同じ名前に書かない。"""
    from snipsync.gui.runner import batch_out_stems
    a, b, c = tmp_path / "clip.mp4", tmp_path / "clip.wav", tmp_path / "sub" / "clip.mp4"
    assert batch_out_stems([a, b, c], None) == ["clip_1", "clip_2", None]       # 別のフォルダーなら、ぶつからない
    assert batch_out_stems([a, c], tmp_path / "out") == ["clip_1", "clip_2"]     # 出力先が同じなら、フォルダーが違っても
    assert batch_out_stems([a], None) == [None]


def test_every_setting_survives_the_round_trip_through_last_used():
    """設定の欄（Settings）と、保存するキー（presets.SETTING_KEYS）がずれると、その設定は起動のたびに既定へ戻る。"""
    from snipsync.gui.settings import Settings
    from snipsync.presets import SETTING_KEYS, set_last_used
    assert set(SETTING_KEYS) == set(Settings.__dataclass_fields__)
    model = SettingsModel()
    model.set(language="en", multilingual=True, review=False)
    store = {"last_used": {}, "presets": {}}
    set_last_used(store, model.to_dict())
    again = SettingsModel()
    again.apply_dict(store["last_used"])
    assert (again.language, again.multilingual, again.review) == ("en", True, False)
