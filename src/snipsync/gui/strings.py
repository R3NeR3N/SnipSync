"""新しい画面で足した文言。i18n.py の文言と合わせて使う（import するだけで、I18N に足される）。日本語と英語を、同じキーで。"""
from __future__ import annotations

from snipsync.i18n import I18N

JA = {
    # ファイル一覧
    "files_title": "ファイル",
    "files_add": "追加…",
    "files_remove": "外す",
    "files_hint": "動画・音声ファイル（複数・フォルダも可）を、ここにドロップ",
    "status_idle": "",
    "status_queued": "待機",
    "status_processing": "処理中",
    "status_review": "字幕あり・未保存",
    "status_saved": "保存済み",
    "status_failed": "失敗",
    # ツールバー・状態
    "btn_open": "開く…",
    "menu_open_media": "動画・音声を開く…",
    "menu_open_folder": "フォルダーを開く…",
    "menu_open_session": "字幕・セッションを開く…",
    "state_idle": "待機中",
    "state_running": "処理中 {0} / {1}",
    "state_rewriting": "タイムラインを書き直しています…",
    "state_stopping": "停止しています…",
    "log_show": "ログ",
    "log_hide": "ログを隠す",
    "btn_open_out_dir": "出力フォルダを開く",
    # 字幕の欄
    "rv_tab_subs": "字幕",
    "rv_tab_speakers": "話者",
    "rv_tab_text": "書き出しの確認",
    "rv_empty": "処理を開始すると、ここに字幕が出ます。",
    "rv_empty_file": "このファイルは、まだ処理していません。",
    "rv_save": "保存",
    "rv_save_all": "すべて保存",
    "rv_save_as": "名前を付けて保存…",
    "rv_copy": "コピー",
    "rv_unsaved": "未保存",
    "rv_saved": "保存済み",
    "rv_dest": "保存先: {0}",
    "rv_no_dest": "保存先は、まだ決まっていません",
    "rv_confirm_title": "字幕を保存していません",
    "rv_confirm_ask": "保存していない字幕があります。保存してから続けますか。",
    "rv_confirm_discard": "保存しない",
    "rv_confirm_cancel": "キャンセル",
    "rv_confirm_save": "保存する",
    "rv_close_ask": "字幕に、保存していない変更があります。保存しますか。",
}

EN = {
    "files_title": "Files",
    "files_add": "Add…",
    "files_remove": "Remove",
    "files_hint": "Drop video / audio files (several, or a folder) here",
    "status_idle": "",
    "status_queued": "Waiting",
    "status_processing": "Processing",
    "status_review": "Subtitles · unsaved",
    "status_saved": "Saved",
    "status_failed": "Failed",
    "btn_open": "Open…",
    "menu_open_media": "Open video / audio…",
    "menu_open_folder": "Open folder…",
    "menu_open_session": "Open subtitles / session…",
    "state_idle": "Ready",
    "state_running": "Processing {0} / {1}",
    "state_rewriting": "Rewriting the timeline…",
    "state_stopping": "Stopping…",
    "log_show": "Log",
    "log_hide": "Hide log",
    "btn_open_out_dir": "Open output folder",
    "rv_tab_subs": "Subtitles",
    "rv_tab_speakers": "Speakers",
    "rv_tab_text": "Export preview",
    "rv_empty": "Subtitles appear here after you start processing.",
    "rv_empty_file": "This file has not been processed yet.",
    "rv_save": "Save",
    "rv_save_all": "Save all",
    "rv_save_as": "Save as…",
    "rv_copy": "Copy",
    "rv_unsaved": "Unsaved",
    "rv_saved": "Saved",
    "rv_dest": "Saves to: {0}",
    "rv_no_dest": "No save location yet",
    "rv_confirm_title": "Subtitles not saved",
    "rv_confirm_ask": "Some subtitles are not saved. Save them before continuing?",
    "rv_confirm_discard": "Don't save",
    "rv_confirm_cancel": "Cancel",
    "rv_confirm_save": "Save",
    "rv_close_ask": "The subtitles have unsaved changes. Save them?",
}

I18N["ja"].update(JA)
I18N["en"].update(EN)


def add(ja: dict, en: dict) -> None:
    """文言を足す（日本語と英語で、同じキーを）。"""
    assert set(ja) == set(en), set(ja) ^ set(en)
    I18N["ja"].update(ja)
    I18N["en"].update(en)
