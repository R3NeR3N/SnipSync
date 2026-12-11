//! 一括処理（Python 版 `gui/runner.py` の `RunController._work`）。選んだファイルを、上から順に、別のスレッドで
//! `snipsync_pipeline::run::run_pipeline` に通す。ログ・進み具合・ファイルごとの結果は、出来事（イベント）で画面へ流す。
//!
//! 出来事（payload は camelCase）:
//! - `run:log` … `{ text, tag }`（tag は "" / info / muted / success / warn / error）
//! - `run:progress` … `{ kind, done, total, text }`。kind: model（AI モデルの取得。バイト）/ load（読み込み）/
//!   transcribe（文字起こし。秒）/ tool（auto-editor の取得。text に文言）。done が null なら、その段階の終わり。
//! - `run:state` … `{ index, total }`（何件目か）
//! - `run:file` … `{ id, status, result, outDir }`（status: processing / queued / failed / idle / review / saved）
//! - `run:done` … `{ finished, total, error }`
//!
//! 始める前の確かめ（処理中・ファイルが無い・見つからない）は `start_run` が文言のキーで返す。
//! 「処理を開始します」のログは、背景のログより前に並ぶよう `start_run` が出す。「停止を受け付けました」
//! 「終わりました」のログは、画面の側（`src/state/run.ts`）が出す（Python 版も、画面のスレッドで出している）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use snipsync_autoeditor::LogLevel;
use snipsync_autoeditor::aebin::get_auto_editor_path;
use snipsync_core::timemap::TimeMap;
use snipsync_core::{Chunk, Cue};
use snipsync_pipeline::backend::{Engines, RealTools, WhisperEngines};
use snipsync_pipeline::params::{CutMode, Export, PipelineParams, PipelineResult};
use snipsync_pipeline::run::run_pipeline;
use snipsync_pipeline::text::{LocalTime, run_folder_name};
use snipsync_pipeline::{Callbacks, Level, Progress, Stop, TrArg};
use snipsync_whisper::models::MODELS;
use tauri::{AppHandle, Emitter, Manager};

use crate::i18n;
use crate::preview::PreviewState;
use crate::rewrite::{RewriteJob, Rewritten, rewrite_timeline};

/// 処理が終わってから、読み込んだ AI モデルを手放すまで（Python 版 `MODEL_IDLE_MS`）。
const MODEL_IDLE: Duration = Duration::from_secs(10 * 60);

/// 処理の状態。読み込んだモデルは、次の処理でも使い回す（読み込みは、大きいモデルで数秒〜数十秒）。
#[derive(Default)]
pub struct RunState {
    running: AtomicBool,
    stop: Arc<AtomicBool>,
    engines: Arc<Mutex<EngineSlot>>,
    /// 処理を始めるたびに増やす（モデルを手放す時計が、次の処理の最中に手放さないように）。
    generation: AtomicU64,
    tools: Arc<RealTools>,
    /// 処理と、保存のあとのタイムラインの書き直しを、1 本ずつ順に動かす（Python 版 `JobQueue`）。
    jobs: Mutex<()>,
    /// 頼まれたまま終わっていない書き直しの数（Python 版 `JobQueue.busy`。その間は処理を始めない）。
    pub(crate) rewriting: AtomicUsize,
}

#[derive(Default)]
struct EngineSlot {
    /// いま読み込んであるモデルの名前（別のモデルを選んだら、前のものは手放す）。
    model: Option<String>,
    engines: WhisperEngines,
}

