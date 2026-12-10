"""字幕の編集の途中経過（セッション）を、出力のそばのファイル（``<名前>.snipsync.json``）に保存・復元する。

なぜ必要か: .srt / .txt / .md だけでは、アプリを閉じたあとに、話者名・元の字幕との差（変更の印）・元に戻す前の
状態・「どの動画の、どのカット設定か」が失われ、続きの編集も、時刻を押しての再生もできない。
セッションには、編集中の字幕と元の字幕、話者名、元の動画のパス、カットの設定を入れる。
壊れたファイル・別の形式のファイルは、SessionError にして、画面は落とさない。
"""
from __future__ import annotations

import json
import math
import os
from dataclasses import dataclass, field
from datetime import datetime
from pathlib import Path

FORMAT = 1
SUFFIX = ".snipsync.json"
MAX_BYTES = 256 * 1024 * 1024        # 想定より大きなファイルは、読まない（誤って別のファイルを開いたとき）

# セッションに残す、カットの設定（再生のために、元の動画から同じカット区間を作り直す）
SETTING_KEYS = ("margin", "threshold", "cut_mode", "silence", "speed", "line_chars", "manual")


class SessionError(Exception):
    """セッションを読めない。利用者に見せてよい原因が入っている。"""


@dataclass
class Session:
    title: str = ""
    source: str = ""                                     # 元の動画のパス（無ければ空）
    settings: dict = field(default_factory=dict)
    editor: dict = field(default_factory=dict)           # CueEditor.export_state() の結果
    saved_at: str = ""
    timeline: dict = field(default_factory=dict)         # 書き出したタイムライン: path・source・tb・chunks・export・markers（無いこともある）


def session_path(output_path) -> Path:
    """出力ファイルのそばに置く、セッションのパス（``名前.srt`` -> ``名前.snipsync.json``）。"""
    p = Path(output_path)
    return p.with_name(p.stem + SUFFIX)


def is_session_path(path) -> bool:
    return str(path).lower().endswith(SUFFIX)


def pick_settings(settings: dict) -> dict:
    return {k: settings[k] for k in SETTING_KEYS if k in settings}


def write_session(path, session: Session) -> Path:
    """path へ書く（書きかけのファイルが残らないよう、別名で書いてから置き換える）。"""
    path = Path(path)
    data = {
        "format": FORMAT, "title": session.title, "source": session.source,
        "settings": pick_settings(session.settings), "editor": session.editor, "timeline": session.timeline,
        "saved_at": session.saved_at or datetime.now().isoformat(timespec="seconds"),
    }
    tmp = path.with_name(path.name + ".part")
    try:
        tmp.write_text(json.dumps(data, ensure_ascii=False, separators=(",", ":")), encoding="utf-8")
        os.replace(tmp, path)
    finally:
        tmp.unlink(missing_ok=True)
    return path


def _finite(x) -> bool:
    """有限の数か。float にあふれる大きな整数（10**400 など）は、OverflowError で落とさず False。"""
    try:
        return isinstance(x, (int, float)) and math.isfinite(x)
    except OverflowError:
        return False


def _check_cue_row(row, *, with_ids: bool) -> None:
    need = 5 if with_ids else 4
    if not isinstance(row, list) or len(row) != need:
        raise SessionError("a subtitle row has an unexpected shape")
    start, end, text, speaker = row[:4]
    ok = (_finite(start) and _finite(end) and isinstance(text, str)
          and (speaker is None or (isinstance(speaker, int) and not isinstance(speaker, bool) and speaker >= 0)))
    if not ok:
        raise SessionError("a subtitle row has an unexpected value")
    if with_ids and not (isinstance(row[4], list) and row[4] and all(isinstance(i, int) and i >= 0 for i in row[4])):
        raise SessionError("a subtitle row has an unexpected origin")


MAX_CHUNKS = 200_000


