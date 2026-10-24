"""
SnipSync - cuts silence from video/audio, exports a timeline for your editor (or the cut media), and
makes subtitles. Layout and styling: DESIGN.md.
"""
import dataclasses
import os
import re
import sys
import threading
import time
import tkinter as tk
from datetime import datetime
from pathlib import Path
from tkinter import filedialog, messagebox

import customtkinter as ctk

os.environ.setdefault("HF_HUB_DISABLE_TELEMETRY", "1")   # モデル取得時の利用統計を送らない（faster_whisper より前）
os.environ.setdefault("HF_HUB_DISABLE_XET", "1")         # Xet 方式の転送は 1.5GB で止まり続けることがある（models.py 参照）

try:
    from tkinterdnd2 import DND_FILES, TkinterDnD
    DND_AVAILABLE = True
except ImportError:
    DND_AVAILABLE = False

try:
    from faster_whisper import WhisperModel  # noqa: F401  (imported only to probe availability)
    WHISPER_AVAILABLE = True
except ImportError:
    WHISPER_AVAILABLE = False

from snipsync.buildinfo import get_build, version_label
from snipsync.core import cudalibs, updater
from snipsync.core.aebin import get_auto_editor_path
from snipsync.core.autoeditor import MEDIA_EXTS
from snipsync.core.diarize import sherpa_available
from snipsync.core.manualcuts import CUT, SPEED, ManualEdit, format_precise, normalize, parse_time
from snipsync.core.manualcuts import from_json as manual_from_json
from snipsync.core.manualcuts import to_json as manual_to_json
from snipsync.core.markers import (
    add_markers,
    merge_head_marker,
    resolve_marks,
    speaker_turn_markers,
    subtitle_head_marker,
    write_marker_edl,
)
from snipsync.core.models import model_folder, models_dir
from snipsync.core.pipeline import PipelineParams, run_folder_name, run_pipeline
from snipsync.core.player import (
    PLAY_SR,
    RATES,
    EditedAudio,
    Player,
    PlayerError,
    sounddevice_available,
)
from snipsync.core.preview import CutSettings, compute_preview
from snipsync.core.session import Session, session_path, write_session
from snipsync.core.subtitle_edit import CueEditor
from snipsync.core.subtitles import (  # noqa: F401  (format_timestamp re-exported for tests)
    cuda_available,
    cuda_libs_ready,
    format_timestamp,
)
from snipsync.core.timemap import srt_placement_lines
from snipsync.core.vad import SAMPLE_RATE, decode_mix
from snipsync.i18n import I18N
from snipsync.presets import delete_preset, load_store, save_store, set_last_used, upsert_preset
from snipsync.ui import theme as T
from snipsync.ui import widgets as W
from snipsync.ui.manual_dialog import ManualListDialog
from snipsync.ui.subtitle_editor import SubtitleEditor
from snipsync.ui.update_dialog import UpdateDialog, collect
from snipsync.version import APP_VERSION  # noqa: F401  (re-exported for tests)

EXPORT_KEYS = ("resolve", "premiere", "final-cut-pro", "media")
SPEAKER_COUNTS = ("auto", *(str(n) for n in range(2, 21)))     # 人数が分かっているときは、指定するのがいちばん正確
LANGS = {"ja": "日本語", "en": "English"}

if DND_AVAILABLE:
    class _Base(ctk.CTk, TkinterDnD.DnDWrapper):
        def __init__(self, *a, **kw):
            super().__init__(*a, **kw)
            self.TkdndVersion = TkinterDnD._require(self)
else:
    class _Base(ctk.CTk):
        pass