/// 処理の設定（Python 版 `gui/settings.py` の `Settings`。名前も同じ。値は画面の側で検査済み）。
#[derive(Clone, Debug, Deserialize)]
pub struct RunSettings {
    pub margin: f64,
    pub threshold: f64,
    pub speed: f64,
    pub cut_mode: String,
    pub silence: String,
    pub export: String,
    pub srt: bool,
    pub model: String,
    pub language: String,
    pub multilingual: bool,
    pub gpu: bool,
    pub snap_srt: bool,
    pub line_chars: i64,
    pub diarize: bool,
    pub speakers: String,
    pub hotwords: String,
    pub txt: bool,
    pub md: bool,
    pub review: bool,
    pub markers: bool,
    pub punctuate: bool,
    pub reading: bool,
    pub run_folder: bool,
    pub speaker_labels: bool,
    pub output_dir: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RunFile {
    pub id: String,
    pub path: String,
}

/// 画面の時計（出力フォルダーの名前「日時_モデル名」に使う）。
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Clock {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

#[derive(Clone, Debug, Deserialize)]
pub struct RunRequest {
    pub files: Vec<RunFile>,
    pub settings: RunSettings,
    /// 画面の言語（"ja" / "en"）。ログと、字幕の話者名に使う。
    pub lang: String,
    pub now: Clock,
}

/// 使えるもの（Python 版 `gui/app.py` の `capabilities`）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Caps {
    /// 字幕を作れる（whisper.cpp を組み込んである）。
    pub whisper: bool,
    /// GPU（Vulkan）で文字起こしできるビルド（名前は Python 版のまま。PC に使える GPU が無ければ、処理のときに CPU に落ちる）。
    pub cuda: bool,
    /// 話者分離（sherpa-onnx を組み込んである）。
    pub sherpa: bool,
    /// 言語が決まっているモデル（Python 版 `LANGUAGE_FIXED_MODELS`）。
    pub language_fixed_models: Vec<&'static str>,
}

/// 処理の設定（Python 版 `SettingsModel.build_params`）。
pub fn build_params(s: &RunSettings, lang: &str, caps: &Caps) -> PipelineParams {
    let export = Export::from_key(&s.export).unwrap_or(Export::Resolve);
    let mut p = PipelineParams::new(s.margin, s.threshold, export, s.srt, s.model.clone());
    p.use_gpu = s.gpu && caps.cuda;
    p.snap_srt = s.snap_srt;
    p.cut_mode = if s.cut_mode == "vad" { CutMode::Vad } else { CutMode::Threshold };
    p.silent_speed = (s.silence == "speed").then_some(s.speed);
    p.hotwords = s.hotwords.clone();
    p.diarize = s.diarize && caps.sherpa;
    p.num_speakers = if s.speakers == "auto" { -1 } else { s.speakers.parse().unwrap_or(-1) };
    p.speaker_labels = s.speaker_labels;
    p.markers = s.markers && export != Export::Media;
    p.language = s.language.clone();
    p.multilingual = s.multilingual;
    p.punctuate = s.punctuate;
    p.reading = s.reading;
    p.line_chars = s.line_chars;
    p.txt = s.txt;
    p.md = s.md;
    p.ui_lang = lang.to_owned();
    p.hold_subtitles = s.review && s.srt;
    p
}

/// Python の `Path(p).stem`（3.13）。名前の先頭の `.` と、末尾の `.` は拡張子の区切りではない。
fn stem_of(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[..i].to_owned(),
        _ => name,
    }
}

/// 一括処理の、ファイルごとの出力名の幹（Python 版 `batch_out_stems`）。同じ出力先で幹がぶつかるファイルだけ
/// 「幹_番号」にする（それ以外は None）。出力先を指定しないときは、入力のフォルダーが出力先なので、フォルダーごとに比べる。
///
/// Python 版との違い: フォルダーと幹を、大文字・小文字を区別せずに比べる（Windows では `Clip.mp4` と `clip.wav` の
/// 字幕が、同じ `clip.srt` になる。Python 版は幹を区別して比べ、片方を上書きする）。
pub fn batch_out_stems(inputs: &[PathBuf], shared_out: Option<&Path>) -> Vec<Option<String>> {
    let keys: Vec<(String, String)> = inputs
        .iter()
        .map(|p| {
            let dir = shared_out.map_or_else(
                || p.parent().unwrap_or(Path::new("")).to_path_buf(),
                Path::to_path_buf,
            );
            (dir.to_string_lossy().replace('/', "\\").to_lowercase(), stem_of(p).to_lowercase())
        })
        .collect();
    inputs
        .iter()
        .zip(&keys)
        .enumerate()
        .map(|(i, (p, k))| {
            (keys.iter().filter(|o| *o == k).count() > 1)
                .then(|| format!("{}_{}", stem_of(p), i + 1))
        })
        .collect()
}

