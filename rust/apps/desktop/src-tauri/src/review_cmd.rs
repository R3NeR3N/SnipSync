//! 字幕の確認・編集のコマンド（画面の `src/state/review.ts` が呼ぶ）。中身は [`crate::review`]。
//!
//! 字幕は、ファイルごとに id（画面の FileDoc の id）で持つ。編集の操作は、届いた順に当てる（同期のコマンド）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Mutex, MutexGuard, PoisonError};

use serde::Serialize;
use snipsync_core::session::SUFFIX as SESSION_SUFFIX;
use snipsync_core::session::pyjson;
use tauri::{Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::rewrite::RewriteDone;
use crate::run::{RunState, rewrite_job};

use crate::review::{
    EditOp, OpOutcome, ReviewDoc, ReviewInput, ReviewView, SaveOutcome, SaveRequest, SpeakerPlan,
    ViewOpts, session_path,
};

/// 開いている字幕（FileDoc の id → 字幕）。
#[derive(Default)]
pub struct Reviews(Mutex<HashMap<String, ReviewDoc>>);

impl Reviews {
    fn lock(&self) -> MutexGuard<'_, HashMap<String, ReviewDoc>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// 書き直しが終わった。頼んだ字幕（serial が同じもの）が、まだ開いていれば、成否をセッションに残す。
    /// 返すのは、セッションを書けなかった理由。
    fn finish_rewrite(&self, serial: u64, ok: bool) -> Option<String> {
        let mut docs = self.lock();
        let doc = docs.values_mut().find(|d| d.serial() == serial)?;
        doc.finish_rewrite(ok, &now()).err()
    }

    fn with<T>(
        &self,
        id: &str,
        f: impl FnOnce(&mut ReviewDoc) -> Result<T, String>,
    ) -> Result<T, String> {
        let mut docs = self.lock();
        let doc = docs.get_mut(id).ok_or_else(|| format!("no subtitles for {id}"))?;
        f(doc)
    }
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OpResult {
    pub outcome: OpOutcome,
    pub view: ReviewView,
}

/// .snipsync.json・.srt を開いた結果。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    /// 元の動画（セッションに書いてあれば）。
    pub source: String,
    /// 元の動画が、いまもある。
    pub source_exists: bool,
    /// セッションから開いた（.srt なら false）。
    pub session: bool,
    /// そのときの設定（セッションの settings。.srt なら空）。
    pub settings: serde_json::Value,
    pub view: ReviewView,
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()
}

/// 処理の結果から、字幕の確認を始める（同じ id の字幕は置き換える）。字幕が無ければ None。
#[tauri::command]
pub fn review_load(
    id: String,
    input: ReviewInput,
    reviews: State<'_, Reviews>,
) -> Option<ReviewView> {
    let doc = ReviewDoc::from_input(&input)?;
    let view = doc.view();
    reviews.lock().insert(id, doc);
    Some(view)
}

/// 字幕の欄の操作を 1 つ当てる（字幕の編集・元に戻す・やり直す・手動のカット・倍速）。
#[tauri::command]
pub fn review_op(id: String, op: EditOp, reviews: State<'_, Reviews>) -> Result<OpResult, String> {
    reviews.with(&id, |doc| {
        let outcome = doc.apply(op)?;
        Ok(OpResult { outcome, view: doc.view() })
    })
}

#[tauri::command]
pub fn review_view(id: String, reviews: State<'_, Reviews>) -> Result<ReviewView, String> {
    reviews.with(&id, |doc| Ok(doc.view()))
}

/// 書き出す字幕の文字列（プレビュー・コピー）。fmt は "srt" / "txt" / "md"。
#[tauri::command]
pub fn review_render(
    id: String,
    fmt: String,
    view: ViewOpts,
    line_chars: i64,
    lang: String,
    reviews: State<'_, Reviews>,
) -> Result<String, String> {
    reviews.with(&id, |doc| doc.render(&fmt, view, line_chars, &lang))
}

/// 話者の整理の計画（確認の窓に出す）。当てるのは `review_op` の apply_plan。
#[tauri::command]
pub fn review_speaker_plan(
    id: String,
    kind: String,
    value: f64,
    reviews: State<'_, Reviews>,
) -> Result<SpeakerPlan, String> {
    reviews.with(&id, |doc| Ok(doc.speaker_plan(&kind, value)))
}

/// 保存（字幕のファイルと、編集の続き .snipsync.json）。
#[tauri::command]
pub fn review_save(
    id: String,
    req: SaveRequest,
    reviews: State<'_, Reviews>,
) -> Result<SaveOutcome, String> {
    reviews.with(&id, |doc| doc.save(&req, &now()))
}

/// 保存が頼んだ、タイムラインの書き直し（Python 版 `SaveService._rewrite`）。頼まれていなければ None。
/// 処理の途中なら、終わってから始める。書き直しの間は、処理を始めない（`start_run` が busy_running を返す）。
#[tauri::command]
pub async fn review_rewrite(
    app: tauri::AppHandle,
    id: String,
    lang: String,
) -> Result<Option<RewriteDone>, String> {
    let Some(job) = app.state::<Reviews>().with(&id, |doc| Ok(doc.take_rewrite()))? else {
        return Ok(None);
    };
    let serial = job.serial;
    app.state::<RunState>().rewriting.fetch_add(1, Ordering::SeqCst);
    let thread_app = app.clone();
    let done =
        tauri::async_runtime::spawn_blocking(move || rewrite_job(&thread_app, &job, &lang)).await;
    app.state::<RunState>().rewriting.fetch_sub(1, Ordering::SeqCst);
    let done = done.map_err(|e| e.to_string())?;
    let session_error = app.state::<Reviews>().finish_rewrite(serial, done.ok);
    Ok(Some(RewriteDone { ok: done.ok, detail: done.detail, session_error }))
}

/// 名前を付けて保存の宛先を選ぶ窓。取り消したら None。
#[tauri::command]
pub async fn review_pick_save(app: tauri::AppHandle, suggested: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_file_name(&suggested)
            .add_filter("SRT", &["srt"])
            .add_filter("Text", &["txt"])
            .add_filter("Markdown", &["md"])
            .blocking_save_file()
    })
    .await
    .ok()
    .flatten()
    .and_then(|f| f.into_path().ok())
    .map(|p| p.to_string_lossy().into_owned())
}

