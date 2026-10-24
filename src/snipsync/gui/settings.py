"""設定（処理の設定）。画面に依存しない。プリセット・前回の設定の読み書きは、snipsync.presets。

波形に効く設定（余白・しきい値・カット方式・無音の扱い・倍速）が変わったときは、プレビューを計算し直す。
"""
from __future__ import annotations

from dataclasses import dataclass, fields

from PySide6.QtCore import QObject, Signal

from snipsync.core.models import MODELS
from snipsync.core.pipeline import PipelineParams
from snipsync.i18n import I18N

EXPORT_KEYS = ("resolve", "premiere", "final-cut-pro", "media")
LANGUAGE_FIXED_MODELS = frozenset(k for k, m in MODELS.items() if m.langs != "multi" or "language" in m.transcribe_kwargs)
LANGUAGES = ("auto", "ja", "en", "zh", "ko")             # 録音の言語（Whisper の言語コード）。"auto" は、自動で判定する
SPEAKER_COUNTS = ("auto", *(str(n) for n in range(2, 21)))     # 人数が分かっているときは、指定するのがいちばん正確
CUT_KEYS = frozenset({"margin", "threshold", "cut_mode", "silence", "speed"})     # 波形（カットの結果）に効く設定


@dataclass
class Settings:
    margin: float = 0.2
    threshold: float = 4.0
    speed: float = 8.0
    cut_mode: str = "threshold"
    silence: str = "cut"
    export: str = "resolve"
    srt: bool = True
    model: str = "small"
    language: str = "auto"
    multilingual: bool = False
    gpu: bool = False
    snap_srt: bool = True
    line_chars: int = 20
    diarize: bool = False
    speakers: str = "auto"
    hotwords: str = ""
    txt: bool = False
    md: bool = False
    review: bool = True              # 字幕を、保存する前に、確認する（オフなら、処理のあと、すぐ書く）
    markers: bool = False
    punctuate: bool = True
    reading: bool = True
    run_folder: bool = True          # 処理ごとに「日時_モデル名」のフォルダーを作って、その中へ書く
    speaker_labels: bool = True      # 画面には出さない（既定どおり話者名を付ける）。プリセットには残す
    output_dir: str = ""

    def to_dict(self) -> dict:
        return {f.name: getattr(self, f.name) for f in fields(self)}


def _clamp(value, lo, hi, default):
    try:
        return max(lo, min(hi, float(value)))
    except (TypeError, ValueError):
        return default


class SettingsModel(QObject):
    """設定を持ち、変わったら changed(変わった名前の集合) を出す。使えない値は、既定へ直す。"""

    changed = Signal(object)

    def __init__(self, capabilities: dict | None = None):
        super().__init__()
        self.values = Settings()
        # 使えるか: whisper（字幕を作れる）・cuda（GPU が使える）・sherpa（話者分離が使える）
        self.caps = {"whisper": True, "cuda": False, "sherpa": True, **(capabilities or {})}

    def __getattr__(self, name):
        if name in Settings.__dataclass_fields__:
            return getattr(self.__dict__["values"], name)
        raise AttributeError(name)

    def _normalize(self, name: str, value):
        if name == "margin":
            return _clamp(value, 0.0, 2.0, self.values.margin)
        if name == "threshold":
            return _clamp(value, 0.0, 50.0, self.values.threshold)
        if name == "speed":
            return _clamp(value, 1.1, 100.0, self.values.speed)
        if name == "line_chars":
            try:
                return max(0, min(60, int(value)))
            except (TypeError, ValueError):
                return self.values.line_chars
        if name == "export":
            return value if value in EXPORT_KEYS else self.values.export
        if name == "cut_mode":
            return value if value in ("threshold", "vad") else self.values.cut_mode
        if name == "silence":
            return value if value in ("cut", "speed") else self.values.silence
        if name == "model":
            return value if value in I18N["ja"]["model_options"] else self.values.model     # 古いプリセットの未対応モデル名は無視する
        if name == "speakers":
            return value if value in SPEAKER_COUNTS else self.values.speakers
        if name == "language":
            return value if value in LANGUAGES else self.values.language
        if name == "srt":
            return bool(value) and self.caps["whisper"]
        if name == "gpu":
            return bool(value) and self.caps["cuda"]
        if name == "diarize":
            return bool(value) and self.caps["sherpa"]
        if name in ("hotwords", "output_dir"):
            return str(value)
        return bool(value) if isinstance(getattr(self.values, name), bool) else value

    def set(self, **kw) -> set:
        """値を変える。実際に変わった名前の集合を返し、changed を出す。"""
        changed = set()
        for name, value in kw.items():
            if name not in Settings.__dataclass_fields__:
                continue
            new = self._normalize(name, value)
            if new != getattr(self.values, name):
                setattr(self.values, name, new)
                changed.add(name)
        if changed:
            self.changed.emit(changed)
        return changed

    def apply_dict(self, data: dict) -> set:
        """プリセット・前回の設定・セッションから、まとめて設定する（知らないキーは、無視する）。"""
        return self.set(**{k: v for k, v in (data or {}).items() if k in Settings.__dataclass_fields__})

    def to_dict(self) -> dict:
        return self.values.to_dict()

    def cut_changed(self, names) -> bool:
        return bool(CUT_KEYS & set(names))

    def build_params(self, lang: str, manual_edits=()) -> PipelineParams:
        s = self.values
        return PipelineParams(
            margin=s.margin, threshold=s.threshold, export_key=s.export,
            do_srt=s.srt, model_size=s.model, use_gpu=s.gpu, snap_srt=s.snap_srt, cut_mode=s.cut_mode,
            silent_speed=s.speed if s.silence == "speed" else None, hotwords=s.hotwords,
            diarize=s.diarize and self.caps["sherpa"],
            num_speakers=-1 if s.speakers == "auto" else int(s.speakers),
            speaker_labels=s.speaker_labels, markers=s.markers and s.export != "media",
            language=s.language, multilingual=s.multilingual,
            punctuate=s.punctuate, reading=s.reading, manual_edits=tuple(manual_edits),
            line_chars=s.line_chars, txt=s.txt, md=s.md, ui_lang=lang,
            hold_subtitles=s.review and s.srt,
        )
