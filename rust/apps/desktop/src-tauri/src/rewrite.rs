//! 字幕を保存したあとの、タイムラインの書き直し（Python 版 `gui/export.py` の `rewrite_timeline` と
//! `add_speaker_markers`）。手動のカット・倍速を重ねた区間で、auto-editor にもう一度タイムラインを書かせ、
//! 話者交代のマーカーを、保存した字幕から入れ直す。
//!
//! 仕事は、保存のときに [`crate::review::ReviewDoc`] が作る（[`RewriteJob`]）。背景で走らせるのは
//! [`crate::review_cmd::review_rewrite`]。処理（run_pipeline）は引数で受け取る（テストでは偽物を渡す）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};

use serde::Serialize;
use snipsync_core::nle::{
    Mark, add_markers, marker_edl, merge_head_marker, resolve_marks, speaker_turn_markers,
    subtitle_head_marker,
};
use snipsync_core::session::pyjson::{Dict, Value};
use snipsync_core::{Chunk, Cue};
use snipsync_pipeline::params::{CutMode, Export, PipelineParams, PipelineResult};

use crate::i18n;
use crate::review::{manual_from_value, number};

/// 書き直しの仕事（Python 版 `SaveService._rewrite` が背景へ渡すもの）。
#[derive(Clone, Debug, PartialEq)]
pub struct RewriteJob {
    /// 頼んだ字幕の番号（終わったとき、同じ字幕にだけ結果を書く）。
    pub serial: u64,
    /// 元の動画。
    pub source: String,
    /// 書き出し先の編集ソフト（"resolve" など）。
    pub export: String,
    /// マーカーを入れる。
    pub markers: bool,
    /// 書き直す前のタイムラインの区間（書き直した結果と比べる）。
    pub chunks: Vec<Chunk>,
    /// そのときの設定（手動の区間 "manual" を含む）。
    pub settings: Dict,
    /// タイムラインを書くフォルダー。
    pub out_dir: PathBuf,
    /// タイムラインの名前の幹（`<幹>_snipsynced.<拡張子>` になる）。
    pub stem: String,
    /// 保存した字幕（話者交代のマーカーに使う）。
    pub cues: Vec<Cue>,
    /// 話者の名前。
    pub names: HashMap<i64, String>,
}

/// 書き直しの結果。detail は、成功ならタイムラインの名前、失敗なら理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rewritten {
    pub ok: bool,
    pub detail: String,
}

/// 画面へ返す結果（`review_rewrite`）。session_error は、終わったあとの .snipsync.json を書けなかった理由。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct RewriteDone {
    pub ok: bool,
    pub detail: String,
    pub session_error: Option<String>,
}

fn setting(settings: &Dict, key: &str, default: f64) -> f64 {
    settings.get(key).and_then(number).unwrap_or(default)
}

/// Python 版 `rewrite_timeline` の PipelineParams（字幕は作らない・区間を結果に入れる・句読点は補わない）。
pub fn rewrite_params(job: &RewriteJob, lang: &str) -> PipelineParams {
    let s = &job.settings;
    let export = Export::from_key(&job.export).unwrap_or(Export::Resolve);
    let mut p = PipelineParams::new(
        setting(s, "margin", 0.2),
        setting(s, "threshold", 4.0),
        export,
        false,
        "small",
    );
    let text = |key: &str| match s.get(key) {
        Some(Value::Str(v)) => v.as_str(),
        _ => "",
    };
    p.cut_mode = if text("cut_mode") == "vad" { CutMode::Vad } else { CutMode::Threshold };
    p.silent_speed = (text("silence") == "speed").then(|| setting(s, "speed", 8.0));
    p.markers = job.markers;
    p.keep_chunks = true;
    p.punctuate = false;
    p.manual_edits = manual_from_value(s.get("manual"));
    p.out_stem = Some(job.stem.clone());
    p.ui_lang = lang.to_string();
    p
}