class SnipSyncApp(_Base):
    def __init__(self):
        super().__init__()
        ctk.set_appearance_mode("dark")
        T.load_fonts(ctk, self)
        T.apply_icon(self)
        self.configure(fg_color=T.BENCH)
        self.geometry("1020x990")
        self.minsize(940, 860)

        self.lang = "ja"
        self.input_files: list[str] = []
        self.run_files: list[dict] = []      # 最後の処理で、字幕ができた各ファイルの情報（字幕編集画面で、切り替えて開く）
        self.current_index = 0               # 波形・再生に出している動画（input_files の何番目か）
        self._manual_store: dict[str, list] = {}   # 手動のカット・倍速（動画ごと）。いま出している動画の分は、manual_edits
        self.output_dir = ""
        self.last_cues: list = []
        self.last_title = ""
        self.last_paths: dict = {}
        self.last_source = ""                # 最後に処理した動画（編集の続きのセッションに残す）
        self._run_settings: dict = {}        # 最後の処理の設定
        self.last_out_dir: Path | None = None
        self.editor_win = None
        self.review_win = None               # 処理中に開く、保存前の確認ウィンドウ
        self._review_waiting = 0             # 保存前の確認画面が閉じられるのを、処理が待っている間は、1 以上（この間は、処理は止まっている）
        self.update_win = None               # 更新の確認画面
        self.manual_edits: list[ManualEdit] = []     # 手動のカット・倍速（いま出している動画の分。ほかの動画の分は _manual_store）
        self.subtitle_cuts: list[tuple[float, float]] = []   # 字幕を消すと同時にカットする、保存前の印（元の動画の秒）
        self.last_timeline: dict = {}                # 最後に書き出したタイムラインの情報（字幕を消すと同時にカットするため）
        self.manual_win = None
        self.running = False
        self.stop_requested = False
        self._reg: list = []                 # (widget, i18n key): 言語切り替えで文言を差し替える
        self._preview_gen = 0
        self._preview_busy = False
        self._preview_again = False
        self._preview_timer = None
        self._preview_cache: dict = {}
        self._preview_result = None          # 最新の確認結果（再生が使う区間を持つ）
        self.player = Player() if sounddevice_available() else None
        self.play_rate = 1.0
        self._play_cache: dict = {}          # 再生用に読み込んだ元の音（ファイルごと）
        self._audio_loading = False
        self._tick_job = None
        self._zoom_synced = 0.0              # 拡大の表示を最後に写した時刻
        self._zoom_state = None              # 最後に写した拡大の表示（変わっていなければ、部品を描き直さない）
        self._clock_text = ""                # 再生位置の時計の、いまの文字
        self._dl_samples: list = []          # モデル取得の速さを出すための直近の記録

        # 設定（プリセットに保存される）
        self.margin_var = tk.DoubleVar(value=0.2)
        self.threshold_var = tk.DoubleVar(value=4.0)
        self.speed_var = tk.DoubleVar(value=8.0)
        self.cut_mode = "threshold"
        self.silence = "cut"
        self.export_key = "resolve"
        self.srt_var = tk.BooleanVar(value=True)
        self.model_key = "small"
        self.gpu_var = tk.BooleanVar(value=False)
        self.snap_var = tk.BooleanVar(value=True)
        self.chars_var = tk.IntVar(value=20)
        self.diarize_var = tk.BooleanVar(value=False)
        self.speakers = "auto"
        self.glossary_var = tk.StringVar(value="")
        self.txt_var = tk.BooleanVar(value=False)
        self.md_var = tk.BooleanVar(value=False)
        self.review_var = tk.BooleanVar(value=True)      # 字幕を保存する前に確認・編集する（無人の一括処理ではオフ）
        self.markers_var = tk.BooleanVar(value=False)
        self.punct_var = tk.BooleanVar(value=True)         # 句読点を補う（字幕 .srt には付けない）
        self.reading_var = tk.BooleanVar(value=True)       # 文字起こしを、読みやすく整える（あいづち・段落）
        self.run_folder_var = tk.BooleanVar(value=True)    # 処理ごとに「日時_モデル名」のフォルダーを作って、その中へ書く
        self.speaker_labels = True           # 画面には出さない（既定どおり話者名を付ける）。プリセットには残す

        self._build()
        for var in (self.margin_var, self.threshold_var, self.speed_var):
            var.trace_add("write", lambda *_: self._mark_stale())

        store = load_store()
        if store.get("last_used"):
            self._apply_settings(store["last_used"])
        self._apply_lang()
        self._refresh_states()
        self._on_files_changed()
        W.Btn.on_blocked = self._explain_blocked         # 押せないボタンを押したとき、理由を出す
        self._busy_tick()
        if not cuda_available():
            self._log(self.t("log_gpu_unavailable"), "muted")
        self._log(self.t("log_welcome"), "muted")

        if DND_AVAILABLE:
            for w in (self, self.monitor, self.cutmap.canvas):
                w.drop_target_register(DND_FILES)
                w.dnd_bind("<<Drop>>", self._on_drop)
        self.bind("<Control-o>", lambda _e: self._browse_file())
        self.bind("<Control-Return>", lambda _e: self._start_process())
        self.bind("<Escape>", lambda _e: self._stop_process() if self.running else None)
        self.protocol("WM_DELETE_WINDOW", self._on_close)

    # ── 文言 ────────────────────────────────────────────────────────────────────────
    def t(self, key, *args):
        s = I18N[self.lang].get(key, key)
        return s.format(*args) if args else s

    def reg(self, widget, key):
        """文言を持つ部品を登録して、いまの言語で文言を設定する。"""
        self._reg.append((widget, key))
        widget.configure(text=self.t(key))
        return widget

    # ── 画面の構築 ───────────────────────────────────────────────────────────────────
    def _build(self):
        # 骨組み: 上の欄 upper（見出し・波形・設定）の上に、下の欄 dock（ボタン・進み具合・ログ）を重ねる。
        # ログ欄を広げるときは、dock の上の端を上へ動かすだけにして、upper は、動かさず、描き直さない
        # （いまの方式で、upper の中身ごと 1 コマ 110 ミリ秒かかっていたのを、17 ミリ秒にする）。
        # 窓の大きさの下限は、place で置いた枠からは決まらないので、sizer（大きさだけを持つ枠）が持つ。
        self.columnconfigure(0, weight=1)
        self.rowconfigure(0, weight=1)
        self.sizer = tk.Frame(self, bg=T.BENCH, width=1, height=1)
        self.sizer.grid(row=0, column=0)
        self.upper = tk.Frame(self, bg=T.BENCH)
        self.upper.columnconfigure(0, weight=1)
        self.dock = tk.Frame(self, bg=T.BENCH)
        self.dock.columnconfigure(0, weight=1)
        self.dock.rowconfigure(2, weight=1)
        self.upper.place(x=0, y=0, relwidth=1.0)
        self.dock.place(x=0, y=0, relwidth=1.0, height=1)
        self._log_extra = 0                    # ログ欄を、標準より何ピクセル広げているか
        self._layout_job = None
        self._shield: dict | None = None       # 取っ手をドラッグしている間だけ出す、画面の画像（本物の部品の代わりに、画像を動かす）
        self.bind("<Configure>", self._on_root_configure, add="+")
        self._build_header()
        self._build_monitor()
        self._build_settings()
        self._build_actions()
        self._build_log()
        self._attach_tips()

    def _attach_tips(self):
        pairs = [
            (self.lang_choice, "tip_lang"), (self.btn_pick, "tip_pick"), (self.btn_clear, "tip_clear"),
            (self.btn_preview, "tip_preview"), (self.tabs, "tip_tabs"), (self.preset_menu, "tip_preset"),
            (self.btn_preset_save, "tip_preset_save"), (self.btn_preset_delete, "tip_preset_delete"),
            (self.btn_start, "tip_start"), (self.btn_stop, "tip_stop"), (self.btn_open_out, "tip_open_out"),
            (self.btn_review, "tip_open_review"), (self.btn_log_clear, "tip_log_clear"),
            (self.btn_model_folder, "tip_model_folder"), (self.btn_gpu_folder, "tip_gpu_folder"),
            (self.btn_change, "tip_folder"), (self.btn_updates, "tip_updates"),
            (self.btn_open_saved, "tip_open_saved"), (self.btn_man_list, "tip_manual_list"),
        ]
        if self.player is not None:
            pairs += [(self.btn_prev, "tip_prev"), (self.btn_play, "tip_play"), (self.btn_next, "tip_next"),
                      (self.rate_choice, "tip_speed"), (self.rate_lbl, "tip_speed"), (self.play_time, "tip_play_time")]
        for widget, key in pairs:
            self._tip(widget, key)

    def _build_header(self):
        bar = ctk.CTkFrame(self.upper, fg_color="transparent")
        bar.grid(row=0, column=0, sticky="ew", padx=T.S6, pady=(T.S4, T.S3))
        bar.columnconfigure(2, weight=1)
        self.header_bar = bar
        W.Logo(bar).grid(row=0, column=0, padx=(0, T.S2))
        W.label(bar, "SnipSync", "wordmark").grid(row=0, column=1, sticky="w")
        self.build = get_build()           # 開発用の印（配布版には無い）
        self.version_lbl = W.caption(bar, version_label(APP_VERSION, self.build))
        self.version_lbl.grid(row=0, column=2, sticky="w", padx=(T.S3, 0), pady=(T.S2, 0))
        if self.build:
            self._tip_version()
        self.btn_updates = self.reg(W.Btn(bar, "", self.open_updates, kind="ghost", height=30), "upd_btn")
        self.btn_updates.grid(row=0, column=3, sticky="e", padx=(0, T.S2))
        self.lang_choice = W.Choice(bar, LANGS, command=self._on_lang_change, height=30)
        self.lang_choice.grid(row=0, column=4, sticky="e")
        self.lang_choice.set_key(self.lang)

    def _tip_version(self):
        """開発用の印があるとき、ヘッダーの版に、コミット・未コミットの変更の有無・作成時刻の説明を付ける。"""
        def text():
            b = self.build or {}
            when = str(b.get("builtAt", "")).replace("T", " ")
            commit = b.get("commit", "?")
            dirty = self.t("build_dirty") if b.get("dirty") else ""
            return self.t("build_title", commit, dirty, when)
        W.tip(self.version_lbl, text)

    def _build_monitor(self):
        self.monitor = ctk.CTkFrame(self.upper, fg_color=T.WELL, corner_radius=T.R_PANEL)
        self.monitor.grid(row=1, column=0, sticky="ew", padx=T.S6)
        self.monitor.columnconfigure(0, weight=1)

        top = ctk.CTkFrame(self.monitor, fg_color="transparent")
        top.grid(row=0, column=0, sticky="ew", padx=T.S4, pady=(T.S3, T.S2))
        top.columnconfigure(0, weight=1)
        names = ctk.CTkFrame(top, fg_color="transparent")
        names.grid(row=0, column=0, sticky="w")
        self.file_name = W.label(names, "", "label")
        self.file_name.pack(side="left")
        self.file_menu_var = tk.StringVar()
        self.file_menu = W.menu(names, [""], command=self._on_file_pick, width=460, variable=self.file_menu_var)
        self._tip(self.file_menu, "tip_file_menu")
        self.busy_lbl = W.label(names, "", "label", T.WARN)        # 処理中・計算中で、押せないボタンがあるとき、その理由
        self.busy_lbl.pack(side="left", padx=(T.S4, 0))
        self.btn_pick = self.reg(W.Btn(top, "", self._browse_file, height=30), "btn_pick")
        self.btn_pick.grid(row=0, column=1, padx=(T.S2, 0))
        self.btn_clear = self.reg(W.Btn(top, "", self._clear_files, kind="ghost", height=30, width=56), "btn_clear")
        self.btn_clear.grid(row=0, column=2, padx=(T.S1, 0))

        self.cutmap = W.CutMap(self.monitor, self.t, on_click=self._browse_file, on_seek=self._seek_source,
                               on_select=self._on_map_select, detail_fn=self._wave_detail,
                               on_view=self._sync_zoom)
        self.cutmap.grid(row=1, column=0, sticky="ew", padx=T.S4)
        self._build_zoom(self.monitor)
        self._build_transport(self.monitor)
        self._build_manual(self.monitor)

        stats = ctk.CTkFrame(self.monitor, fg_color="transparent")
        stats.grid(row=5, column=0, sticky="ew", padx=T.S4, pady=(T.S2, T.S3))
        stats.columnconfigure(1, weight=1)
        self.stats_time = W.label(stats, "", "mono_large")
        self.stats_time.grid(row=0, column=0, sticky="w")
        self.stats_text = W.caption(stats)
        self.stats_text.grid(row=0, column=1, sticky="w", padx=(T.S3, 0), pady=(T.S2, 0))
        self.legend = W.Legend(stats, self.t)
        self.legend.grid(row=0, column=2, padx=(T.S3, T.S3))
        self.legend.grid_remove()
        self.btn_preview = W.Btn(stats, "", self._run_preview, height=32)
        self.btn_preview.grid(row=0, column=3)
        self.btn_preview.enable(False)       # ファイルを選ぶまでは押せない

    def _build_zoom(self, parent):
        """波形の拡大・縮小（時間の方向と、波形の大きさの方向）と、拡大したときの左右の移動。"""
        bar = ctk.CTkFrame(parent, fg_color="transparent")
        bar.grid(row=2, column=0, sticky="ew", padx=T.S4, pady=(T.S2, 0))
        bar.columnconfigure(8, weight=1)
        self._zoom_texts = []

        def btn(col, text_key, command, tip, *, text=None):
            b = W.Btn(bar, text if text is not None else self.t(text_key), command, kind="ghost", height=26)
            b.grid(row=0, column=col, padx=(0, T.S1))
            if text is None:
                self._zoom_texts.append((b, text_key))
            self._tip(b, tip)
            return b

        self.zoom_time_lbl = self.reg(W.caption(bar), "zoom_time")
        self.zoom_time_lbl.grid(row=0, column=0, padx=(0, T.S2))
        self.btn_zoom_out = btn(1, "", lambda: self.cutmap.zoom_time(1.5), "tip_zoom_out", text="−")
        self.btn_zoom_in = btn(2, "", lambda: self.cutmap.zoom_time(1 / 1.5), "tip_zoom_in", text="+")
        self.btn_zoom_all = btn(3, "zoom_all", self.cutmap.zoom_all, "tip_zoom_all")
        self.zoom_amp_lbl = self.reg(W.caption(bar), "zoom_amp")
        self.zoom_amp_lbl.grid(row=0, column=4, padx=(T.S3, T.S2))
        self.btn_amp_down = btn(5, "", lambda: self.cutmap.zoom_gain(-1), "tip_amp_down", text="−")
        self.btn_amp_up = btn(6, "", lambda: self.cutmap.zoom_gain(1), "tip_amp_up", text="+")
        self.btn_amp_reset = btn(7, "zoom_amp_reset", self.cutmap.reset_gain, "tip_amp_reset")
        self.zoom_scroll = ctk.CTkScrollbar(bar, orientation="horizontal", command=self.cutmap.xview, height=12,
                                            fg_color=T.WELL, button_color=T.EDGE, button_hover_color=T.RAISED)
        self.zoom_scroll.grid(row=0, column=8, sticky="ew", padx=(T.S3, T.S3))
        self.zoom_info = W.caption(bar)
        self.zoom_info.grid(row=0, column=9, sticky="e")
        self.zoom_bar = bar
        self._sync_zoom()

    def _sync_zoom(self):
        """拡大の状態を、スクロールバーと表示に写す。"""
        cm = self.cutmap
        now = time.perf_counter()
        if cm.following and now - self._zoom_synced < 0.1:
            return                                   # 再生を追いかけて動いている間は、10 回/秒までに（毎回だと、部品の描き直しで、動きがカクつく）
        self._zoom_synced = now
        first, last = cm.view_fraction()
        a, b = cm.view()
        parts = []
        if cm.zoomed:
            parts.append(f"{W.fmt_time_step(a, 0.1)}–{W.fmt_time_step(b, 0.1)}")
        if cm.gain != 1.0:
            parts.append(self.t("zoom_gain", f"{cm.gain:g}"))
        state = (round(first, 4), round(last, 4), "  ".join(parts), cm.has_data and (b - a) > cm.MIN_VIEW * 1.01, cm.zoomed)
        if state == self._zoom_state:
            return
        self._zoom_state = state
        self.zoom_scroll.set(first, last)
        self.zoom_info.configure(text=state[2])
        self.btn_zoom_in.enable(state[3])
        self.btn_zoom_out.enable(state[4])
        self.btn_zoom_all.enable(cm.zoomed)
        self.btn_amp_up.enable(cm.has_data and cm.gain < cm.GAINS[-1])
        self.btn_amp_down.enable(cm.has_data and cm.gain > cm.GAINS[0])
        self.btn_amp_reset.enable(cm.gain != 1.0)

    def _wave_detail(self, start: float, end: float, bins: int):
        """拡大したときの、細かい波形（横 1 ピクセルごとの、波形の大きさ）。元の音声が手元に無ければ None。"""
        import numpy as np
        samples = self._preview_cache.get("samples")
        if samples is None or not self.input_files or self._preview_cache.get("path") != str(self.current_file):
            return None
        seg = np.abs(samples[int(start * SAMPLE_RATE):int(end * SAMPLE_RATE)])
        n = len(seg)
        if n == 0 or bins <= 0:
            return None
        if n < bins:
            return seg[np.linspace(0, n - 1, bins).astype(int)]
        m = n // bins * bins
        return seg[:m].reshape(bins, -1).max(axis=1)

    def _build_manual(self, parent):
        """波形をドラッグして選んだ区間（または、数値で指定した区間）を、削除・倍速にする。決めた区間の一覧も開ける。"""
        bar = ctk.CTkFrame(parent, fg_color="transparent")
        bar.grid(row=4, column=0, sticky="ew", padx=T.S4, pady=(T.S2, 0))
        bar.columnconfigure(0, weight=1)
        left = ctk.CTkFrame(bar, fg_color="transparent")
        left.grid(row=0, column=0, sticky="w")
        self.manual_hint = self.reg(W.caption(left), "manual_hint")
        self.btn_man_num = self.reg(W.Btn(left, "", self._numeric_start, kind="ghost", height=28), "manual_numeric")
        self.man_from_lbl = self.reg(W.caption(left), "manual_from")
        self.man_start_var = tk.StringVar()
        self.man_end_var = tk.StringVar()
        self.man_start_entry = W.entry(left, self.man_start_var, width=116, mono=True, justify="center")
        self.man_to_lbl = self.reg(W.caption(left), "manual_to")
        self.man_end_entry = W.entry(left, self.man_end_var, width=116, mono=True, justify="center")
        for e in (self.man_start_entry, self.man_end_entry):
            e.bind("<Return>", self._commit_manual_entries)
            e.bind("<FocusOut>", self._commit_manual_entries)
        self.manual_sel = W.caption(left)                 # 長さ（秒）
        self.btn_man_cut = W.Btn(left, "", lambda: self._add_manual(CUT), height=28)
        self.btn_man_speed = W.Btn(left, "", lambda: self._add_manual(SPEED), height=28)
        self.btn_man_unsel = self.reg(W.Btn(left, "", self._clear_selection, kind="ghost", height=28), "manual_unselect")
        self.btn_man_list = W.Btn(bar, "", self.open_manual_list, kind="ghost", height=28)
        self.btn_man_list.grid(row=0, column=1, sticky="e")
        self.btn_man_list.grid_remove()
        self.manual_bar = bar
        self._manual_widgets = (self.manual_hint, self.btn_man_num, self.man_from_lbl, self.man_start_entry,
                                self.man_to_lbl, self.man_end_entry, self.manual_sel, self.btn_man_cut,
                                self.btn_man_speed, self.btn_man_unsel)
        self._update_manual()

    def _on_map_select(self, start: float, end: float):
        """波形をドラッグして区間を選んだ。短すぎる選択は、誤操作として外す。"""
        if end - start < 0.2:
            self.cutmap.set_selection(None)
        self._update_manual()

    def _clear_selection(self):
        self.cutmap.set_selection(None)
        self._update_manual()

    def _numeric_start(self):
        """「数値で指定」: 再生位置（無ければ、いま見ている範囲の左端）から 5 秒の区間を作り、数値の欄を出す。"""
        dur = self.cutmap.duration
        if not self.cutmap.has_data or dur <= 0:
            return
        start = self.player.source_position if (self.player is not None and self.player.loaded) else self.cutmap.view()[0]
        start = min(max(0.0, start), max(0.0, dur - 0.5))
        self.cutmap.set_selection((start, min(dur, start + 5.0)))
        self._update_manual()
        self.man_start_entry.focus_set()

    def _fill_manual_entries(self, sel):
        if sel:
            self.man_start_var.set(format_precise(sel[0]))
            self.man_end_var.set(format_precise(sel[1]))
            self.manual_sel.configure(text=self.t("manual_sel", f"{sel[1] - sel[0]:.3f}"))

    def _commit_manual_entries(self, _event=None):
        """数値の欄の確定（Enter か、欄を出たとき）。読めない・順序が逆の値は、直前の区間に戻す。"""
        sel = self.cutmap.selection
        if not sel:
            return
        s, e = parse_time(self.man_start_var.get()), parse_time(self.man_end_var.get())
        dur = self.cutmap.duration
        if s is None or e is None or e - s < 0.05 or s >= dur:
            self._log(self.t("manual_bad_time"), "warn")
            self._fill_manual_entries(sel)
            return
        new = (s, min(e, dur))
        if new != sel:
            self.cutmap.set_selection(new)
            a, b = self.cutmap.view()
            if self.cutmap.zoomed and not (a <= new[0] <= b and a <= new[1] <= b):
                self.cutmap.center_on((new[0] + new[1]) / 2)
        self._fill_manual_entries(new)

    def _update_manual(self):
        sel = self.cutmap.selection
        for w in self._manual_widgets:
            w.pack_forget()
        if sel:
            self._fill_manual_entries(sel)
            self.btn_man_cut.configure(text=self.t("manual_cut"))
            self.btn_man_speed.configure(text=self.t("manual_speed", f"{self._speed():g}"))
            for w, pad in ((self.man_from_lbl, (0, T.S1)), (self.man_start_entry, (0, T.S3)), (self.man_to_lbl, (0, T.S1)),
                           (self.man_end_entry, (0, T.S2)), (self.manual_sel, (0, T.S3)), (self.btn_man_cut, (0, T.S2)),
                           (self.btn_man_speed, (0, T.S2)), (self.btn_man_unsel, (0, 0))):
                w.pack(side="left", padx=pad)
        else:
            self.manual_hint.pack(side="left", padx=(0, T.S3))
            self.btn_man_num.pack(side="left")
            self.btn_man_num.enable(self.cutmap.has_data)
        if self.manual_edits:
            self.btn_man_list.configure(text=self.t("manual_list", len(self.manual_edits)))
            self.btn_man_list.grid()
        else:
            self.btn_man_list.grid_remove()

    def _add_manual(self, action: str):
        sel = self.cutmap.selection
        if not sel or not self.input_files:
            return
        edit = ManualEdit(sel[0], sel[1], action, self._speed())
        self.manual_edits = normalize([*self.manual_edits, edit])
        self.cutmap.set_selection(None)
        self._manual_changed()

    def remove_manual(self, edit: ManualEdit):
        self.manual_edits = [e for e in self.manual_edits if e != edit]
        self._manual_changed()

    def clear_manual(self):
        self.manual_edits = []
        self._manual_changed()

    def _manual_changed(self):
        self._update_manual()
        self._mark_stale()                      # 手動の区間を重ねて、カットマップと再生を、少し待って自動で更新する
        self._log(self.t("log_manual_changed", len(self.manual_edits)), "muted")
        self._sync_editors_manual()

    def _sync_editors_manual(self):
        """字幕の画面が開いている間は、その動画の字幕の時刻（カットしたあとの時間）を、手動の区間に合わせて付け直す。"""
        if not self.current_file:
            return
        for win in self._open_editors():
            win.manual_changed(self.current_file, self.manual_edits)

    def open_manual_list(self):
        if self.manual_win is not None and self.manual_win.alive():
            self.manual_win.lift()
            return
        self.manual_win = ManualListDialog(self)

    def play_source(self, source_sec: float):
        """元の動画の時刻から、再生を始める（手動の区間を、聞いて確かめる）。"""
        self._seek_source(source_sec)

    def _build_transport(self, parent):
        """編集後の音を聞く操作。カットマップの真下に置き、波形を見ながら押せるようにする。"""
        self.transport = ctk.CTkFrame(parent, fg_color="transparent")
        self.transport.grid(row=3, column=0, sticky="ew", padx=T.S4, pady=(T.S2, 0))
        self.transport.columnconfigure(4, weight=1)
        if self.player is None:
            self.transport_note = W.caption(self.transport)
            self.transport_note.grid(row=0, column=0, sticky="w")
            return
        self.btn_prev = self.reg(W.Btn(self.transport, "", self._play_prev, height=32), "tr_prev")
        self.btn_prev.grid(row=0, column=0)
        self.btn_play = W.Btn(self.transport, "", self._play_toggle, height=32, width=104)
        self.btn_play.grid(row=0, column=1, padx=(T.S2, T.S2))
        self.btn_next = self.reg(W.Btn(self.transport, "", self._play_next, height=32), "tr_next")
        self.btn_next.grid(row=0, column=2)
        self.play_time = W.label(self.transport, "", "mono", T.CHALK, anchor="w", width=290)
        self.play_time.grid(row=0, column=3, padx=(T.S4, 0))
        self.rate_lbl = self.reg(W.caption(self.transport), "tr_speed")
        self.rate_lbl.grid(row=0, column=5, padx=(0, T.S2))
        self.rate_choice = W.Choice(self.transport, {f"{r:g}": f"{r:g}×" for r in RATES},
                                    command=self._on_rate, height=30)
        self.rate_choice.grid(row=0, column=6)
        self.rate_choice.set_key("1")

    def _build_settings(self):
        self.panel = ctk.CTkFrame(self.upper, fg_color=T.PANEL, corner_radius=T.R_PANEL)
        self.panel.grid(row=2, column=0, sticky="ew", padx=T.S6, pady=(T.S3, 0))
        self.panel.columnconfigure(0, weight=1)

        bar = ctk.CTkFrame(self.panel, fg_color="transparent")
        bar.grid(row=0, column=0, sticky="ew", padx=T.S4, pady=(T.S3, T.S1))
        bar.columnconfigure(1, weight=1)
        self.tabs = W.Choice(bar, self._tab_options(), command=self._show_tab, height=32)
        self.tabs.grid(row=0, column=0, sticky="w")
        presets = ctk.CTkFrame(bar, fg_color="transparent")
        presets.grid(row=0, column=2, sticky="e")
        self.preset_lbl = W.caption(presets)
        self.preset_lbl.pack(side="left", padx=(0, T.S2))
        self.preset_var = tk.StringVar()
        self.preset_menu = W.menu(presets, [""], command=self._on_preset_select, width=170, variable=self.preset_var)
        self.preset_menu.pack(side="left")
        self.btn_preset_save = self.reg(W.Btn(presets, "", self._on_preset_save, height=32, width=64), "preset_save")
        self.btn_preset_save.pack(side="left", padx=(T.S2, 0))
        self.btn_preset_delete = self.reg(W.Btn(presets, "", self._on_preset_delete, kind="ghost", height=32, width=64),
                                          "preset_delete")
        self.btn_preset_delete.pack(side="left", padx=(T.S1, 0))

        self.tab_frames = {}
        holder = ctk.CTkFrame(self.panel, fg_color="transparent")
        holder.grid(row=1, column=0, sticky="ew", padx=T.S4, pady=(T.S2, T.S4))
        holder.columnconfigure(0, weight=1)
        for key, build in (("cut", self._tab_cut), ("subs", self._tab_subs), ("export", self._tab_export)):
            f = ctk.CTkFrame(holder, fg_color="transparent")
            f.grid(row=0, column=0, sticky="nsew")
            f.columnconfigure((0, 1), weight=1, uniform="col")
            build(f)
            self.tab_frames[key] = f
        self.tab_frames["cut"].tkraise()

    def _tab_options(self) -> dict:
        return {"cut": self.t("tab_cut"), "subs": self.t("tab_subs"), "export": self.t("tab_export")}

    def _show_tab(self, key):
        self.tab_frames[key].tkraise()

    # 設定の1項目: 見出し、操作部品、補足の3段
    def _field(self, parent, title, build, cap=None, wrap=460, tip=None):
        f = ctk.CTkFrame(parent, fg_color="transparent")
        f.columnconfigure(0, weight=1)
        r = 0
        if title:
            self.reg(W.label(f, "", "label"), title).grid(row=r, column=0, sticky="w")
            r += 1
        build(f).grid(row=r, column=0, sticky="w", pady=(T.S1, 0))
        r += 1
        if cap:
            self.reg(W.caption(f, wraplength=wrap), cap).grid(row=r, column=0, sticky="w", pady=(T.S1, 0))
        if tip:
            self._tip(f, tip)                 # ラベル・部品・補足のどこに重ねても出る
        return f

    def _tip(self, widget, key):
        """簡易ヘルプを付ける。key は i18n のキー（言語を切り替えると、文言も切り替わる）。"""
        return W.tip(widget, lambda: self.t(key))

    def _column(self, parent, col):
        c = ctk.CTkFrame(parent, fg_color="transparent")
        c.grid(row=0, column=col, sticky="nsew", padx=(0 if col == 0 else T.S3, T.S3 if col == 0 else 0))
        return c

    def _slider_row(self, parent, var, from_, to, steps, fmt, command=None):
        row = ctk.CTkFrame(parent, fg_color="transparent")
        value = W.label(row, "", "mono", T.CHALK, width=84, anchor="w")
        def changed(_v=None):
            value.configure(text=fmt(var.get()))
            if command:
                command()
        s = W.slider(row, from_, to, steps, var, changed, width=250)
        s.pack(side="left")
        value.pack(side="left", padx=(T.S3, 0))
        row.slider, row.value, row.update_label = s, value, changed
        changed()
        return row

    def _tab_cut(self, f):
        left, right = self._column(f, 0), self._column(f, 1)
        def method(p):
            self.method_choice = W.Choice(p, self.t("method_options"), command=self._on_method)
            return self.method_choice
        self._field(left, "f_method", method, "cap_method", tip="tip_method").pack(anchor="w", fill="x")
        def silence(p):
            row = ctk.CTkFrame(p, fg_color="transparent")
            self.silence_choice = W.Choice(row, self.t("silence_options"), command=self._on_silence)
            self.silence_choice.pack(side="left")
            self.speed_prefix = self.reg(W.caption(row), "speed_prefix")
            self.speed_prefix.pack(side="left", padx=(T.S3, T.S1))
            self.speed_entry = W.entry(row, self.speed_var, width=56, mono=True, justify="center")
            self.speed_entry.pack(side="left")
            self.speed_entry.bind("<FocusOut>", self._commit_speed, add="+")
            self.speed_entry.bind("<Return>", self._commit_speed, add="+")
            return row
        self._field(left, "f_silence", silence, "cap_silence", tip="tip_silence").pack(anchor="w", fill="x", pady=(T.S4, 0))
        def threshold(p):
            self.threshold_row = self._slider_row(p, self.threshold_var, 0.0, 50.0, 100,
                                                  lambda v: f"{v:.1f} {self.t('unit_pct')}")
            return self.threshold_row
        self._field(right, "f_threshold", threshold, "cap_threshold", tip="tip_threshold").pack(anchor="w", fill="x")
        def margin(p):
            self.margin_row = self._slider_row(p, self.margin_var, 0.0, 2.0, 40,
                                               lambda v: f"{v:.2f} {self.t('unit_sec')}")
            return self.margin_row
        self._field(right, "f_margin", margin, "cap_margin", tip="tip_margin").pack(anchor="w", fill="x", pady=(T.S4, 0))

    def _tab_subs(self, f):
        left, right = self._column(f, 0), self._column(f, 1)
        def srt(p):
            self.srt_switch = self.reg(W.switch(p, "", self.srt_var, self._refresh_states), "f_srt")
            return self.srt_switch
        self._field(left, None, srt, tip="tip_srt").pack(anchor="w", fill="x")
        def model(p):
            row = ctk.CTkFrame(p, fg_color="transparent")
            self.model_menu = W.menu(row, [""], command=self._on_model, width=290)
            self.model_menu.pack(side="left")
            self.btn_model_folder = self.reg(W.Btn(row, "", self._open_model_folder, height=32), "btn_model_folder")
            self.btn_model_folder.pack(side="left", padx=(T.S2, 0))
            return row
        self._field(left, "f_model", model, "cap_model", tip="tip_model").pack(anchor="w", fill="x", pady=(T.S3, 0))
        def gpu(p):
            row = ctk.CTkFrame(p, fg_color="transparent")
            self.gpu_switch = self.reg(W.switch(row, "", self.gpu_var), "f_gpu")
            self.gpu_switch.pack(side="left")
            self.btn_gpu_folder = self.reg(W.Btn(row, "", self._open_cuda_folder, height=28), "btn_gpu_folder")
            self.btn_gpu_folder.pack(side="left", padx=(T.S4, 0))
            return row
        self._field(left, None, gpu, "cap_gpu", tip="tip_gpu").pack(anchor="w", fill="x", pady=(T.S3, 0))
        def glossary(p):
            self.glossary_entry = W.entry(p, self.glossary_var, width=380)
            return self.glossary_entry
        self._field(left, "f_glossary", glossary, tip="tip_glossary").pack(anchor="w", fill="x", pady=(T.S3, 0))
        def review(p):
            self.review_switch = self.reg(W.switch(p, "", self.review_var), "f_review")
            return self.review_switch
        self._field(left, None, review, "cap_review", tip="tip_review").pack(anchor="w", fill="x", pady=(T.S3, 0))

        def snap(p):
            self.snap_switch = self.reg(W.switch(p, "", self.snap_var), "f_snap")
            return self.snap_switch
        self._field(right, None, snap, "cap_snap", tip="tip_snap").pack(anchor="w", fill="x")
        def chars(p):
            self.chars_row = self._slider_row(p, self.chars_var, 0, 40, 40,
                                              lambda v: self.t("chars_off") if int(v) == 0 else f"{int(v)} {self.t('unit_chars')}")
            return self.chars_row
        self._field(right, "f_chars", chars, "cap_chars", tip="tip_chars").pack(anchor="w", fill="x", pady=(T.S3, 0))
        def speakers(p):
            row = ctk.CTkFrame(p, fg_color="transparent")
            self.diarize_switch = self.reg(W.switch(row, "", self.diarize_var, self._refresh_states), "f_speakers")
            self.diarize_switch.pack(side="left")
            self.speakers_lbl = self.reg(W.caption(row), "speakers_count")
            self.speakers_lbl.pack(side="left", padx=(T.S4, T.S1))
            self.speakers_menu = W.menu(row, [""], command=self._on_speakers, width=96)
            self.speakers_menu.pack(side="left")
            return row
        self._field(right, None, speakers, "cap_speakers", tip="tip_speakers").pack(anchor="w", fill="x", pady=(T.S3, 0))

    def _tab_export(self, f):
        left, right = self._column(f, 0), self._column(f, 1)
        def output(p):
            self.export_choice = W.Choice(p, self.t("export_options"), command=self._on_export)
            return self.export_choice
        box = self._field(left, "f_export", output, None, tip="tip_export")
        box.pack(anchor="w", fill="x")
        self.export_cap = W.caption(box, wraplength=430)
        self.export_cap.grid(row=2, column=0, sticky="w", pady=(T.S1, 0))
        def folder(p):
            col = ctk.CTkFrame(p, fg_color="transparent")
            row = ctk.CTkFrame(col, fg_color="transparent")
            row.pack(anchor="w")
            self.folder_lbl = W.label(row, "", "literal", T.DUST, anchor="w", width=300)
            self.folder_lbl.pack(side="left")
            self.btn_change = self.reg(W.Btn(row, "", self._browse_outdir, height=30), "btn_change")
            self.btn_change.pack(side="left", padx=(T.S2, 0))
            self.run_folder_switch = self.reg(W.switch(col, "", self.run_folder_var), "f_run_folder")
            self.run_folder_switch.pack(anchor="w", pady=(T.S2, 0))
            self._tip(self.run_folder_switch, "tip_run_folder")
            return col
        self._field(left, "f_folder", folder, tip="tip_folder").pack(anchor="w", fill="x", pady=(T.S4, 0))

        def extra(p):
            col = ctk.CTkFrame(p, fg_color="transparent")
            self.txt_switch = self.reg(W.switch(col, "", self.txt_var), "extra_txt")
            self.md_switch = self.reg(W.switch(col, "", self.md_var), "extra_md")
            self.reading_switch = self.reg(W.switch(col, "", self.reading_var), "extra_reading")
            self.punct_switch = self.reg(W.switch(col, "", self.punct_var), "extra_punct")
            self.markers_switch = self.reg(W.switch(col, "", self.markers_var), "extra_markers")
            for s, key in ((self.txt_switch, "tip_txt"), (self.md_switch, "tip_md"), (self.reading_switch, "tip_reading"), (self.punct_switch, "tip_punct"),
                           (self.markers_switch, "tip_markers")):
                s.pack(anchor="w", pady=(0, T.S2))
                self._tip(s, key)
            return col
        self._field(right, "f_extra", extra).pack(anchor="w", fill="x")

    def _build_actions(self):
        row = ctk.CTkFrame(self.dock, fg_color="transparent")
        row.grid(row=0, column=0, sticky="ew", padx=T.S6, pady=(T.S4, T.S2))
        row.columnconfigure(2, weight=1)
        self.btn_start = self.reg(W.Btn(row, "", self._start_process, kind="primary", height=44, width=200), "btn_start")
        self.btn_start.grid(row=0, column=0)
        self.btn_stop = self.reg(W.Btn(row, "", self._stop_process, kind="danger", height=44, width=96), "btn_stop")
        self.btn_stop.grid(row=0, column=1, padx=(T.S2, 0))
        self.btn_stop.enable(False)
        self.btn_open_out = self.reg(W.Btn(row, "", self._open_output, height=44), "btn_open_out")
        self.btn_open_out.grid(row=0, column=3, padx=(0, T.S2))
        self.btn_open_out.enable(False)
        self.btn_open_saved = self.reg(W.Btn(row, "", self.open_saved, height=44), "btn_open_saved")
        self.btn_open_saved.grid(row=0, column=4, padx=(0, T.S2))
        self.btn_review = self.reg(W.Btn(row, "", self._open_editor, height=44), "btn_review")
        self.btn_review.grid(row=0, column=5)
        self.btn_review.enable(False)        # 字幕ができるまで押せない（空の編集画面を開かせない）
        self.progress = ctk.CTkProgressBar(self.dock, mode="determinate", height=3, corner_radius=0, fg_color=T.EDGE,
                                           progress_color=T.PENCIL)
        self.progress.grid(row=1, column=0, sticky="ew", padx=T.S6)
        self.progress.set(0)

    def _build_log(self):
        box = tk.Frame(self.dock, bg=T.BENCH)           # 大きさが変わるたびに描き直す CTkFrame は、使わない（ドラッグが重くなる）
        box.grid(row=2, column=0, sticky="nsew", padx=T.S6, pady=(T.S3, T.S4))
        box.columnconfigure(0, weight=1)
        box.rowconfigure(2, weight=1)
        self.log_grip = tk.Frame(box, height=10, bg=T.BENCH, cursor="sb_v_double_arrow")    # つかんで、上下にドラッグすると、ログ欄の高さが変わる
        self.log_grip.grid(row=0, column=0, sticky="ew")
        self._grip_mark = tk.Frame(self.log_grip, height=3, width=72, bg=T.EDGE, cursor="sb_v_double_arrow")
        self._grip_mark.place(relx=0.5, rely=0.5, anchor="center")
        for grip in (self.log_grip, self._grip_mark):
            grip.bind("<ButtonPress-1>", self._grip_press)
            grip.bind("<B1-Motion>", self._grip_drag)
            grip.bind("<ButtonRelease-1>", self._grip_release)
            grip.bind("<Double-Button-1>", self._grip_reset)
        self._tip(self.log_grip, "tip_log_grip")
        head = ctk.CTkFrame(box, fg_color="transparent")
        head.grid(row=1, column=0, sticky="ew")
        head.columnconfigure(0, weight=1)
        self.log_title = self.reg(W.label(head, "", "label", T.DUST), "log_header")
        self.log_title.grid(row=0, column=0, sticky="w")
        self.dl_text = W.caption(head)
        self.dl_text.grid(row=0, column=1, padx=(0, T.S3))
        self.dl_bar = ctk.CTkProgressBar(head, mode="determinate", width=200, height=8, corner_radius=4,
                                         fg_color=T.EDGE, progress_color=T.PENCIL)
        self.dl_bar.grid(row=0, column=2, padx=(0, T.S4))
        self.dl_text.grid_remove()
        self.dl_bar.grid_remove()
        self.btn_log_save = self.reg(W.Btn(head, "", self._save_log, kind="ghost", height=26), "btn_log_save")
        self.btn_log_save.grid(row=0, column=3, padx=(0, T.S1))
        self.btn_log_clear = self.reg(W.Btn(head, "", self._clear_log, kind="ghost", height=26), "btn_log_clear")
        self.btn_log_clear.grid(row=0, column=4)
        self.console = W.LogView(box, font=T.font(ctk, "literal"),
                                 tags={"info": T.SPEED, "success": T.OK, "error": T.CUT, "warn": T.WARN, "muted": T.DUST})
        self.console.grid(row=2, column=0, sticky="nsew", pady=(T.S1, 0))

    # ── 画面の配置: 下の欄を、上の欄に重ねる ─────────────────────────────────────────────
    def _on_root_configure(self, event):
        if event.widget is self:                 # 子の部品の大きさの変化では、配置し直さない
            self._schedule_layout()

    def _schedule_layout(self):
        """配置し直しを、ひとまとめにする（ドラッグ中に、動きのたびに配置し直さない）。"""
        if self._layout_job is None:
            self._layout_job = self.after_idle(self._layout)

    def _upper_floor(self) -> int:
        """ログ欄をどれだけ広げても、上の欄を、これ（見出し）より低くはしない（ピクセル）。"""
        return self.header_bar.winfo_reqheight() + 2 * T.S4

    def _layout(self, height: int | None = None):
        """下の欄 dock の上端と高さを決める。標準では、上の欄の下に、ちょうど続ける。広げているときは、その分だけ上へ（上の欄に重なる）。
        height: 窓の高さ（省略すると、いまの窓の高さ）。"""
        self._layout_job = None
        wh = height if height is not None else self.winfo_height()
        if wh < 100:
            return
        natural, floor = self.upper.winfo_reqheight(), self._upper_floor()
        self._log_extra = max(0, min(self._log_extra, natural - floor))
        top = self._dock_top(wh, self._log_extra)
        self.dock.place_configure(y=top, height=max(wh - top, 1))
        self.dock.lift()

    def _dock_top(self, wh: int, extra: int) -> int:
        """下の欄 dock の上端（窓の上からのピクセル）。extra だけ広げたとき。"""
        natural, need, floor = self.upper.winfo_reqheight(), self.dock.winfo_reqheight(), self._upper_floor()
        extra = max(0, min(extra, natural - floor))
        return max(min(natural - extra, wh - need), floor)

    def _refit_sizer(self):
        """窓の大きさの下限のもとになる大きさ（上の欄と下の欄を、重ねずに並べた大きさ）を、sizer に持たせる。"""
        self.update_idletasks()
        self.sizer.configure(width=max(self.upper.winfo_reqwidth(), self.dock.winfo_reqwidth()),
                             height=self.upper.winfo_reqheight() + self.dock.winfo_reqheight())

    def _grip_press(self, event):
        self._grip_start = (event.y_root, int(self.dock.place_info().get("y", 0)))
        if not self._start_shield():
            self.console.hold(True)              # 画像を使えないときは、ドラッグ中だけ、ログの文字を描かない（描き直しが重く、カクつくため）

    def _grip_release(self, _event=None):
        self._grip_start = None
        if self._shield is not None:
            self._end_shield()
        else:
            self.console.hold(False)

    # ── ドラッグ中は、画面の画像を動かす ───────────────────────────────────────────────────
    # 本物の部品を動かすと、欄ごとに別々に描き直すので、描き終わっていない部分が見える（黒い抜け・ちらつき）。
    # 引き始めに、いまの画面を画像として撮り、引いている間は、その画像（4 枚に分けたもの）だけを動かす。
    # 離したときに、本物の部品を、一度だけ配置し直す。
    def _start_shield(self) -> bool:
        if self._shield is not None:
            return True
        try:
            if not self.winfo_viewable():
                return False
            from snipsync.ui import snapshot
            ww, wh = self.winfo_width(), self.winfo_height()
            ox, oy = self.winfo_rootx(), self.winfo_rooty()
            top = int(self.dock.place_info().get("y", 0))
            natural = self.upper.winfo_reqheight()
            well_top = self.console.winfo_rooty() - oy
            well_bottom = well_top + self.console.winfo_height()
            if not (0 < top <= well_top < well_bottom <= wh):
                return False
            frame_rgb = snapshot.capture(ox, oy, ww, wh)
            if frame_rgb is None:
                return False
            upper_rgb = frame_rgb
            if top < natural:                    # 下の欄に隠れている、上の欄の下側も、撮る（下へ戻すとき、見えてくるため）
                self.dock.lower()
                self.update()
                upper_rgb = snapshot.capture(ox, oy, ww, wh)
                self.dock.lift()
                self.update_idletasks()
                if upper_rgb is None:
                    return False
            frame = tk.Frame(self, bg=T.BENCH)
            parts = {"upper": (upper_rgb[0:natural], "nw", T.BENCH), "dock_top": (frame_rgb[top:well_top], "nw", T.BENCH),
                     "well": (frame_rgb[well_top:well_bottom], "sw", T.WELL), "bottom": (frame_rgb[well_bottom:wh], "nw", T.BENCH)}
            labels, images = {}, []
            for name, (rgb, anchor, bg) in parts.items():
                image = snapshot.to_photo(self, rgb)
                images.append(image)
                labels[name] = tk.Label(frame, image=image, anchor=anchor, bg=bg, bd=0, highlightthickness=0, padx=0, pady=0)
            frame.place(x=0, y=0, relwidth=1.0, relheight=1.0)
            self._shield = {"frame": frame, "labels": labels, "images": images, "ww": ww, "wh": wh,
                            "dock_top_h": well_top - top, "bottom_h": wh - well_bottom}
            self._move_shield(top)
            return True
        except Exception:
            self._end_shield(apply=False)
            return False

    def _move_shield(self, top: int) -> None:
        s = self._shield
        well_top = top + s["dock_top_h"]
        well_h = max(s["wh"] - s["bottom_h"] - well_top, 1)
        ww, labels = s["ww"], s["labels"]
        labels["upper"].place(x=0, y=0, width=ww, height=max(top, 1))
        labels["dock_top"].place(x=0, y=top, width=ww, height=s["dock_top_h"])
        labels["well"].place(x=0, y=well_top, width=ww, height=well_h)
        labels["bottom"].place(x=0, y=s["wh"] - s["bottom_h"], width=ww, height=s["bottom_h"])

    def _end_shield(self, apply: bool = True) -> None:
        """画像を片付ける。apply=True なら、先に、本物の部品を、いまの位置へ配置し直す。"""
        s, self._shield = self._shield, None
        if s is None:
            return
        if apply:
            self._layout()
            self.update_idletasks()
        try:
            s["frame"].destroy()
        except tk.TclError:
            pass

    def _grip_drag(self, event):
        """ログ欄の上の取っ手を、上へドラッグすると、ログ欄が高くなり、下へドラッグすると、低くなる。
        ウィンドウの大きさは、変わらない。ログ欄が高くなった分、上の波形・設定の欄の下側が、隠れる。"""
        start = getattr(self, "_grip_start", None)
        if start is None:
            return
        self._set_log_extra(self.upper.winfo_reqheight() - (start[1] + event.y_root - start[0]))
        if self._shield is not None:
            self._move_shield(self._dock_top(self._shield["wh"], self._log_extra))

    def _grip_reset(self, _event=None):
        self._set_log_extra(0)

    def _set_log_extra(self, extra: int):
        """ログ欄を、標準より何ピクセル広げるか（0 = 標準）。"""
        extra = max(0, int(extra))
        if extra != self._log_extra:
            self._log_extra = extra
            if self._shield is None:                 # 画像を動かしている間は、本物の部品は、動かさない
                self._schedule_layout()

    # ── 言語 ────────────────────────────────────────────────────────────────────────
    def _on_lang_change(self, key):
        self.lang = key
        self._apply_lang()

    def _apply_lang(self):
        self.title(self.t("title"))
        for widget, key in self._reg:
            widget.configure(text=self.t(key))
        self.tabs.relabel(self._tab_options())
        self.method_choice.relabel(self.t("method_options"))
        self.silence_choice.relabel(self.t("silence_options"))
        self.export_choice.relabel(self.t("export_options"))
        self.preset_lbl.configure(text=self.t("preset_label"))
        self.model_menu.configure(values=list(self.t("model_options").values()))
        self.model_menu.set(self.t("model_options")[self.model_key])
        self.speakers_menu.configure(values=[self.t("speakers_auto")] + list(SPEAKER_COUNTS[1:]))
        self._sync_speakers_menu()
        self.glossary_entry.configure(placeholder_text=self.t("glossary_hint"))
        for row in (self.threshold_row, self.margin_row, self.chars_row):
            row.update_label()
        self._update_preset_menu()
        self._update_export_caption()
        self._update_folder_label()
        self._update_file_header()
        self._update_stats()
        self.legend.relabel()
        for widget, key in self._zoom_texts:
            widget.configure(text=self.t(key))
        self._sync_zoom()
        self._update_manual()
        self.cutmap.redraw()
        for win in self._open_editors():
            win.relabel()
        self._update_busy()
        self._fit_window()

    def _fit_window(self):
        """中身が切れない大きさにする（画面に収まる範囲で）。最初の 1 回は、最初の大きさも決める。"""
        first = not getattr(self, "_fitted", False)
        self._fitted = True
        self._refit_sizer()
        W.fit_window(self, default=(1020, 990), floor=(940, 860), slack_h=80, first=first)
        self._schedule_layout()

    # ── 設定の収集・反映 ──────────────────────────────────────────────────────────────
    def line_chars(self) -> int:
        try:
            return max(0, min(60, int(self.chars_var.get())))
        except (ValueError, tk.TclError):
            return 20

    def _speed(self) -> float:
        try:
            return max(1.1, min(100.0, float(self.speed_var.get())))
        except (ValueError, tk.TclError):
            return 8.0

    def _collect_settings(self) -> dict:
        return {
            "margin": self.margin_var.get(), "threshold": self.threshold_var.get(), "export": self.export_key,
            "srt": self.srt_var.get(), "model": self.model_key, "output_dir": self.output_dir,
            "gpu": self.gpu_var.get(), "snap_srt": self.snap_var.get(), "cut_mode": self.cut_mode,
            "silence": self.silence, "speed": self._speed(), "hotwords": self.glossary_var.get(),
            "diarize": self.diarize_var.get(), "speakers": self.speakers, "speaker_labels": self.speaker_labels,
            "markers": self.markers_var.get(), "punctuate": self.punct_var.get(), "reading": self.reading_var.get(),
            "line_chars": self.line_chars(),
            "txt": self.txt_var.get(),
            "md": self.md_var.get(), "review": self.review_var.get(), "run_folder": self.run_folder_var.get(),
        }

    def _apply_settings(self, s: dict):
        if "margin" in s:
            self.margin_var.set(s["margin"])
        if "threshold" in s:
            self.threshold_var.set(s["threshold"])
        if s.get("export") in EXPORT_KEYS:
            self.export_key = s["export"]
            self.export_choice.set_key(self.export_key)
        if "srt" in s:
            self.srt_var.set(bool(s["srt"]) and WHISPER_AVAILABLE)
        if s.get("model") in self.t("model_options"):    # 古いプリセットの未対応モデル名は無視する
            self.model_key = s["model"]
            self.model_menu.set(self.t("model_options")[self.model_key])
        if "output_dir" in s:
            self.output_dir = s["output_dir"]
            self._update_folder_label()
        if "gpu" in s:
            self.gpu_var.set(bool(s["gpu"]) and cuda_available())
        if "snap_srt" in s:
            self.snap_var.set(s["snap_srt"])
        if s.get("cut_mode") in self.t("method_options"):
            self.cut_mode = s["cut_mode"]
            self.method_choice.set_key(self.cut_mode)
        if s.get("silence") in self.t("silence_options"):
            self.silence = s["silence"]
            self.silence_choice.set_key(self.silence)
        if "speed" in s:
            self.speed_var.set(s["speed"])
        if "hotwords" in s:
            self.glossary_var.set(s["hotwords"])
        if "diarize" in s:
            self.diarize_var.set(bool(s["diarize"]) and sherpa_available())
        if s.get("speakers") in SPEAKER_COUNTS:
            self.speakers = s["speakers"]
            self._sync_speakers_menu()
        if "speaker_labels" in s:
            self.speaker_labels = bool(s["speaker_labels"])
        if "markers" in s:
            self.markers_var.set(s["markers"])
        if "punctuate" in s:
            self.punct_var.set(bool(s["punctuate"]))
        if "reading" in s:
            self.reading_var.set(bool(s["reading"]))
        if "line_chars" in s:
            self.chars_var.set(int(s["line_chars"]))
        if "txt" in s:
            self.txt_var.set(s["txt"])
        if "md" in s:
            self.md_var.set(s["md"])
        if "review" in s:
            self.review_var.set(bool(s["review"]))
        if "run_folder" in s:
            self.run_folder_var.set(bool(s["run_folder"]))
        for row in (self.threshold_row, self.margin_row, self.chars_row):
            row.update_label()
        self._update_export_caption()
        self._refresh_states()
        self._mark_stale()

    def _build_params(self) -> PipelineParams:
        return PipelineParams(
            margin=self.margin_var.get(), threshold=self.threshold_var.get(), export_key=self.export_key,
            do_srt=self.srt_var.get(), model_size=self.model_key, use_gpu=self.gpu_var.get(),
            snap_srt=self.snap_var.get(), cut_mode=self.cut_mode,
            silent_speed=self._speed() if self.silence == "speed" else None,
            hotwords=self.glossary_var.get(), diarize=self.diarize_var.get() and sherpa_available(),
            num_speakers=-1 if self.speakers == "auto" else int(self.speakers),
            speaker_labels=self.speaker_labels, markers=self.markers_var.get() and self.export_key != "media",
            punctuate=self.punct_var.get(), reading=self.reading_var.get(), manual_edits=self._all_manual(),
            line_chars=self.line_chars(), txt=self.txt_var.get(), md=self.md_var.get(), ui_lang=self.lang,
            hold_subtitles=self.review_var.get() and self.srt_var.get(),
        )

    # ── 部品の状態 ───────────────────────────────────────────────────────────────────
    def _refresh_states(self, *_):
        """設定の組み合わせに応じて、使えない項目を無効にする。"""
        srt_on = self.srt_var.get() and WHISPER_AVAILABLE
        def sw(widget, on):
            widget.configure(state="normal" if on else "disabled")
        sw(self.srt_switch, WHISPER_AVAILABLE)
        sw(self.model_menu, srt_on)
        sw(self.gpu_switch, srt_on and cuda_available())
        sw(self.snap_switch, srt_on)
        sw(self.glossary_entry, srt_on)
        sw(self.chars_row.slider, srt_on)
        sw(self.diarize_switch, srt_on and sherpa_available())
        diar = srt_on and self.diarize_var.get() and sherpa_available()
        sw(self.speakers_menu, diar)
        sw(self.txt_switch, srt_on)
        sw(self.md_switch, srt_on)
        sw(self.review_switch, srt_on)
        sw(self.markers_switch, self.export_key != "media")
        sw(self.punct_switch, srt_on)
        sw(self.reading_switch, srt_on)
        vad = self.cut_mode == "vad"
        sw(self.threshold_row.slider, not vad)
        self.threshold_row.value.configure(text_color=T.DUST if vad else T.CHALK)
        sw(self.speed_entry, self.silence == "speed")
        self.speed_prefix.configure(text_color=T.DUST if self.silence == "cut" else T.CHALK)

    def _on_method(self, key):
        self.cut_mode = key
        self._refresh_states()
        self._mark_stale()

    def _on_silence(self, key):
        self.silence = key
        self._refresh_states()
        self._mark_stale()

    def _on_export(self, key):
        self.export_key = key
        self._update_export_caption()
        self._refresh_states()

    def _on_model(self, shown):
        for k, v in self.t("model_options").items():
            if v == shown:
                self.model_key = k

    def _on_speakers(self, shown):
        self.speakers = "auto" if shown == self.t("speakers_auto") else shown

    def _sync_speakers_menu(self):
        self.speakers_menu.set(self.t("speakers_auto") if self.speakers == "auto" else self.speakers)

    def _commit_speed(self, _e=None):
        self.speed_var.set(self._speed())

    def _update_export_caption(self):
        self.export_cap.configure(text=self.t(f"cap_export_{self.export_key}"))

    def _update_folder_label(self):
        self.folder_lbl.configure(text=self.output_dir or self.t("folder_default"),
                                  text_color=T.CHALK if self.output_dir else T.DUST)

    # ── 素材 ────────────────────────────────────────────────────────────────────────
    def _on_drop(self, event):
        found = re.findall(r"\{([^}]+)\}|(\S+)", event.data.strip())
        self._set_files([f[0] or f[1] for f in found])

    def _browse_file(self):
        exts = " ".join(f"*{e}" for e in sorted(MEDIA_EXTS))
        paths = filedialog.askopenfilenames(title=self.t("file_dialog"),
                                            filetypes=[("Media files", exts), ("All files", "*.*")])
        if paths:
            self._set_files(list(paths))

    def _set_files(self, paths):
        """ファイル/フォルダを受け取り、対応する拡張子のファイルだけを入力にする。"""
        files: list[str] = []
        for p in paths:
            path = Path(p)
            if path.is_dir():
                files += [str(f) for f in sorted(path.iterdir()) if f.is_file() and f.suffix.lower() in MEDIA_EXTS]
            elif path.suffix.lower() in MEDIA_EXTS or path.exists():
                files.append(str(path))
        if not files:
            return
        self.input_files = files
        self._on_files_changed()
        self._run_preview()
        self._log(self.t("log_file", Path(files[0]).name) if len(files) == 1 else self.t("log_files", len(files)), "muted")

    def _clear_files(self):
        self.input_files = []
        self._on_files_changed()

    @property
    def current_file(self) -> str | None:
        """波形・再生に出している動画。"""
        if 0 <= self.current_index < len(self.input_files):
            return self.input_files[self.current_index]
        return None

    def _stash_manual(self):
        """いま出している動画の、手動のカット・倍速を、動画ごとの入れ物へ移す。"""
        if self.current_file:
            self._manual_store[self.current_file] = list(self.manual_edits)

    def _manual_for(self, path) -> list:
        return list(self.manual_edits) if path == self.current_file else list(self._manual_store.get(path, []))

    def _can_switch_file(self) -> bool:
        """波形・再生に出す動画を、切り替えてよいか。処理中は、だめ。ただし、保存前の確認画面を待っている間は、処理は止まっているので、よい。"""
        return not self.running or self._review_waiting > 0

    def select_file(self, index: int):
        """波形・再生に出す動画を切り替える。手動のカット・倍速は、動画ごとに覚えている。処理中は、切り替えない。"""
        if not self._can_switch_file() or not (0 <= index < len(self.input_files)) or index == self.current_index:
            self._update_file_header()
            return
        self._stash_manual()
        self.current_index = index
        self.manual_edits = list(self._manual_store.get(self.input_files[index], []))
        self._after_file_switch()
        self._run_preview()
        for win in self._open_editors():                 # 開いている字幕画面の、カットの印を、改めて知らせる
            win.resync_cuts()
        self._log(self.t("log_file_switched", Path(self.input_files[index]).name, index + 1, len(self.input_files)), "muted")

    def _file_labels(self) -> list[str]:
        n = len(self.input_files)
        return [f"{i + 1} / {n}   {Path(f).name}" for i, f in enumerate(self.input_files)]

    def _on_file_pick(self, shown: str):
        labels = self._file_labels()
        if shown in labels:
            self.select_file(labels.index(shown))

    def _on_files_changed(self):
        self._manual_store = {}
        self.manual_edits = []                 # 手動のカット・倍速は、動画ごと。ファイルを選び直したら、消える
        self.current_index = 0
        self._after_file_switch()

    def _after_file_switch(self):
        """出している動画が変わった（選び直した・切り替えた）。計算結果・再生・選択範囲を、いったん捨てる。"""
        self._preview_gen += 1                 # 計算中の確認は破棄する
        self._preview_cache.clear()
        self._play_cache.clear()
        self._preview_result = None
        self.subtitle_cuts = []
        self.cutmap.set_selection(None)
        self._update_manual()
        self._reset_player()
        self._update_file_header()
        has = bool(self.input_files)
        if not has:
            self.cutmap.set_empty()
        self._stats = None
        self.btn_preview.enable(has)
        self.btn_clear.enable(has)
        self._update_stats()

    def _update_file_header(self):
        """ファイル名の欄。1 件なら名前、複数なら、切り替えの一覧（いま出している動画が、選ばれている）。"""
        if len(self.input_files) > 1:
            labels = self._file_labels()
            self.file_name.pack_forget()
            widest = max(len(label.encode("cp932", "replace")) for label in labels)       # 半角 1・全角 2 で、文字の幅を見積もる
            self.file_menu.configure(values=labels, width=min(max(widest * 8 + 64, 220), 600))
            self.file_menu_var.set(labels[self.current_index])
            self.file_menu.pack(side="left")
            return
        self.file_menu.pack_forget()
        self.file_name.pack(side="left")
        if not self.input_files:
            self.file_name.configure(text=self.t("file_none"), text_color=T.DUST)
            return
        self.file_name.configure(text=Path(self.input_files[0]).name, text_color=T.CHALK)

    def _browse_outdir(self):
        path = filedialog.askdirectory(title=self.t("dir_dialog"))
        if path:
            self.output_dir = path
            self._update_folder_label()
            self._log(self.t("log_outdir", path), "muted")

    # ── 切れる場所の確認 ──────────────────────────────────────────────────────────────
    def _mark_stale(self):
        """設定が変わった。結果が出ているなら、少し待って自動で更新する。"""
        self.cutmap.set_stale(True)
        if self.player is not None and self.player.playing:
            self.player.pause()                # 設定が変わった: 古い設定の音を流し続けない
        self._update_transport()
        if getattr(self, "_preview_timer", None):
            self.after_cancel(self._preview_timer)
            self._preview_timer = None
        if self.input_files and self.cutmap.has_data:
            self._preview_timer = self.after(700, self._run_preview)

    def _update_stats(self):
        self.btn_preview.configure(text=self.t("btn_preview_again" if self.cutmap.has_data else "btn_preview"))
        (self.legend.grid if self.cutmap.has_data else self.legend.grid_remove)()
        s = getattr(self, "_stats", None)
        if self.cutmap.has_data and s:
            self.stats_time.configure(text=f"{W.fmt_time(s['original'])} → {W.fmt_time(s['result'])}")
            self.stats_text.configure(text=self.t("stats_line", s["saved_pct"], s["cuts"]))
        else:
            self.stats_time.configure(text="")
            self.stats_text.configure(text="")
        self._update_transport()

    def _run_preview(self):
        self._preview_timer = None
        if not self.input_files or not Path(self.current_file).exists():
            return
        if self._preview_busy:
            self._preview_again = True       # 実行中なら、終わってから最新の設定でやり直す
            return
        self._preview_busy, self._preview_again = True, False
        gen = self._preview_gen
        cfg = CutSettings(self.margin_var.get(), self.threshold_var.get(), self.cut_mode,
                          self._speed() if self.silence == "speed" else None, self._all_manual())
        path = self.current_file
        if not self.cutmap.has_data:
            self.cutmap.set_busy()
        self.btn_preview.enable(False)

        def work():
            try:
                ae = get_auto_editor_path(self._log) if cfg.cut_mode == "threshold" else None
                result = compute_preview(path, cfg, ae, self._preview_cache)
                self.after(0, lambda: self._preview_done(gen, result, None))
            except Exception as exc:
                msg = str(exc)
                self.after(0, lambda m=msg: self._preview_done(gen, None, m))

        threading.Thread(target=work, daemon=True).start()

    def _preview_done(self, gen, result, error):
        self._preview_busy = False
        current = gen == self._preview_gen
        if current:
            self._reset_player()               # 新しい結果の区間で、次の再生時に組み立て直す
            if error is not None:
                self.cutmap.set_error(error)
                self._stats = None
                self._preview_result = None
            else:
                self._stats = result.stats
                self._preview_result = result
                self.cutmap.set_data(result.peaks, result.regions, result.duration)
        self.btn_preview.enable(bool(self.input_files))
        self._update_stats()
        if (self._preview_again or not current) and self.input_files:
            self._run_preview()

    # ── 編集後の音を聞く ─────────────────────────────────────────────────────────────
    def _transport_ready(self) -> bool:
        return (self.player is not None and self._preview_result is not None and self.cutmap.has_data
                and not self.cutmap.is_stale and bool(self.input_files))

    def _update_transport(self):
        if self.player is None:
            self.transport_note.configure(text=self.t("tr_unavailable"))
            return
        ready = self._transport_ready() and not self._audio_loading
        for b in (self.btn_prev, self.btn_play, self.btn_next):
            b.enable(ready)
        self.rate_choice.enable(ready)
        if self._audio_loading:
            label = self.t("tr_busy")
        else:
            label = self.t("tr_pause" if self.player.playing else "tr_play")
        self.btn_play.configure(text=label)
        self._update_clock()

    def _update_clock(self):
        if self.player is None:
            return
        if not self._transport_ready() or not self._stats:
            self._clock_text = ""
            self.play_time.configure(text="")
            return
        pos = self.player.position if self.player.loaded else 0.0
        text = f"{W.fmt_time(pos)} / {W.fmt_time(self._stats['result'])}"
        if self.player.loaded:                                   # 字幕の時刻は、カット後の時間。上の波形の目盛りは、元の動画の時間。両方を見せる
            text += "   " + self.t("tr_source_time", W.fmt_time(self.player.source_position))
        if text != self._clock_text:                             # 表示は 1 秒単位。変わったときだけ、部品を描き直す
            self._clock_text = text
            self.play_time.configure(text=text)

    def _reset_player(self):
        if self.player is not None:
            self.player.unload()
        self.cutmap.set_playhead(None)
        if self._tick_job is not None:
            self.after_cancel(self._tick_job)
            self._tick_job = None
        if hasattr(self, "play_time"):
            self._update_transport()

    def _with_player(self, action):
        """音の準備ができていれば action を実行する。まだなら、元の音を読み込み、編集後の音を組み立ててから実行する。"""
        if not self._transport_ready() or self._audio_loading:
            return
        if self.player.loaded:
            self._run_player(action)
            return
        self._audio_loading = True
        self._update_transport()
        result, path, gen = self._preview_result, self.current_file, self._preview_gen

        def work():
            try:
                if self._play_cache.get("path") != path:
                    self._play_cache.clear()
                    self._play_cache["samples"] = decode_mix(path, PLAY_SR)
                    self._play_cache["path"] = path
                audio = EditedAudio.build(self._play_cache["samples"], result.chunks, result.fps, PLAY_SR)
                self.after(0, lambda: self._audio_ready(gen, result, audio, action, None))
            except Exception as exc:
                self.after(0, lambda m=str(exc): self._audio_ready(gen, result, None, action, m))

        threading.Thread(target=work, daemon=True).start()

    def _audio_ready(self, gen, result, audio, action, error):
        self._audio_loading = False
        if error is not None:
            self._log(self.t("log_play_failed", error), "error")
        elif gen == self._preview_gen and result is self._preview_result:     # 準備中に設定が変わっていなければ
            self.player.load(audio, self.play_rate)
            self._run_player(action)
            return
        self._update_transport()

    def _run_player(self, action):
        try:
            action()
        except PlayerError as exc:
            self._log(self.t("log_play_failed", exc), "error")
        self._update_transport()
        self._sync_playhead()
        if self.player.playing:
            self._start_tick()

    def _sync_playhead(self, follow: bool = False):
        pos = self.player.source_position if self.player.loaded else None
        if follow and pos is not None:
            self.cutmap.follow(pos)              # 拡大しているとき、再生位置が真ん中に来たら、波形のほうを動かす
        self.cutmap.set_playhead(pos)

    def _start_tick(self):
        if self._tick_job is None:
            self._tick_job = self.after(16, self._tick)

    def _tick(self):
        self._tick_job = None
        self._sync_playhead(follow=self.player.playing)
        if self.player.playing:
            self._update_clock()
            self._start_tick()
        else:
            self._update_transport()       # 末尾まで再生した: ボタンを「再生」に戻す

    def _play_toggle(self):
        self.cutmap.resume_follow()
        self._with_player(self.player.toggle)

    def _play_next(self):
        self.cutmap.resume_follow()
        self._with_player(self.player.next_cut)

    def _play_prev(self):
        self.cutmap.resume_follow()
        self._with_player(self.player.prev_cut)

    def _seek_source(self, source_sec: float):
        self.cutmap.resume_follow()
        self._with_player(lambda: self.player.seek_source(source_sec))

    def play_from(self, edited_sec: float, source: str | None = None, source_sec: float | None = None) -> str | None:
        """編集後の時刻 edited_sec へ再生位置を移し、そこから再生する（字幕編集ウィンドウから呼ぶ）。
        source: その字幕の動画。メイン画面が、別の動画の波形を出しているときは、その時刻へ再生すると、音と字幕が合わない。
        一覧にあれば、波形をその動画に切り替えて（計算が終わってから、もう一度押してもらう）、無ければ、再生しない。
        source_sec: 字幕のタイムラインで、edited_sec を、元の動画の時刻にしたもの。分かっていれば、こちらで移る
        （本体のプレビューの区間が、字幕の区間と違っていても、同じ音の所へ移る）。無ければ、edited_sec を、プレビューの時間で見る。
        できないときは、利用者に見せる文言のキーを返す。"""
        if self.player is None:
            return "tr_unavailable"
        if source and not self._same_media(source):
            index = self._index_of(source)
            if index is None or not self._can_switch_file():
                return "ed_play_other_file"
            self.select_file(index)
            return "ed_play_switched"
        if self._audio_loading:
            return "tr_busy"
        if not self._transport_ready():
            return "ed_play_not_ready"

        def go():
            if source_sec is not None:
                self.player.seek_source(source_sec)
            else:
                self.player.seek(edited_sec)
            self.player.play()

        self.cutmap.resume_follow()
        self._with_player(go)
        return None

    def _on_rate(self, key):
        self.play_rate = float(key)
        if self.player is None or not self.player.loaded:
            return
        self._audio_loading = True            # 変換中は操作を止める（長い音声では数秒かかる）
        self._update_transport()

        def work():
            try:
                self.player.set_rate(self.play_rate)
            finally:
                self.after(0, self._rate_done)

        threading.Thread(target=work, daemon=True).start()

    def _rate_done(self):
        self._audio_loading = False
        self._update_transport()
        self._sync_playhead()

    # ── ログ ────────────────────────────────────────────────────────────────────────
    def _clear_log(self):
        self.console.configure(state="normal")
        self.console.delete("1.0", "end")
        self.console.configure(state="disabled")

    def _save_log(self):
        """画面のログを、テキストファイルに書き出す（先頭に、版と日時を付ける。不具合の連絡に、そのまま添えられるように）。"""
        text = self.console.get("1.0", "end").strip("\n")
        if not text.strip():
            self._note_blocked(self.t("log_save_empty"))
            return
        stamp = datetime.now()
        start = self.output_dir or (str(self.last_out_dir) if self.last_out_dir else "")
        path = filedialog.asksaveasfilename(
            parent=self, title=self.t("log_save_title"), defaultextension=".txt",
            filetypes=[("Text", "*.txt"), ("All files", "*.*")], initialfile=f"snipsync_log_{stamp:%Y%m%d_%H%M%S}.txt",
            initialdir=start if start and Path(start).is_dir() else None)
        if not path:
            return
        header = f"SnipSync {self.version_lbl.cget('text')}  {stamp:%Y-%m-%d %H:%M:%S}"
        try:
            Path(path).write_text(f"{header}\n\n{text}\n", encoding="utf-8-sig")
        except OSError as exc:
            messagebox.showerror(self.t("err_title"), self.t("log_save_failed", exc), parent=self)
            return
        self._log(self.t("log_saved", path), "muted")

    # ── いま押せないボタンがあるとき、そう分かるようにする ─────────────────────────────────────
    def _busy_reason(self) -> str | None:
        """押せないボタンが出る、実行中の処理。無ければ None。"""
        if self.running:
            return "busy_running"
        if self._preview_busy:
            return "busy_preview"
        if getattr(self, "_audio_loading", False):
            return "busy_audio"
        return None

    def _note_blocked(self, text: str, seconds: float = 3.5):
        """理由を、ファイル名の横に、しばらく出す（押せないボタンを押したとき）。"""
        self._note = (text, time.monotonic() + seconds)
        self._update_busy()

    def _explain_blocked(self, button):
        """押せない状態のボタンを押した。なぜ押せないかを、画面に出す（ほかのウィンドウのボタンは、そのウィンドウが扱う）。"""
        if button.winfo_toplevel() is not self:
            return
        reason = self._busy_reason()
        if reason:
            self._note_blocked(self.t(reason))
        elif not self.input_files:
            self._note_blocked(self.t("blocked_no_file"))
        else:
            self._note_blocked(self.t("blocked_generic"))

    def _update_busy(self):
        note = getattr(self, "_note", None)
        if note and time.monotonic() < note[1]:
            text = note[0]
        else:
            self._note = None
            reason = self._busy_reason()
            text = self.t(reason) if reason else ""
        if self.busy_lbl.cget("text") != text:
            self.busy_lbl.configure(text=text)
        cursor = "watch" if self._busy_reason() else ""
        if getattr(self, "_cursor", None) != cursor:
            self._cursor = cursor
            self.configure(cursor=cursor)

    def _busy_tick(self):
        try:
            self._update_busy()
        finally:
            self.after(250, self._busy_tick)

    def _log(self, msg, tag=""):
        def _ins():
            self.console.configure(state="normal")
            self.console.insert("end", msg + "\n", tag) if tag else self.console.insert("end", msg + "\n")
            self.console.configure(state="disabled")
            self.console.see("end")
        self.after(0, _ins)

    # ── プリセット ───────────────────────────────────────────────────────────────────
    def _update_preset_menu(self):
        presets = load_store().get("presets", {})
        none = self.t("preset_none")
        self.preset_menu.configure(values=[none] + list(presets))
        if self.preset_var.get() not in presets:
            self.preset_var.set(none)

    def _on_preset_select(self, choice):
        presets = load_store().get("presets", {})
        if choice in presets:
            self._apply_settings(presets[choice])

    def _on_preset_save(self):
        dialog = ctk.CTkInputDialog(text=self.t("preset_name_prompt"), title=self.t("preset_save"),
                                    fg_color=T.PANEL, text_color=T.CHALK, button_fg_color=T.PENCIL,
                                    button_hover_color=T.PENCIL_HOVER, button_text_color=T.PENCIL_INK,
                                    entry_fg_color=T.WELL, entry_border_color=T.EDGE, entry_text_color=T.CHALK,
                                    font=T.font(ctk, "body"))
        name = (dialog.get_input() or "").strip()
        if not name:
            return
        store = load_store()
        upsert_preset(store, name, self._collect_settings())
        save_store(store)
        self._log(self.t("log_preset_saved", name), "success")
        self.preset_var.set(name)
        self._update_preset_menu()

    def _on_preset_delete(self):
        choice = self.preset_var.get()
        store = load_store()
        if choice in store.get("presets", {}):
            delete_preset(store, choice)
            save_store(store)
            self._log(self.t("log_preset_deleted", choice), "muted")
        self.preset_var.set(self.t("preset_none"))
        self._update_preset_menu()

    def confirm_close_editors(self) -> bool:
        """開いている字幕ウィンドウの、未保存の変更を捨ててよいか確かめる（やめるなら False）。"""
        return all(win._confirm_discard() for win in self._open_editors())

    def _on_close(self):
        if self.player is not None:
            self.player.close()
        if not self.confirm_close_editors():
            return
        self.exit_now()

    def exit_now(self):
        """確認なしで、設定を保存して終了する。"""
        try:
            store = load_store()
            set_last_used(store, self._collect_settings())
            save_store(store)
        except Exception as e:
            print(f"Error saving presets on close: {e}", file=sys.stderr)
        self.destroy()

    # ── 更新 ────────────────────────────────────────────────────────────────────────
    def open_updates(self):
        """「更新」ボタン: 更新の確認画面を開き、すぐ確認する。"""
        if self.update_win is not None and self.update_win.winfo_exists():
            self.update_win.lift()
            return
        self.update_win = UpdateDialog(self)

    def auto_check_updates(self):
        """起動時の自動確認（1 日に 1 回まで）。新しい版があるときだけ、確認画面を開く。通信できなくても何も出さない。"""
        state = updater.load_state()
        if not updater.check_due(state):
            return

        def work():
            found = collect(state, manual=False)
            state["last_check"] = time.time()
            updater.save_state(state)
            try:
                self.after(0, lambda: self._auto_checked(found))
            except (tk.TclError, RuntimeError):          # 確認の間にアプリが閉じられた
                pass

        threading.Thread(target=work, daemon=True).start()

    def _auto_checked(self, found):
        if found.has_news and not self.running and (self.update_win is None or not self.update_win.winfo_exists()):
            self.update_win = UpdateDialog(self, found)

    # ── 処理 ────────────────────────────────────────────────────────────────────────
    def _start_process(self):
        if self.running:
            return
        if not self.input_files:
            messagebox.showwarning(self.t("warn_title"), self.t("warn_no_file"))
            return
        if any(not Path(f).exists() for f in self.input_files):
            messagebox.showerror(self.t("err_title"), self.t("err_not_found"))
            return
        params = self._build_params()
        fetch_gpu_libs = False
        if params.do_srt and params.use_gpu and cuda_available() and not cuda_libs_ready():
            # GPU の部品（cuBLAS・cuDNN）が無いと、GPU を選んでも CPU に切り替わる。取得してよいか、先に聞く。
            answer = messagebox.askyesnocancel(self.t("gpu_ask_title"), self.t("gpu_ask"))
            if answer is None:
                return
            if answer:
                fetch_gpu_libs = True
            else:
                params = dataclasses.replace(params, use_gpu=False)
        files = [Path(f).resolve() for f in self.input_files]
        self._log("", "")
        self._log(self.t("log_start"), "info")
        self.running = True
        self.stop_requested = False
        self.btn_start.enable(False)
        self.btn_stop.enable(True)
        self.progress.configure(mode="indeterminate")
        self.progress.start()
        run_folder = self.run_folder_var.get()      # 画面の値は、この（画面の）スレッドで読む
        self.run_files = []
        self._stash_manual()
        per_file = []                                # 動画ごとの、手動のカット・倍速（処理に使う分と、セッションに残す分）
        for f in self.input_files:
            own = self._manual_for(f)
            marks = [ManualEdit(a, b, CUT) for a, b in self.subtitle_cuts] if f == self.current_file else []
            per_file.append({"edits": tuple(normalize([*own, *marks])), "json": manual_to_json(own)})
        self._run_settings = {**self._collect_settings(), "manual": per_file[0]["json"]}
        threading.Thread(target=self._worker, args=(files, params, fetch_gpu_libs, run_folder, per_file),
                         daemon=True).start()

    def _worker(self, files, params, fetch_gpu_libs=False, run_folder=False, per_file=None):
        if fetch_gpu_libs:
            params = self._fetch_gpu_libs(params)
            if self.stop_requested:
                self.running = False
                self.after(0, self._reset_ui)
                return
        try:
            ae_path = get_auto_editor_path(self._log)    # 初回のみ公式リリースから取得（SHA-256 検証）
        except Exception as exc:
            self._log(self.t("log_ae_download_failed", exc), "error")
            self.running = False
            self.after(0, self._reset_ui)
            return
        shared_out = Path(self.output_dir).resolve() if self.output_dir else None
        run_name = run_folder_name(params.model_size, datetime.now(), with_model=params.do_srt) if run_folder else None
        stems = [f.stem for f in files]
        model_cache: dict = {}           # バッチ中は Whisper モデルを読み込み直さない
        finished, last_out, last_result, last_inp = 0, None, None, None
        total = len(files)
        base_settings = dict(self._run_settings)
        for idx, inp in enumerate(files, start=1):
            if self.stop_requested:
                break
            # 手動のカット・倍速は、動画ごと（その動画の波形で決めた時刻）。per_file が無ければ、1 件目だけ
            if per_file is not None:
                edits, manual_json = per_file[idx - 1]["edits"], per_file[idx - 1]["json"]
            else:
                edits, manual_json = (params.manual_edits, base_settings.get("manual", [])) if idx == 1 else ((), [])
            self._run_settings = {**base_settings, "manual": manual_json}
            file_params = dataclasses.replace(params, manual_edits=tuple(edits))
            out_dir = shared_out or inp.parent
            if run_name:                        # 1 回の処理（一括も）は、同じフォルダーへ。前の結果は、上書きしない
                out_dir = out_dir / run_name
                try:
                    out_dir.mkdir(parents=True, exist_ok=True)
                except OSError as exc:          # 書き込めない保存先など。処理スレッドを落として、画面を「処理中」のままにしない
                    self._log(self.t("log_run_folder_failed", out_dir, exc), "error")
                    continue
                self._log(self.t("log_outdir", out_dir), "muted")
            stem = f"{inp.stem}_{idx}" if (shared_out and stems.count(inp.stem) > 1) else None
            self._log(self.t("log_batch_item", idx, total, inp.name) if total > 1 else self.t("log_input", inp.name),
                      "info")
            result = run_pipeline(ae_path, inp, out_dir, dataclasses.replace(file_params, out_stem=stem),
                                  on_log=self._log, should_stop=lambda: self.stop_requested, tr=self.t,
                                  model_cache=model_cache, on_progress=self._progress_threadsafe)
            timeline = self._timeline_info(result, inp, params)
            if result.pending_paths and not result.stopped:
                info = self._review_and_wait(result, inp.stem if stem is None else stem, str(inp), timeline, (idx, total))
                if info and info.get("retimed"):          # 確認中に、手動の区間を変えた: 区間も、設定も、新しいものにする
                    self._run_settings = {**self._run_settings, "manual": (info.get("settings") or {}).get("manual", [])}
                    timeline = self._timeline_info(result, inp, params)
            elif result.ok and not result.stopped and result.srt_path and result.cues:
                for line in srt_placement_lines(min(c.start for c in result.cues), timeline.get("tb"), self.t):
                    self._log(line, "info")
                self._save_run_session(result, inp, timeline)          # 確認なしで書いた字幕も、あとで続きを編集できるように
            if result.ok and not result.stopped:
                finished += 1
                last_out, last_result, last_inp = out_dir, result, inp
                if result.cues:
                    self.run_files.append(self._run_entry(result, inp, timeline))
        model_cache.clear()
        self.running = False
        if last_result is not None:
            self.last_cues = list(last_result.cues)
            self.last_title = Path(last_result.timeline_path).stem if last_result.timeline_path else ""
            self.last_out_dir = last_out
            self.last_source = str(last_inp)
            self.last_timeline = self._timeline_info(last_result, last_inp, params)
            paths = {}
            if last_result.srt_path:
                paths["srt"] = last_result.srt_path
            for p in last_result.extra_paths:
                paths[p.suffix.lstrip(".")] = p
            self.last_paths = paths
        if finished and not self.stop_requested:
            self._log(self.t("log_batch_done", finished) if total > 1 else self.t("log_done_all"), "success")
        self.after(0, self._reset_ui)

    def _run_entry(self, result, inp, timeline) -> dict:
        """字幕編集画面で、切り替えて開けるように、このファイルの処理結果を、まとめる。"""
        paths = {}
        if result.srt_path:
            paths["srt"] = result.srt_path
        for p in result.extra_paths:
            paths[p.suffix.lstrip(".")] = p
        return {"label": Path(inp).name, "title": Path(result.timeline_path).stem if result.timeline_path else "",
                "source": str(inp), "cues": list(result.cues), "paths": paths, "settings": dict(self._run_settings),
                "timeline": dict(timeline or {}), "names": dict(getattr(result, "speaker_names", None) or {})}

    def _index_of(self, source: str) -> int | None:
        """読み込んだファイルの一覧で、source が何番目か。無ければ None。"""
        for i, f in enumerate(self.input_files):
            try:
                if source and Path(f).resolve() == Path(source).resolve():
                    return i
            except OSError:
                continue
        return None

    def show_source(self, source: str):
        """字幕編集画面で、別のファイルに切り替えた。同じ動画が、読み込んだ一覧にあれば、波形・再生も、その動画にする。"""
        index = self._index_of(source)
        if index is not None and self._can_switch_file():
            self.select_file(index)

    def _save_run_session(self, result, source, timeline=None):
        """書き出した字幕のそばに、編集の続きを残すファイル（セッション）を書く。"""
        try:
            write_session(session_path(result.srt_path), Session(
                title=Path(result.srt_path).stem, source=str(source), settings=self._run_settings,
                editor=CueEditor(result.cues).export_state(), timeline=timeline or {}))
        except OSError as exc:
            self._log(self.t("log_session_failed", exc), "warn")

    def _review_and_wait(self, result, title: str, source: str = "", timeline: dict | None = None, position=None):
        """字幕を保存する前に確認・編集ウィンドウを開き、閉じるまで処理を止める（ワーカースレッドで呼ぶ）。

        保存した宛先だけを result に反映する。保存しなかった字幕はファイルにならない。
        """
        done = threading.Event()
        outcome: dict = {}

        def finished(cues, saved, paths, info):
            outcome.update(cues=cues, saved=saved, paths=paths, info=info)
            done.set()

        self._log(self.t("log_review_wait"), "info")
        self._review_waiting += 1
        try:
            self.after(0, lambda: self._open_review(result, title, finished, source, timeline, position))
            while not done.wait(0.2):
                if self.stop_requested:       # 停止しても窓は残り、保存はできる
                    return
        finally:
            self._review_waiting -= 1
        result.cues = outcome["cues"]
        result.speaker_names = dict(outcome["info"]["names"]) if outcome["saved"] else {}
        written = outcome["paths"] if outcome["saved"] else {}
        result.srt_path = written.get("srt")
        result.extra_paths = [p for k, p in written.items() if k != "srt"]
        if outcome["saved"]:
            self._log(self.t("log_review_saved", ", ".join(p.name for p in written.values())), "success")
        else:
            self._log(self.t("log_review_discarded"), "warn")
        info = outcome["info"]
        if info.get("retimed") and result.timeline_path:
            self._rewrite_after_review(result, outcome)       # 確認中に、手動の区間を変えた: タイムラインを、新しい区間で書き直す
        else:
            self._add_speaker_markers(result, outcome)
        return info

    def _rewrite_after_review(self, result, outcome):
        """確認中に、手動のカット・倍速を変えた。字幕の時刻は付け直してあるので、タイムライン（と、マーカー）も、同じ区間で書き直す。"""
        info = outcome["info"]
        tl, settings = dict(info["timeline"]), info["settings"]
        tl_path = Path(result.timeline_path)
        stem = tl_path.name[:-len(tl_path.suffix)] if tl_path.suffix else tl_path.name
        stem = stem[:-len("_snipsynced")] if stem.endswith("_snipsynced") else stem
        self._log(self.t("log_retimed_rewrite"), "info")
        try:
            ok, detail, rerun = self._rewrite_timeline(
                timeline=tl, settings=settings, out_dir=tl_path.parent, stem=stem,
                cues=info["saved_cues"] or [], names=info["names"], saved=bool(outcome["saved"]))
        except Exception as exc:
            ok, detail, rerun = False, str(exc) or type(exc).__name__, None
        result.speaker_markers_pending = False
        if not ok:
            self._log(self.t("log_retimed_rewrite_failed", detail), "error")
            return
        result.chunks, result.chunks_tb = [list(c) for c in tl["chunks"]], float(tl["tb"])
        if rerun is not None:
            result.markers_added = rerun.markers_added
            result.marker_cuts, result.marker_edl_path = rerun.marker_cuts, rerun.marker_edl_path

    def _add_speaker_markers(self, result, outcome):
        """保存した字幕（編集後）から、話者交代のマーカーをタイムラインへ入れる。"""
        if not result.speaker_markers_pending:
            return
        result.speaker_markers_pending = False
        if not outcome["saved"]:
            self._log(self.t("log_markers_speaker_skipped"), "muted")
            return
        info = outcome["info"]
        if result.marker_edl_path:          # Resolve: マーカーは EDL。カット点に、話者交代を足して、書き直す
            speaker = speaker_turn_markers(info["saved_cues"] or [], self.lang, info["names"])
            head = subtitle_head_marker(info["saved_cues"] or [], self.t("marker_srt_head"))
            try:
                written = write_marker_edl(result.marker_edl_path, result.timeline_path,
                                           resolve_marks(result.marker_cuts, speaker, head), title=result.marker_edl_path.stem)
            except Exception:
                written = 0
            count = len(speaker) if written else 0
            result.markers_added = written or result.markers_added
        else:
            speaker = speaker_turn_markers(info["saved_cues"] or [], self.lang, info["names"])
            head = subtitle_head_marker(info["saved_cues"] or [], self.t("marker_srt_head"))
            added = add_markers(result.timeline_path, merge_head_marker(speaker, head))
            count = len(speaker) if added else 0
            result.markers_added += added
        if count:
            self._log(self.t("log_markers_speaker_added", count), "success")

    def _open_review(self, result, title: str, on_closed, source: str = "", timeline: dict | None = None, position=None):
        note = self.t("ed_batch_file", position[0], position[1], Path(source).name) if position and position[1] > 1 else ""
        self.review_win = SubtitleEditor(self, result.cues, title, result.pending_paths, pending=True,
                                         on_closed=on_closed, source=source, settings=self._run_settings,
                                         timeline=timeline, batch_label=note)
        self.review_win.focus()
        self.show_source(source)                 # 波形・再生も、いま確認しているファイルにする（時刻を押して、音と合わせるため）

    # ── AI モデルの取得 ──────────────────────────────────────────────────────────────
    def _progress_threadsafe(self, kind, done, total):
        self.after(0, lambda: self._on_progress(kind, done, total))

    def _on_progress(self, kind, done, total):
        """処理の途中経過を、ログの上に出す。kind: "model"=AI モデルの取得（バイト）/ "load"=モデルの読み込み /
        "transcribe"=文字起こし（秒）。done=None は、その段階の終わり。"""
        if done is None:
            self._dl_samples = []
            self.dl_text.grid_remove()
            self.dl_bar.grid_remove()
            return
        if kind in ("model", "gpu"):
            pass                                          # 下の「バイトの取得」の表示を使う
        if kind == "load":
            self.dl_bar.grid_remove()
            self.dl_text.configure(text=self.t("model_loading"))
            self.dl_text.grid()
            return
        if kind == "transcribe":
            self.dl_bar.set(min(1.0, done / total) if total else 0)
            self.dl_text.configure(text=self.t("transcribe_progress", W.fmt_time(done), W.fmt_time(total),
                                               done / total * 100 if total else 0))
            self.dl_text.grid()
            self.dl_bar.grid()
            return
        now = time.monotonic()
        self._dl_samples = [x for x in [*self._dl_samples, (now, done)] if now - x[0] <= 4.0]
        t0, b0 = self._dl_samples[0]
        speed = (done - b0) / (now - t0) / 1e6 if now - t0 > 0.5 else 0.0
        if total:
            self.dl_bar.set(min(1.0, done / total))
            text = self.t("gpu_progress" if kind == "gpu" else "model_progress", done / 1e6, total / 1e6,
                          done / total * 100, speed)
        else:
            self.dl_bar.set(0)
            text = self.t("model_progress_wait")
        self.dl_text.configure(text=text)
        self.dl_text.grid()
        self.dl_bar.grid()

    def _open_cuda_folder(self):
        """取得した GPU 用の部品の置き場を開く。まだ無ければ、いちばん近い既存のフォルダ。"""
        target = cudalibs.cuda_dir()
        if not target.exists():
            target = next((q for q in target.parents if q.exists()), None)
            if target is None or target == Path(target.anchor):
                target = cudalibs.cuda_dir().parent
                target.mkdir(parents=True, exist_ok=True)
        os.startfile(str(target))

    def _open_model_folder(self):
        """選んでいるモデルの保存先を開く。まだ無ければ、いちばん近い既存のフォルダを開く。"""
        target = model_folder(self.model_key)
        if not target.exists():
            target = next((q for q in target.parents if q.exists()), None)
            if target is None or target == Path(target.anchor):
                target = models_dir()
                target.mkdir(parents=True, exist_ok=True)
        os.startfile(str(target))

    def _fetch_gpu_libs(self, params):
        """GPU 用の部品を取得する。失敗したら、その旨を知らせて CPU で続ける（params を返す）。"""
        self._log(self.t("log_gpu_libs_download"), "info")
        try:
            cudalibs.download_libs(on_progress=lambda d, t: self._progress_threadsafe("gpu", d, t),
                                   should_stop=lambda: self.stop_requested)
            self._log(self.t("log_gpu_libs_done"), "success")
        except cudalibs.CudaLibsCancelled:
            self._log(self.t("log_stopped"), "warn")
        except cudalibs.CudaLibsFailed as exc:
            self._log(self.t("log_gpu_libs_failed", exc), "error")
            params = dataclasses.replace(params, use_gpu=False)
        return params

    def _stop_process(self):
        self.stop_requested = True
        self._log(self.t("log_stop_requested"), "warn")
        self.dl_bar.grid_remove()                    # すぐ効かない段階（モデルの読み込み・文字起こしの途中）でも、反応を見せる
        self.dl_text.configure(text=self.t("stopping"))
        self.dl_text.grid()

    def _reset_ui(self):
        self.running = False
        self.btn_start.enable(True)
        self.btn_stop.enable(False)
        self.btn_open_out.enable(self.last_out_dir is not None)
        self.btn_review.enable(bool(self.last_cues))
        self.progress.stop()
        self.progress.configure(mode="determinate")
        self.progress.set(0)
        self._on_progress("model", None, None)

    def _open_output(self):
        if self.last_out_dir:
            os.startfile(str(self.last_out_dir))

    # ── 字幕の確認・編集 ──────────────────────────────────────────────────────────────
    def _editor_alive(self) -> bool:
        return self.editor_win in self._open_editors()

    def _open_editors(self) -> list:
        """開いている字幕ウィンドウ（処理後に開いたものと、保存前の確認用）。"""
        alive = []
        for win in (self.editor_win, self.review_win):
            try:
                if win is not None and win.winfo_exists():
                    alive.append(win)
            except tk.TclError:
                pass
        return alive

    def _open_editor(self):
        if self._editor_alive():
            self.editor_win.lift()
            self.editor_win.focus()
            return
        self.editor_win = SubtitleEditor(self, self.last_cues, self.last_title, self.last_paths,
                                         source=self.last_source, settings=self._run_settings,
                                         timeline=self.last_timeline, files=self.run_files,
                                         file_index=len(self.run_files) - 1)

    def open_saved(self):
        """「出力済みを開く」: 保存した編集セッション（.snipsync.json）か .srt を選び、編集画面で開く。"""
        if not self._editor_alive():
            self.editor_win = SubtitleEditor(self)
        else:
            self.editor_win.lift()
            self.editor_win.focus()
        self.editor_win.open_file()

    # ── 字幕を消すと同時にカット: タイムラインの書き直し ────────────────────────────────────────
    def _all_manual(self) -> tuple:
        """プレビュー・処理に使う、手動の区間。手動のカット・倍速に、字幕を消したときのカットの印を足したもの。"""
        marks = [ManualEdit(a, b, CUT) for a, b in self.subtitle_cuts]
        return tuple(normalize([*self.manual_edits, *marks]))

    def _same_media(self, source: str) -> bool:
        try:
            return bool(self.current_file) and bool(source) and Path(self.current_file).resolve() == Path(source).resolve()
        except OSError:
            return False

    def set_subtitle_cuts(self, source: str, cuts) -> None:
        """字幕編集画面の、「消すと同時にカット」の印を、カットマップに出す（本体で、同じ動画を開いているときだけ）。"""
        new = [(float(a), float(b)) for a, b in cuts] if self._same_media(source) else []
        if new == self.subtitle_cuts:
            return
        self.subtitle_cuts = new
        self._update_manual()
        if self.cutmap.has_data:
            self._mark_stale()

    def bake_subtitle_cuts(self, source: str, edits) -> None:
        """カットを、タイムラインに反映した。印から、ふつうの手動の区間に移す（これから先の、プレビュー・処理に、効き続ける）。"""
        if not self._same_media(source):
            return
        self.manual_edits = normalize([*self.manual_edits, *edits])
        self.subtitle_cuts = []
        self._update_manual()
        if self.cutmap.has_data:
            self._mark_stale()

    def _timeline_info(self, result, source, params) -> dict:
        """字幕編集画面に渡す、書き出したタイムラインの情報（無ければ空）。"""
        chunks, tb = getattr(result, "chunks", None), getattr(result, "chunks_tb", 0.0)
        if not (result.ok and chunks and tb and result.timeline_path):
            return {}
        return {"path": str(result.timeline_path), "source": str(source), "tb": tb,
                "chunks": chunks, "base_chunks": getattr(result, "base_chunks", None) or chunks,
                "export": params.export_key, "markers": bool(params.markers)}

    def _rewrite_timeline(self, *, timeline, settings, out_dir, stem, cues, names, saved: bool = True):
        """タイムライン（と、マーカー）を、settings の手動の区間で書き直す。呼んだスレッドで、最後まで行う。
        返す: (成功か, 名前または理由, 書き直した処理の結果)。"""
        source = Path(timeline.get("source", ""))
        if not source.exists():
            return False, self.t("ed_reexport_nosource"), None
        params = PipelineParams(
            margin=float(settings.get("margin", 0.2)), threshold=float(settings.get("threshold", 4.0)),
            export_key=timeline.get("export", "resolve"), do_srt=False, model_size="small",
            cut_mode=settings.get("cut_mode", "threshold"),
            silent_speed=float(settings.get("speed", 8.0)) if settings.get("silence") == "speed" else None,
            markers=bool(timeline.get("markers")), keep_chunks=True, punctuate=False,
            manual_edits=tuple(manual_from_json(settings.get("manual"))), out_stem=stem, ui_lang=self.lang)
        ae = get_auto_editor_path(self._log)
        result = run_pipeline(ae, source.resolve(), Path(out_dir), params, on_log=self._log,
                              should_stop=lambda: False, tr=self.t)
        if not result.ok:
            return False, self.t("ed_reexport_failed_run"), result
        if params.markers:                              # 話者交代のマーカーを、いまの字幕で足す
            result.speaker_markers_pending = True
            self._add_speaker_markers(result, {"saved": saved, "info": {"saved_cues": cues, "names": names}})
        expected = timeline.get("chunks")
        if expected and [list(c) for c in result.chunks] != [list(c) for c in expected]:
            self._log(self.t("log_reexport_mismatch"), "warn")
        return True, Path(result.timeline_path).name, result

    def reexport_timeline(self, *, timeline, settings, out_dir, stem, cues, names, on_done) -> bool:
        """タイムラインを、いまの区間（手動の区間を含む）で書き直す（別のスレッドで）。字幕の保存は、呼ぶ側で済ませておく。
        ほかの処理の最中なら、始めず False。終わったら、on_done(成功か, 名前または理由) を、画面のスレッドで呼ぶ。"""
        if self.running:
            return False
        if not Path(timeline.get("source", "")).exists():
            self.after(0, lambda: on_done(False, self.t("ed_reexport_nosource")))
            return True
        self.running, self.stop_requested = True, False
        self.btn_start.enable(False)
        self.progress.configure(mode="indeterminate")
        self.progress.start()

        def work():
            ok, detail = False, ""
            try:
                ok, detail, _ = self._rewrite_timeline(timeline=timeline, settings=settings, out_dir=out_dir,
                                                       stem=stem, cues=cues, names=names)
            except Exception as exc:
                detail = str(exc) or type(exc).__name__
            finally:
                self.running = False
            self.after(0, lambda: (self._reset_ui(), on_done(ok, detail)))

        threading.Thread(target=work, daemon=True).start()
        return True

    def restore_context(self, source: str, settings: dict) -> str | None:
        """セッションを開いたとき、元の動画とカットの設定を本体へ戻す（時刻を押しての再生のため）。
        動画が見つからなければ、利用者に見せる文言のキーを返す。"""
        if settings:
            self._apply_settings(settings)
        if not source:
            return None
        if not Path(source).exists():
            return "ed_session_source_missing"
        self._set_files([source])
        self.manual_edits = manual_from_json(settings.get("manual"))
        self._stash_manual()
        if self.manual_edits:
            self._update_manual()
            self._mark_stale()
        return None


def main():
    if sys.platform == "win32":
        try:    # Python から起動しても、タスクバーに python.exe ではなく SnipSync のアイコンを出す
            import ctypes
            ctypes.windll.shell32.SetCurrentProcessExplicitAppUserModelID("R3NeR3N.SnipSync")
        except Exception:
            pass
    updater.cleanup_old()                    # 前回の更新で残った古い exe を片付ける
    app = SnipSyncApp()
    if not WHISPER_AVAILABLE:
        app._log(app.t("log_whisper_unavailable"), "warn")
    app.after(2500, app.auto_check_updates)  # 起動の動作が落ち着いてから、更新を確認する
    app.mainloop()


if __name__ == "__main__":
    main()
