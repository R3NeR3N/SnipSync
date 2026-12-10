//! 字幕の確認・編集（Python 版 `gui/document.py` の SubtitleDoc、`gui/history.py` の 1 本の元に戻す、`gui/saver.py` の
//! 保存、`gui/project.py` の手動の区間の履歴）。画面（Tauri）を知らない部分。コマンドの受け口は [`crate::review_cmd`]。
//!
//! 字幕の編集は、どれも snipsync-core の [`CueEditor`] の同じ関数を呼ぶ（[`EditOp`] は、Python 版の正解データ
//! `rust/golden/editor.json` の操作と、同じ名前・同じ引数の形）。手動のカット・倍速は、このファイルの [`ReviewDoc`] が
//! 持ち、字幕の編集と 1 本の流れで元に戻す（どちらにも [`next_tick`] の番号が付く）。
//!
//! 保存のあとのタイムラインの書き直し（Python 版 `SaveService._rewrite`）は、保存が仕事（[`RewriteJob`]）を作り、
//! [`crate::review_cmd::review_rewrite`] が背景で [`crate::rewrite::rewrite_timeline`] に通す。
//! まだ無いもの: 初めての保存で入れる話者交代のマーカー。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use snipsync_core::editor::{CueEditor, RenderOptions, format_for_path, next_tick, render};
use snipsync_core::manualcuts::{Action, DEFAULT_SPEED, ManualEdit, apply_manual_edits, normalize};
use snipsync_core::session::pyjson::{self, Dict, PyInt, Value};
use snipsync_core::session::{self, ReadError, SUFFIX as SESSION_SUFFIX, Session};
use snipsync_core::speaker_cleanup::{count_after, plan_sandwiched, plan_small_speakers};
use snipsync_core::timemap::{TimeMap, timecode};
use snipsync_core::transcript::parse_srt;
use snipsync_core::{Chunk, Cue};
use snipsync_media::waveform::chunk_regions;

use crate::rewrite::RewriteJob;

/// 手動の区間の、元に戻すの記録をいくつまで取っておくか（Python 版 `project.MAX_MANUAL_HISTORY`）。
pub const MAX_MANUAL_HISTORY: usize = 200;
/// 字幕を消すと同時にカットするときの、前後の余白の既定（秒。Python 版 `document.DEFAULT_CUT_MARGIN`）。
pub const DEFAULT_CUT_MARGIN: f64 = 0.1;

/// 区間 1 つ: [開始フレーム, 終了フレーム, 速度]（auto-editor の v1 JSON の chunks の行）。
pub type ChunkRow = (i64, i64, f64);
/// 手動の区間 1 つ: [開始秒, 終了秒, "cut" か "speed", 倍率]（Python 版 `manualcuts.to_json` の行）。
pub type ManualRow = (f64, f64, String, f64);

// ── 受け取り口 ───────────────────────────────────────────────────────────────────────────

/// 字幕 1 件（画面から渡す形。時刻は編集後の秒）。
#[derive(Clone, Debug, Deserialize)]
pub struct CueIn {
    pub start: f64,
    pub end: f64,
    pub text: String,
    #[serde(default)]
    pub speaker: Option<i64>,
}

impl From<&CueIn> for Cue {
    fn from(c: &CueIn) -> Self {
        Cue { start: c.start, end: c.end, text: c.text.clone(), speaker: c.speaker }
    }
}

/// まだ書いていない字幕の宛先（snipsync-pipeline の `PendingPaths`）。
#[derive(Clone, Debug, Default, Deserialize)]
pub struct PendingPathsIn {
    pub srt: String,
    #[serde(default)]
    pub txt: Option<String>,
    #[serde(default)]
    pub md: Option<String>,
}

/// 処理の結果から字幕の確認を始めるときの入力。snipsync-pipeline の `PipelineResult` の項目（camelCase）に、
/// 処理の設定のうち要るもの（元の動画・題・書き出しの形式・マーカー・手動の区間・カットの設定）を足したもの。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReviewInput {
    /// 元の動画のパス。
    pub source: String,
    /// 字幕の題（出力ファイル名の幹。Python 版の `out_stem` か入力の幹）。
    pub title: String,
    #[serde(default = "yes")]
    pub ok: bool,
    #[serde(default)]
    pub stopped: bool,
    pub cues: Vec<CueIn>,
    #[serde(default)]
    pub base_cues: Vec<CueIn>,
    #[serde(default)]
    pub chunks: Vec<ChunkRow>,
    #[serde(default)]
    pub chunks_tb: f64,
    #[serde(default)]
    pub base_chunks: Vec<ChunkRow>,
    #[serde(default)]
    pub timeline_path: Option<String>,
    #[serde(default)]
    pub srt_path: Option<String>,
    #[serde(default)]
    pub extra_paths: Vec<String>,
    #[serde(default)]
    pub pending_paths: Option<PendingPathsIn>,
    /// 書き出しの形式（"resolve" / "premiere" / "final-cut-pro" / "media"）。
    pub export: String,
    #[serde(default)]
    pub markers: bool,
    /// 処理の設定（margin・threshold・cut_mode・silence・speed・line_chars。セッションに残す分）。
    #[serde(default)]
    pub settings: serde_json::Value,
    /// 処理のときの手動のカット・倍速。
    #[serde(default)]
    pub manual: Vec<ManualRow>,
}

fn yes() -> bool {
    true
}

// ── 操作 ─────────────────────────────────────────────────────────────────────────────────

/// 字幕の欄の操作。`op` の名前と引数は、Python 版の正解データ（`rust/golden/editor.json`）の操作と同じ。
#[derive(Clone, Debug, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum EditOp {
    SetText {
        index: usize,
        text: String,
    },
    EndTyping,
    SetSpeaker {
        index: usize,
        speaker: Option<i64>,
    },
    SetSpeakers {
        indices: Vec<usize>,
        speaker: Option<i64>,
    },
    RenameSpeaker {
        speaker: i64,
        name: String,
    },
    Revert {
        index: usize,
    },
    Split {
        index: usize,
        offset: i64,
    },
    MergeNext {
        index: i64,
    },
    MergeRuns {
        indices: Vec<i64>,
    },
    DeleteMany {
        indices: Vec<i64>,
        #[serde(default)]
        ranges: Vec<(f64, f64)>,
    },
    /// 消して、その区間（前後に margin 秒）に、映像・音声のカットの印も付ける（Python 版 `ReviewPanel.delete`）。
    DeleteCut {
        indices: Vec<i64>,
        margin: f64,
    },
    MergeSpeakers {
        sources: Vec<i64>,
        target: i64,
    },
    RenumberSpeakers,
    Reassign {
        mapping: Vec<(i64, Option<i64>)>,
    },
    /// 話者の整理の計画を作って当てる（kind: "small" = 発話の少ない話者 / それ以外 = 挟まれた短い字幕）。
    ApplyPlan {
        kind: String,
        value: f64,
    },
    /// 字幕の検索・置換（Python 版には無い）。indices が無ければ全件。元に戻すは 1 回分。
    Replace {
        find: String,
        replace: String,
        #[serde(default)]
        match_case: bool,
        #[serde(default)]
        indices: Option<Vec<usize>>,
    },
    Undo,
    Redo,
    /// 手動のカット・倍速を edits にする（Python 版 `FileDoc.change_manual` と `SubtitleDoc.manual_changed`）。
    SetManual {
        edits: Vec<ManualRow>,
    },
}

/// 操作の結果（字幕の欄が、一言を出すのに使う）。
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpOutcome {
    /// 何かが変わった（CueEditor の関数の戻り値）。
    pub ok: bool,
    /// 元に戻す・やり直すで戻したもの（"subs" か "manual"）。
    pub history: Option<&'static str>,
    /// 手動の区間を字幕へ反映できない理由（文言のキー。Python 版 `ManualOutcome.reason`）。
    pub reason: Option<&'static str>,
    /// 手動の区間に合わせて、字幕の時刻を付け直した。
    pub retimed: bool,
    /// 付け直しで、手動のカットに飲まれて隠れた字幕の数。
    pub dropped: usize,
    /// 置換した字幕の数。
    pub replaced: usize,
}

/// 書き出しの見せ方（Python 版 `ViewOptions`）。
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ViewOpts {
    pub timestamps: bool,
    pub reading: bool,
    pub speaker_names: bool,
}

// ── 画面へ返す形 ─────────────────────────────────────────────────────────────────────────

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct CueView {
    pub start: f64,
    pub end: f64,
    /// 元の動画の秒（波形の帯）。区間の情報が無ければ start・end と同じ。
    pub source_start: f64,
    pub source_end: f64,
    pub text: String,
    pub speaker: Option<i64>,
    /// 元の字幕から変えた（黄色の印）。
    pub changed: bool,
}