/// タイムラインを、設定の手動の区間で書き直す（呼んだスレッドで、最後まで行う）。
/// run は処理の本体（元の動画, 出力先, 設定）。Err は、処理を始められなかった理由（auto-editor の取得など）。
pub fn rewrite_timeline(
    job: &RewriteJob,
    lang: &str,
    log: &dyn Fn(&str, &str),
    run: impl FnOnce(&Path, &Path, &PipelineParams) -> Result<PipelineResult, String>,
) -> Rewritten {
    let tr = |key: &str| i18n::t(lang, key, &[]);
    let source = Path::new(&job.source);
    if job.source.is_empty() || !source.exists() {
        return Rewritten { ok: false, detail: tr("ed_reexport_nosource") };
    }
    let params = rewrite_params(job, lang);
    let source = std::path::absolute(source).unwrap_or_else(|_| source.to_path_buf());
    let result = match run(&source, &job.out_dir, &params) {
        Ok(r) => r,
        Err(e) => return Rewritten { ok: false, detail: e },
    };
    if !result.ok {
        return Rewritten { ok: false, detail: tr("ed_reexport_failed_run") };
    }
    if params.markers {
        // 話者交代のマーカーを、いまの字幕で足す
        add_speaker_markers(&result, &job.cues, &job.names, lang, log);
    }
    if !job.chunks.is_empty() && result.chunks != job.chunks {
        log(&tr("log_reexport_mismatch"), "warn");
    }
    let detail = result
        .timeline_path
        .as_deref()
        .and_then(Path::file_name)
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    Rewritten { ok: true, detail }
}

/// 保存した字幕から、話者交代のマーカーをタイムラインへ入れる（Python 版 `gui/export.py` の
/// `add_speaker_markers`。saved=True のとき）。入れた話者交代の数を返す。
pub fn add_speaker_markers(
    result: &PipelineResult,
    cues: &[Cue],
    names: &HashMap<i64, String>,
    lang: &str,
    log: &dyn Fn(&str, &str),
) -> usize {
    let speaker = speaker_turn_markers(cues, lang, Some(names));
    let head = subtitle_head_marker(cues, &i18n::t(lang, "marker_srt_head", &[]));
    let Some(timeline) = result.timeline_path.as_deref() else { return 0 };
    let count = if let Some(edl) = &result.marker_edl_path {
        // Resolve: マーカーは EDL。カット点に、話者交代を足して、書き直す
        let title = edl.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
        let marks = resolve_marks(&result.marker_cuts, &speaker, &head);
        let written = write_marker_edl(edl, timeline, &marks, &title);
        if written > 0 { speaker.len() } else { 0 }
    } else {
        let pairs: Vec<(f64, String)> = merge_head_marker(&speaker, &head, None)
            .into_iter()
            .map(|m| (m.time, m.name))
            .collect();
        let added = std::fs::read_to_string(timeline)
            .ok()
            .map(|xml| add_markers(&xml, &pairs))
            .filter(|a| a.count > 0)
            .and_then(|a| a.xml.map(|new| write_text(timeline, &new).is_ok()));
        if added == Some(true) { speaker.len() } else { 0 }
    };
    if count > 0 {
        log(&i18n::t(lang, "log_markers_speaker_added", &[count.into()]), "success");
    }
    count
}

/// Python 版 `markers.write_marker_edl`。書いた件数（読めない・書けないときは 0。Python 版の呼び出し側も 0 にする）。
fn write_marker_edl(edl: &Path, timeline: &Path, marks: &[Mark], title: &str) -> usize {
    let Ok(xml) = std::fs::read_to_string(timeline) else { return 0 };
    match marker_edl(&xml, marks, title) {
        Ok(Some(text)) if std::fs::write(edl, &text).is_ok() => marks.len(),
        _ => 0,
    }
}

/// Python 版 ElementTree の `tree.write(path, encoding="utf-8")`（Windows では改行を CRLF にして書く）。
fn write_text(path: &Path, text: &str) -> std::io::Result<()> {
    let body = if cfg!(windows) { text.replace('\n', "\r\n") } else { text.to_string() };
    std::fs::write(path, body)
}