// ── 画面へ流す出来事 ──

#[derive(Clone, Serialize)]
struct LogEvent<'a> {
    text: &'a str,
    tag: &'a str,
}

#[derive(Clone, Serialize)]
struct ProgressEvent<'a> {
    kind: &'a str,
    done: Option<f64>,
    total: Option<f64>,
    text: Option<&'a str>,
}

#[derive(Clone, Serialize)]
struct StateEvent {
    index: usize,
    total: usize,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct FileEvent<'a> {
    id: &'a str,
    status: &'a str,
    result: Option<ResultDto>,
    out_dir: Option<String>,
}

#[derive(Clone, Serialize)]
struct DoneEvent {
    finished: usize,
    total: usize,
    error: Option<String>,
}

pub fn emit_log(app: &AppHandle, text: &str, tag: &str) {
    let _ = app.emit("run:log", LogEvent { text, tag });
}

fn emit_progress(app: &AppHandle, kind: &str, done: Option<f64>, total: Option<f64>) {
    let _ = app.emit("run:progress", ProgressEvent { kind, done, total, text: None });
}

/// auto-editor の取得中（text に文言）と、その終わり（None）。取得の量は分からないので、割合は出さない。
pub fn emit_tool_progress(app: &AppHandle, text: Option<&str>) {
    let done = text.map(|_| 0.0);
    let _ = app.emit("run:progress", ProgressEvent { kind: "tool", done, total: None, text });
}

pub fn tag_of(level: LogLevel) -> &'static str {
    match level {
        LogLevel::Info => "",
        LogLevel::Muted => "muted",
        LogLevel::Warn => "warn",
        LogLevel::Error => "error",
    }
}

// ── 結果（PipelineResult）を画面へ渡す形 ──

