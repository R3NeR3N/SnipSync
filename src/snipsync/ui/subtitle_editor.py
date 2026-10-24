"""字幕を確認し、保存する前に直すウィンドウ。

上に字幕の表、下に選んだ1件の編集欄（マスター/ディテール）。表は1行1件で、自分が直した行は黄色で示す。
「編集」以外のタブは、編集内容を反映した出力（.txt / .md / .srt）のプレビュー。
"""
from __future__ import annotations

import tkinter as tk
from pathlib import Path
from tkinter import filedialog, messagebox, ttk

import customtkinter as ctk

from snipsync.core.manualcuts import CUT, ManualEdit, apply_manual_edits
from snipsync.core.manualcuts import from_json as manual_from_json
from snipsync.core.manualcuts import to_json as manual_to_json
from snipsync.core.session import (
    SUFFIX as SESSION_SUFFIX,
)
from snipsync.core.session import (
    Session,
    SessionError,
    is_session_path,
    read_session,
    session_path,
    write_session,
)
from snipsync.core.speaker_cleanup import count_after, plan_sandwiched, plan_small_speakers
from snipsync.core.subtitle_edit import CueEditor, format_for_path, render, save
from snipsync.core.timemap import (
    Retimer,
    TimeMap,
    edited_range_to_source,
    manual_retime,
    srt_placement_lines,
)
from snipsync.core.transcript import parse_srt
from snipsync.ui import theme as T
from snipsync.ui import widgets as W

MAX_SPEAKERS = 6
SMALL_SPEAKER_SECONDS = 30      # 話者の自動整理の初期値: 発話の合計がこれに満たない話者を、近い話者へ寄せる
SANDWICHED_CHARS = 10           # 同: 前後を同じ話者に挟まれた、これ以下の字数の発言を寄せる
DEFAULT_CUT_MARGIN = 0.1        # 字幕を消すと同時にカットするとき、字幕の前後に足す余白（秒）
SPEAKER_TARGETS = 30            # 「まとめる」先の候補は、よく話した順の上位だけ


def _hms(sec: float) -> str:
    sec = int(sec)
    return f"{sec // 3600:02d}:{sec % 3600 // 60:02d}:{sec % 60:02d}"


