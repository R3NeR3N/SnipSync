//! 画面から呼ぶコマンド（`invoke`）。いまは、ファイルを開く・情報を読む・波形のピークを返す、だけ。
//!
//! 名前と引数は、画面の側の `src/backend/commands.ts` と 1 対 1 で対応する（引数名は camelCase で届く）。
//! 処理の流れ（auto-editor・文字起こし）は、snipsync-pipeline（別の担当）ができてから、ここへつなぐ。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use serde::Serialize;
use snipsync_media::decode::{self, SAMPLE_RATE};
use snipsync_media::{probe, waveform};
use tauri::State;
use tauri_plugin_dialog::DialogExt;

use crate::detail::detail_peaks;

/// 動画・音声として受け付ける拡張子（Python 版 `core/autoeditor.py` の `MEDIA_EXTS`）。
pub const MEDIA_EXTS: &[&str] = &[
    "wav", "mp3", "m4a", "flac", "aac", "ogg", "opus", "wma", "mp4", "mov", "avi", "mkv", "webm",
    "wmv", "flv", "m4v",
];

/// 開いたファイルの情報。読めなかった値は None。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MediaInfo {
    pub path: String,
    pub name: String,
    pub duration: Option<f64>,
    pub fps: Option<f64>,
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub audio_streams: usize,
}

/// 波形の全体（横 bins 本のピーク）。duration は、読み込んだ音声の長さ（秒）。
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Peaks {
    pub peaks: Vec<f32>,
    pub duration: f64,
    pub sample_rate: u32,
}

/// 最後に読み込んだ音声（16 kHz・mono）。拡大したときの細かい波形に使い回す。
/// 別のファイルの読み込みを始めたら、読み込み中のものは止める。
#[derive(Default)]
pub struct Samples {
    loaded: Mutex<Option<(PathBuf, Arc<Vec<f32>>)>>,
    cancel: Mutex<Option<Arc<AtomicBool>>>,
}

impl Samples {
    /// 読み込み済みの path の音声（カットの確認・処理が使い回す）。
    pub(crate) fn get(&self, path: &Path) -> Option<Arc<Vec<f32>>> {
        let loaded = self.loaded.lock().ok()?;
        loaded.as_ref().filter(|(p, _)| p == path).map(|(_, s)| Arc::clone(s))
    }

    /// 前の読み込みを止め、新しい読み込みの「止める印」を返す。
    pub(crate) fn start(&self) -> Arc<AtomicBool> {
        let flag = Arc::new(AtomicBool::new(false));
        if let Ok(mut cancel) = self.cancel.lock()
            && let Some(old) = cancel.replace(Arc::clone(&flag))
        {
            old.store(true, Ordering::Relaxed);
        }
        flag
    }

    pub(crate) fn put(&self, path: PathBuf, samples: Arc<Vec<f32>>) {
        if let Ok(mut loaded) = self.loaded.lock() {
            *loaded = Some((path, samples));
        }
    }
}

/// ファイルの情報（長さ・fps・解像度・音声の本数）。
#[tauri::command]
pub async fn probe_media(path: String) -> Result<MediaInfo, String> {
    tauri::async_runtime::spawn_blocking(move || probe_blocking(&path))
        .await
        .map_err(|e| e.to_string())?
}

fn probe_blocking(path: &str) -> Result<MediaInfo, String> {
    let p = Path::new(path);
    if !p.is_file() {
        return Err(format!("ファイルが見つかりません: {}", file_name(p)));
    }
    let audio_streams = decode::audio_stream_count(p).map_err(|e| e.to_string())?;
    let resolution = probe::probe_resolution(p);
    Ok(MediaInfo {
        path: path.to_owned(),
        name: file_name(p),
        duration: probe::probe_duration(p),
        fps: probe::probe_fps(p),
        width: resolution.map(|r| r.0),
        height: resolution.map(|r| r.1),
        audio_streams,
    })
}

/// 音声を読み込み（全トラックを足して 16 kHz・mono）、横 bins 本のピークを返す（`snipsync_media::waveform::compute_peaks`）。
#[tauri::command]
pub async fn waveform_peaks(
    path: String,
    bins: usize,
    samples: State<'_, Samples>,
) -> Result<Peaks, String> {
    let p = PathBuf::from(&path);
    let audio = match samples.get(&p) {
        Some(s) => s,
        None => {
            let cancel = samples.start();
            let decode_path = p.clone();
            let decoded = tauri::async_runtime::spawn_blocking(move || {
                decode::decode_mix(&decode_path, SAMPLE_RATE, &cancel)
            })
            .await
            .map_err(|e| e.to_string())?
            .map_err(|e| e.to_string())?;
            let decoded = Arc::new(decoded);
            samples.put(p, Arc::clone(&decoded));
            decoded
        }
    };
    if audio.is_empty() {
        return Err("音声がありません".to_owned());
    }
    Ok(Peaks {
        peaks: waveform::compute_peaks(&audio, bins),
        duration: audio.len() as f64 / f64::from(SAMPLE_RATE),
        sample_rate: SAMPLE_RATE,
    })
}

/// 拡大したときの細かい波形。音声をまだ読み込んでいなければ None（画面は粗い波形のまま描く）。
#[tauri::command]
pub fn waveform_detail(
    path: String,
    start: f64,
    end: f64,
    bins: usize,
    samples: State<'_, Samples>,
) -> Option<Vec<f32>> {
    let audio = samples.get(Path::new(&path))?;
    detail_peaks(&audio, SAMPLE_RATE, start, end, bins)
}

/// 「開く…」: 動画・音声を選ぶ窓。選んだファイルのパス（取り消したら空）。
#[tauri::command]
pub async fn pick_media(app: tauri::AppHandle) -> Vec<String> {
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().add_filter("Media files", MEDIA_EXTS).blocking_pick_files()
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default();
    picked
        .into_iter()
        .filter_map(|f| f.into_path().ok())
        .map(|p| p.to_string_lossy().into_owned())
        .collect()
}

/// ログに出すのは、ファイル名だけ（フォルダーのパスには利用者名が入る。DESIGN.md §10）。
fn file_name(p: &Path) -> String {
    p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}