/// 字幕 1 件。start・end は書き出し後の時刻、sourceStart・sourceEnd は元の動画の時刻（画面の `Cue` と同じ形）。
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CueDto {
    pub start: f64,
    pub end: f64,
    pub source_start: f64,
    pub source_end: f64,
    pub text: String,
    pub speaker: Option<i64>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PendingDto {
    pub srt: String,
    pub txt: Option<String>,
    pub md: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MarkDto {
    pub time: f64,
    pub name: String,
    pub color: Option<String>,
}

/// Python 版 `PipelineResult`（字幕の確認・保存に要るもの）。chunks は `[開始フレーム, 終了フレーム, 速度]`。
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResultDto {
    /// 出力名の幹（同名を避けて付け直したものか、入力の幹）。
    pub stem: String,
    pub timeline_path: Option<String>,
    pub srt_path: Option<String>,
    pub extra_paths: Vec<String>,
    pub pending_paths: Option<PendingDto>,
    pub markers_added: usize,
    pub marker_edl_path: Option<String>,
    pub marker_cuts: Vec<MarkDto>,
    pub speaker_markers_pending: bool,
    pub chunks: Vec<(i64, i64, f64)>,
    pub chunks_tb: f64,
    pub base_chunks: Vec<(i64, i64, f64)>,
    pub cues: Vec<CueDto>,
    pub base_cues: Vec<CueDto>,
}

fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn chunk_tuples(chunks: &[Chunk]) -> Vec<(i64, i64, f64)> {
    chunks.iter().map(|c| (c.start, c.end, c.speed)).collect()
}

/// 字幕に、元の動画の時刻を付ける（chunks が無ければ、書き出し後の時刻のまま）。
pub fn cues_with_source(cues: &[Cue], chunks: &[Chunk], tb: f64) -> Vec<CueDto> {
    let map = (!chunks.is_empty() && tb > 0.0).then(|| TimeMap::new(chunks, tb));
    cues.iter()
        .map(|c| {
            let (source_start, source_end) = match &map {
                Some(m) => (m.edited_to_source(c.start, false), m.edited_to_source(c.end, true)),
                None => (c.start, c.end),
            };
            CueDto {
                start: c.start,
                end: c.end,
                source_start,
                source_end,
                text: c.text.clone(),
                speaker: c.speaker,
            }
        })
        .collect()
}

pub fn result_dto(r: &PipelineResult, stem: String) -> ResultDto {
    ResultDto {
        stem,
        timeline_path: r.timeline_path.as_deref().map(path_str),
        srt_path: r.srt_path.as_deref().map(path_str),
        extra_paths: r.extra_paths.iter().map(|p| path_str(p)).collect(),
        pending_paths: r.pending_paths.as_ref().map(|p| PendingDto {
            srt: path_str(&p.srt),
            txt: p.txt.as_deref().map(path_str),
            md: p.md.as_deref().map(path_str),
        }),
        markers_added: r.markers_added,
        marker_edl_path: r.marker_edl_path.as_deref().map(path_str),
        marker_cuts: r
            .marker_cuts
            .iter()
            .map(|m| MarkDto { time: m.time, name: m.name.clone(), color: m.color.clone() })
            .collect(),
        speaker_markers_pending: r.speaker_markers_pending,
        chunks: chunk_tuples(&r.chunks),
        chunks_tb: r.chunks_tb,
        base_chunks: chunk_tuples(&r.base_chunks),
        cues: cues_with_source(&r.cues, &r.chunks, r.chunks_tb),
        base_cues: cues_with_source(&r.base_cues, &r.base_chunks, r.chunks_tb),
    }
}

/// 処理のあとのファイルの状態（Python 版 `_work` と `_file_done`）。
/// auto-editor の途中で止めたもの（カットの結果が無い）は、Python 版は「失敗」だが、Rust 版は「待機」
/// （まだ処理していない扱い。オーナーの決定 2026-12-11）。書きかけの出力は、処理の流れ（pipeline）が消す。
fn status_after(r: &PipelineResult) -> &'static str {
    if !r.ok && r.stopped {
        "queued"
    } else if !r.ok {
        "failed"
    } else if r.stopped {
        "idle"
    } else if !r.cues.is_empty() && r.pending_paths.is_some() {
        "review" // 保存前の確認（既定）: 字幕ファイルは、まだ無い
    } else {
        "saved"
    }
}

// ── コマンド ──

pub fn caps() -> Caps {
    Caps {
        whisper: true,
        cuda: WhisperEngines::new().gpu_available(),
        sherpa: true,
        language_fixed_models: MODELS
            .iter()
            .filter(|m| m.langs != "multi" || m.fixed.language.is_some())
            .map(|m| m.key)
            .collect(),
    }
}

#[tauri::command]
pub fn run_caps() -> Caps {
    caps()
}

/// 処理を始める。始められなければ、理由の文言のキー（Python 版 `RunController.start` の戻り値）。
#[tauri::command]
pub fn start_run(app: AppHandle, request: RunRequest) -> Result<(), String> {
    let state = app.state::<RunState>();
    if state.running.load(Ordering::SeqCst) || state.rewriting.load(Ordering::SeqCst) > 0 {
        return Err("busy_running".into());
    }
    if request.files.is_empty() {
        return Err("warn_no_file".into());
    }
    if request.files.iter().any(|f| !Path::new(&f.path).exists()) {
        return Err("err_not_found".into());
    }
    if state.running.swap(true, Ordering::SeqCst) {
        return Err("busy_running".into());
    }
    state.stop.store(false, Ordering::SeqCst);
    // 開始の行は、背景のスレッドのログより前に出す（画面から出すと、出来事と順番が入れ替わることがある）
    emit_log(&app, "", "");
    emit_log(&app, &i18n::t(&request.lang, "log_start", &[]), "info");
    let generation = state.generation.fetch_add(1, Ordering::SeqCst) + 1;
    let thread_app = app.clone();
    let spawned = std::thread::Builder::new().name("snipsync-run".into()).spawn(move || {
        let outcome =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&thread_app, &request)));
        let (finished, total, error) = match outcome {
            Ok((f, t)) => (f, t, None),
            Err(panic) => {
                let msg = panic
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_owned())
                    .or_else(|| panic.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "panic".into());
                (0, request.files.len(), Some(msg))
            }
        };
        let state = thread_app.state::<RunState>();
        state.running.store(false, Ordering::SeqCst);
        emit_progress(&thread_app, "end", None, None);
        let _ = thread_app.emit("run:done", DoneEvent { finished, total, error });
        release_later(&thread_app, generation);
    });
    if let Err(e) = spawned {
        state.running.store(false, Ordering::SeqCst);
        return Err(e.to_string());
    }
    Ok(())
}