#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct StatView {
    pub speaker: i64,
    pub seconds: f64,
    pub cues: usize,
    pub longest: usize,
}

/// 字幕の欄が描くのに要るもの全部。
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ReviewView {
    pub cues: Vec<CueView>,
    /// 話者名（番号の順）。
    pub names: Vec<(i64, String)>,
    pub speakers: Vec<i64>,
    pub stats: Vec<StatView>,
    pub can_undo: bool,
    pub can_redo: bool,
    /// 保存していない変更がある（まだ一度も保存していない字幕を含む。Python 版 `SubtitleDoc.unsaved`）。
    pub unsaved: bool,
    /// まだ一度も保存していない（字幕ファイルが無い）。
    pub pending: bool,
    /// 字幕を消したときのカットの印（元の動画の秒）。
    pub cuts: Vec<(f64, f64)>,
    /// カットの印を付けられるか（タイムラインの情報があり、書き出しがメディアでない）。
    pub can_cut: bool,
    pub manual: Vec<ManualRow>,
    /// いまのタイムラインの区間（手動の区間を重ねたあと）と、そのフレームレート。再生に使う。無ければ空。
    pub chunks: Vec<ChunkRow>,
    pub tb: f64,
    /// chunks を波形の区間にしたもの（開始秒, 終了秒, "keep"/"cut"/"speed"）。
    pub regions: Vec<(f64, f64, &'static str)>,
    /// 保存先のファイル名（Python 版 `ed_dest`）。
    pub dest: Vec<String>,
    pub stem: String,
    pub source: String,
}

/// 話者の整理の計画（確認の窓に出す数と、当てる中身）。
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct SpeakerPlan {
    pub before: usize,
    pub after: usize,
    pub mapping: Vec<(i64, Option<i64>)>,
}

/// 保存の結果。
#[derive(Clone, Debug, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SaveOutcome {
    /// 宛先が決まっていない（呼ぶ側が「名前を付けて保存」へ）。suggested は、名前の候補。
    #[serde(rename_all = "camelCase")]
    NeedsPath { suggested: String },
    /// 字幕を消すと同時にカットした印がある。反映してよいか、先に確かめる（Python 版 `_confirm_cut`）。
    #[serde(rename_all = "camelCase")]
    Confirm { count: usize, saved: f64, name: String, overwrite: bool },
    #[serde(rename_all = "camelCase")]
    Saved {
        /// 書いたファイルの名前。
        written: Vec<String>,
        /// .srt を書いたとき: 編集ソフトのタイムラインに置く位置（タイムコード, 秒）。前回と同じなら None。
        placement: Option<(String, f64)>,
        /// タイムラインの書き直しが要る（手動の区間の変更・カットの印）。画面は `review_rewrite` で書き直させる。
        needs_rewrite: bool,
        /// 編集の続き（.snipsync.json）を書けなかった理由。
        session_error: Option<String>,
        /// カットの印を、手動の区間へ移した（本体の手動の区間にも足した）。
        cuts_applied: bool,
    },
}

/// 保存の依頼。
#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveRequest {
    /// 名前を付けて保存の宛先（無ければ、いまの宛先へ上書き）。
    #[serde(default)]
    pub path: Option<String>,
    /// カットの印の反映を、確かめ済み。
    #[serde(default)]
    pub confirm_cuts: bool,
    pub view: ViewOpts,
    pub line_chars: i64,
    pub lang: String,
}

// ── タイムラインの情報 ───────────────────────────────────────────────────────────────────

/// 書き出したタイムラインの情報（Python 版 `export.timeline_info` の dict。無いときは全部空）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Timeline {
    pub path: String,
    pub source: String,
    pub tb: f64,
    pub chunks: Vec<Chunk>,
    pub base_chunks: Vec<Chunk>,
    pub export: String,
    pub markers: bool,
    /// 保存するときに、タイムラインも書き直す（Python 版の `export_pending`。無ければ None）。
    pub export_pending: Option<bool>,
    /// 元の dict に無かったキー（空の dict は、空のまま書き戻す）。
    empty: bool,
}

impl Timeline {
    fn empty() -> Self {
        Self { empty: true, ..Self::default() }
    }

    fn timemap(&self) -> Option<TimeMap> {
        (!self.chunks.is_empty() && self.tb != 0.0).then(|| TimeMap::new(&self.chunks, self.tb))
    }

    fn to_dict(&self) -> Dict {
        let mut d = Dict::new();
        if self.empty {
            return d;
        }
        d.insert("path", Value::Str(self.path.clone()));
        d.insert("source", Value::Str(self.source.clone()));
        d.insert("tb", Value::Float(self.tb));
        d.insert("chunks", chunk_list(&self.chunks));
        d.insert("base_chunks", chunk_list(&self.base_chunks));
        d.insert("export", Value::Str(self.export.clone()));
        d.insert("markers", Value::Bool(self.markers));
        if let Some(p) = self.export_pending {
            d.insert("export_pending", Value::Bool(p));
        }
        d
    }

    fn from_dict(d: &Dict) -> Self {
        if d.is_empty() {
            return Self::empty();
        }
        let s = |k: &str| match d.get(k) {
            Some(Value::Str(s)) => s.clone(),
            _ => String::new(),
        };
        let chunks = |k: &str| d.get(k).map(parse_chunks).unwrap_or_default();
        Self {
            path: s("path"),
            source: s("source"),
            tb: d.get("tb").and_then(number).unwrap_or(0.0),
            chunks: chunks("chunks"),
            base_chunks: chunks("base_chunks"),
            export: s("export"),
            markers: d.get("markers").is_some_and(Value::truthy),
            export_pending: d.get("export_pending").map(Value::truthy),
            empty: false,
        }
    }
}

fn chunk_list(chunks: &[Chunk]) -> Value {
    Value::List(
        chunks
            .iter()
            .map(|c| {
                Value::List(vec![
                    Value::Int(PyInt::from(c.start)),
                    Value::Int(PyInt::from(c.end)),
                    Value::Float(c.speed),
                ])
            })
            .collect(),
    )
}

pub(crate) fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Float(f) => Some(*f),
        Value::Int(i) => i.to_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

fn parse_chunks(v: &Value) -> Vec<Chunk> {
    let Value::List(rows) = v else { return Vec::new() };
    rows.iter()
        .filter_map(|r| match r {
            Value::List(c) if c.len() == 3 => {
                Some(Chunk::new(number(&c[0])? as i64, number(&c[1])? as i64, number(&c[2])?))
            }
            _ => None,
        })
        .collect()
}

fn to_chunks(rows: &[ChunkRow]) -> Vec<Chunk> {
    rows.iter().map(|&(s, e, sp)| Chunk::new(s, e, sp)).collect()
}

fn chunk_rows(chunks: &[Chunk]) -> Vec<ChunkRow> {
    chunks.iter().map(|c| (c.start, c.end, c.speed)).collect()
}

// ── 手動の区間の行 ───────────────────────────────────────────────────────────────────────

/// 画面・セッションの行から（Python 版 `manualcuts.from_json`: 形の合わない行と、知らない種類は捨てて、normalize する）。
pub fn manual_from_rows(rows: &[ManualRow]) -> Vec<ManualEdit> {
    let edits: Vec<ManualEdit> = rows
        .iter()
        .filter_map(|(s, e, a, sp)| Some(ManualEdit::new(*s, *e, Action::from_name(a)?, *sp)))
        .collect();
    normalize(&edits)
}

/// Python 版 `manualcuts.to_json`。
pub fn manual_rows(edits: &[ManualEdit]) -> Vec<ManualRow> {
    normalize(edits)
        .iter()
        .map(|e| (e.start, e.end, e.action.name().to_string(), e.speed))
        .collect()
}

fn manual_value(edits: &[ManualEdit]) -> Value {
    Value::List(
        manual_rows(edits)
            .into_iter()
            .map(|(s, e, a, sp)| {
                Value::List(vec![Value::Float(s), Value::Float(e), Value::Str(a), Value::Float(sp)])
            })
            .collect(),
    )
}