class SubtitleEditor(ctk.CTkToplevel):
    def __init__(self, app, cues=(), title: str = "", paths: dict | None = None, *, pending: bool = False,
                 on_closed=None, source: str = "", settings: dict | None = None, timeline: dict | None = None,
                 files: list | None = None, file_index: int = 0, batch_label: str = ""):
        """files: 複数のファイルを処理したときの、各ファイルの情報（app.run_files）。2 件以上なら、編集画面の上に、切り替えの一覧が出る。
        files があるとき、cues・title・paths・source・settings・timeline は、files[file_index] のものを使う。
        pending=True: 字幕ファイルはまだ無い（処理は保存前で止まっている）。最初の保存で paths へ書く。
        on_closed(cues, saved, paths, info): 閉じたときに、編集後の字幕・保存したか・保存先を受け取る。
        info["saved_cues"] / info["names"] は、最後に保存した時点の字幕と話者名（保存していなければ None / {}）。"""
        super().__init__(app)
        self.app = app
        self.t = app.t
        self.editor = CueEditor(cues)
        self.stem = title
        self.paths: dict[str, Path] = dict(paths or {})     # 保存先（形式 -> パス）
        self.pending = pending
        self.saved = False
        self.saved_cues = None                              # 最後に保存した時点の字幕（ファイルの中身と同じ）
        self.saved_names: dict = {}
        self._on_closed = on_closed
        self.source = source                                # 元の動画（編集の続きと、時刻を押しての再生のため、セッションに残す）
        self.settings = dict(settings or {})                # そのときのカットの設定
        self.timeline = dict(timeline or {})                # 書き出したタイムライン（字幕を消すと同時にカットするのに使う）
        self._tm: TimeMap | None = None
        self._retimed = False                               # 本体の手動のカット・倍速に合わせて、字幕の時刻を付け直した（タイムラインは、まだ、書き直していない）
        self._warned_manual: set = set()                    # 反映できない理由を、すでに知らせた（同じ案内を、続けて出さない）
        self._synced_cuts = None                            # 本体のカットマップへ知らせた、カットの印
        self._placement_logged = None                       # 直前に、ログへ出した、字幕の置き場所（最初の字幕の時刻, fps）
        self.batch_label = batch_label        # 処理中の確認画面で、いま何件目のファイルかを、上に出す（複数のファイルを処理しているとき）
        self.files: list = list(files or [])
        self.file_index = min(max(int(file_index), 0), max(len(self.files) - 1, 0))
        if self.files:
            self._apply_entry(self.files[self.file_index])
        self._sel: int | None = None          # 1件だけ選んでいるときの番号
        self._sels: list[int] = []            # 選んでいる件（複数のことがある）
        self._loading = False
        self._status_after = None
        self.configure(fg_color=T.BENCH)
        T.apply_icon(self)
        self.geometry("980x720")
        self.minsize(820, 580)
        self.protocol("WM_DELETE_WINDOW", self._close)
        self._style_tree()
        self._build()
        self._help = None
        self._bind_keys()
        self._attach_tips()
        self._refresh_all()
        if self.pending and self.paths:
            self.status.configure(text=self.t("ed_dest", ", ".join(p.name for p in self.paths.values())))
        W.fit_window(self, default=(980, 720), floor=(820, 580), slack_h=220, first=True)
        self.after(50, self.lift)

    # ── 構築 ───────────────────────────────────────────────────────────────────────
    def _style_tree(self):
        st = ttk.Style(self)
        st.theme_use("clam")
        st.configure("Snip.Treeview", background=T.WELL, fieldbackground=T.WELL, foreground=T.CHALK,
                     bordercolor=T.WELL, lightcolor=T.WELL, darkcolor=T.WELL, rowheight=32, borderwidth=0,
                     font=T.font(ctk, "mono"))
        st.map("Snip.Treeview", background=[("selected", T.blend(T.PENCIL, T.WELL, 0.28))],
               foreground=[("selected", T.CHALK)])
        st.configure("Snip.Treeview.Heading", background=T.PANEL, foreground=T.DUST, relief="flat",
                     borderwidth=0, padding=(10, 8), font=T.font(ctk, "label"))
        st.map("Snip.Treeview.Heading", background=[("active", T.PANEL)])
        st.layout("Snip.Treeview", [("Treeview.treearea", {"sticky": "nswe"})])

    def _build(self):
        self.columnconfigure(0, weight=1)
        self.rowconfigure(1, weight=1)

        # 上段: 表示の切り替えと件数
        bar = ctk.CTkFrame(self, fg_color="transparent")
        bar.grid(row=0, column=0, sticky="ew", padx=T.S4, pady=(T.S4, T.S2))
        bar.columnconfigure(1, weight=1)
        self.view = W.Choice(bar, self._view_options(), command=lambda _k: self._show_view())
        self.view.grid(row=0, column=0, sticky="w")
        self.count_lbl = W.caption(bar)
        self.count_lbl.grid(row=0, column=1, sticky="e", padx=(0, T.S4))
        self.dirty_lbl = W.label(bar, "", "label", T.PENCIL)
        self.dirty_lbl.grid(row=0, column=2, sticky="e", padx=(0, T.S4))
        self.btn_undo = W.Btn(bar, self.t("ed_undo"), self.undo, height=30)
        self.btn_undo.grid(row=0, column=3, padx=(0, T.S2))
        self.btn_redo = W.Btn(bar, self.t("ed_redo"), self.redo, height=30)
        self.btn_redo.grid(row=0, column=4, padx=(0, T.S2))
        self.btn_keys = W.Btn(bar, self.t("ed_keys"), self.toggle_help, kind="ghost", height=30)
        self.btn_keys.grid(row=0, column=5)
        self.btn_polish = W.Btn(bar, self.t("ed_polish"), self.open_polish, kind="ghost", height=30)
        self.btn_polish.grid(row=0, column=6, padx=(T.S2, 0))
        self._polish_win = None
        # 複数のファイルを処理したときだけ出す、ファイルの切り替え
        self.file_row = ctk.CTkFrame(bar, fg_color="transparent")
        self.file_row.grid(row=1, column=0, columnspan=7, sticky="w", pady=(T.S2, 0))
        self.file_lbl = W.caption(self.file_row, self.t("ed_file"))
        self.file_lbl.pack(side="left", padx=(0, T.S2))
        self.file_var = tk.StringVar()
        self.file_menu = W.menu(self.file_row, [""], command=self._on_file_pick, width=480, variable=self.file_var)
        self.file_menu.pack(side="left")
        self._update_file_row()

        # 中段: 編集ビューとプレビュー（重ねて切り替える）
        self.body = ctk.CTkFrame(self, fg_color="transparent")
        self.body.grid(row=1, column=0, sticky="nsew", padx=T.S4)
        self.body.columnconfigure(0, weight=1)
        self.body.rowconfigure(0, weight=1)
        self._build_edit_view()
        self._build_speaker_view()
        self._build_preview_view()

        # 下段: 保存まわり
        foot = ctk.CTkFrame(self, fg_color="transparent")
        foot.grid(row=2, column=0, sticky="ew", padx=T.S4, pady=T.S4)
        foot.columnconfigure(1, weight=1)
        opts = ctk.CTkFrame(foot, fg_color="transparent")
        opts.grid(row=0, column=0, sticky="w")
        self.ts_var = tk.BooleanVar(value=True)
        self.ts_switch = W.switch(opts, self.t("ed_timestamps"), self.ts_var, command=self._show_view)
        self.ts_switch.grid(row=0, column=0, sticky="w")
        self.rd_var = tk.BooleanVar(value=self.app.reading_var.get() if hasattr(self.app, "reading_var") else True)
        self.rd_switch = W.switch(opts, self.t("ed_reading"), self.rd_var, command=self._show_view)
        self.rd_switch.grid(row=0, column=2, sticky="w", padx=(T.S4, 0))
        self.sp_var = tk.BooleanVar(value=bool(getattr(self.app, "speaker_labels", True)))   # 既定は、処理の設定どおり
        self.sp_switch = W.switch(opts, self.t("ed_speaker_names"), self.sp_var, command=self._show_view)
        self.sp_switch.grid(row=0, column=1, sticky="w", padx=(T.S4, 0))
        self.status = W.caption(foot, wraplength=1000)                       # 長い案内（書き直しの結果・失敗の理由）が切れないよう、ボタンの下の段に置く
        self.status.grid(row=1, column=0, columnspan=6, sticky="w", pady=(T.S2, 0))
        self.btn_open = W.Btn(foot, self.t("ed_open"), self.open_file)
        self.btn_open.grid(row=0, column=2, padx=(0, T.S2))
        self.btn_copy = W.Btn(foot, self.t("ed_copy"), self.copy)
        self.btn_copy.grid(row=0, column=3, padx=(0, T.S2))
        self.btn_save_as = W.Btn(foot, self.t("ed_save_as"), self.save_as)
        self.btn_save_as.grid(row=0, column=4, padx=(0, T.S2))
        self.btn_save = W.Btn(foot, self.t("ed_save"), self.save, kind="primary", width=120)
        self.btn_save.grid(row=0, column=5)
        self.close_note = None
        if self._on_closed is not None:         # 処理が、この画面を閉じるのを待っている
            self.close_note = W.caption(foot, self.t("ed_close_note"), wraplength=900)
            self.close_note.grid(row=2, column=0, columnspan=6, sticky="w", pady=(T.S2, 0))

    # ── 複数のファイルの切り替え ──────────────────────────────────────────────────────────
    def _file_labels(self) -> list[str]:
        n = len(self.files)
        return [f"{i + 1} / {n}   {e.get('label') or e.get('title') or '?'}" for i, e in enumerate(self.files)]

    def _update_file_row(self):
        """ファイルの切り替え（2 件以上のときだけ表示）。いま開いているファイルが、選ばれている。
        処理中の確認画面では、切り替えは無く、何件目のファイルかだけを出す。"""
        if len(self.files) < 2:
            if self.batch_label:
                self.file_menu.pack_forget()
                self.file_lbl.configure(text=self.batch_label, text_color=T.CHALK)
                self.file_row.grid()
            else:
                self.file_row.grid_remove()
            return
        self.file_menu.pack(side="left")
        self.file_lbl.configure(text_color=T.DUST)
        labels = self._file_labels()
        widest = max(len(label.encode("cp932", "replace")) for label in labels)
        self.file_menu.configure(values=labels, width=min(max(widest * 8 + 64, 260), 640))
        self.file_var.set(labels[self.file_index])
        self.file_lbl.configure(text=self.t("ed_file"))
        self.file_row.grid()

    def _apply_entry(self, entry: dict):
        """ファイルの情報を、この編集画面の状態にする（画面の更新は、呼ぶ側）。"""
        state = entry.get("state")
        self.editor = CueEditor.from_state(state) if state else CueEditor(entry.get("cues", ()))
        if not state and entry.get("names"):
            self.editor.names = {int(k): v for k, v in entry["names"].items()}
        self.stem = entry.get("title", "")
        self.paths = dict(entry.get("paths") or {})
        self.source = entry.get("source", "")
        self.settings = dict(entry.get("settings") or {})
        self.timeline = dict(entry.get("timeline") or {})
        self._tm, self._synced_cuts, self._placement_logged = None, None, None
        self.pending, self.saved, self.saved_cues, self.saved_names = False, False, None, {}
        self._retimed = bool(entry.get("retimed"))
        if self._retimed:                                # 時刻を付け直したまま、まだ保存していない
            self.editor.dirty = True

    def _stash_file(self):
        """いま開いているファイルの、編集内容（話者名・変更の印・保存先など）を、ファイルの情報へ戻す。切り替えたり、閉じたりしても、残る。"""
        if not self.files or self.editor.dirty:          # 変更を破棄したとき（保存していない）は、残さない。前に保存した状態のまま
            return
        self.files[self.file_index].update(
            state=self.editor.export_state(), cues=self.editor.cues, paths=dict(self.paths),
            settings=dict(self.settings), timeline=dict(self.timeline), retimed=False)

    def _on_file_pick(self, shown: str):
        labels = self._file_labels()
        if shown in labels:
            self.switch_file(labels.index(shown))

    def switch_file(self, index: int):
        """別のファイルの字幕へ切り替える。未保存の変更があれば、先に確認する（取り消せば、そのまま）。"""
        if not (0 <= index < len(self.files)) or index == self.file_index:
            self._update_file_row()
            return
        if not self._confirm_discard():
            self._update_file_row()
            return
        self._stash_file()
        self.file_index = index
        self._apply_entry(self.files[index])
        self._update_file_row()
        self._refresh_all()
        self.app.show_source(self.source)               # 本体の波形・再生も、同じ動画にする（一覧にあるとき）
        self.flash(self.t("ed_file_switched", self._file_labels()[index].split("   ", 1)[-1], index + 1, len(self.files)))

    def _view_options(self) -> dict:
        return {"edit": self.t("ed_view_edit"), "speakers": self.t("ed_view_speakers"), "txt": ".txt", "md": ".md",
                "srt": ".srt"}

    def _build_edit_view(self):
        self.edit_view = ctk.CTkFrame(self.body, fg_color="transparent")
        self.edit_view.grid(row=0, column=0, sticky="nsew")
        self.edit_view.columnconfigure(0, weight=1)
        self.edit_view.rowconfigure(0, weight=1)

        # 表
        well = ctk.CTkFrame(self.edit_view, fg_color=T.WELL, corner_radius=T.R_PANEL)
        well.grid(row=0, column=0, sticky="nsew")
        well.columnconfigure(0, weight=1)
        well.rowconfigure(0, weight=1)
        self.tree = ttk.Treeview(well, columns=("time", "speaker", "text"), show="headings",
                                 style="Snip.Treeview", selectmode="extended")
        self.tree.grid(row=0, column=0, sticky="nsew", padx=(T.S2, 0), pady=T.S2)
        sb = ctk.CTkScrollbar(well, command=self.tree.yview, fg_color=T.WELL, button_color=T.EDGE,
                              button_hover_color=T.RAISED)
        sb.grid(row=0, column=1, sticky="ns", padx=(0, T.S1), pady=T.S2)
        self.tree.configure(yscrollcommand=sb.set)
        self.tree.column("time", width=100, stretch=False, anchor="w")
        self.tree.column("speaker", width=96, stretch=False, anchor="w")
        self.tree.column("text", width=500, stretch=True, anchor="w")
        for i in range(len(T.SPEAKERS)):
            self.tree.tag_configure(f"s{i}", background=T.blend(T.SPEAKERS[i], T.WELL, 0.13))
        self.tree.tag_configure("changed", foreground=T.PENCIL)
        self.tree.bind("<<TreeviewSelect>>", lambda _e: self._on_select())
        self.tree.bind("<ButtonRelease-1>", self._on_tree_click)
        self.tree.bind("<Motion>", self._on_tree_motion)

        # 空の状態（字幕が無いとき表の上に出す）
        self.empty = ctk.CTkFrame(well, fg_color=T.WELL, corner_radius=0)
        W.label(self.empty, self.t("ed_empty"), "body", T.DUST).pack(pady=(60, T.S3))
        W.Btn(self.empty, self.t("ed_open"), self.open_file).pack()
        self._empty_label = self.empty.winfo_children()[0]
        self._empty_btn = self.empty.winfo_children()[1]

        # 選んだ1件の編集欄
        self.detail = ctk.CTkFrame(self.edit_view, fg_color=T.PANEL, corner_radius=T.R_PANEL)
        self.detail.grid(row=1, column=0, sticky="ew", pady=(T.S3, 0))
        self.detail.columnconfigure(0, weight=1)
        head = ctk.CTkFrame(self.detail, fg_color="transparent")
        head.grid(row=0, column=0, sticky="ew", padx=T.S4, pady=(T.S3, T.S1))
        head.columnconfigure(1, weight=1)
        self.detail_title = W.label(head, self.t("ed_detail"), "label")
        self.detail_title.grid(row=0, column=0, sticky="w")
        self.detail_time = W.label(head, "", "mono", T.DUST)
        self.detail_time.grid(row=0, column=1, sticky="w", padx=T.S4)
        self.detail_time.bind("<Button-1>", lambda _e: self._play_selected())
        self.time_note = W.caption(head, self.t("ed_time_note"))
        self.time_note.grid(row=0, column=2, sticky="e")
        self.text = ctk.CTkTextbox(self.detail, height=86, wrap="word", undo=False, corner_radius=T.R_CONTROL,
                                   fg_color=T.WELL, text_color=T.CHALK, border_width=1, border_color=T.EDGE,
                                   font=T.font(ctk, "body"))
        self.text.grid(row=1, column=0, sticky="ew", padx=T.S4, pady=(T.S1, T.S2))
        self.text._textbox.bind("<<Modified>>", self._on_text_modified)
        self.text._textbox.bind("<FocusIn>", lambda _e: self.text.configure(border_color=T.PENCIL))
        self.text._textbox.bind("<FocusOut>", lambda _e: self.text.configure(border_color=T.EDGE))
        tools = ctk.CTkFrame(self.detail, fg_color="transparent")
        tools.grid(row=2, column=0, sticky="ew", padx=T.S4, pady=(0, T.S3))
        self.speaker_lbl = W.caption(tools, self.t("ed_speaker"))
        self.speaker_lbl.pack(side="left", padx=(0, T.S2))
        self.speaker_var = tk.StringVar()
        self.speaker_menu = W.menu(tools, [""], command=self._on_speaker, width=120, variable=self.speaker_var)
        self.speaker_menu.pack(side="left", padx=(0, T.S2))
        self.name_lbl = W.caption(tools, self.t("ed_name"))
        self.name_lbl.pack(side="left", padx=(0, T.S2))
        self.name_var = tk.StringVar()
        self.name_entry = W.entry(tools, self.name_var, width=110, placeholder=self.t("ed_name_placeholder"))
        self.name_entry.pack(side="left", padx=(0, T.S4))
        self.name_entry.bind("<Return>", lambda _e: self._on_rename())
        self.name_entry.bind("<FocusOut>", lambda _e: self._on_rename())
        self.btn_revert = W.Btn(tools, self.t("ed_revert"), self.revert)
        self.btn_split = W.Btn(tools, self.t("ed_split"), self.split)
        self.btn_merge = W.Btn(tools, self.t("ed_merge"), self.merge)
        self.btn_delete = W.Btn(tools, self.t("ed_delete"), self.delete, kind="danger", width=72)
        for b in (self.btn_revert, self.btn_split, self.btn_merge):
            b.pack(side="left", padx=(0, T.S2))
        self.btn_delete.pack(side="right")
        self.split_hint = W.caption(self.detail, self.t("ed_split_hint"))
        self.split_hint.grid(row=3, column=0, sticky="w", padx=T.S4, pady=(0, T.S3))

        # 字幕を消すと同時に、映像・音声もカットする（保存のとき、タイムラインを書き直す）
        cut = ctk.CTkFrame(self.detail, fg_color="transparent")
        cut.grid(row=4, column=0, sticky="ew", padx=T.S4, pady=(0, T.S3))
        self.cut_var = tk.BooleanVar(value=False)
        self.cut_switch = W.switch(cut, self.t("ed_cut_with_delete"), self.cut_var, command=self._update_cut_info)
        self.cut_switch.pack(side="left", padx=(0, T.S3))
        self.cut_margin_lbl = W.caption(cut, self.t("ed_cut_margin"))
        self.cut_margin_lbl.pack(side="left", padx=(0, T.S1))
        self.cut_margin_var = tk.StringVar(value=str(DEFAULT_CUT_MARGIN))
        self.cut_margin_entry = W.entry(cut, self.cut_margin_var, width=52, justify="right")
        self.cut_margin_entry.pack(side="left", padx=(0, T.S1))
        self.cut_margin_unit = W.caption(cut, self.t("ed_cut_margin_unit"))
        self.cut_margin_unit.pack(side="left", padx=(0, T.S3))
        self.cut_info = W.caption(cut, wraplength=520)
        self.cut_info.pack(side="left")

    def _build_speaker_view(self):
        """話者の一覧。同じ人のラベルをまとめたり、名前を付けたり、小さなラベルを自動で寄せたりする。"""
        self.speaker_view = ctk.CTkFrame(self.body, fg_color="transparent")
        self.speaker_view.grid(row=0, column=0, sticky="nsew")
        self.speaker_view.columnconfigure(0, weight=1)
        self.speaker_view.rowconfigure(1, weight=1)
        self._spk_texts: list = []            # (部品, 文言のキー): 言語を切り替えたときに、文言を差し替える
        self._spk_targets: dict = {}          # 「まとめる」先の表示名 -> 話者の番号

        def txt(widget, key):
            self._spk_texts.append((widget, key))
            widget.configure(text=self.t(key))
            return widget

        self.spk_note = txt(W.caption(self.speaker_view, wraplength=880), "ed_spk_note")
        self.spk_note.grid(row=0, column=0, sticky="w", pady=(0, T.S2))
        well = ctk.CTkFrame(self.speaker_view, fg_color=T.WELL, corner_radius=T.R_PANEL)
        well.grid(row=1, column=0, sticky="nsew")
        well.columnconfigure(0, weight=1)
        well.rowconfigure(0, weight=1)
        self.spk_tree = ttk.Treeview(well, columns=("who", "time", "cues", "share"), show="headings",
                                     style="Snip.Treeview", selectmode="extended")
        self.spk_tree.grid(row=0, column=0, sticky="nsew", padx=(T.S2, 0), pady=T.S2)
        sb = ctk.CTkScrollbar(well, command=self.spk_tree.yview, fg_color=T.WELL, button_color=T.EDGE,
                              button_hover_color=T.RAISED)
        sb.grid(row=0, column=1, sticky="ns", padx=(0, T.S1), pady=T.S2)
        self.spk_tree.configure(yscrollcommand=sb.set)
        for col, width, anchor in (("who", 280, "w"), ("time", 110, "e"), ("cues", 90, "e"), ("share", 90, "e")):
            self.spk_tree.column(col, width=width, stretch=col == "who", anchor=anchor)
        for i in range(len(T.SPEAKERS)):
            self.spk_tree.tag_configure(f"s{i}", background=T.blend(T.SPEAKERS[i], T.WELL, 0.13))
        self.spk_tree.bind("<<TreeviewSelect>>", lambda _e: self._spk_selection_changed())

        panel = ctk.CTkFrame(self.speaker_view, fg_color=T.PANEL, corner_radius=T.R_PANEL)
        panel.grid(row=2, column=0, sticky="ew", pady=(T.S3, 0))
        pad = dict(padx=T.S4)

        row = ctk.CTkFrame(panel, fg_color="transparent")
        row.grid(row=0, column=0, sticky="ew", pady=(T.S3, T.S2), **pad)
        self.btn_spk_listen = txt(W.Btn(row, "", self._spk_listen), "ed_spk_listen")
        self.btn_spk_listen.pack(side="left", padx=(0, T.S4))
        txt(W.caption(row), "ed_name").pack(side="left", padx=(0, T.S2))
        self.spk_name_var = tk.StringVar()
        self.spk_name_entry = W.entry(row, self.spk_name_var, width=130)
        self.spk_name_entry.pack(side="left", padx=(0, T.S2))
        self.spk_name_entry.bind("<Return>", lambda _e: self._spk_rename())
        self.btn_spk_rename = txt(W.Btn(row, "", self._spk_rename), "ed_spk_rename")
        self.btn_spk_rename.pack(side="left")

        row = ctk.CTkFrame(panel, fg_color="transparent")
        row.grid(row=1, column=0, sticky="ew", pady=(0, T.S2), **pad)
        txt(W.caption(row), "ed_spk_merge_a").pack(side="left", padx=(0, T.S2))
        self.spk_target_var = tk.StringVar()
        self.spk_target_menu = W.menu(row, [""], variable=self.spk_target_var, width=220)
        self.spk_target_menu.pack(side="left", padx=(0, T.S2))
        self.btn_spk_merge = txt(W.Btn(row, "", self._spk_merge, kind="primary"), "ed_spk_merge")
        self.btn_spk_merge.pack(side="left")

        row = ctk.CTkFrame(panel, fg_color="transparent")
        row.grid(row=2, column=0, sticky="ew", pady=(0, T.S2), **pad)
        txt(W.caption(row), "ed_spk_small_a").pack(side="left", padx=(0, T.S2))
        self.spk_min_var = tk.StringVar(value=str(SMALL_SPEAKER_SECONDS))
        W.entry(row, self.spk_min_var, width=56, justify="right").pack(side="left", padx=(0, T.S2))
        txt(W.caption(row), "ed_spk_small_b").pack(side="left", padx=(0, T.S3))
        self.btn_spk_small = txt(W.Btn(row, "", self._spk_small), "ed_spk_apply")
        self.btn_spk_small.pack(side="left")

        row = ctk.CTkFrame(panel, fg_color="transparent")
        row.grid(row=3, column=0, sticky="ew", pady=(0, T.S2), **pad)
        txt(W.caption(row), "ed_spk_sand_a").pack(side="left", padx=(0, T.S2))
        self.spk_chars_var = tk.StringVar(value=str(SANDWICHED_CHARS))
        W.entry(row, self.spk_chars_var, width=56, justify="right").pack(side="left", padx=(0, T.S2))
        txt(W.caption(row), "ed_spk_sand_b").pack(side="left", padx=(0, T.S3))
        self.btn_spk_sand = txt(W.Btn(row, "", self._spk_sandwiched), "ed_spk_apply")
        self.btn_spk_sand.pack(side="left")

        row = ctk.CTkFrame(panel, fg_color="transparent")
        row.grid(row=4, column=0, sticky="ew", pady=(0, T.S3), **pad)
        self.btn_spk_renum = txt(W.Btn(row, "", self._spk_renumber), "ed_spk_renumber")
        self.btn_spk_renum.pack(side="left")

    # ── 話者の一覧 ─────────────────────────────────────────────────────────────────
    def _fill_speakers(self):
        """いまの字幕から、話者の一覧を作り直す（選んでいた話者は、残っていれば選び直す）。"""
        keep = set(self.spk_tree.selection())
        self.spk_tree.delete(*self.spk_tree.get_children())
        stats = self.editor.speaker_stats()
        total = sum(s.seconds for s in stats) or 1.0
        for st in stats:
            name = self._speaker_name(st.speaker)
            self.spk_tree.insert("", "end", iid=str(st.speaker), tags=(f"s{st.speaker % len(T.SPEAKERS)}",),
                                 values=(name, _hms(st.seconds), st.cues, f"{st.seconds / total * 100:.1f}%"))
        for col, key in (("who", "ed_col_speaker"), ("time", "ed_spk_col_time"), ("cues", "ed_spk_col_cues"),
                         ("share", "ed_spk_col_share")):
            self.spk_tree.heading(col, text=self.t(key), anchor="w" if col == "who" else "e")
        keep = [i for i in keep if self.spk_tree.exists(i)]
        if keep:
            self.spk_tree.selection_set(*keep)
        self.spk_note.configure(text=self.t("ed_spk_note" if stats else "ed_spk_empty"))
        top = stats[:SPEAKER_TARGETS]                     # まとめ先の候補は、よく話した順の上位だけ
        names = [self._speaker_name(s.speaker) for s in top]
        self._spk_targets = {}
        labels = []
        for st, name in zip(top, names, strict=True):
            label = name if names.count(name) == 1 else f"{name} ({st.speaker + 1})"
            labels.append(label)
            self._spk_targets[label] = st.speaker
        self.spk_target_menu.configure(values=labels or [""])
        if self.spk_target_var.get() not in self._spk_targets:
            self.spk_target_var.set(labels[0] if labels else "")
        self._spk_selection_changed()

    def _spk_selected(self) -> list[int]:
        return [int(i) for i in self.spk_tree.selection()]

    def _spk_selection_changed(self):
        sel = self._spk_selected()
        one = len(sel) == 1
        self.btn_spk_listen.enable(bool(sel))
        self.btn_spk_rename.enable(one)
        self.btn_spk_merge.enable(bool(sel))
        if one:
            self.spk_name_var.set(self.editor.names.get(sel[0], ""))
        elif not sel:
            self.spk_name_var.set("")

    def _spk_listen(self):
        """選んだ話者の、いちばん長い字幕を、本体のプレビューで再生する（誰の声かを確かめる）。"""
        sel = set(self._spk_selected())
        for st in self.editor.speaker_stats():
            if st.speaker in sel:
                self._play_cue(st.longest)
                return

    def _spk_rename(self):
        sel = self._spk_selected()
        if len(sel) == 1 and self.editor.rename_speaker(sel[0], self.spk_name_var.get()):
            self._after_speaker_change()

    def _spk_merge(self):
        sel = self._spk_selected()
        target = self._spk_targets.get(self.spk_target_var.get())
        if not sel:
            self.flash(self.t("ed_spk_pick"))
            return
        if target is None:
            return
        before = len(self.editor.speakers())
        if self.editor.merge_speakers(sel, target):
            self._after_speaker_change()
            self.flash(self.t("ed_spk_merged", before, len(self.editor.speakers())))

    @staticmethod
    def _number(var, default, cast=float):
        try:
            value = cast(var.get().strip())
        except ValueError:
            return default
        return value if value >= 0 else default

    def _apply_plan(self, plan: dict):
        """計画を見せて、よければ適用する（話者のラベルの数と、変わる字幕の数を、先に知らせる）。"""
        if not plan:
            self.flash(self.t("ed_spk_nothing"))
            return
        cues = self.editor.cues
        before, after = len(self.editor.speakers()), count_after(cues, plan)
        if not messagebox.askyesno(self.t("ed_spk_confirm_title"),
                                   self.t("ed_spk_confirm", before, after, len(plan)), parent=self):
            return
        if self.editor.reassign(plan):
            self._after_speaker_change()
            self.flash(self.t("ed_spk_merged", before, after))

    def _spk_small(self):
        seconds = self._number(self.spk_min_var, SMALL_SPEAKER_SECONDS)
        self._apply_plan(plan_small_speakers(self.editor.cues, seconds))

    def _spk_sandwiched(self):
        chars = self._number(self.spk_chars_var, SANDWICHED_CHARS, int)
        self._apply_plan(plan_sandwiched(self.editor.cues, chars))

    def _spk_renumber(self):
        if self.editor.renumber_speakers():
            self._after_speaker_change()
            self.flash(self.t("ed_spk_renumbered"))

    def _after_speaker_change(self):
        self._refresh_rows()
        self._load_detail()
        self._update_chrome()
        self._show_view()

    def _build_preview_view(self):
        self.preview_view = ctk.CTkFrame(self.body, fg_color="transparent")
        self.preview_view.grid(row=0, column=0, sticky="nsew")
        self.preview_view.columnconfigure(0, weight=1)
        self.preview_view.rowconfigure(1, weight=1)
        self.preview_note = W.caption(self.preview_view, self.t("ed_preview_note"))
        self.preview_note.grid(row=0, column=0, sticky="w", pady=(0, T.S2))
        self.preview = ctk.CTkTextbox(self.preview_view, wrap="word", corner_radius=T.R_PANEL, fg_color=T.WELL,
                                      text_color=T.CHALK, font=T.font(ctk, "mono"), border_width=0)
        self.preview.grid(row=1, column=0, sticky="nsew")

    # ── 表示 ───────────────────────────────────────────────────────────────────────
    def _refresh_all(self, select: int | None = None):
        self._fill_tree()
        self._update_chrome()
        n = len(self.editor)
        if n:
            self.empty.place_forget()
            idx = min(max(select if select is not None else 0, 0), n - 1)
            self.tree.selection_set(str(idx))
            self.tree.see(str(idx))
            self._on_select(force=True)
        else:
            self.empty.place(relx=0, rely=0, relwidth=1, relheight=1)
            self._sel, self._sels = None, []
            self._load_detail()
        self._show_view()

    def _fill_tree(self):
        self.tree.delete(*self.tree.get_children())
        for i in range(len(self.editor)):
            self.tree.insert("", "end", iid=str(i), values=self._row(i), tags=self._tags(i))
        self.tree.heading("time", text=self.t("ed_col_time"), anchor="w")
        self.tree.heading("speaker", text=self.t("ed_col_speaker"), anchor="w")
        self.tree.heading("text", text=self.t("ed_col_text"), anchor="w")

    def _row(self, i: int):
        c = self.editor.cue(i)
        return (_hms(c.start), self._speaker_name(c.speaker), c.text.replace("\n", " "))

    def _speaker_name(self, speaker) -> str:
        if speaker is None:
            return ""
        return self.editor.speaker_name(speaker, self.t("ed_speaker_n", speaker + 1))

    def _tags(self, i: int):
        c = self.editor.cue(i)
        tags = []
        if c.speaker is not None:
            tags.append(f"s{c.speaker % len(T.SPEAKERS)}")
        if self.editor.is_changed(i):
            tags.append("changed")
        return tuple(tags)

    def _update_chrome(self):
        self.count_lbl.configure(text=self.t("ed_count", len(self.editor)))
        dirty = self.editor.dirty
        unsaved = dirty or self.pending
        self.dirty_lbl.configure(text=self.t("ed_pending") if self.pending else (self.t("ed_dirty") if dirty else ""))
        name = f" — {self.stem}" if self.stem else ""
        self.title(f"{'● ' if unsaved else ''}{self.t('ed_title')}{name}")
        self.btn_undo.enable(self.editor.can_undo)
        self.btn_redo.enable(self.editor.can_redo)
        self.btn_save.enable(bool(len(self.editor)))
        self.btn_save_as.enable(bool(len(self.editor)))
        self.btn_copy.enable(bool(len(self.editor)))
        self.sp_switch.configure(state="normal" if self.editor.speakers() else "disabled")   # 話者が無ければ、効くものが無い
        self._update_cut_info()

    def _show_view(self):
        key = self.view.get_key()
        editing = key == "edit"
        if key == "speakers":
            self.speaker_view.tkraise()
            self.ts_switch.configure(state="disabled")
            self.rd_switch.configure(state="disabled")
            self._fill_speakers()
        elif editing:
            self.edit_view.tkraise()
            self.ts_switch.configure(state="disabled")
            self.rd_switch.configure(state="disabled")
        else:
            self.preview_view.tkraise()
            self.ts_switch.configure(state="normal" if key in ("txt", "md") else "disabled")
            self.rd_switch.configure(state="normal" if key in ("txt", "md") else "disabled")
            text = render(self.editor.cues, key, title=self.stem,
                          **self._render_args()) if len(self.editor) else self.t("ed_empty")
            self.preview.configure(state="normal")
            self.preview.delete("1.0", "end")
            self.preview.insert("1.0", text)
            self.preview.configure(state="disabled")

    def flash(self, message: str):
        self.status.configure(text=message)
        if self._status_after:
            self.after_cancel(self._status_after)
        self._status_after = self.after(5000, lambda: self.status.configure(text=""))

    # ── 選択と編集 ──────────────────────────────────────────────────────────────────
    def _on_select(self, force=False):
        sels = sorted(int(i) for i in self.tree.selection())
        if sels == self._sels and not force:
            return          # 同じ選択の通知（プログラムで選んだあとに遅れて届く分）で、編集欄を読み直さない（カーソルが飛ぶ）
        self.editor.end_typing()                       # 別の字幕へ移ったら、文字入力のまとまりはここで区切る
        self._sels = sels
        self._sel = self._sels[0] if len(self._sels) == 1 else None
        self._load_detail()

    # ── 時刻を押して、本体のプレビューで再生する ───────────────────────────────────────
    def _time_cell_at(self, event) -> int | None:
        """event の位置が「時刻」列のセルなら、その字幕の番号。違えば None。"""
        if self.tree.identify_region(event.x, event.y) != "cell" or self.tree.identify_column(event.x) != "#1":
            return None
        row = self.tree.identify_row(event.y)
        return int(row) if row else None

    def _on_tree_motion(self, event):
        self.tree.configure(cursor="hand2" if self._time_cell_at(event) is not None else "")

    def _on_tree_click(self, event):
        if event.state & 0x5:              # Shift / Ctrl は、複数選択の操作。再生はしない
            return
        i = self._time_cell_at(event)
        if i is not None:
            self._play_cue(i)

    def _play_selected(self):
        if self._sel is not None:
            self._play_cue(self._sel)

    def _play_cue(self, i: int):
        start = self.editor.cue(i).start
        key = self.app.play_from(start, self.source, self._source_of(start))
        if key:
            self.flash(self.t(key))

    def _speaker_values(self) -> list[str]:
        top = max([MAX_SPEAKERS, *(sp + 1 for sp in self.editor.speakers())])
        return [self.t("ed_speaker_none")] + [self._speaker_name(i) for i in range(top)]

    def _shared_speaker(self):
        """選んでいる字幕の話者が全部同じならその番号。違う・話者なしなら None。"""
        found = {self.editor.cue(i).speaker for i in self._sels}
        return found.pop() if len(found) == 1 else None

    def _load_detail(self):
        self._loading = True
        n = len(self._sels)
        single = self._sel is not None
        self.text.configure(state="normal" if single else "disabled")
        self.text.delete("1.0", "end")
        if single:
            c = self.editor.cue(self._sel)
            self.text.insert("1.0", c.text)
            self.text._textbox.edit_reset()
            self.text._textbox.edit_modified(False)
            self.detail_title.configure(text=self.t("ed_detail"))
            self.detail_time.configure(text=f"{_hms(c.start)} – {_hms(c.end)}")
        elif n > 1:
            self.detail_title.configure(text=self.t("ed_detail_multi", n))
            self.detail_time.configure(text=self.t("ed_multi_note"))
        else:
            self.detail_title.configure(text=self.t("ed_detail"))
            self.detail_time.configure(text=self.t("ed_detail_none"))
        values = self._speaker_values()
        self.speaker_menu.configure(values=values, state="normal" if n else "disabled")
        shared = self._shared_speaker() if n else None
        if n and len({self.editor.cue(i).speaker for i in self._sels}) > 1:
            self.speaker_var.set(self.t("ed_speaker_mixed"))
        elif n:
            self.speaker_var.set(values[0 if shared is None else shared + 1])
        self.detail_time.configure(cursor="hand2" if single else "")
        self._load_name()
        for b in (self.btn_split, self.btn_merge):
            b.enable(single)
        self.btn_delete.enable(single)
        self.btn_revert.enable(single and self.editor.is_changed(self._sel))
        if single:
            self.btn_merge.enable(self._sel < len(self.editor) - 1)
        self._loading = False

    def _load_name(self):
        """話者名の欄: 選んだ字幕の話者が1人なら、その人の名前（未設定なら空で「話者N」を薄く出す）。"""
        spk = self._shared_speaker() if self._sels else None
        usable = spk is not None
        self.name_entry.configure(state="normal" if usable else "disabled",
                                  placeholder_text=self._speaker_name(spk) if usable else self.t("ed_name_placeholder"))
        self.name_var.set(self.editor.names.get(spk, "") if usable else "")
        try:                                   # 入力欄が空のとき、薄い「話者N」を出し直す（CTkEntry は設定だけでは描き直さない）
            self.name_entry._deactivate_placeholder()
            self.name_entry._activate_placeholder()
        except Exception:
            pass

    def _on_text_modified(self, _e=None):
        tb = self.text._textbox
        if not tb.edit_modified():
            return
        tb.edit_modified(False)
        if self._loading or self._sel is None:
            return
        if self.editor.set_text(self._sel, tb.get("1.0", "end-1c")):
            self._refresh_row(self._sel)
            self.btn_revert.enable(self.editor.is_changed(self._sel))
            self._update_chrome()

    def _refresh_row(self, i: int):
        self.tree.item(str(i), values=self._row(i), tags=self._tags(i))

    def _refresh_rows(self):
        for i in range(len(self.editor)):
            self._refresh_row(i)

    def _on_speaker(self, shown: str):
        if not self._sels:
            return
        values = self._speaker_values()
        idx = values.index(shown) if shown in values else 0
        if self.editor.set_speakers(self._sels, None if idx == 0 else idx - 1):
            self._refresh_rows()
            self._load_detail()
            self._update_chrome()

    def _on_rename(self):
        """話者名の欄の確定。その話者のすべての字幕の表示と、書き出しの名前が変わる。"""
        if self._loading or not self._sels:
            return
        spk = self._shared_speaker()
        if spk is None:
            return
        if self.editor.rename_speaker(spk, self.name_var.get()):
            self._refresh_rows()
            self._load_detail()
            self._update_chrome()
            self._show_view()

    def revert(self):
        """この字幕を取り込んだときの状態へ。結合・分割したものは、元の字幕に戻る（件数が変わる）。"""
        if self._sel is not None and self.editor.revert(self._sel):
            self._refresh_all(select=self._sel)

    def undo(self):
        if self.editor.undo():
            self._after_history()

    def redo(self):
        if self.editor.redo():
            self._after_history()

    def _after_history(self):
        keep = self._sels[0] if self._sels else None
        self._refresh_all(select=keep)

    def split(self):
        """カーソル位置で2件に分け、あとの方を選ぶ（続けて、その先で分けられる）。"""
        if self._sel is None:
            return
        offset = len(self.text._textbox.get("1.0", "insert"))
        if self.editor.split(self._sel, offset):
            self._refresh_all(select=self._sel + 1)
            self._focus_text("start")

    def merge(self):
        """次の字幕と結合し、つなぎ目にカーソルを置く（続けて、さらに次と結合できる）。"""
        if self._sel is not None:
            joint = len(self.editor.cue(self._sel).text)
            if self.editor.merge_next(self._sel):
                self._refresh_all(select=self._sel)
                self._focus_text(joint)

    def delete(self):
        """字幕を消す。「映像・音声もカットする」がオンなら、その区間（前後に余白つき）に、カットの印も付ける。"""
        if self._sel is not None:
            i = self._sel
            if self._cut_wanted():
                c = self.editor.cue(i)
                rng = edited_range_to_source(self._timemap(), c.start, c.end, self._cut_margin())
                self.editor.delete_and_cut(i, rng)
            else:
                self.editor.delete(i)
            self._refresh_all(select=i)
            self._focus_text("start")

    def _focus_text(self, at="end"):
        """本文の欄にフォーカスを置き、カーソルを位置 at（"start" / "end" / 文字数）に置く。"""
        if self._sel is None:
            return
        tb = self.text._textbox
        tb.focus_set()
        tb.mark_set("insert", "1.0" if at == "start" else ("end-1c" if at == "end" else f"1.0+{at}c"))
        tb.see("insert")

    # ── キー操作 ───────────────────────────────────────────────────────────────────
    def _move_row(self, delta: int):
        n = len(self.editor)
        if not n:
            return
        base = self._sels[0] if self._sels else -1
        idx = min(max(base + delta, 0), n - 1)
        self.tree.selection_set(str(idx))
        self.tree.see(str(idx))
        self._on_select()
        self._focus_text("end")

    def _set_speaker_key(self, number: int):
        """Ctrl+1〜9 で話者 N に、Ctrl+0 でなしにする（選んでいる字幕すべて）。"""
        if self._sels and self.editor.set_speakers(self._sels, None if number == 0 else number - 1):
            self._refresh_rows()
            self._load_detail()
            self._update_chrome()

    def _select_all_rows(self):
        self.tree.selection_set(*self.tree.get_children())
        self._on_select()

    def _bind_keys(self):
        keys = {
            "<Control-Return>": self.split, "<Control-j>": self.merge, "<Control-J>": self.merge,
            "<Control-d>": self.delete, "<Control-D>": self.delete, "<Control-r>": self.revert,
            "<Control-R>": self.revert, "<Alt-Up>": lambda: self._move_row(-1),
            "<Alt-Down>": lambda: self._move_row(1), "<Control-s>": self.save, "<Control-z>": self.undo,
            "<Control-Z>": self.redo, "<Control-y>": self.redo, "<Control-Y>": self.redo,
            "<F1>": self.toggle_help, "<Escape>": self.close_help,
        }
        for n in range(10):
            keys[f"<Control-Key-{n}>"] = (lambda n=n: self._set_speaker_key(n))

        def handler(fn):
            def run(_e=None):
                fn()
                return "break"             # 入力欄の標準の動き（Ctrl+D で1文字消える等）より、こちらを優先する
            return run

        targets = [self, self.text._textbox, self.name_entry, self.tree]
        for seq, fn in keys.items():
            for w in targets:
                tk.Misc.bind(w, seq, handler(fn))
        tk.Misc.bind(self.tree, "<Control-a>", handler(self._select_all_rows))
        tk.Misc.bind(self.tree, "<Control-A>", handler(self._select_all_rows))

    def toggle_help(self):
        self.close_help() if self._help is not None else self._open_help()

    def close_help(self):
        if self._help is not None:
            self._help.destroy()
            self._help = None

    def _open_help(self):
        """ショートカットの一覧を、窓の上に重ねて出す（普段は隠れている）。"""
        rows = [("Ctrl+Enter", "sc_split"), ("Ctrl+J", "sc_merge"), ("Ctrl+D", "sc_delete"),
                ("Ctrl+R", "sc_revert"), ("Alt+\u2191", "sc_prev"), ("Alt+\u2193", "sc_next"),
                ("Ctrl+1 \u2013 9", "sc_speaker"), ("Ctrl+0", "sc_speaker_none"), ("Ctrl+Z", "sc_undo"),
                ("Ctrl+Y", "sc_redo"), ("Ctrl+S", "sc_save"), ("Ctrl+A", "sc_select_all"), ("F1", "sc_help")]
        box = ctk.CTkFrame(self, fg_color=T.PANEL, corner_radius=T.R_PANEL, border_width=1, border_color=T.EDGE)
        W.label(box, self.t("sc_title"), "title").grid(row=0, column=0, columnspan=2, sticky="w",
                                                      padx=T.S6, pady=(T.S4, T.S3))
        for i, (key, text_key) in enumerate(rows, start=1):
            chip = ctk.CTkLabel(box, text=key, font=T.font(ctk, "mono"), text_color=T.CHALK, fg_color=T.WELL,
                                corner_radius=T.R_CONTROL, width=128, height=26)
            chip.grid(row=i, column=0, sticky="w", padx=(T.S6, T.S3), pady=2)
            W.label(box, self.t(text_key), "body").grid(row=i, column=1, sticky="w", padx=(0, T.S6), pady=2)
        W.caption(box, self.t("sc_hint")).grid(row=len(rows) + 1, column=0, columnspan=2, sticky="w",
                                              padx=T.S6, pady=(T.S3, T.S4))
        box.place(relx=0.5, rely=0.5, anchor="center")
        box.lift()
        for w in (box, *box.winfo_children()):
            tk.Misc.bind(w, "<Button-1>", lambda _e: self.close_help())
        self._help = box

    def _attach_tips(self):
        pairs = [
            (self.view, "tip_ed_view"), (self.btn_undo, "tip_ed_undo"), (self.btn_redo, "tip_ed_redo"),
            (self.btn_keys, "tip_ed_keys"), (self.file_menu, "tip_ed_file"), (self.text, "tip_ed_text"), (self.speaker_menu, "tip_ed_speaker"),
            (self.name_entry, "tip_ed_name"), (self.name_lbl, "tip_ed_name"), (self.btn_revert, "tip_ed_revert"),
            (self.btn_split, "tip_ed_split"), (self.btn_merge, "tip_ed_merge"), (self.btn_delete, "tip_ed_delete"),
            (self.ts_switch, "tip_ed_timestamps"), (self.rd_switch, "tip_ed_reading"), (self.btn_polish, "tip_ed_polish"), (self.sp_switch, "tip_ed_speaker_names"), (self.btn_open, "tip_ed_open"), (self.btn_copy, "tip_ed_copy"),
            (self.btn_save_as, "tip_ed_save_as"), (self.btn_save, "tip_ed_save"),
            (self.detail_time, "tip_ed_time"), (self.cut_switch, "tip_ed_cut"), (self.btn_spk_listen, "tip_ed_spk_listen"),
            (self.btn_spk_merge, "tip_ed_spk_merge"), (self.btn_spk_small, "tip_ed_spk_small"),
            (self.btn_spk_sand, "tip_ed_spk_sand"), (self.btn_spk_renum, "tip_ed_spk_renumber"),
        ]
        for widget, key in pairs:
            W.tip(widget, (lambda k=key: self.t(k)))

    # ── 保存・コピー・読み込み ────────────────────────────────────────────────────────
    def _render_args(self) -> dict:
        return dict(timestamps=self.ts_var.get(), line_chars=self.app.line_chars(), ui_lang=self.app.lang,
                    names=self.editor.names, show_speakers=self.sp_var.get(), reading=self.rd_var.get())

    # ── 字幕を消すと同時に、映像・音声もカットする ─────────────────────────────────────────────────
    def _can_cut(self) -> bool:
        """カットの印を付けられるか。タイムラインの情報があり、処理が字幕の確認待ちでなく、書き出し形式が、動画・音声そのものでないとき。"""
        tl = self.timeline
        return bool(tl.get("chunks") and tl.get("tb") and tl.get("path") and tl.get("source")
                    and tl.get("export") != "media" and not self.pending)

    # ── 本体で、手動のカット・倍速が変わったとき ──────────────────────────────────────────────────
    # 字幕の時刻は、カットしたあとの時間。手動の区間が変われば、同じ台詞でも、時刻が動く。この画面が開いている間は、
    # 本体の手動の区間と、字幕の時刻（と、タイムライン）が、ずれないようにする。
    @staticmethod
    def _same_file(a: str, b: str) -> bool:
        try:
            return bool(a) and bool(b) and Path(a).resolve() == Path(b).resolve()
        except OSError:
            return False

    def manual_changed(self, source: str, edits) -> None:
        """本体で、source の動画の手動のカット・倍速が、edits になった。その動画の字幕を、新しい区間に、付け直す。"""
        edits = list(edits)
        if not self.files:
            if self._same_file(self.source, source):
                self._retime_active(edits)
            return
        for i, entry in enumerate(self.files):
            if not self._same_file(entry.get("source", ""), source):
                continue
            if i == self.file_index:
                self._retime_active(edits)
            else:
                self._retime_entry(entry, edits)

    def _manual_unsupported(self, tl: dict) -> str | None:
        """手動の区間を、字幕の時刻に反映できないとき、その理由の文言のキー。"""
        if tl.get("export") == "media":
            return "ed_manual_media"                 # 切ったあとの動画・音声そのものは、もう書き出してある
        if not (tl.get("base_chunks") and tl.get("tb") and tl.get("chunks")):
            return "ed_manual_old"                   # 区間の情報が無い（古いセッション・タイムラインなし）
        return None

    def _retime_active(self, edits: list) -> None:
        tl = self.timeline
        if not tl.get("chunks"):
            return                                   # タイムラインを書き出していない（字幕だけ）: 付け直す、もとが無い
        why = self._manual_unsupported(tl)
        if why:
            if why not in self._warned_manual:
                self._warned_manual.add(why)
                self.flash(self.t(why))
            return
        plan = manual_retime(tl, edits)
        if plan is None:
            return
        new_chunks, fn = plan
        before = len(self.editor)
        self.editor.retime(fn, keep_cuts=True, end_fn=fn.end)
        dropped = before - len(self.editor)
        self.editor.dirty = True
        self.timeline = {**tl, "chunks": new_chunks}
        if not self.pending:
            self.timeline["export_pending"] = True    # 保存するときに、タイムラインも書き直す
        self._retimed = True
        self.settings = {**self.settings, "manual": manual_to_json(edits)}
        self._tm, self._synced_cuts = None, None
        self._refresh_all(select=self._sel)
        text = self.t("ed_retimed_pending" if self.pending else "ed_retimed")
        self.flash(text + (" " + self.t("ed_retimed_dropped", dropped) if dropped else ""))

    def _retime_entry(self, entry: dict, edits: list) -> None:
        """いま開いていないファイル（一覧の、ほかのファイル）の字幕を、新しい区間に付け直す。開いたときに、未保存の変更として出る。"""
        tl = dict(entry.get("timeline") or {})
        if not tl.get("chunks") or self._manual_unsupported(tl):
            return
        plan = manual_retime(tl, edits)
        if plan is None:
            return
        new_chunks, fn = plan
        state = entry.get("state")
        ed = CueEditor.from_state(state) if state else CueEditor(entry.get("cues", ()))
        if not state and entry.get("names"):
            ed.names = {int(k): v for k, v in entry["names"].items()}
        ed.retime(fn, keep_cuts=True, end_fn=fn.end)
        entry.update(state=ed.export_state(), cues=ed.cues, retimed=True,
                     timeline={**tl, "chunks": new_chunks, "export_pending": True},
                     settings={**(entry.get("settings") or {}), "manual": manual_to_json(edits)})

    def _source_of(self, edited: float) -> float | None:
        """字幕の時刻（カットしたあとの時間）を、元の動画の時刻にする。タイムラインの情報が無ければ None。"""
        tl = self.timeline
        if not (tl.get("chunks") and tl.get("tb")):
            return None
        return TimeMap([tuple(c) for c in tl["chunks"]], tl["tb"]).edited_to_source(edited)

    def _timemap(self) -> TimeMap | None:
        if not self._can_cut():
            return None
        if self._tm is None:
            self._tm = TimeMap([tuple(c) for c in self.timeline["chunks"]], self.timeline["tb"])
        return self._tm

    def _cut_margin(self) -> float:
        try:
            return min(max(float(self.cut_margin_var.get().strip()), 0.0), 2.0)
        except ValueError:
            return DEFAULT_CUT_MARGIN

    def _cut_wanted(self) -> bool:
        return self._can_cut() and bool(self.cut_var.get())

    def _update_cut_info(self):
        """カットの欄の、使えるか・印の件数の表示。印が変わったら、本体のカットマップにも知らせる。"""
        can = self._can_cut()
        for w in (self.cut_switch, self.cut_margin_entry):
            w.configure(state="normal" if can else "disabled")
        cuts = self.editor.cuts
        if not can:
            note = self.t("ed_cut_unavailable_pending" if self.pending else "ed_cut_unavailable")
        elif cuts:
            note = self.t("ed_cut_pending", len(cuts), f"{sum(b - a for a, b in cuts):.1f}")
        else:
            note = ""
        self.cut_info.configure(text=note)
        if cuts != self._synced_cuts:
            self._synced_cuts = cuts
            self.app.set_subtitle_cuts(self.timeline.get("source", ""), cuts)

    def _plan_cuts(self, *, overwrite: bool, dest_name: str = ""):
        """保存の前に、カットの印を、どう反映するかを決める。印が無ければ None。利用者がやめたら False。
        反映する案は、タイムラインの新しい区間・付け直した字幕・新しい編集内容を持つ（保存に成功してから、使う）。"""
        cuts = self.editor.cuts
        if not cuts:
            return None
        tm = self._timemap()
        if tm is None:
            return None
        tl = self.timeline
        old_chunks = [tuple(c) for c in tl["chunks"]]
        edits = [ManualEdit(a, b, CUT) for a, b in cuts]
        new_chunks = apply_manual_edits(old_chunks, tl["tb"], edits)
        new_tm = TimeMap(new_chunks, tl["tb"])
        saved = tm.duration - new_tm.duration
        name = Path(tl["path"]).name if overwrite else dest_name
        key = "ed_cut_confirm_overwrite" if overwrite else "ed_cut_confirm_new"
        if not messagebox.askyesno(self.t("ed_cut_confirm_title"), self.t(key, len(cuts), f"{max(saved, 0.0):.1f}", name), parent=self):
            return False
        clone = CueEditor.from_state(self.editor.export_state())
        retimer = Retimer(tm, new_tm)
        clone.retime(retimer, end_fn=retimer.end)
        return {"editor": clone, "chunks": [list(c) for c in new_chunks], "edits": edits}

    def _commit_cuts(self, plan: dict, new_path: Path | None):
        """保存に成功した。編集内容を、付け直した字幕に差し替え、タイムラインの情報と、手動の区間に、カットを足す。"""
        self.editor = plan["editor"]
        self.timeline = {**self.timeline, "chunks": plan["chunks"]}
        if new_path is not None:
            self.timeline["path"] = str(new_path)
        manual = manual_from_json(self.settings.get("manual"))
        self.settings = {**self.settings, "manual": manual_to_json([*manual, *plan["edits"]])}
        self._tm = None
        self._synced_cuts = None
        self.app.bake_subtitle_cuts(self.timeline.get("source", ""), plan["edits"])
        self._refresh_all()

    def _reexport_target(self, *, new_path: Path | None) -> tuple[Path, str]:
        """タイムラインを書く場所（フォルダー）と、名前の幹。上書きは、いまのタイムラインのまま。別名は、保存先の名前から。"""
        if new_path is not None:
            return new_path.parent, new_path.stem
        tl_path = Path(self.timeline["path"])
        stem = tl_path.name[:-len(tl_path.suffix)] if tl_path.suffix else tl_path.name
        stem = stem[:-len("_snipsynced")] if stem.endswith("_snipsynced") else stem
        return tl_path.parent, stem

    def _start_reexport(self, *, new_path: Path | None):
        """タイムライン（と、マーカー）を、いまの区間で書き直す（別のスレッドで）。字幕は、すでに保存してある。"""
        out_dir, stem = self._reexport_target(new_path=new_path)
        if new_path is not None:                           # 別名: 新しいタイムラインの名前を、先に決めておく
            ext = Path(self.timeline["path"]).suffix
            self.timeline["path"] = str(out_dir / f"{stem}_snipsynced{ext}")
        self.timeline["export_pending"] = True
        self._write_session()                              # 書き直しが終わる前に閉じられても、やり直しが要ると分かるように
        started = self.app.reexport_timeline(
            timeline=self.timeline, settings=self.settings, out_dir=out_dir, stem=stem, cues=self.editor.cues,
            names=dict(self.editor.names), on_done=self._reexport_done)
        self.flash(self.t("ed_reexport_running" if started else "ed_reexport_busy"))

    def _reexport_done(self, ok: bool, detail: str):
        if not self.winfo_exists():
            return
        self.timeline["export_pending"] = not ok
        self._write_session()
        self.flash(self.t("ed_reexport_done", detail) if ok else self.t("ed_reexport_failed", detail))

    def _save_files(self, cues, paths) -> list[str] | None:
        """paths の形式ごとに、cues を書く。失敗したら、理由を見せて None。"""
        written = []
        try:
            for path in paths:
                save(cues, path, **self._render_args())
                written.append(Path(path).name)
        except OSError as exc:
            messagebox.showerror(self.t("err_title"), str(exc), parent=self)
            return None
        return written

    def save(self):
        """上書き保存。宛先が決まっていなければ「名前を付けて保存」。カットの印があれば、タイムラインも上書きして書き直す。"""
        if not len(self.editor):
            return
        if not self.paths:
            return self.save_as()
        plan = self._plan_cuts(overwrite=True)
        if plan is False:
            return
        cues = plan["editor"].cues if plan else self.editor.cues
        written = self._save_files(cues, list(self.paths.values()))
        if written is None:
            return
        retry = bool(self.timeline.get("export_pending")) and self._can_cut()
        if plan:
            self._commit_cuts(plan, None)
        self._mark_saved()
        names = ", ".join(written)
        self.flash(self.t("ed_saved", names))
        self._log_srt_placement(self.editor.cues, written)
        self._write_session()
        if plan or retry:
            self._start_reexport(new_path=None)

    def resync_cuts(self):
        """本体が、波形に出す動画を切り替えた。カットの印を、改めて本体へ知らせる（同じ動画のときだけ、カットマップに出る）。"""
        self._synced_cuts = None
        self._update_cut_info()

    def _log_srt_placement(self, cues, written):
        """保存した中に .srt があれば、それを、編集ソフトのタイムラインのどこへ置くかを、メイン画面のログに出す。"""
        if cues and any(str(name).lower().endswith(".srt") for name in written):
            first, tb = min(c.start for c in cues), self.timeline.get("tb")
            if (first, tb) == self._placement_logged:           # 同じ案内を、続けて出さない（「保存」を続けて押したとき）
                return
            self._placement_logged = (first, tb)
            for line in srt_placement_lines(first, tb, self.t):
                self.app._log(line, "info")

    def _mark_saved(self):
        if self.files:
            self.files[self.file_index]["retimed"] = False
        self.editor.mark_saved()
        self.saved_cues, self.saved_names = self.editor.cues, dict(self.editor.names)
        self.pending = False
        self.saved = True
        self._update_chrome()

    def save_as(self):
        if not len(self.editor):
            return
        current = self.view.get_key()
        ext = current if current in ("txt", "md", "srt") else "srt"
        types = [(f".{e}", f"*.{e}") for e in ([ext] + [x for x in ("srt", "txt", "md") if x != ext])]
        path = filedialog.asksaveasfilename(parent=self, defaultextension=f".{ext}", filetypes=types,
                                            initialfile=f"{self.stem or 'subtitles'}.{ext}")
        if not path:
            return
        plan = self._plan_cuts(overwrite=False, dest_name=f"{Path(path).stem}_snipsynced{Path(self.timeline.get('path', '')).suffix}")
        if plan is False:
            return
        cues = plan["editor"].cues if plan else self.editor.cues
        if self._save_files(cues, [path]) is None:
            return
        retry = bool(self.timeline.get("export_pending")) and self._can_cut()
        self.paths = {format_for_path(path): Path(path)}
        self.stem = Path(path).stem
        if plan:
            self._commit_cuts(plan, None)
        self._mark_saved()
        self.flash(self.t("ed_saved", Path(path).name))
        self._log_srt_placement(self.editor.cues, [Path(path).name])
        self._write_session()
        if plan or retry:
            self._start_reexport(new_path=Path(path))

    def copy(self):
        key = self.view.get_key()
        fmt = key if key in ("txt", "md", "srt") else "txt"
        self.clipboard_clear()
        self.clipboard_append(render(self.editor.cues, fmt, title=self.stem, **self._render_args()))
        self.flash(self.t("ed_copied"))

    def open_polish(self):
        """文字起こしの清書の画面を開く（PC 上の LLM／貼り付け用ファイル）。"""
        if not len(self.editor):
            return
        if self._polish_win is not None and self._polish_win.winfo_exists():
            self._polish_win.lift()
            return
        from snipsync.ui.polish_dialog import PolishDialog
        self._polish_win = PolishDialog(self)

    def open_file(self):
        """「開く」: 保存した編集セッション（.snipsync.json）か、.srt を選んで開く。"""
        start = self.paths.get("srt") or next(iter(self.paths.values()), None)
        path = filedialog.askopenfilename(
            parent=self, title=self.t("ed_open_title"), initialdir=str(Path(start).parent) if start else None,
            filetypes=[(self.t("ed_open_types"), "*.snipsync.json *.srt"), ("All files", "*.*")])
        if path:
            self.open_path(path)

    def open_path(self, path):
        """path を開く。セッションなら、話者名・変更の印・元の動画とカットの設定まで戻す。.srt は、字幕と話者だけ。"""
        if not self._confirm_discard():
            return
        path = Path(path)
        try:
            if is_session_path(path):
                self._open_session(path)
                return
            sibling = session_path(path)
            if sibling.exists() and messagebox.askyesno(self.t("ed_session_ask_title"), self.t("ed_session_ask"),
                                                        parent=self):
                self._open_session(sibling)
                return
            cues = parse_srt(path.read_text(encoding="utf-8-sig"), speakers=True)
        except (OSError, UnicodeDecodeError, SessionError) as exc:
            messagebox.showerror(self.t("err_title"), self.t("ed_open_failed", exc), parent=self)
            return
        self.load(cues, path.stem, {"srt": path})
        self.source, self.settings = "", {}

    def _open_session(self, path: Path):
        session = read_session(path)
        base = str(path)[:-len(SESSION_SUFFIX)]
        paths = {ext: Path(f"{base}.{ext}") for ext in ("srt", "txt", "md") if Path(f"{base}.{ext}").exists()}
        self.editor = CueEditor.from_state(session.editor)
        self.stem = session.title or Path(base).name
        self.paths = paths
        self.source, self.settings = session.source, dict(session.settings)
        self.timeline, self._tm, self._synced_cuts = dict(session.timeline), None, None
        self.files, self.file_index = [], 0                  # ディスクから開いたものは、いまの処理の一覧とは、別
        self._update_file_row()
        if self.timeline.get("path"):         # タイムラインの書き直し先は、このセッションと同じフォルダー（ファイル内の別の場所を、信用しない）
            self.timeline["path"] = str(path.parent / Path(self.timeline["path"]).name)
        self.pending = False
        self._refresh_all()
        problem = self.app.restore_context(session.source, session.settings)
        self.flash(self.t(problem) if problem else self.t("ed_session_opened"))

    def _write_session(self):
        """保存したあとに、編集の続きを残すファイル（出力のそばの .snipsync.json）を書く。失敗しても、保存は成功のまま。"""
        base = self.paths.get("srt") or next(iter(self.paths.values()), None)
        if base is None:
            return
        try:
            write_session(session_path(base), Session(title=self.stem, source=self.source, settings=self.settings,
                                                      editor=self.editor.export_state(), timeline=self.timeline))
        except OSError as exc:
            self.flash(self.t("ed_session_failed", exc))

    def load(self, cues, title: str = "", paths: dict | None = None):
        self.files, self.file_index = [], 0                  # ディスクから開いたものは、いまの処理の一覧とは、別
        self._update_file_row()
        self.editor = CueEditor(cues)
        self.stem = title
        self.paths = dict(paths or {})
        self.pending = False             # 別の字幕を読み込んだので、保存待ちだった字幕は破棄された
        self._refresh_all()

    # ── 閉じる ─────────────────────────────────────────────────────────────────────
    def _confirm_discard(self) -> bool:
        """未保存の変更があれば確認する。続けてよければ True。"""
        waiting = self.pending and len(self.editor) > 0       # まだ一度も保存しておらず、書くものがある
        if not self.editor.dirty and not waiting:
            return True
        if waiting:
            ans = messagebox.askyesnocancel(self.t("ed_pending_title"), self.t("ed_pending_ask"), parent=self)
        else:
            ans = messagebox.askyesnocancel(self.t("ed_close_title"), self.t("ed_close_ask"), parent=self)
        if ans is None:
            return False
        if ans:
            self.save()
            return not (self.editor.dirty or (self.pending and len(self.editor) > 0))
        return True

    def _close(self):
        if self._confirm_discard():
            self._stash_file()
            callback, self._on_closed = self._on_closed, None
            if callback:
                callback(self.editor.cues, self.saved, dict(self.paths),
                         {"saved_cues": self.saved_cues, "names": dict(self.saved_names),
                          "retimed": self._retimed, "timeline": dict(self.timeline), "settings": dict(self.settings)})
            self.destroy()

    # ── 言語の切り替え ──────────────────────────────────────────────────────────────
    def relabel(self):
        self._update_file_row()
        self.view.relabel(self._view_options())
        self.ts_switch.configure(text=self.t("ed_timestamps"))
        self.sp_switch.configure(text=self.t("ed_speaker_names"))
        self.rd_switch.configure(text=self.t("ed_reading"))
        self.btn_polish.configure(text=self.t("ed_polish"))
        for btn, key in ((self.btn_open, "ed_open"), (self.btn_copy, "ed_copy"), (self.btn_save_as, "ed_save_as"),
                         (self.btn_save, "ed_save"), (self.btn_revert, "ed_revert"), (self.btn_split, "ed_split"),
                         (self.btn_merge, "ed_merge"), (self.btn_delete, "ed_delete"), (self.btn_undo, "ed_undo"),
                         (self.btn_redo, "ed_redo")):
            btn.configure(text=self.t(key))
        self.detail_title.configure(text=self.t("ed_detail"))
        self.time_note.configure(text=self.t("ed_time_note"))
        self.speaker_lbl.configure(text=self.t("ed_speaker"))
        self.split_hint.configure(text=self.t("ed_split_hint"))
        self.cut_switch.configure(text=self.t("ed_cut_with_delete"))
        self.cut_margin_lbl.configure(text=self.t("ed_cut_margin"))
        self.cut_margin_unit.configure(text=self.t("ed_cut_margin_unit"))
        self._update_cut_info()
        self.name_lbl.configure(text=self.t("ed_name"))
        self.btn_keys.configure(text=self.t("ed_keys"))
        if self.close_note is not None:
            self.close_note.configure(text=self.t("ed_close_note"))
        if self._help is not None:                   # 開いている一覧は、閉じて開き直す
            self.close_help()
            self._open_help()
        self.preview_note.configure(text=self.t("ed_preview_note"))
        for widget, key in self._spk_texts:
            widget.configure(text=self.t(key))
        self._fill_speakers()
        self._empty_label.configure(text=self.t("ed_empty"))
        self._empty_btn.configure(text=self.t("ed_open"))
        sel = self._sel
        self._refresh_all(select=sel)
        W.fit_window(self, default=(980, 720), floor=(820, 580), slack_h=220)