/// 字幕を開く窓（.snipsync.json・.srt）。取り消したら None。
#[tauri::command]
pub async fn review_pick_open(app: tauri::AppHandle) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().add_filter("SnipSync / SRT", &["json", "srt"]).blocking_pick_file()
    })
    .await
    .ok()
    .flatten()
    .and_then(|f| f.into_path().ok())
    .map(|p| p.to_string_lossy().into_owned())
}

/// 編集の続き（.snipsync.json）か .srt を開く（Python 版 `MainWindow.open_subtitle_path`）。
#[tauri::command]
pub fn review_open(
    id: String,
    path: String,
    reviews: State<'_, Reviews>,
) -> Result<Opened, String> {
    let p = PathBuf::from(&path);
    let doc = open_file(&p)?;
    let settings = serde_json::from_str(&pyjson::dumps(&pyjson::Value::Dict(doc.settings.clone())))
        .map_err(|e| e.to_string())?;
    let opened = Opened {
        source: doc.source.clone(),
        source_exists: !doc.source.is_empty() && Path::new(&doc.source).is_file(),
        session: is_session(&p),
        settings,
        view: doc.view(),
    };
    reviews.lock().insert(id, doc);
    Ok(opened)
}

fn is_session(p: &Path) -> bool {
    p.to_string_lossy().to_lowercase().ends_with(SESSION_SUFFIX)
}

/// .srt の隣に、同じ名前の編集の続き（.snipsync.json）があれば、そのパス（Python 版 `SubtitleDoc.sibling_session`）。
#[tauri::command]
pub fn review_sibling(path: String) -> Option<String> {
    let p = Path::new(&path);
    if is_session(p) {
        return None;
    }
    let s = session_path(p);
    s.is_file().then(|| s.to_string_lossy().into_owned())
}

/// 字幕の持ち主（画面の FileDoc の id）を付け替える（開いた字幕を、元の動画の欄へ移すとき）。
#[tauri::command]
pub fn review_rekey(from: String, to: String, reviews: State<'_, Reviews>) {
    let mut docs = reviews.lock();
    if let Some(doc) = docs.remove(&from) {
        docs.insert(to, doc);
    }
}

pub fn open_file(p: &Path) -> Result<ReviewDoc, String> {
    let bytes = std::fs::read(p).map_err(|e| e.to_string())?;
    if is_session(p) {
        return ReviewDoc::from_session(p, &bytes);
    }
    let text = String::from_utf8(bytes).map_err(|e| e.to_string())?;
    Ok(ReviewDoc::from_srt(p, &text))
}

#[tauri::command]
pub fn review_close(id: String, reviews: State<'_, Reviews>) {
    reviews.lock().remove(&id);
}