/// セッションの settings["manual"] から（Python 版 `manualcuts.from_json`）。
pub(crate) fn manual_from_value(v: Option<&Value>) -> Vec<ManualEdit> {
    let Some(Value::List(rows)) = v else { return Vec::new() };
    let edits: Vec<ManualEdit> = rows
        .iter()
        .filter_map(|r| {
            let Value::List(c) = r else { return None };
            let [s, e, Value::Str(a), sp] = c.as_slice() else { return None };
            Some(ManualEdit::new(number(s)?, number(e)?, Action::from_name(a)?, number(sp)?))
        })
        .collect();
    normalize(&edits)
}

// ── 文書 ─────────────────────────────────────────────────────────────────────────────────

/// 1 つのファイルの字幕（Python 版 `SubtitleDoc`）と、その手動の区間（Python 版 `FileDoc.manual` と履歴）。
#[derive(Clone, Debug)]
pub struct ReviewDoc {
    pub editor: CueEditor,
    pub stem: String,
    /// 保存先（形式 → パス）。並びは足した順。
    pub paths: Vec<(String, PathBuf)>,
    pub source: String,
    /// そのときの設定（手動の区間を含む）。セッションに残す。
    pub settings: Dict,
    pub timeline: Timeline,
    /// まだ一度も保存していない。
    pub pending: bool,
    /// 手動の区間に合わせて時刻を付け直した（タイムラインは、まだ書き直していない）。
    pub retimed: bool,
    pub manual: Vec<ManualEdit>,
    manual_undo: Vec<(u64, Vec<ManualEdit>)>,
    manual_redo: Vec<(u64, Vec<ManualEdit>)>,
    placement_logged: Option<(f64, f64)>,
    /// この字幕の番号（作るたびに振る。書き直しの結果を、頼んだ字幕にだけ書くため）。
    serial: u64,
    /// 保存が頼んだ、タイムラインの書き直し（画面が `review_rewrite` で取り出す）。
    rewrite: Option<RewriteJob>,
}

/// [`ReviewDoc`] の番号の元。
static SERIAL: AtomicU64 = AtomicU64::new(1);

/// 手動の区間を字幕に反映した結果（Python 版 `ManualOutcome`）。
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ManualOutcome {
    applied: bool,
    dropped: usize,
    reason: Option<&'static str>,
}

/// 保存の前に決める、カットの印の反映（Python 版 `plan_cuts` の dict）。
struct CutPlan {
    editor: CueEditor,
    chunks: Vec<Chunk>,
    edits: Vec<ManualEdit>,
    count: usize,
    saved: f64,
    name: String,
    overwrite: bool,
}

impl ReviewDoc {
    fn new(editor: CueEditor) -> Self {
        Self {
            editor,
            stem: String::new(),
            paths: Vec::new(),
            source: String::new(),
            settings: Dict::new(),
            timeline: Timeline::empty(),
            pending: false,
            retimed: false,
            manual: Vec::new(),
            manual_undo: Vec::new(),
            manual_redo: Vec::new(),
            placement_logged: None,
            serial: SERIAL.fetch_add(1, Ordering::Relaxed),
            rewrite: None,
        }
    }

    pub fn serial(&self) -> u64 {
        self.serial
    }

    /// 保存が頼んだ書き直しを取り出す（1 回だけ渡す）。
    pub fn take_rewrite(&mut self) -> Option<RewriteJob> {
        self.rewrite.take()
    }

    /// 書き直しが終わった（Python 版 `_rewrite` の done: `export_pending = not ok` でセッションを書き直す）。
    pub fn finish_rewrite(&mut self, ok: bool, now: &str) -> Result<PathBuf, String> {
        self.timeline.export_pending = Some(!ok);
        self.write_session(now)
    }

    /// 書き直しの仕事を作る（Python 版 `_rewrite`）。new_path は、名前を付けて保存の宛先。
    fn plan_rewrite(&mut self, new_path: Option<&Path>) {
        let stem_of = |p: &Path| p.file_stem().map(|s| s.to_string_lossy().into_owned());
        let tl_path = PathBuf::from(&self.timeline.path);
        let (out_dir, stem) = match new_path {
            // 別名: 保存先のフォルダーと名前の幹。新しいタイムラインの名前を、先に決めておく
            Some(p) => {
                let dir = p.parent().unwrap_or(Path::new("")).to_path_buf();
                let stem = stem_of(p).unwrap_or_default();
                let ext = tl_path.extension().map(|e| format!(".{}", e.to_string_lossy()));
                let new_tl = dir.join(format!("{stem}_snipsynced{}", ext.unwrap_or_default()));
                self.timeline.path = new_tl.to_string_lossy().into_owned();
                (dir, stem)
            }
            // 上書き: いまのタイムラインのフォルダーと、`_snipsynced` を除いた名前の幹
            None => {
                let dir = tl_path.parent().unwrap_or(Path::new("")).to_path_buf();
                let stem = stem_of(&tl_path).unwrap_or_default();
                let stem = stem.strip_suffix("_snipsynced").map_or(stem.clone(), str::to_string);
                (dir, stem)
            }
        };
        // 書き直しが終わる前に閉じられても、やり直しが要ると分かるように、印を残す
        self.timeline.export_pending = Some(true);
        self.rewrite = Some(RewriteJob {
            serial: self.serial,
            source: self.timeline.source.clone(),
            export: self.timeline.export.clone(),
            markers: self.timeline.markers,
            chunks: self.timeline.chunks.clone(),
            settings: self.settings.clone(),
            out_dir,
            stem,
            cues: self.editor.cues(),
            names: self.editor.names().to_map(),
        });
    }

    /// 字幕だけから作る（区間・保存先なし。正解データのテスト用）。
    pub fn from_cues(cues: &[Cue]) -> Self {
        Self::new(CueEditor::new(cues))
    }

    /// 処理の結果から作る（Python 版 `Runner._make_sub`・`_start_point`・`_adopt`）。字幕が無ければ None。
    pub fn from_input(input: &ReviewInput) -> Option<Self> {
        if input.cues.is_empty() {
            return None;
        }
        let chunks = to_chunks(&input.chunks);
        let base = to_chunks(&input.base_chunks);
        let timeline = match (&input.timeline_path, input.ok) {
            (Some(path), true) if !chunks.is_empty() && input.chunks_tb != 0.0 => Timeline {
                path: path.clone(),
                source: input.source.clone(),
                tb: input.chunks_tb,
                chunks: chunks.clone(),
                base_chunks: if base.is_empty() { chunks.clone() } else { base.clone() },
                export: input.export.clone(),
                markers: input.markers,
                export_pending: None,
                empty: false,
            },
            _ => Timeline::empty(),
        };
        let manual = manual_from_rows(&input.manual);
        let mut settings = json_to_dict(&input.settings);
        settings.insert("manual", manual_value(&manual));
        // 手動の区間を重ねる前の字幕（と区間）から始め、あとで重ねる（手動のカットに飲まれた字幕も取っておける）
        let start_from_base = !input.base_cues.is_empty() && !timeline.base_chunks.is_empty();
        let (cues, mut doc_timeline) = if start_from_base {
            let mut tl = timeline.clone();
            tl.chunks = tl.base_chunks.clone();
            (&input.base_cues, tl)
        } else {
            (&input.cues, timeline.clone())
        };
        let cues: Vec<Cue> = cues.iter().map(Cue::from).collect();
        let pending = input.pending_paths.is_some() && !input.stopped;
        let (stem, paths) = match (&input.pending_paths, pending) {
            (Some(p), true) => {
                let mut paths = vec![("srt".to_string(), PathBuf::from(&p.srt))];
                paths.extend(p.txt.iter().map(|t| ("txt".to_string(), PathBuf::from(t))));
                paths.extend(p.md.iter().map(|m| ("md".to_string(), PathBuf::from(m))));
                (input.title.clone(), paths)
            }
            _ => {
                let mut paths: Vec<(String, PathBuf)> = Vec::new();
                if let Some(srt) = &input.srt_path {
                    paths.push(("srt".into(), PathBuf::from(srt)));
                }
                for p in &input.extra_paths {
                    let p = PathBuf::from(p);
                    let ext =
                        p.extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or_default();
                    set_path(&mut paths, &ext, p);
                }
                let stem = input
                    .timeline_path
                    .as_deref()
                    .and_then(|t| Path::new(t).file_stem())
                    .map_or_else(|| input.title.clone(), |s| s.to_string_lossy().into_owned());
                (stem, paths)
            }
        };
        let mut doc = Self::new(CueEditor::new(&cues));
        doc.stem = stem;
        doc.paths = paths;
        doc.source = input.source.clone();
        doc.settings = settings;
        doc.pending = pending;
        doc.manual = manual.clone();
        if start_from_base {
            // Python 版 `adopt_manual`: 重ねる前の区間から、手動の区間を重ねた区間へ。処理が書いた中身と同じなので、未保存にしない
            if let Some((_, old, new)) = manual_retime(&doc_timeline, &manual) {
                doc.editor.retime_lossless(&old, &new, true);
            }
            doc_timeline.chunks = chunks;
            doc.editor.mark_saved();
        }
        doc.timeline = doc_timeline;
        Some(doc)
    }