/// 停止を頼む（Python 版 `RunController.stop`）。受け付けたら true（処理中でない・もう頼んでいるなら false）。
#[tauri::command]
pub fn stop_run(app: AppHandle) -> bool {
    let state = app.state::<RunState>();
    state.running.load(Ordering::SeqCst) && !state.stop.swap(true, Ordering::SeqCst)
}

/// 使わないまま MODEL_IDLE たったら、読み込んだモデルを手放す（Python 版 `release_models`）。
fn release_later(app: &AppHandle, generation: u64) {
    let app = app.clone();
    let _ = std::thread::Builder::new().name("snipsync-release".into()).spawn(move || {
        std::thread::sleep(MODEL_IDLE);
        let state = app.state::<RunState>();
        if state.generation.load(Ordering::SeqCst) != generation
            || state.running.load(Ordering::SeqCst)
        {
            return;
        }
        if let Ok(mut slot) = state.engines.try_lock() {
            *slot = EngineSlot::default();
        }
    });
}

/// 背景のスレッドの仕事（Python 版 `_work`）。(完了したファイル数, 全ファイル数)。
fn work(app: &AppHandle, req: &RunRequest) -> (usize, usize) {
    let state = app.state::<RunState>();
    // 書き直しの途中なら、終わるのを待つ（Python 版も、同じ 1 本の列で順に動かす）
    let _turn = state.jobs.lock().unwrap_or_else(PoisonError::into_inner);
    let lang = req.lang.clone();
    let tr = |key: &str, args: &[TrArg]| i18n::t(&lang, key, args);
    let log = |text: &str, tag: &str| emit_log(app, text, tag);
    let file_event =
        |id: &str, status: &str, result: Option<ResultDto>, out_dir: Option<String>| {
            let _ = app.emit("run:file", FileEvent { id, status, result, out_dir });
        };
    let total = req.files.len();
    let caps = caps();
    let params = build_params(&req.settings, &req.lang, &caps);

    // auto-editor（初回だけ公式リリースから取得。SHA-256 を確かめる）
    let ae = get_auto_editor_path(&mut |line, level| {
        log(line, tag_of(level));
        emit_tool_progress(app, Some(line));
    });
    emit_tool_progress(app, None);
    let ae = match ae {
        Ok(p) => p,
        Err(e) => {
            log(&tr("log_ae_download_failed", &[e.to_string().into()]), "error");
            for f in &req.files {
                file_event(&f.id, "failed", None, None);
            }
            return (0, total);
        }
    };

    let shared_out = (!req.settings.output_dir.is_empty()).then(|| {
        std::path::absolute(&req.settings.output_dir)
            .unwrap_or_else(|_| PathBuf::from(&req.settings.output_dir))
    });
    let n = req.now;
    let when = LocalTime {
        year: n.year,
        month: n.month,
        day: n.day,
        hour: n.hour,
        minute: n.minute,
        second: n.second,
    };
    let run_name =
        req.settings.run_folder.then(|| run_folder_name(&params.model_size, &when, params.do_srt));
    let inputs: Vec<PathBuf> = req
        .files
        .iter()
        .map(|f| std::path::absolute(&f.path).unwrap_or_else(|_| PathBuf::from(&f.path)))
        .collect();
    let stems = batch_out_stems(&inputs, shared_out.as_deref());

    let stop_flag = Arc::clone(&state.stop);
    let stopped = || stop_flag.load(Ordering::SeqCst);
    let cb = {
        let log_app = app.clone();
        let progress_app = app.clone();
        let flag = Arc::clone(&state.stop);
        let tr_lang = lang.clone();
        Callbacks::new(
            move |msg: &str, level: Level| emit_log(&log_app, msg, level.as_str()),
            Stop::new(move || flag.load(Ordering::SeqCst)),
            move |key: &str, args: &[TrArg]| i18n::t(&tr_lang, key, args),
        )
        .with_progress(move |p| match p {
            Progress::Model { done, total } => {
                emit_progress(&progress_app, "model", Some(done as f64), Some(total as f64));
            }
            Progress::Load => emit_progress(&progress_app, "load", Some(0.0), Some(0.0)),
            Progress::Transcribe { done, total } => {
                emit_progress(&progress_app, "transcribe", Some(done), Some(total))
            }
            Progress::LoadDone | Progress::TranscribeDone => {
                emit_progress(&progress_app, "end", None, None)
            }
        })
    };

    let mut slot = state.engines.lock().unwrap_or_else(|e| e.into_inner());
    if slot.model.as_deref() != Some(params.model_size.as_str()) {
        *slot =
            EngineSlot { model: Some(params.model_size.clone()), engines: WhisperEngines::new() };
    }
    let mut finished = 0;
    for (i, (file, inp)) in req.files.iter().zip(&inputs).enumerate() {
        if stopped() {
            break;
        }
        let index = i + 1;
        let _ = app.emit("run:state", StateEvent { index, total });
        file_event(&file.id, "processing", None, None);
        let mut out_dir = shared_out
            .clone()
            .unwrap_or_else(|| inp.parent().unwrap_or(Path::new("")).to_path_buf());
        if let Some(name) = &run_name {
            // 1 回の処理（一括も）は、同じフォルダーへ。前の結果は、上書きしない
            out_dir = out_dir.join(name);
            if let Err(e) = std::fs::create_dir_all(&out_dir) {
                log(
                    &tr(
                        "log_run_folder_failed",
                        &[path_str(&out_dir).into(), e.to_string().into()],
                    ),
                    "error",
                );
                file_event(&file.id, "failed", None, None);
                continue;
            }
            log(&tr("log_outdir", &[path_str(&out_dir).into()]), "muted");
        }
        let name = inp.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let head = if total > 1 {
            tr("log_batch_item", &[index.into(), total.into(), name.into()])
        } else {
            tr("log_input", &[name.into()])
        };
        log(&head, "info");
        let stem = stems[i].clone();
        let file_params = PipelineParams { out_stem: stem.clone(), ..params.clone() };
        let samples = app
            .state::<PreviewState>()
            .samples_for(inp)
            .or_else(|| app.state::<crate::commands::Samples>().get(inp));
        let result = run_pipeline(
            &ae,
            inp,
            &out_dir,
            &file_params,
            &cb,
            &*state.tools,
            &mut slot.engines,
            samples,
        );
        let status = status_after(&result);
        if !(result.ok && !result.stopped) {
            file_event(&file.id, status, None, None);
            continue;
        }
        finished += 1;
        let dto = result_dto(&result, stem.unwrap_or_else(|| stem_of(inp)));
        file_event(&file.id, status, Some(dto), Some(path_str(&out_dir)));
    }
    (finished, total)
}

