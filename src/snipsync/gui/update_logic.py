"""更新の確認の中身（通信して、本体とモデルの新しい版を調べる）。画面に依存しない。"""
from __future__ import annotations

import re
from dataclasses import dataclass, field

from snipsync.core import models, updater

NOTES_LIMIT = 1800


@dataclass
class Findings:
    """確認の結果。release / model_updates は、利用者に知らせるもの（通知しないと決めた版を除く）。"""
    release: updater.Release | None = None
    latest: str = ""                                  # 見つかった最新版（新しくなくても入る。確認できなければ空）
    app_error: str = ""
    model_updates: list = field(default_factory=list)
    models_checked: int = 0
    models_failed: int = 0

    @property
    def has_news(self) -> bool:
        return self.release is not None or bool(self.model_updates)


def collect(state: dict, *, manual: bool, fetch=updater.fetch_latest, check_models=models.find_model_updates) -> Findings:
    """本体とモデルの更新を確認する（通信する。画面のスレッドでは呼ばない）。
    manual=False のときは、「通知しない」と決めた版を除く。"""
    out = Findings()
    try:
        latest = fetch()
        out.latest = latest.version
        if updater.is_newer(latest.version) and (manual or state["skip_version"] != latest.version):
            out.release = latest
    except updater.UpdateError as exc:
        out.app_error = str(exc)
    check = check_models()
    out.models_checked, out.models_failed = check.checked, check.failed
    out.model_updates = [m for m in check.updates if manual or state["skip_models"].get(m.key) != m.remote]
    return out


def notes_for(text: str, lang: str) -> str:
    """リリースの説明文を、画面に出せる形にする。「## 日本語」「## English」の 2 部構成なら、いまの言語の側だけを取り、
    Markdown の記号（見出し・強調・コード・リンク）を外す。"""
    head, sep, tail = text.partition("## English")
    if sep:
        text = tail if lang == "en" else head.replace("## 日本語", "")
    text = re.sub(r"\[([^\]]+)\]\([^)]*\)", r"\1", text)        # [名前](URL) を、名前だけにする
    text = re.sub(r"^#{1,6}\s*", "", text, flags=re.M)            # 見出しの #
    text = re.sub(r"(\*\*|`)", "", text)                         # 強調・コード
    text = re.sub(r"\n{3,}", "\n\n", text)
    return text.strip()


def mb(n: float) -> str:
    return f"{n / 1_000_000:,.0f}"