    /// .snipsync.json から作る（Python 版 `SubtitleDoc.from_session_file`）。
    pub fn from_session(path: &Path, data: &[u8]) -> Result<Self, String> {
        let session = session::read_session(data).map_err(|e| match e {
            ReadError::Session(m) | ReadError::Decode(m) => m,
        })?;
        let text = path.to_string_lossy();
        let base = text.get(..text.len().saturating_sub(SESSION_SUFFIX.len())).unwrap_or(&text);
        let mut paths = Vec::new();
        for ext in ["srt", "txt", "md"] {
            let p = PathBuf::from(format!("{base}.{ext}"));
            if p.exists() {
                paths.push((ext.to_string(), p));
            }
        }
        let mut timeline = Timeline::from_dict(&session.timeline);
        if !timeline.path.is_empty() {
            // タイムラインの書き直し先は、このセッションと同じフォルダー（ファイル内の別の場所を、信用しない）
            let name = Path::new(&timeline.path).file_name().map(|n| n.to_os_string());
            if let (Some(dir), Some(name)) = (path.parent(), name) {
                timeline.path = dir.join(name).to_string_lossy().into_owned();
            }
        }
        let editor = if session.editor.is_empty() {
            CueEditor::new(&[])
        } else {
            CueEditor::from_state(&session.editor).ok_or("the editor state is broken")?
        };
        let mut doc = Self::new(editor);
        doc.stem = if session.title.is_empty() {
            Path::new(base)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            session.title.clone()
        };
        doc.paths = paths;
        doc.source = session.source.clone();
        doc.manual = manual_from_value(session.settings.get("manual"));
        doc.settings = session.settings;
        doc.timeline = timeline;
        Ok(doc)
    }

    /// .srt から作る（Python 版 `SubtitleDoc.from_srt_file`。字幕と話者だけ）。
    pub fn from_srt(path: &Path, text: &str) -> Self {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut doc = Self::new(CueEditor::new(&parse_srt(text, true)));
        doc.stem = path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        doc.paths = vec![("srt".into(), path.to_path_buf())];
        doc
    }

    // ── 状態 ──

    pub fn unsaved(&self) -> bool {
        (self.pending && !self.editor.is_empty()) || self.editor.dirty()
    }

    pub fn can_cut(&self) -> bool {
        let tl = &self.timeline;
        !tl.chunks.is_empty()
            && tl.tb != 0.0
            && !tl.path.is_empty()
            && !tl.source.is_empty()
            && tl.export != "media"
    }

    fn needs_rewrite(&self) -> bool {
        (self.retimed || self.timeline.export_pending == Some(true)) && self.can_cut()
    }

    pub fn view(&self) -> ReviewView {
        let tm = self.timeline.timemap();
        let cues = (0..self.editor.len())
            .map(|i| {
                let c = self.editor.cue(i);
                let (ss, se) = match &tm {
                    Some(tm) => {
                        (tm.edited_to_source(c.start, false), tm.edited_to_source(c.end, true))
                    }
                    None => (c.start, c.end),
                };
                CueView {
                    start: c.start,
                    end: c.end,
                    source_start: ss,
                    source_end: se,
                    text: c.text.clone(),
                    speaker: c.speaker,
                    changed: self.editor.is_changed(i),
                }
            })
            .collect();
        let mut names: Vec<(i64, String)> =
            self.editor.names().iter().map(|(k, v)| (k, v.to_string())).collect();
        names.sort_by_key(|(k, _)| *k);
        let tl = &self.timeline;
        ReviewView {
            cues,
            names,
            speakers: self.editor.speakers(),
            stats: self
                .editor
                .speaker_stats()
                .into_iter()
                .map(|s| StatView {
                    speaker: s.speaker,
                    seconds: s.seconds,
                    cues: s.cues,
                    longest: s.longest,
                })
                .collect(),
            can_undo: self.can_undo(),
            can_redo: self.can_redo(),
            unsaved: self.unsaved(),
            pending: self.pending,
            cuts: if self.can_cut() { self.editor.cuts() } else { Vec::new() },
            can_cut: self.can_cut(),
            manual: manual_rows(&self.manual),
            chunks: chunk_rows(&tl.chunks),
            tb: tl.tb,
            regions: if tl.tb > 0.0 {
                chunk_regions(&tl.chunks, tl.tb)
                    .into_iter()
                    .map(|(a, b, k)| (a, b, k.as_str()))
                    .collect()
            } else {
                Vec::new()
            },
            dest: self
                .paths
                .iter()
                .filter_map(|(_, p)| p.file_name().map(|n| n.to_string_lossy().into_owned()))
                .collect(),
            stem: self.stem.clone(),
            source: self.source.clone(),
        }
    }

    /// 書き出す字幕の文字列（プレビュー・コピー。Python 版 `SubtitleDoc.render`）。
    pub fn render(
        &self,
        fmt: &str,
        view: ViewOpts,
        line_chars: i64,
        lang: &str,
    ) -> Result<String, String> {
        let names = self.editor.names().to_map();
        render(
            &self.editor.cues(),
            fmt,
            &self.render_opts(view, line_chars, lang, &self.stem, &names),
        )
        .map_err(|e| e.to_string())
    }