/// 保存のあとのタイムラインの書き直しを、本物の auto-editor で行う（Python 版 `_rewrite` の work）。
/// 処理の途中なら、終わるのを待ってから始める。止める口は無い（Python 版も should_stop は常に偽）。
pub fn rewrite_job(app: &AppHandle, job: &RewriteJob, lang: &str) -> Rewritten {
    let state = app.state::<RunState>();
    let _turn = state.jobs.lock().unwrap_or_else(PoisonError::into_inner);
    let log = |text: &str, tag: &str| emit_log(app, text, tag);
    rewrite_timeline(job, lang, &log, |inp, out, params| {
        let ae = get_auto_editor_path(&mut |line, level| {
            log(line, tag_of(level));
            emit_tool_progress(app, Some(line));
        });
        emit_tool_progress(app, None);
        let ae = ae.map_err(|e| e.to_string())?;
        let log_app = app.clone();
        let tr_lang = lang.to_string();
        let cb = Callbacks::new(
            move |msg: &str, level: Level| emit_log(&log_app, msg, level.as_str()),
            Stop::new(|| false),
            move |key: &str, args: &[TrArg]| i18n::t(&tr_lang, key, args),
        );
        let mut engines = WhisperEngines::new();
        Ok(run_pipeline(&ae, inp, out, params, &cb, &*state.tools, &mut engines, None))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> RunSettings {
        // Python 版 Settings の既定値
        RunSettings {
            margin: 0.2,
            threshold: 4.0,
            speed: 8.0,
            cut_mode: "threshold".into(),
            silence: "cut".into(),
            export: "resolve".into(),
            srt: true,
            model: "small".into(),
            language: "auto".into(),
            multilingual: false,
            gpu: false,
            snap_srt: true,
            line_chars: 20,
            diarize: false,
            speakers: "auto".into(),
            hotwords: String::new(),
            txt: false,
            md: false,
            review: true,
            markers: false,
            punctuate: true,
            reading: true,
            run_folder: true,
            speaker_labels: true,
            output_dir: String::new(),
        }
    }

    fn caps_with(cuda: bool, sherpa: bool) -> Caps {
        Caps { whisper: true, cuda, sherpa, language_fixed_models: vec![] }
    }

    /// 「GPU を使う」の欄は、GPU（Vulkan）で文字起こしできるビルドで押せる（Python 版 caps["cuda"]）。
    /// 設定を on にしたら、処理の設定でも GPU を頼む。
    #[test]
    fn the_gpu_switch_is_offered_by_the_vulkan_build() {
        let c = caps();
        assert_eq!(c.cuda, snipsync_whisper::GPU_BUILD);
        let p = build_params(&RunSettings { gpu: true, ..settings() }, "ja", &c);
        assert_eq!(p.use_gpu, snipsync_whisper::GPU_BUILD);
        assert!(!build_params(&settings(), "ja", &c).use_gpu, "既定（off）は CPU");
    }

    #[test]
    fn build_params_follows_python() {
        let p = build_params(&settings(), "en", &caps_with(false, true));
        assert_eq!(p.export, Export::Resolve);
        assert_eq!(p.silent_speed, None);
        assert_eq!(p.num_speakers, -1);
        assert!(p.hold_subtitles);
        assert_eq!(p.ui_lang, "en");
        assert_eq!(p.line_chars, 20);
        assert!(!p.keep_chunks); // Python 版 build_params は keep_chunks を渡さない

        let s = RunSettings {
            silence: "speed".into(),
            speed: 4.0,
            speakers: "3".into(),
            export: "media".into(),
            markers: true,
            gpu: true,
            diarize: true,
            review: true,
            srt: false,
            cut_mode: "vad".into(),
            ..settings()
        };
        let p = build_params(&s, "ja", &caps_with(false, false));
        assert_eq!(p.silent_speed, Some(4.0));
        assert_eq!(p.num_speakers, 3);
        assert!(!p.markers, "メディアの書き出しにはマーカーを付けない");
        assert!(!p.use_gpu, "GPU が無ければ使わない");
        assert!(!p.diarize, "話者分離が無ければ使わない");
        assert!(!p.hold_subtitles, "字幕を作らないなら、確認もしない");
        assert_eq!(p.cut_mode, CutMode::Vad);
    }

    #[test]
    fn stems_follow_python_batch_out_stems() {
        let a = PathBuf::from(r"C:\v\clip.mp4");
        let b = PathBuf::from(r"C:\v\clip.wav");
        let c = PathBuf::from(r"C:\w\clip.mp4");
        let d = PathBuf::from(r"C:\v\other.mp4");
        // 出力先を指定しない: フォルダーごとに比べる
        assert_eq!(
            batch_out_stems(&[a.clone(), b.clone(), c.clone(), d.clone()], None),
            vec![Some("clip_1".into()), Some("clip_2".into()), None, None]
        );
        // 出力先を指定: 全部が同じ出力先
        assert_eq!(
            batch_out_stems(&[a.clone(), c.clone(), d.clone()], Some(Path::new(r"D:\out"))),
            vec![Some("clip_1".into()), Some("clip_2".into()), None]
        );
        // 大文字・小文字だけ違う幹も、ぶつかる（Windows では同じファイル名になる）
        let upper = PathBuf::from(r"C:\v\Clip.mov");
        assert_eq!(
            batch_out_stems(&[a, upper], None),
            vec![Some("clip_1".into()), Some("Clip_2".into())]
        );
        // 名前に「.」がある動画（Python 3.13 の stem）
        assert_eq!(stem_of(Path::new(r"C:\v\2026.12.01 talk.mp4")), "2026.12.01 talk");
        assert_eq!(stem_of(Path::new(r"C:\v\.mp4")), ".mp4");
    }

    #[test]
    fn cues_get_source_times_through_the_chunks() {
        // 0〜30 フレームは残す、30〜60 は切る、60〜90 は残す（30fps）
        let chunks = vec![
            Chunk { start: 0, end: 30, speed: 1.0 },
            Chunk { start: 30, end: 60, speed: 99999.0 },
            Chunk { start: 60, end: 90, speed: 1.0 },
        ];
        let cues = vec![Cue { start: 0.5, end: 1.5, text: "a".into(), speaker: Some(1) }];
        let out = cues_with_source(&cues, &chunks, 30.0);
        assert_eq!(out[0].source_start, 0.5);
        assert!((out[0].source_end - 2.5).abs() < 1e-9, "{}", out[0].source_end);
        assert_eq!(out[0].speaker, Some(1));
        // 区間が無ければ、そのまま
        assert_eq!(cues_with_source(&cues, &[], 0.0)[0].source_end, 1.5);
    }

    #[test]
    fn status_follows_python_work_and_file_done() {
        let mut r = PipelineResult::default();
        assert_eq!(status_after(&r), "failed");
        // auto-editor の途中で止めた（カットの結果が無い）: Rust 版は「失敗」ではなく「待機」（まだ処理していない扱い）。
        // Python 版は「失敗」（オーナーの決定 2026-12-11 で Rust 版だけ変えた）
        r.stopped = true;
        assert_eq!(status_after(&r), "queued");
        r.ok = true;
        r.stopped = true;
        assert_eq!(status_after(&r), "idle");
        r.stopped = false;
        assert_eq!(status_after(&r), "saved");
        r.cues = vec![Cue { start: 0.0, end: 1.0, text: "x".into(), speaker: None }];
        assert_eq!(status_after(&r), "saved"); // 書き出し済み（確認しない設定）
        r.pending_paths = Some(snipsync_pipeline::params::PendingPaths {
            srt: "a.srt".into(),
            txt: None,
            md: None,
        });
        assert_eq!(status_after(&r), "review");
    }

    #[test]
    fn language_fixed_models_follow_python() {
        // Python 版: langs が multi でないか、言語を決めているモデル
        let mut keys = caps().language_fixed_models;
        keys.sort_unstable();
        assert_eq!(keys, vec!["distil-en", "kotoba-ja"]);
    }
}