def _clean_timeline(tl) -> dict:
    """タイムラインの情報を検査して返す。形が合わなければ、空（この機能だけが使えなくなる。ほかは読める）。"""
    if not isinstance(tl, dict):
        return {}
    chunks, tb = tl.get("chunks"), tl.get("tb")
    if isinstance(tb, bool) or not _finite(tb) or tb <= 0:
        return {}
    if not isinstance(chunks, list) or not chunks or len(chunks) > MAX_CHUNKS:
        return {}
    def valid(rows) -> bool:
        return all(isinstance(c, list) and len(c) == 3 and all(_finite(x) for x in c)
                   and c[1] > c[0] >= 0 for c in rows)

    if not valid(chunks):
        return {}
    out = {"chunks": chunks, "tb": float(tb)}
    base = tl.get("base_chunks")            # 自動の判定だけの区間。手動のカット・倍速を、あとから外す・変えるのに要る
    if isinstance(base, list) and base and len(base) <= MAX_CHUNKS and valid(base):
        out["base_chunks"] = base
    if tl.get("export_pending") is True:    # タイムラインの書き直しが、まだ済んでいない（次の保存でやり直す）
        out["export_pending"] = True
    for key in ("path", "source", "export"):
        if isinstance(tl.get(key), str):
            out[key] = tl[key]
    out["markers"] = bool(tl.get("markers"))
    return out


FORBIDDEN_NAME_CHARS = "/\\:\x00"      # パスの区切り・ドライブ・NUL


def _bare_name(value) -> str:
    """ファイル名として使える、名前だけの文字列にする。パスの区切り・ドライブ・「..」を含むときは、空（呼ぶ側が、ファイル名から決める）。
    セッションは、人から受け取ることもあるので、書き出し先の名前に、そのまま使わない。"""
    name = str(value or "")
    if not name or name in (".", "..") or any(ch in name for ch in FORBIDDEN_NAME_CHARS) or Path(name).name != name:
        return ""
    return name


def read_session(path) -> Session:
    """path のセッションを読む。形式が合わなければ SessionError。"""
    path = Path(path)
    try:
        if path.stat().st_size > MAX_BYTES:
            raise SessionError("the file is too large to be a session")
        data = json.loads(path.read_text(encoding="utf-8-sig"))
    except SessionError:
        raise
    except (OSError, ValueError, RecursionError) as exc:     # RecursionError: 深すぎる入れ子
        raise SessionError(str(exc) or type(exc).__name__) from exc
    if not isinstance(data, dict) or data.get("format") != FORMAT:
        raise SessionError("this is not a SnipSync session of a supported version")
    ed = data.get("editor")
    if not isinstance(ed, dict) or not isinstance(ed.get("items"), list) or not isinstance(ed.get("original"), list):
        raise SessionError("the session has no subtitles")
    for row in ed["original"]:
        _check_cue_row(row, with_ids=False)
    for row in ed["items"]:
        _check_cue_row(row, with_ids=True)
        if any(i >= len(ed["original"]) for i in row[4]):
            raise SessionError("a subtitle points to a missing original")
    dropped = ed.get("dropped", [])
    if not isinstance(dropped, list):
        raise SessionError("the dropped subtitles are malformed")
    for row in dropped:
        _check_cue_row(row, with_ids=True)
        if any(i >= len(ed["original"]) for i in row[4]):
            raise SessionError("a subtitle points to a missing original")
    for key, count in (("item_src", len(ed["items"])), ("dropped_src", len(dropped))):
        rows = ed.get(key)
        if rows is not None and not (isinstance(rows, list) and len(rows) == count and all(
                r is None or (isinstance(r, list) and len(r) == 3 and all(_finite(x) for x in r))
                for r in rows)):
            raise SessionError("the retiming data is malformed")
    osrc = ed.get("original_src", [])
    if not (isinstance(osrc, list) and len(osrc) in (0, len(ed["original"])) and all(
            isinstance(r, list) and len(r) == 2 and all(_finite(x) for x in r) for r in osrc)):
        raise SessionError("the retiming data is malformed")
    names = ed.get("names", {})
    # isdigit は「²」も数字とみなすが、int() で読めない（開いたあとの CueEditor.from_state で落ちる）。isdecimal なら読める
    if not isinstance(names, dict) or not all(isinstance(v, str) and str(k).isdecimal() for k, v in names.items()):
        raise SessionError("the speaker names are malformed")
    cuts = ed.get("cuts", [])
    if not isinstance(cuts, list) or not all(
            isinstance(c, list) and len(c) == 2 and all(_finite(x) for x in c) for c in cuts):
        raise SessionError("the pending cuts are malformed")
    settings = data.get("settings")
    return Session(timeline=_clean_timeline(data.get("timeline")),
        title=_bare_name(data.get("title")), source=str(data.get("source") or ""),
        settings=pick_settings(settings) if isinstance(settings, dict) else {},
        editor=ed, saved_at=str(data.get("saved_at") or ""))