    fn render_opts<'a>(
        &self,
        view: ViewOpts,
        line_chars: i64,
        lang: &'a str,
        title: &'a str,
        names: &'a std::collections::HashMap<i64, String>,
    ) -> RenderOptions<'a> {
        RenderOptions {
            timestamps: view.timestamps,
            line_chars,
            ui_lang: lang,
            title,
            names: Some(names),
            show_speakers: view.speaker_names,
            reading: view.reading,
        }
    }

    // ── 元に戻す・やり直す（字幕の編集と、手動の区間を 1 本の流れで。Python 版 `HistoryController`） ──

    fn can_undo(&self) -> bool {
        self.editor.undo_tick() != 0 || !self.manual_undo.is_empty()
    }

    fn manual_undo_top(&self) -> u64 {
        self.manual_undo.last().map_or(0, |(t, _)| *t)
    }

    /// やり直せる操作の番号（字幕, 手動）。無ければ u64::MAX。あとから別の操作をしたときの古いやり直しは、ここで捨てる。
    fn redo_tops(&mut self) -> (u64, u64) {
        let latest = self.editor.undo_tick().max(self.manual_undo_top());
        if self.manual_redo.last().is_some_and(|(t, _)| *t < latest) {
            self.manual_redo.clear(); // 戻したあとに、別の操作をした: やり直せない
        }
        let e = match self.editor.redo_tick() {
            0 => u64::MAX,
            t => t,
        };
        (e, self.manual_redo.last().map_or(u64::MAX, |(t, _)| *t))
    }

    fn can_redo(&self) -> bool {
        let mut probe = self.clone_history();
        let (e, m) = probe.redo_tops();
        e.min(m) != u64::MAX
    }

    /// redo_tops は古いやり直しを捨てる（状態を変える）ので、問い合わせだけのときは写しで調べる。
    fn clone_history(&self) -> HistoryProbe {
        HistoryProbe {
            undo_tick: self.editor.undo_tick(),
            redo_tick: self.editor.redo_tick(),
            manual_undo_top: self.manual_undo_top(),
            manual_redo: self.manual_redo.iter().map(|(t, _)| *t).collect(),
        }
    }

    fn undo(&mut self) -> OpOutcome {
        let (e, m) = (self.editor.undo_tick(), self.manual_undo_top());
        if e == 0 && m == 0 {
            return OpOutcome::default();
        }
        if e > m {
            self.editor.undo();
            return OpOutcome { ok: true, history: Some("subs"), ..OpOutcome::default() };
        }
        let Some((tick, before)) = self.manual_undo.pop() else { return OpOutcome::default() };
        self.manual_redo.push((tick, std::mem::replace(&mut self.manual, before)));
        self.after_manual(Some("manual"))
    }

    fn redo(&mut self) -> OpOutcome {
        let (e, m) = self.redo_tops();
        if e.min(m) == u64::MAX {
            return OpOutcome::default();
        }
        if e < m {
            self.editor.redo();
            return OpOutcome { ok: true, history: Some("subs"), ..OpOutcome::default() };
        }
        let Some((tick, after)) = self.manual_redo.pop() else { return OpOutcome::default() };
        self.manual_undo.push((tick, std::mem::replace(&mut self.manual, after)));
        self.after_manual(Some("manual"))
    }

    // ── 手動のカット・倍速 ──

    /// Python 版 `FileDoc.change_manual`（変わらなければ false）。
    fn change_manual(&mut self, edits: Vec<ManualEdit>) -> bool {
        if edits == self.manual {
            return false;
        }
        self.manual_undo.push((next_tick(), std::mem::take(&mut self.manual)));
        let extra = self.manual_undo.len().saturating_sub(MAX_MANUAL_HISTORY);
        self.manual_undo.drain(..extra);
        self.manual_redo.clear();
        self.manual = edits;
        true
    }

    fn after_manual(&mut self, history: Option<&'static str>) -> OpOutcome {
        let out = self.manual_changed();
        OpOutcome {
            ok: true,
            history,
            reason: out.reason,
            retimed: out.applied,
            dropped: out.dropped,
            replaced: 0,
        }
    }

    /// Python 版 `SubtitleDoc.manual_unsupported`。
    fn manual_unsupported(&self) -> Option<&'static str> {
        let tl = &self.timeline;
        if tl.export == "media" {
            return Some("ed_manual_media");
        }
        if tl.base_chunks.is_empty() || tl.tb == 0.0 || tl.chunks.is_empty() {
            return Some("ed_manual_old");
        }
        None
    }

    /// Python 版 `SubtitleDoc.manual_changed`: 手動の区間が変わった。字幕を、新しい区間に付け直す。
    fn manual_changed(&mut self) -> ManualOutcome {
        if self.timeline.chunks.is_empty() {
            return ManualOutcome::default(); // タイムラインを書き出していない（字幕だけ）: 付け直すもとが無い
        }
        if let Some(reason) = self.manual_unsupported() {
            return ManualOutcome { reason: Some(reason), ..ManualOutcome::default() };
        }
        let Some((new_chunks, old, new)) = manual_retime(&self.timeline, &self.manual) else {
            return ManualOutcome::default();
        };
        let before = self.editor.len();
        self.editor.retime_lossless(&old, &new, true);
        let dropped = before.saturating_sub(self.editor.len());
        self.editor.set_dirty(true);
        self.timeline.chunks = new_chunks;
        if !self.pending {
            self.timeline.export_pending = Some(true); // 保存するときに、タイムラインも書き直す
        }
        self.retimed = true;
        self.settings.insert("manual", manual_value(&self.manual));
        ManualOutcome { applied: true, dropped, reason: None }
    }

    // ── 字幕を消すと同時にカットする ──

    /// Python 版 `SubtitleDoc.cut_range`（`timemap.edited_range_to_source`）。
    fn cut_range(&self, index: usize, margin: f64) -> Option<(f64, f64)> {
        let tm = self.timeline.timemap()?;
        let c = self.editor.cue(index);
        let a = (c.start - margin).max(0.0);
        let b = (c.end + margin).min(tm.duration());
        Some((tm.edited_to_source(a, false), tm.edited_to_source(b, false)))
    }

    /// Python 版 `SubtitleDoc.plan_cuts`。
    fn plan_cuts(&self, overwrite: bool, dest_name: &str) -> Result<Option<CutPlan>, String> {
        let cuts = self.editor.cuts();
        if cuts.is_empty() || !self.can_cut() {
            return Ok(None);
        }
        let Some(tm) = self.timeline.timemap() else { return Ok(None) };
        let tb = self.timeline.tb;
        let edits: Vec<ManualEdit> =
            cuts.iter().map(|&(a, b)| ManualEdit::new(a, b, Action::Cut, DEFAULT_SPEED)).collect();
        let chunks = apply_manual_edits(&self.timeline.chunks, tb, &edits);
        let new_tm = TimeMap::new(&chunks, tb);
        let saved = tm.duration() - new_tm.duration();
        let mut editor = CueEditor::from_state(&self.editor.export_state())
            .ok_or("the editor state could not be copied")?;
        editor.retime_lossless(&tm, &new_tm, false);
        let name = if overwrite {
            Path::new(&self.timeline.path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            dest_name.to_string()
        };
        Ok(Some(CutPlan {
            editor,
            chunks,
            edits,
            count: cuts.len(),
            saved: saved.max(0.0),
            name,
            overwrite,
        }))
    }

    /// Python 版 `SubtitleDoc.commit_cuts` と、本体の手動の区間へ移す所（`SaveService._write`）。
    fn commit_cuts(&mut self, plan: CutPlan) {
        self.editor = plan.editor;
        self.timeline.chunks = plan.chunks;
        self.timeline.export_pending = Some(true);
        let mut manual = manual_from_value(self.settings.get("manual"));
        manual.extend(plan.edits.iter().copied());
        self.settings.insert("manual", manual_value(&manual));
        let mut all = self.manual.clone();
        all.extend(plan.edits);
        // 印から、ふつうの手動の区間に移す（履歴なしで置き換える。Python 版 `FileDoc.reset_manual`）
        self.manual = normalize(&all);
        self.manual_undo.clear();
        self.manual_redo.clear();
    }

    // ── 操作 ──

    /// 字幕の欄の操作を 1 つ当てる。番号が範囲外なら Err（画面の不具合。字幕は変えない）。
    pub fn apply(&mut self, op: EditOp) -> Result<OpOutcome, String> {
        let n = self.editor.len();
        let check = |i: usize| {
            if i < n { Ok(()) } else { Err(format!("index out of range: {i} (len {n})")) }
        };
        let ok = |b: bool| OpOutcome { ok: b, ..OpOutcome::default() };
        let ed = &mut self.editor;
        Ok(match op {
            EditOp::SetText { index, text } => {
                check(index)?;
                ok(ed.set_text(index, &text))
            }
            EditOp::EndTyping => {
                ed.end_typing();
                ok(false)
            }
            EditOp::SetSpeaker { index, speaker } => {
                check(index)?;
                ok(ed.set_speaker(index, speaker))
            }
            EditOp::SetSpeakers { indices, speaker } => {
                indices.iter().try_for_each(|&i| check(i))?;
                ok(ed.set_speakers(&indices, speaker))
            }
            EditOp::RenameSpeaker { speaker, name } => ok(ed.rename_speaker(speaker, &name)),
            EditOp::Revert { index } => {
                check(index)?;
                ok(ed.revert(index))
            }
            EditOp::Split { index, offset } => {
                check(index)?;
                ok(ed.split(index, offset))
            }
            EditOp::MergeNext { index } => ok(ed.merge_next(index)),
            EditOp::MergeRuns { indices } => ok(ed.merge_runs(&indices)),
            EditOp::DeleteMany { indices, ranges } => ok(ed.delete_many(&indices, &ranges)),
            EditOp::DeleteCut { indices, margin } => {
                let margin =
                    if margin.is_finite() { margin.clamp(0.0, 2.0) } else { DEFAULT_CUT_MARGIN };
                let ranges: Vec<(f64, f64)> = if self.can_cut() {
                    let mut picked: Vec<usize> = indices
                        .iter()
                        .filter(|&&i| (0..n as i64).contains(&i))
                        .map(|&i| i as usize)
                        .collect();
                    picked.sort_unstable();
                    picked.dedup();
                    picked.into_iter().filter_map(|i| self.cut_range(i, margin)).collect()
                } else {
                    Vec::new()
                };
                ok(self.editor.delete_many(&indices, &ranges))
            }
            EditOp::MergeSpeakers { sources, target } => ok(ed.merge_speakers(&sources, target)),
            EditOp::RenumberSpeakers => ok(ed.renumber_speakers()),
            EditOp::Reassign { mapping } => ok(ed.reassign(mapping)),
            EditOp::ApplyPlan { kind, value } => {
                let plan = self.speaker_plan(&kind, value);
                ok(self.editor.reassign(plan.mapping))
            }
            EditOp::Replace { find, replace, match_case, indices } => {
                let targets: Vec<usize> = match indices {
                    Some(list) => {
                        list.iter().try_for_each(|&i| check(i))?;
                        list
                    }
                    None => (0..n).collect(),
                };
                let changes: Vec<(usize, String)> = targets
                    .into_iter()
                    .filter_map(|i| {
                        let text = &ed.cue(i).text;
                        let out = replace_text(text, &find, &replace, match_case);
                        (out != *text).then_some((i, out))
                    })
                    .collect();
                let replaced = changes.len();
                OpOutcome { ok: ed.set_texts(&changes), replaced, ..OpOutcome::default() }
            }
            EditOp::Undo => self.undo(),
            EditOp::Redo => self.redo(),
            EditOp::SetManual { edits } => {
                if !self.change_manual(manual_from_rows(&edits)) {
                    return Ok(OpOutcome::default());
                }
                self.after_manual(None)
            }
        })
    }

    /// 話者の整理の計画（Python 版 `_spk_small`・`_spk_sandwiched` の、確認の前まで）。
    pub fn speaker_plan(&self, kind: &str, value: f64) -> SpeakerPlan {
        let cues = self.editor.cues();
        let plan = if kind == "small" {
            plan_small_speakers(&cues, value)
        } else {
            plan_sandwiched(&cues, value as i64)
        };
        SpeakerPlan {
            before: self.editor.speakers().len(),
            after: count_after(&cues, &plan),
            mapping: plan.into_iter().map(|(i, sp)| (i as i64, Some(sp))).collect(),
        }
    }

    // ── 保存（Python 版 `SaveService`） ──

    /// 保存する。req.path があれば、名前を付けて保存。now は、セッションに書く日時（ISO 形式・秒まで）。
    pub fn save(&mut self, req: &SaveRequest, now: &str) -> Result<SaveOutcome, String> {
        if self.editor.is_empty() {
            return Err("no subtitles".into());
        }
        let (plan, targets, as_new) = match &req.path {
            None => {
                if self.paths.is_empty() {
                    let stem = if self.stem.is_empty() { "subtitles" } else { &self.stem };
                    return Ok(SaveOutcome::NeedsPath { suggested: format!("{stem}.srt") });
                }
                let plan = self.plan_cuts(true, "")?;
                (plan, self.paths.iter().map(|(_, p)| p.clone()).collect::<Vec<_>>(), false)
            }
            Some(path) => {
                let p = PathBuf::from(path);
                let stem =
                    p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                let suffix = Path::new(&self.timeline.path)
                    .extension()
                    .map(|e| format!(".{}", e.to_string_lossy()))
                    .unwrap_or_default();
                let plan = self.plan_cuts(false, &format!("{stem}_snipsynced{suffix}"))?;
                (plan, vec![p], true)
            }
        };
        if let Some(plan) = &plan
            && !req.confirm_cuts
        {
            return Ok(SaveOutcome::Confirm {
                count: plan.count,
                saved: plan.saved,
                name: plan.name.clone(),
                overwrite: plan.overwrite,
            });
        }
        let cues = plan.as_ref().map_or_else(|| self.editor.cues(), |p| p.editor.cues());
        let names =
            plan.as_ref().map_or_else(|| self.editor.names(), |p| p.editor.names()).to_map();
        let mut written = Vec::new();
        for path in &targets {
            let title =
                path.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
            let opts = self.render_opts(req.view, req.line_chars, &req.lang, &title, &names);
            let text = render(&cues, format_for_path(&path.to_string_lossy()), &opts)
                .map_err(|e| e.to_string())?;
            write_text(path, &text).map_err(|e| format!("{}: {e}", file_name(path)))?;
            written.push(file_name(path));
        }
        let need_rewrite = plan.is_some() || self.needs_rewrite();
        if as_new && let Some(p) = targets.first() {
            self.paths = vec![(format_for_path(&p.to_string_lossy()).to_string(), p.clone())];
            self.stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        }
        let cuts_applied = plan.is_some();
        if let Some(plan) = plan {
            self.commit_cuts(plan);
        }
        self.editor.mark_saved();
        self.pending = false;
        self.retimed = false;
        let placement = self.placement(&written);
        self.rewrite = None;
        if need_rewrite && self.can_cut() {
            self.plan_rewrite(as_new.then(|| targets[0].as_path()));
        }
        let session_error = self.write_session(now).err();
        Ok(SaveOutcome::Saved {
            written,
            placement,
            needs_rewrite: need_rewrite && self.can_cut(),
            session_error,
            cuts_applied,
        })
    }

    /// 保存した中に .srt があれば、それを編集ソフトのタイムラインのどこへ置くか（Python 版 `_log_placement`）。
    fn placement(&mut self, written: &[String]) -> Option<(String, f64)> {
        if self.editor.is_empty() || !written.iter().any(|n| n.to_lowercase().ends_with(".srt")) {
            return None;
        }
        let first = self.editor.cues().iter().map(|c| c.start).fold(f64::INFINITY, f64::min);
        let tb = self.timeline.tb;
        if self.placement_logged == Some((first, tb)) {
            return None; // 同じ案内を、続けて出さない
        }
        self.placement_logged = Some((first, tb));
        Some((timecode(first, (tb != 0.0).then_some(tb)), first))
    }

    /// 編集の続きを残すファイル（出力のそばの .snipsync.json。Python 版 `SubtitleDoc.write_session`）。
    pub fn write_session(&self, now: &str) -> Result<PathBuf, String> {
        let base = self
            .paths
            .iter()
            .find(|(k, _)| k == "srt")
            .or_else(|| self.paths.first())
            .map(|(_, p)| p.clone())
            .ok_or("no destination")?;
        let path = session_path(&base);
        let s = Session {
            title: self.stem.clone(),
            source: self.source.clone(),
            settings: self.settings.clone(),
            editor: self.editor.export_state(),
            saved_at: String::new(),
            timeline: self.timeline.to_dict(),
        };
        let text = session::write_session(&s, now);
        let tmp = path.with_file_name(format!("{}.part", file_name(&path)));
        let result =
            std::fs::write(&tmp, text.as_bytes()).and_then(|()| std::fs::rename(&tmp, &path));
        if result.is_err() {
            let _ = std::fs::remove_file(&tmp);
        }
        result.map(|()| path).map_err(|e| e.to_string())
    }
}

