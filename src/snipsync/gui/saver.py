"""字幕の保存。字幕・文字起こしのファイルを書き、タイムラインとマーカーへ反映する。

- 手動のカット・倍速を変えた・字幕を消すと同時にカットした: タイムラインを書き直す（背景の仕事）。
- 初めての保存で、話者交代のマーカーが要る: 保存した字幕から、マーカーを足す。
- 保存のたびに、編集の続きを残すファイル（.snipsync.json）を書く。
"""
from __future__ import annotations

from pathlib import Path

from PySide6.QtCore import QObject, Signal

from snipsync.core.manualcuts import normalize
from snipsync.core.subtitle_edit import format_for_path
from snipsync.core.timemap import srt_placement_lines
from snipsync.gui.document import SubtitleDoc, ViewOptions
from snipsync.gui.export import add_speaker_markers, rewrite_timeline
from snipsync.gui.project import SAVED


class SaveService(QObject):
    message = Signal(str)             # 画面に、しばらく出す一言（保存した・書き直した・失敗した）
    saved = Signal(object)            # FileDoc

    def __init__(self, tr, project, settings, jobs, log):
        super().__init__()
        self.tr_, self.project, self.settings, self.jobs, self.log = tr, project, settings, jobs, log
        self.view = ViewOptions(reading=settings.reading)       # 見せ方（時刻・話者名・読みやすさ）。字幕の欄の下のスイッチ

    def _doc_of(self, sub: SubtitleDoc):
        return next((d for d in self.project.files if d.sub is sub), None)

    # ── 上書き保存 ──
    def save(self, doc, confirm_cut) -> bool:
        """doc（FileDoc）の字幕を保存する。宛先が決まっていなければ、False（呼ぶ側が「名前を付けて保存」へ）。
        confirm_cut(plan) -> bool: 字幕を消すと同時にカットした印があるとき、反映してよいかの確認。"""
        sub = doc.sub
        if sub is None or not sub.has_cues or not sub.paths:
            return False
        plan = sub.plan_cuts(overwrite=True)
        if plan and not confirm_cut(plan):
            return False
        return self._write(doc, plan, list(sub.paths.values()), new_path=None)

    def save_as(self, doc, path, confirm_cut) -> bool:
        sub = doc.sub
        if sub is None or not sub.has_cues:
            return False
        plan = sub.plan_cuts(overwrite=False, dest_name=f"{Path(path).stem}_snipsynced{Path(sub.timeline.get('path', '')).suffix}")
        if plan and not confirm_cut(plan):
            return False
        return self._write(doc, plan, [Path(path)], new_path=Path(path), as_new=True)

    def _write(self, doc, plan, paths, new_path, as_new: bool = False) -> bool:
        sub = doc.sub
        tr = self.tr_
        cues = plan["editor"].cues if plan else sub.editor.cues
        try:
            written = sub.write_files(cues, paths, self.view, self.settings.line_chars, tr.lang)
        except OSError as exc:
            self.message.emit(str(exc))
            self.log(str(exc), "error")
            return False
        first = sub.pending
        need_rewrite = bool(plan) or sub.needs_rewrite
        if as_new:
            sub.paths = {format_for_path(paths[0]): Path(paths[0])}
            sub.stem = Path(paths[0]).stem
        if plan:
            edits = sub.commit_cuts(plan, new_path)
            doc.reset_manual(normalize([*doc.manual, *edits]))         # 印から、ふつうの手動の区間に移す
            doc.subtitle_cuts = []
            doc.changed.emit("manual")
        sub.mark_saved()
        doc.set_status(SAVED)
        doc.changed.emit("saved")
        self._log_placement(sub, written)
        sub.write_session(self.log, tr)
        names = ", ".join(written)
        self.message.emit(tr("ed_saved", names))
        self.log(tr("log_review_saved", names), "success")
        if need_rewrite and sub.can_cut():
            self._rewrite(doc, new_path=new_path)
        elif first and sub.result is not None:
            add_speaker_markers(sub.result, True, sub.saved_cues, dict(sub.saved_names), tr.lang, tr, self.log)
        self.saved.emit(doc)
        return True

    def _log_placement(self, sub, written) -> None:
        """保存した中に .srt があれば、それを、編集ソフトのタイムラインのどこへ置くかを、ログに出す。"""
        cues = sub.editor.cues
        if cues and any(str(n).lower().endswith(".srt") for n in written):
            first, tb = min(c.start for c in cues), sub.timeline.get("tb")
            if (first, tb) == sub._placement_logged:           # 同じ案内を、続けて出さない
                return
            sub._placement_logged = (first, tb)
            for line in srt_placement_lines(first, tb, self.tr_):
                self.log(line, "info")

    # ── タイムラインの書き直し（背景） ──
    def _rewrite(self, doc, new_path) -> None:
        sub, tr = doc.sub, self.tr_
        out_dir, stem = sub.rewrite_target(new_path)
        if new_path is not None:                           # 別名: 新しいタイムラインの名前を、先に決めておく
            ext = Path(sub.timeline["path"]).suffix
            sub.timeline["path"] = str(out_dir / f"{stem}_snipsynced{ext}")
        sub.timeline["export_pending"] = True
        sub.write_session(self.log, tr)                    # 書き直しが終わる前に閉じられても、やり直しが要ると分かるように
        timeline, settings = dict(sub.timeline), dict(sub.settings)
        cues, names, lang = list(sub.saved_cues or sub.editor.cues), dict(sub.saved_names), tr.lang
        self.message.emit(tr("ed_reexport_running"))
        self.log(tr("log_retimed_rewrite"), "info")

        def work():
            return rewrite_timeline(timeline=timeline, settings=settings, out_dir=out_dir, stem=stem, cues=cues,
                                    names=names, saved=True, lang=lang, tr=tr, log=self.log)

        def done(result, error):
            ok, detail = (result[0], result[1]) if result else (False, error or "")
            sub.timeline["export_pending"] = not ok
            if ok and sub.result is not None and result[2] is not None:
                r = result[2]
                sub.result.speaker_markers_pending = False
                sub.result.markers_added, sub.result.marker_cuts = r.markers_added, r.marker_cuts
                sub.result.marker_edl_path = r.marker_edl_path
            sub.write_session(self.log, tr)
            text = tr("ed_reexport_done", detail) if ok else tr("ed_reexport_failed", detail)
            self.message.emit(text)
            self.log(text, "success" if ok else "error")

        self.jobs.submit(work, done)
