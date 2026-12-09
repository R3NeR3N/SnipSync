"""1 つのファイルの字幕（編集内容・保存先・タイムラインの情報）。画面に依存しない。

字幕の時刻は、カットしたあとの時間。手動のカット・倍速が変わると、同じ台詞でも時刻が動く。窓は一つなので、
手動の区間（FileDoc.manual）が、唯一の元になり、ここ（manual_changed）で、字幕の時刻を付け直す。
"""
from __future__ import annotations

from dataclasses import dataclass
from pathlib import Path

from snipsync.core.manualcuts import CUT, ManualEdit, apply_manual_edits, normalize
from snipsync.core.manualcuts import from_json as manual_from_json
from snipsync.core.manualcuts import to_json as manual_to_json
from snipsync.core.session import SUFFIX as SESSION_SUFFIX
from snipsync.core.session import (
    Session,
    SessionError,
    is_session_path,
    read_session,
    session_path,
    write_session,
)
from snipsync.core.subtitle_edit import CueEditor, format_for_path, render, save
from snipsync.core.timemap import Retimer, TimeMap, edited_range_to_source, manual_retime
from snipsync.core.transcript import parse_srt
from snipsync.gui import theme as T

DEFAULT_CUT_MARGIN = 0.1


@dataclass
class ViewOptions:
    """書き出す字幕の見せ方（保存・コピー・プレビューで共通）。"""
    timestamps: bool = True       # .txt / .md に時刻を含める
    reading: bool = True          # 文字起こしを、読みやすく整える
    speaker_names: bool = True    # 話者名を付ける


@dataclass
class ManualOutcome:
    applied: bool = False
    dropped: int = 0
    reason: str | None = None     # 反映できないときの理由（文言のキー）