/// 問い合わせ用の、履歴の番号の写し。
struct HistoryProbe {
    undo_tick: u64,
    redo_tick: u64,
    manual_undo_top: u64,
    manual_redo: Vec<u64>,
}

impl HistoryProbe {
    fn redo_tops(&mut self) -> (u64, u64) {
        let latest = self.undo_tick.max(self.manual_undo_top);
        if self.manual_redo.last().is_some_and(|t| *t < latest) {
            self.manual_redo.clear();
        }
        let e = if self.redo_tick == 0 { u64::MAX } else { self.redo_tick };
        (e, self.manual_redo.last().copied().unwrap_or(u64::MAX))
    }
}

/// Python 版 `timemap.manual_retime`: 自動の判定だけの区間（base_chunks）に edits を重ねた、新しい区間と、
/// 付け直しの古い・新しい時間軸。区間が変わらないとき・情報が足りないときは None。
fn manual_retime(tl: &Timeline, edits: &[ManualEdit]) -> Option<(Vec<Chunk>, TimeMap, TimeMap)> {
    if tl.base_chunks.is_empty() || tl.chunks.is_empty() || tl.tb == 0.0 {
        return None;
    }
    let new_chunks = apply_manual_edits(&tl.base_chunks, tl.tb, edits);
    if new_chunks == tl.chunks {
        return None;
    }
    let old = TimeMap::new(&tl.chunks, tl.tb);
    let new = TimeMap::new(&new_chunks, tl.tb);
    Some((new_chunks, old, new))
}

/// `名前.srt` → `名前.snipsync.json`（Python 版 `session.session_path`）。
pub fn session_path(output: &Path) -> PathBuf {
    let stem = output.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    output.with_file_name(format!("{stem}{SESSION_SUFFIX}"))
}

