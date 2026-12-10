//! カットの確認（カットマップ）の計算（Python 版 `gui/preview.py` の `PreviewController.run` の、背景の仕事）。
//!
//! 実際の処理と同じ判定（auto-editor の v1 の書き出し・Silero VAD）を `snipsync_pipeline::preview::compute_preview` で使う。
//! 待ち時間（設定を変えてから 700ms）・古い印・ファイルを切り替えたときの破棄は、画面の側（`src/state/preview.ts`）。
//! 新しい計算を頼まれたら、前の計算（auto-editor）は止める（Python 版は止めずに、結果を捨てていた）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use snipsync_autoeditor::aebin::get_auto_editor_path;
use snipsync_pipeline::Stop;
use snipsync_pipeline::backend::RealTools;
use snipsync_pipeline::params::CutMode;
use snipsync_pipeline::preview::{CutSettings, PreviewCache, PreviewError, compute_preview};
use tauri::{AppHandle, Manager};

use crate::commands::Samples;
use crate::run::{emit_log, emit_tool_progress};

/// 確認の計算の状態。音声は、同じファイルの再計算のために残す。
#[derive(Default)]
pub struct PreviewState {
    cache: Mutex<PreviewCache>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
    tools: RealTools,
}

impl PreviewState {
    /// 前の計算を止め、新しい計算の「止める印」を返す。
    fn start(&self) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut cancel) = self.cancel.lock()
            && let Some(old) = cancel.replace(Arc::clone(&flag))
        {
            old.store(true, Ordering::Relaxed);
        }
        flag
    }

    /// 処理（一括処理）に渡す、読み込み済みの音声。計算中で使えなければ None（処理は自分で読み込む）。
    pub fn samples_for(&self, path: &Path) -> Option<Arc<Vec<f32>>> {
        self.cache.try_lock().ok()?.samples_for(path)
    }
}

/// カットの設定（Python 版 `CutSettings`）。手動の区間は、手動の区間をつなぐ担当が足す。
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewRequest {
    pub path: String,
    pub margin: f64,
    pub threshold: f64,
    /// "threshold" | "vad"
    pub cut_mode: String,
    /// 無音を倍速にするときの倍率（カットなら None）。
    pub silent_speed: Option<f64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewStatsDto {
    pub original: f64,
    pub result: f64,
    pub cuts: usize,
    pub saved_pct: f64,
}

/// 画面に渡す確認の結果（Python 版 `CutPreview`）。区間は `[開始秒, 終了秒, "keep"|"cut"|"speed"]`、
/// chunks は `[開始フレーム, 終了フレーム, 速度]`（v1 JSON と同じ並び）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PreviewDto {
    pub peaks: Vec<f32>,
    pub regions: Vec<(f64, f64, &'static str)>,
    pub duration: f64,
    pub stats: PreviewStatsDto,
    pub chunks: Vec<(i64, i64, f64)>,
    /// chunks の時間の単位（fps。Python 版 `CutPreview.fps`）。画面の再生が `{ chunks, tb }` として読む。
    pub tb: f64,
}

/// 停止で終わったとき（新しい計算に置き換わった）の、失敗の文言。画面は、これを出さずに捨てる。
pub const STOPPED: &str = "stopped";

#[tauri::command]
pub async fn compute_cut_preview(
    app: AppHandle,
    request: PreviewRequest,
) -> Result<PreviewDto, String> {
    tauri::async_runtime::spawn_blocking(move || preview_blocking(&app, &request))
        .await
        .map_err(|e| e.to_string())?
}

fn preview_blocking(app: &AppHandle, req: &PreviewRequest) -> Result<PreviewDto, String> {
    let state = app.state::<PreviewState>();
    let flag = state.start();
    let path = PathBuf::from(&req.path);
    let cut_mode = if req.cut_mode == "vad" { CutMode::Vad } else { CutMode::Threshold };
    // 音量の方式だけが auto-editor を使う。初回は取得する（Python 版 `get_auto_editor_path(self.log)`）
    let ae = match cut_mode {
        CutMode::Threshold => {
            let got = get_auto_editor_path(&mut |line, level| {
                emit_log(app, line, crate::run::tag_of(level));
                emit_tool_progress(app, Some(line));
            });
            emit_tool_progress(app, None);
            got.map_err(|e| e.to_string())?
        }
        CutMode::Vad => PathBuf::new(),
    };
    let cfg = CutSettings {
        margin: req.margin,
        threshold: req.threshold,
        cut_mode,
        silent_speed: req.silent_speed,
        manual: Vec::new(),
    };
    let stop_flag = Arc::clone(&flag);
    let stop = Stop::new(move || stop_flag.load(Ordering::Relaxed));
    let mut cache = state.cache.lock().map_err(|e| e.to_string())?;
    if flag.load(Ordering::Relaxed) {
        return Err(STOPPED.into()); // 待っているあいだに、次の計算を頼まれた
    }
    if cache.samples_for(&path).is_none()
        && let Some(samples) = app.state::<Samples>().get(&path)
    {
        *cache = PreviewCache::with_samples(&path, samples);
    }
    let result = compute_preview(&path, &cfg, &ae, &mut cache, &state.tools, &stop);
    match result {
        Ok(p) => Ok(PreviewDto {
            peaks: p.peaks,
            regions: p.regions.iter().map(|(a, b, k)| (*a, *b, k.as_str())).collect(),
            duration: p.duration,
            stats: PreviewStatsDto {
                original: p.stats.original,
                result: p.stats.result,
                cuts: p.stats.cuts,
                saved_pct: p.stats.saved_pct,
            },
            chunks: p.chunks.iter().map(|c| (c.start, c.end, c.speed)).collect(),
            tb: p.fps,
        }),
        Err(PreviewError::Stopped) => Err(STOPPED.into()),
        Err(e) => Err(e.to_string()),
    }
}