class SubtitleDoc:
    def __init__(self, *, cues=(), stem: str = "", paths: dict | None = None, source: str = "", settings: dict | None = None,
                 timeline: dict | None = None, result=None, pending: bool = False, state: dict | None = None,
                 names: dict | None = None):
        self.editor = CueEditor.from_state(state) if state else CueEditor(cues)
        if names and not state:
            self.editor.names = {int(k): v for k, v in names.items()}
        self.stem = stem
        self.paths: dict[str, Path] = {k: Path(v) for k, v in (paths or {}).items()}   # 保存先（形式 -> パス）
        self.source = source
        self.settings = dict(settings or {})          # そのときの設定（手動の区間を含む）
        self.timeline = dict(timeline or {})          # 書き出したタイムラインの情報
        self.result = result                          # 処理の結果（話者交代のマーカーを、保存のときに入れるため）
        self.pending = pending                        # まだ一度も保存していない（字幕ファイルは、まだ無い）
        self.saved_cues = None                        # 最後に保存した時点の字幕（ファイルの中身と同じ）
        self.saved_names: dict = {}
        self.retimed = False                          # 手動の区間に合わせて時刻を付け直した（タイムラインは、まだ書き直していない）
        self._tm: TimeMap | None = None
        self._placement_logged = None
        self.selected: list[int] = []                 # 画面で選んでいる字幕の番号（波形の帯に、印を付ける）

    # ── 状態 ──
    @property
    def unsaved(self) -> bool:
        return (self.pending and len(self.editor) > 0) or self.editor.dirty

    @property
    def has_cues(self) -> bool:
        return len(self.editor) > 0

    def mark_saved(self) -> None:
        self.editor.mark_saved()
        self.saved_cues, self.saved_names = self.editor.cues, dict(self.editor.names)
        self.pending = False
        self.retimed = False

    # ── 保存・書き出し ──
    def render_args(self, opts: ViewOptions, line_chars: int, lang: str) -> dict:
        return dict(timestamps=opts.timestamps, line_chars=line_chars, ui_lang=lang, names=self.editor.names,
                    show_speakers=opts.speaker_names, reading=opts.reading)

    def render(self, fmt: str, opts: ViewOptions, line_chars: int, lang: str) -> str:
        return render(self.editor.cues, fmt, title=self.stem, **self.render_args(opts, line_chars, lang))

    def write_files(self, cues, paths, opts: ViewOptions, line_chars: int, lang: str) -> list[str]:
        """paths の形式ごとに、cues を書く。書いたファイルの名前を返す（失敗したら OSError）。"""
        written = []
        for path in paths:
            save(cues, path, **self.render_args(opts, line_chars, lang))
            written.append(Path(path).name)
        return written

    def write_session(self, log=None, tr=None) -> bool:
        """保存したあとに、編集の続きを残すファイル（出力のそばの .snipsync.json）を書く。失敗しても、保存は成功のまま。"""
        base = self.paths.get("srt") or next(iter(self.paths.values()), None)
        if base is None:
            return False
        try:
            write_session(session_path(base), Session(title=self.stem, source=self.source, settings=self.settings,
                                                      editor=self.editor.export_state(), timeline=self.timeline))
        except OSError as exc:
            if log and tr:
                log(tr("ed_session_failed", exc), "warn")
            return False
        return True

    # ── 開く ──
    @classmethod
    def from_session_file(cls, path) -> SubtitleDoc:
        path = Path(path)
        session = read_session(path)
        base = str(path)[:-len(SESSION_SUFFIX)]
        paths = {ext: Path(f"{base}.{ext}") for ext in ("srt", "txt", "md") if Path(f"{base}.{ext}").exists()}
        timeline = dict(session.timeline)
        if timeline.get("path"):      # タイムラインの書き直し先は、このセッションと同じフォルダー（ファイル内の別の場所を、信用しない）
            timeline["path"] = str(path.parent / Path(timeline["path"]).name)
        return cls(state=session.editor, stem=session.title or Path(base).name, paths=paths, source=session.source,
                   settings=session.settings, timeline=timeline)

    @classmethod
    def from_srt_file(cls, path) -> SubtitleDoc:
        path = Path(path)
        cues = parse_srt(path.read_text(encoding="utf-8-sig"), speakers=True)
        return cls(cues=cues, stem=path.stem, paths={"srt": path})

    @staticmethod
    def classify(path) -> str:
        """開くファイルの種類: session / srt。"""
        return "session" if is_session_path(Path(path)) else "srt"

    @staticmethod
    def sibling_session(path) -> Path | None:
        p = session_path(Path(path))
        return p if p.exists() else None

    # ── 時刻の対応 ──
    def can_cut(self) -> bool:
        """カットの印を付けられるか（タイムラインの情報があり、書き出しが、動画・音声そのものでないとき）。"""
        tl = self.timeline
        return bool(tl.get("chunks") and tl.get("tb") and tl.get("path") and tl.get("source") and tl.get("export") != "media")

    def timemap(self) -> TimeMap | None:
        tl = self.timeline
        if not (tl.get("chunks") and tl.get("tb")):
            return None
        if self._tm is None:
            self._tm = TimeMap([tuple(c) for c in tl["chunks"]], tl["tb"])
        return self._tm

    def source_of(self, edited: float) -> float | None:
        """字幕の時刻（カットしたあとの時間）を、元の動画の時刻にする。タイムラインの情報が無ければ None。"""
        tm = self.timemap()
        return tm.edited_to_source(edited) if tm else None

    def source_bands(self, selected=()) -> list:
        """波形に出す、字幕の帯。[(開始秒, 終了秒, 色, 選んでいるか)]（元の動画の時刻）。"""
        tm = self.timemap()
        if tm is None:
            return []
        selected = set(selected)
        out = []
        for i in range(len(self.editor)):
            c = self.editor.cue(i)
            color = T.SPEAKERS[c.speaker % len(T.SPEAKERS)] if c.speaker is not None else T.DUST
            out.append((tm.edited_to_source(c.start), tm.edited_to_source(c.end, end=True), color, i in selected))
        return out

    # ── 手動のカット・倍速の変更（窓が一つなので、唯一の区間のデータから、付け直す） ──
    def manual_unsupported(self) -> str | None:
        tl = self.timeline
        if tl.get("export") == "media":
            return "ed_manual_media"                 # 切ったあとの動画・音声そのものは、もう書き出してある
        if not (tl.get("base_chunks") and tl.get("tb") and tl.get("chunks")):
            return "ed_manual_old"                   # 区間の情報が無い（古いセッション・タイムラインなし）
        return None

    def manual_changed(self, edits) -> ManualOutcome:
        """手動のカット・倍速が edits になった。字幕を、新しい区間に、付け直す。"""
        edits = list(edits)
        tl = self.timeline
        if not tl.get("chunks"):
            return ManualOutcome()                   # タイムラインを書き出していない（字幕だけ）: 付け直す、もとが無い
        why = self.manual_unsupported()
        if why:
            return ManualOutcome(reason=why)
        plan = manual_retime(tl, edits)
        if plan is None:
            return ManualOutcome()
        new_chunks, fn = plan
        before = len(self.editor)
        self.editor.retime_lossless(fn, keep_cuts=True)
        dropped = before - len(self.editor)
        self.editor.dirty = True
        self.timeline = {**tl, "chunks": new_chunks}
        if not self.pending:
            self.timeline["export_pending"] = True    # 保存するときに、タイムラインも書き直す
        self.retimed = True
        self.settings = {**self.settings, "manual": manual_to_json(edits)}
        self._tm = None
        return ManualOutcome(applied=True, dropped=dropped)

    def adopt_manual(self, edits, final_chunks) -> None:
        """処理の直後: 手動の区間を重ねる前の字幕（と区間）から始めた文書に、手動の区間を重ねる。
        手動のカットに飲まれた字幕は、消さずに取っておくので、あとから手動の区間を外す・元に戻すと、戻る。
        処理がすでに書いたファイルと同じ内容なので、「未保存の変更」にも、書き直し待ちにもしない。"""
        plan = manual_retime(self.timeline, list(edits))
        if plan is not None:
            _chunks, fn = plan
            self.editor.retime_lossless(fn, keep_cuts=True)
        self.timeline = {**self.timeline, "chunks": [list(c) for c in final_chunks]}
        self._tm = None
        self.editor.mark_saved()

    # ── 字幕を消すと同時に、映像・音声もカットする（保存のとき、タイムラインを書き直す） ──
    def cut_range(self, index: int, margin: float) -> tuple[float, float] | None:
        tm = self.timemap()
        if tm is None:
            return None
        c = self.editor.cue(index)
        return edited_range_to_source(tm, c.start, c.end, margin)

    def plan_cuts(self, *, overwrite: bool, dest_name: str = "") -> dict | None:
        """保存の前に、カットの印を、どう反映するかを決める。印が無ければ None。
        反映する案は、タイムラインの新しい区間・付け直した字幕・新しい編集内容を持つ（保存に成功してから、使う）。"""
        cuts = self.editor.cuts
        if not cuts or not self.can_cut():
            return None
        tm = self.timemap()
        tl = self.timeline
        old_chunks = [tuple(c) for c in tl["chunks"]]
        edits = [ManualEdit(a, b, CUT) for a, b in cuts]
        new_chunks = apply_manual_edits(old_chunks, tl["tb"], edits)
        new_tm = TimeMap(new_chunks, tl["tb"])
        saved = tm.duration - new_tm.duration
        clone = CueEditor.from_state(self.editor.export_state())
        clone.retime_lossless(Retimer(tm, new_tm), keep_cuts=False)    # 非可逆の retime は、手動のカットに飲まれた字幕（_dropped）を捨てる
        name = Path(tl["path"]).name if overwrite else dest_name
        return {"editor": clone, "chunks": [list(c) for c in new_chunks], "edits": edits, "count": len(cuts),
                "saved": max(saved, 0.0), "name": name, "overwrite": overwrite}

    def commit_cuts(self, plan: dict, new_path: Path | None = None) -> list:
        """保存に成功した。編集内容を、付け直した字幕に差し替え、タイムラインの情報と、手動の区間に、カットを足す。
        足したカットを返す（本体の手動の区間にも足すため）。"""
        self.editor = plan["editor"]
        self.timeline = {**self.timeline, "chunks": plan["chunks"], "export_pending": True}
        if new_path is not None:
            self.timeline["path"] = str(new_path)
        manual = manual_from_json(self.settings.get("manual"))
        self.settings = {**self.settings, "manual": manual_to_json(normalize([*manual, *plan["edits"]]))}
        self._tm = None
        return plan["edits"]

    @property
    def needs_rewrite(self) -> bool:
        return bool(self.retimed or self.timeline.get("export_pending")) and self.can_cut()

    def rewrite_target(self, new_path: Path | None = None) -> tuple[Path, str]:
        """タイムラインを書く場所（フォルダー）と、名前の幹。上書きは、いまのタイムラインのまま。別名は、保存先の名前から。"""
        from snipsync.gui.export import stem_of_timeline
        if new_path is not None:
            return new_path.parent, new_path.stem
        tl_path = Path(self.timeline["path"])
        return tl_path.parent, stem_of_timeline(tl_path)


__all__ = ["DEFAULT_CUT_MARGIN", "ManualOutcome", "SessionError", "SubtitleDoc", "ViewOptions", "format_for_path"]