/// Python 版 `Path.write_text(text, encoding="utf-8")` と同じ中身（Windows では改行を CRLF にして書く）。
fn write_text(path: &Path, text: &str) -> std::io::Result<()> {
    let body = if cfg!(windows) { text.replace('\n', "\r\n") } else { text.to_string() };
    std::fs::write(path, body)
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn set_path(paths: &mut Vec<(String, PathBuf)>, fmt: &str, p: PathBuf) {
    match paths.iter_mut().find(|(k, _)| k == fmt) {
        Some(slot) => slot.1 = p,
        None => paths.push((fmt.to_string(), p)),
    }
}

/// serde の JSON（画面から来た設定）を、セッションに書く形へ。オブジェクトでなければ空。
pub fn json_to_dict(v: &serde_json::Value) -> Dict {
    if !v.is_object() {
        return Dict::new();
    }
    match pyjson::loads(&v.to_string()) {
        Ok(Value::Dict(d)) => d,
        _ => Dict::new(),
    }
}

/// text の中の find を、すべて replace にする。match_case が偽なら、大文字・小文字を区別しない（Unicode の小文字にそろえて比べる）。
pub fn replace_text(text: &str, find: &str, replace: &str, match_case: bool) -> String {
    if find.is_empty() {
        return text.to_string();
    }
    if match_case {
        return text.replace(find, replace);
    }
    let needle: Vec<char> = find.chars().flat_map(char::to_lowercase).collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        match match_len(&text[i..], &needle) {
            Some(len) => {
                out.push_str(replace);
                i += len;
            }
            None => {
                let ch = text[i..].chars().next().unwrap_or_default();
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }
    out
}

/// hay の先頭が needle（小文字にしたもの）と一致すれば、一致した長さ（バイト）。文字の途中で終わる一致は、一致にしない。
fn match_len(hay: &str, needle: &[char]) -> Option<usize> {
    let mut k = 0;
    for (pos, ch) in hay.char_indices() {
        for low in ch.to_lowercase() {
            if needle.get(k) != Some(&low) {
                return None;
            }
            k += 1;
        }
        if k == needle.len() {
            return Some(pos + ch.len_utf8());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cue(start: f64, end: f64, text: &str, speaker: Option<i64>) -> CueIn {
        CueIn { start, end, text: text.into(), speaker }
    }

    fn input() -> ReviewInput {
        serde_json::from_value(serde_json::json!({
            "source": "C:/v/a.mp4", "title": "a", "export": "resolve",
            "cues": [], "chunks": [], "chunksTb": 0.0
        }))
        .unwrap()
    }

    #[test]
    fn replace_is_case_insensitive_unless_asked() {
        assert_eq!(replace_text("Apple apple APPLE", "apple", "x", false), "x x x");
        assert_eq!(replace_text("Apple apple APPLE", "apple", "x", true), "Apple x APPLE");
        assert_eq!(replace_text("東京とトウキョウ", "東京", "大阪", false), "大阪とトウキョウ");
        assert_eq!(replace_text("abc", "", "x", false), "abc");
        // 小文字にすると 2 文字になる İ（i + 結合点）の途中では、一致にしない
        assert_eq!(replace_text("İx", "i", "y", false), "İx");
    }

    #[test]
    fn replace_is_one_undo_step() {
        let mut inp = input();
        inp.cues = vec![
            cue(0.0, 1.0, "Tokyo", None),
            cue(1.0, 2.0, "tokyo tower", None),
            cue(2.0, 3.0, "Osaka", None),
        ];
        let mut doc = ReviewDoc::from_input(&inp).unwrap();
        let out = doc
            .apply(EditOp::Replace {
                find: "tokyo".into(),
                replace: "Kyoto".into(),
                match_case: false,
                indices: None,
            })
            .unwrap();
        assert_eq!(out.replaced, 2);
        assert!(out.ok);
        let texts: Vec<String> = doc.editor.cues().into_iter().map(|c| c.text).collect();
        assert_eq!(texts, ["Kyoto", "Kyoto tower", "Osaka"]);
        assert!(doc.apply(EditOp::Undo).unwrap().ok);
        let texts: Vec<String> = doc.editor.cues().into_iter().map(|c| c.text).collect();
        assert_eq!(texts, ["Tokyo", "tokyo tower", "Osaka"]);
        assert!(!doc.view().can_undo);
    }

    #[test]
    fn out_of_range_index_is_an_error_not_a_panic() {
        let mut inp = input();
        inp.cues = vec![cue(0.0, 1.0, "a", None)];
        let mut doc = ReviewDoc::from_input(&inp).unwrap();
        assert!(doc.apply(EditOp::SetText { index: 3, text: "x".into() }).is_err());
        assert!(doc.apply(EditOp::Split { index: 1, offset: 0 }).is_err());
        assert_eq!(doc.editor.len(), 1);
    }

    #[test]
    fn manual_rows_round_trip_drops_unknown_actions() {
        let rows: Vec<ManualRow> = vec![
            (3.0, 4.0, "speed".into(), 8.0),
            (1.0, 2.0, "cut".into(), 8.0),
            (5.0, 6.0, "zap".into(), 1.0),
        ];
        let edits = manual_from_rows(&rows);
        assert_eq!(
            manual_rows(&edits),
            vec![(1.0, 2.0, "cut".to_string(), 8.0), (3.0, 4.0, "speed".to_string(), 8.0)]
        );
    }

    /// 10 秒（tb = 10）を全部残したタイムラインと、字幕 3 つ。保存先は dir の a.srt（まだ書いていない）。
    fn timeline_input(dir: &Path) -> ReviewInput {
        let mut inp = input();
        inp.cues = vec![
            cue(1.0, 2.0, "a", Some(0)),
            cue(3.0, 4.0, "b", Some(1)),
            cue(6.0, 7.0, "c", Some(0)),
        ];
        inp.chunks = vec![(0, 100, 1.0)];
        inp.base_chunks = vec![(0, 100, 1.0)];
        inp.chunks_tb = 10.0;
        inp.timeline_path = Some(dir.join("a.fcpxml").to_string_lossy().into_owned());
        inp.pending_paths = Some(PendingPathsIn {
            srt: dir.join("a.srt").to_string_lossy().into_owned(),
            txt: None,
            md: None,
        });
        inp
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("snipsync-review-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn texts(doc: &ReviewDoc) -> Vec<String> {
        doc.editor.cues().into_iter().map(|c| c.text).collect()
    }

    fn cut(a: f64, b: f64) -> ManualRow {
        (a, b, "cut".into(), DEFAULT_SPEED)
    }

    #[test]
    fn manual_cuts_and_subtitle_edits_share_one_undo_stream() {
        let dir = temp_dir("undo");
        let mut doc = ReviewDoc::from_input(&timeline_input(&dir)).unwrap();
        assert!(!doc.unsaved() || doc.pending);
        // 手動のカット（2.5〜5 秒）: 字幕 b は飲まれて隠れる
        let out = doc.apply(EditOp::SetManual { edits: vec![cut(2.5, 5.0)] }).unwrap();
        assert!(out.ok && out.retimed);
        assert_eq!(out.dropped, 1);
        assert_eq!(texts(&doc), ["a", "c"]);
        assert_eq!(doc.view().regions.iter().filter(|r| r.2 == "cut").count(), 1);
        // そのあと字幕を直す
        doc.apply(EditOp::SetText { index: 0, text: "A".into() }).unwrap();
        doc.apply(EditOp::EndTyping).unwrap();
        // 元に戻す: 新しい方（字幕）から
        assert_eq!(doc.apply(EditOp::Undo).unwrap().history, Some("subs"));
        assert_eq!(texts(&doc), ["a", "c"]);
        let out = doc.apply(EditOp::Undo).unwrap();
        assert_eq!(out.history, Some("manual"));
        assert_eq!(texts(&doc), ["a", "b", "c"], "カットを戻すと、隠れた字幕も戻る");
        assert!(doc.view().manual.is_empty());
        assert!(!doc.view().can_undo);
        // やり直す: 手動のカットを戻すと時間軸が変わるので、字幕の編集の履歴は消える（Python 版と同じ）。やり直せるのは手動だけ
        assert!(doc.view().can_redo);
        assert_eq!(doc.apply(EditOp::Redo).unwrap().history, Some("manual"));
        assert_eq!(texts(&doc), ["a", "c"]);
        assert!(!doc.view().can_redo);
        // 戻したあとに字幕を直したら、手動のやり直しは消える
        assert_eq!(doc.apply(EditOp::Undo).unwrap().history, Some("manual"));
        assert!(doc.view().can_redo);
        doc.apply(EditOp::SetText { index: 2, text: "C".into() }).unwrap();
        assert!(!doc.view().can_redo);
        assert_eq!(doc.apply(EditOp::Redo).unwrap(), OpOutcome::default());
        assert_eq!(texts(&doc), ["a", "b", "C"]);
    }

    #[test]
    fn manual_edits_are_refused_for_media_export() {
        let dir = temp_dir("media");
        let mut inp = timeline_input(&dir);
        inp.export = "media".into();
        let mut doc = ReviewDoc::from_input(&inp).unwrap();
        let out = doc.apply(EditOp::SetManual { edits: vec![cut(2.5, 5.0)] }).unwrap();
        assert_eq!(out.reason, Some("ed_manual_media"));
        assert_eq!(texts(&doc), ["a", "b", "c"]);
    }

    #[test]
    fn save_writes_subtitles_and_a_session_that_opens_again() {
        let dir = temp_dir("save");
        let mut doc = ReviewDoc::from_input(&timeline_input(&dir)).unwrap();
        doc.apply(EditOp::SetManual { edits: vec![cut(2.5, 5.0)] }).unwrap();
        doc.apply(EditOp::RenameSpeaker { speaker: 0, name: "Ren".into() }).unwrap();
        assert!(doc.view().unsaved);
        let req = SaveRequest {
            path: None,
            confirm_cuts: false,
            view: ViewOpts { timestamps: true, reading: false, speaker_names: true },
            line_chars: 0,
            lang: "ja".into(),
        };
        let SaveOutcome::Saved { written, placement, needs_rewrite, session_error, cuts_applied } =
            doc.save(&req, "2026-12-11T10:00:00").unwrap()
        else {
            panic!("保存できなかった")
        };
        assert_eq!(written, ["a.srt"]);
        assert!(placement.is_some());
        assert!(needs_rewrite, "手動の区間を変えたので、タイムラインの書き直しが要る");
        assert_eq!(session_error, None);
        assert!(!cuts_applied);
        assert!(!doc.view().unsaved);
        let srt = std::fs::read_to_string(dir.join("a.srt")).unwrap();
        assert!(srt.starts_with("1"));
        assert!(srt.contains("Ren"));
        if cfg!(windows) {
            assert!(srt.contains("\r\n") && !srt.replace("\r\n", "").contains('\n'), "CRLF で書く");
        }
        // 開き直す: 字幕・話者名・手動の区間・書き直しの印が戻る
        let session = dir.join("a.snipsync.json");
        let back = ReviewDoc::from_session(&session, &std::fs::read(&session).unwrap()).unwrap();
        assert_eq!(texts(&back), ["a", "c"]);
        assert_eq!(back.view().names, vec![(0, "Ren".to_string())]);
        assert_eq!(back.view().manual, vec![cut(2.5, 5.0)]);
        assert_eq!(back.timeline.export_pending, Some(true));
        assert_eq!(back.timeline.path, dir.join("a.fcpxml").to_string_lossy());
        assert!(!back.view().unsaved);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deleting_with_cut_asks_before_saving_and_then_moves_the_cut_to_manual() {
        let dir = temp_dir("cut");
        let mut doc = ReviewDoc::from_input(&timeline_input(&dir)).unwrap();
        doc.apply(EditOp::DeleteCut { indices: vec![1], margin: 0.1 }).unwrap();
        assert_eq!(texts(&doc), ["a", "c"]);
        assert_eq!(doc.view().cuts, vec![(2.9, 4.1)]);
        let mut req = SaveRequest {
            path: None,
            confirm_cuts: false,
            view: ViewOpts { timestamps: false, reading: false, speaker_names: false },
            line_chars: 0,
            lang: "en".into(),
        };
        let SaveOutcome::Confirm { count, saved, name, overwrite } = doc.save(&req, "t").unwrap()
        else {
            panic!("先に確かめる")
        };
        assert_eq!((count, overwrite, name.as_str()), (1, true, "a.fcpxml"));
        assert!((saved - 1.2).abs() < 0.11, "{saved}");
        assert!(!dir.join("a.srt").exists(), "確かめる前は、書かない");
        req.confirm_cuts = true;
        let SaveOutcome::Saved { cuts_applied, needs_rewrite, .. } = doc.save(&req, "t").unwrap()
        else {
            panic!()
        };
        assert!(cuts_applied && needs_rewrite);
        assert!(doc.view().cuts.is_empty());
        assert_eq!(doc.view().manual.len(), 1);
        // 字幕は、カットのあとの時刻へ（c は 6 秒 → 約 4.8 秒）
        let c = doc.editor.cue(1);
        assert!((c.start - 4.8).abs() < 0.11, "{}", c.start);
        let _ = std::fs::remove_dir_all(&dir);
    }

    fn save_req(path: Option<&Path>) -> SaveRequest {
        SaveRequest {
            path: path.map(|p| p.to_string_lossy().into_owned()),
            confirm_cuts: true,
            view: ViewOpts { timestamps: false, reading: false, speaker_names: false },
            line_chars: 0,
            lang: "ja".into(),
        }
    }

    fn session_pending(path: &Path) -> Option<bool> {
        let back = ReviewDoc::from_session(path, &std::fs::read(path).unwrap()).unwrap();
        back.timeline.export_pending
    }

    #[test]
    fn saving_after_a_manual_cut_hands_over_a_rewrite_like_python() {
        // Python 版 SaveService._rewrite: 上書きは、いまのタイムラインのフォルダーと、`_snipsynced` を除いた名前の幹
        let dir = temp_dir("rewrite");
        let mut inp = timeline_input(&dir);
        inp.timeline_path = Some(dir.join("a_snipsynced.fcpxml").to_string_lossy().into_owned());
        inp.markers = true;
        let mut doc = ReviewDoc::from_input(&inp).unwrap();
        doc.save(&save_req(None), "t").unwrap();
        assert!(doc.take_rewrite().is_none(), "区間が変わっていなければ、書き直さない");
        doc.apply(EditOp::SetManual { edits: vec![cut(2.5, 5.0)] }).unwrap();
        doc.apply(EditOp::RenameSpeaker { speaker: 0, name: "Ren".into() }).unwrap();
        let SaveOutcome::Saved { needs_rewrite, .. } = doc.save(&save_req(None), "t").unwrap()
        else {
            panic!()
        };
        assert!(needs_rewrite);
        let job = doc.take_rewrite().expect("書き直しの仕事");
        assert!(doc.take_rewrite().is_none(), "仕事は 1 回だけ渡す");
        assert_eq!(job.serial, doc.serial());
        assert_eq!(job.out_dir, dir);
        assert_eq!(job.stem, "a");
        assert_eq!(job.source, "C:/v/a.mp4");
        assert_eq!((job.export.as_str(), job.markers), ("resolve", true));
        assert_eq!(job.chunks, doc.timeline.chunks, "手動のカットを重ねた区間");
        assert_eq!(job.cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["a", "c"]);
        assert_eq!(job.names.get(&0).map(String::as_str), Some("Ren"));
        assert!(job.settings.get("manual").is_some_and(Value::truthy));
        // 書き直しが終わる前に閉じられても、やり直しが要ると分かる
        let session = dir.join("a.snipsync.json");
        assert_eq!(session_pending(&session), Some(true));
        // 終わったら、成否を印に残す（Python 版 done: export_pending = not ok）
        doc.finish_rewrite(false, "t").unwrap();
        assert_eq!(session_pending(&session), Some(true));
        doc.finish_rewrite(true, "t").unwrap();
        // 済んだら false を書く。読むときは True だけを残す（Python 版 session.py の _timeline と同じ）
        assert_eq!(session_pending(&session), None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_as_rewrites_a_new_timeline_next_to_the_new_subtitles() {
        // Python 版: 別名は、保存先のフォルダーと名前の幹で、`<幹>_snipsynced.<タイムラインの拡張子>` を新しく書く
        let dir = temp_dir("rewrite-as");
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        let mut doc = ReviewDoc::from_input(&timeline_input(&dir)).unwrap();
        doc.apply(EditOp::SetManual { edits: vec![cut(2.5, 5.0)] }).unwrap();
        doc.save(&save_req(Some(&other.join("b.srt"))), "t").unwrap();
        let job = doc.take_rewrite().expect("書き直しの仕事");
        assert_eq!((job.out_dir.as_path(), job.stem.as_str()), (other.as_path(), "b"));
        let new_tl = other.join("b_snipsynced.fcpxml").to_string_lossy().into_owned();
        assert_eq!(doc.timeline.path, new_tl);
        let session = other.join("b.snipsync.json");
        let back = ReviewDoc::from_session(&session, &std::fs::read(&session).unwrap()).unwrap();
        assert_eq!(back.timeline.path, new_tl);
        assert_eq!(back.timeline.export_pending, Some(true));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_without_destination_asks_for_a_path() {
        let mut inp = input();
        inp.cues = vec![cue(0.0, 1.0, "a", None)];
        let mut doc = ReviewDoc::from_input(&inp).unwrap();
        let req = SaveRequest {
            path: None,
            confirm_cuts: false,
            view: ViewOpts { timestamps: false, reading: false, speaker_names: false },
            line_chars: 0,
            lang: "en".into(),
        };
        assert_eq!(
            doc.save(&req, "t").unwrap(),
            SaveOutcome::NeedsPath { suggested: "a.srt".into() }
        );
    }

    #[test]
    fn session_path_replaces_the_extension() {
        assert_eq!(
            session_path(Path::new("C:/o/a.b.srt")),
            PathBuf::from("C:/o/a.b.snipsync.json")
        );
    }
}
