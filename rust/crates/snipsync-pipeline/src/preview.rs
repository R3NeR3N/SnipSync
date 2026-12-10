//! 切れる場所の確認（カットマップ）に使うデータ（Python 版 `core/preview.py`）。
//!
//! 実際の処理と同じ判定を使う。音量の方式は auto-editor の v1 の書き出し、声の方式は Silero VAD。
//! 近似ではなく、処理を実行したときと同じ区間が出る。

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use snipsync_autoeditor::commands::{AUDIO_ONLY_TIMEBASE, build_v1_export_cmd, is_audio_only};
use snipsync_core::Chunk;
use snipsync_core::manualcuts::{ManualEdit, apply_manual_edits};
use snipsync_diarize::vad::{read_v1_chunks, speech_to_chunks};
use snipsync_media::waveform::{
    PreviewStats, RegionKind, chunk_regions, compute_peaks, preview_stats,
};

use crate::Stop;
use crate::backend::Tools;
use crate::params::CutMode;
use crate::pyio::rmtree_quiet;
use crate::run::SAMPLE_RATE;

/// 波形の山の数。
pub const PEAK_BINS: usize = 2400;
/// 声の方式で、これより短い無音は切らない（`speech_to_chunks` の既定）。
const VAD_MIN_CUT: f64 = 0.2;

/// カットの設定（Python 版 `CutSettings`）。
#[derive(Clone, Debug, PartialEq)]
pub struct CutSettings {
    pub margin: f64,
    pub threshold: f64,
    pub cut_mode: CutMode,
    pub silent_speed: Option<f64>,
    /// 手動のカット・倍速。自動の判定に重ねる。
    pub manual: Vec<ManualEdit>,
}

impl CutSettings {
    pub fn new(margin: f64, threshold: f64) -> Self {
        Self {
            margin,
            threshold,
            cut_mode: CutMode::Threshold,
            silent_speed: None,
            manual: Vec::new(),
        }
    }
}

/// 確認の画面に出すもの（Python 版 `CutPreview`）。
#[derive(Clone, Debug)]
pub struct CutPreview {
    pub peaks: Vec<f32>,
    pub regions: Vec<(f64, f64, RegionKind)>,
    pub stats: PreviewStats,
    /// 元の長さ（秒。`stats.original`）。
    pub duration: f64,
    /// 再生用: (開始フレーム, 終了フレーム, 速度)。
    pub chunks: Vec<Chunk>,
    /// chunks のフレームレート（タイムベース）。
    pub fps: f64,
}

/// 利用者に見せてよい失敗（Python 版 `PreviewError` と、そこから漏れていた失敗）。
#[derive(Debug)]
pub enum PreviewError {
    /// fps が分からない（Python 版の `PreviewError("fps")`）。
    Fps,
    /// 区間が取れなかった（Python 版の `PreviewError("no cut data")`）。
    NoCutData,
    /// 音声を読めなかった（Python 版は `decode_mix` の例外がそのまま上がる）。
    Decode(String),
    /// 声の検出に失敗した（同じく、例外がそのまま上がる）。
    Vad(String),
    /// auto-editor を起動できなかった（同じく `FileNotFoundError` など）。
    Run(String),
    /// 停止した（Python 版には無い。auto-editor の実行を途中で止められるようにした）。
    Stopped,
}

impl fmt::Display for PreviewError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Fps => f.write_str("fps"),
            Self::NoCutData => f.write_str("no cut data"),
            Self::Stopped => f.write_str("stopped"),
            Self::Decode(m) | Self::Vad(m) | Self::Run(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for PreviewError {}

/// 読み込んだ音声を、同じ入力の再計算のために残しておく（Python 版の `cache` の dict）。
#[derive(Default)]
pub struct PreviewCache {
    path: Option<PathBuf>,
    samples: Option<Arc<Vec<f32>>>,
}

impl PreviewCache {
    pub fn new() -> Self {
        Self::default()
    }

    /// ほかで読み込み済みの path の音声（16kHz mono）で始める（画面が波形のために読んだものを使い回す）。
    pub fn with_samples(path: &Path, samples: Arc<Vec<f32>>) -> Self {
        Self { path: Some(path.to_path_buf()), samples: Some(samples) }
    }

    /// 残っている音声（16kHz mono）。処理（[`crate::run::run_pipeline`]）にそのまま渡せる。
    pub fn samples_for(&self, path: &Path) -> Option<Arc<Vec<f32>>> {
        (self.path.as_deref() == Some(path)).then(|| self.samples.clone()).flatten()
    }
}

/// path のカット結果を計算する（Python 版 `compute_preview`）。cache に音声を残すと、設定だけ変えた再計算が速い。
pub fn compute_preview(
    path: &Path,
    cfg: &CutSettings,
    ae_path: &Path,
    cache: &mut PreviewCache,
    tools: &dyn Tools,
    stop: &Stop,
) -> Result<CutPreview, PreviewError> {
    let fps = if is_audio_only(path) {
        f64::from(AUDIO_ONLY_TIMEBASE)
    } else {
        tools.probe_fps(path).filter(|f| *f != 0.0).ok_or(PreviewError::Fps)?
    };
    let samples = match cache.samples_for(path) {
        Some(s) => s,
        None => {
            *cache = PreviewCache::default();
            let s = Arc::new(tools.decode_mix(path, SAMPLE_RATE).map_err(PreviewError::Decode)?);
            *cache = PreviewCache { path: Some(path.to_path_buf()), samples: Some(s.clone()) };
            s
        }
    };
    let mut chunks = match cfg.cut_mode {
        CutMode::Vad => {
            let ranges = tools.detect_speech(&samples, &mut |_| {}).map_err(PreviewError::Vad)?;
            speech_to_chunks(
                &ranges,
                samples.len() as f64 / f64::from(SAMPLE_RATE),
                fps,
                cfg.margin,
                VAD_MIN_CUT,
                cfg.silent_speed,
            )
        }
        CutMode::Threshold => {
            let tmp = TempDir::new().map_err(|e| PreviewError::Run(e.to_string()))?;
            let out_json = tmp.0.join("v1.json");
            let cmd = build_v1_export_cmd(
                ae_path,
                path,
                cfg.margin,
                cfg.threshold,
                &out_json,
                fps,
                cfg.silent_speed,
            );
            // Python 版と同じく、終了コードは見ない（JSON が読めたかで決める）
            let finished = tools
                .run(&cmd, &mut |_, _| {}, &|| stop.requested())
                .map_err(|e| PreviewError::Run(e.to_string()))?;
            if finished == snipsync_autoeditor::run::Finished::Stopped {
                return Err(PreviewError::Stopped);
            }
            read_v1_chunks(&out_json)
        }
    };
    if chunks.is_empty() {
        return Err(PreviewError::NoCutData);
    }
    if !cfg.manual.is_empty() {
        chunks = apply_manual_edits(&chunks, fps, &cfg.manual);
    }
    let stats = preview_stats(&chunks, fps);
    Ok(CutPreview {
        peaks: compute_peaks(&samples, PEAK_BINS),
        regions: chunk_regions(&chunks, fps),
        duration: stats.original,
        stats,
        chunks,
        fps,
    })
}

/// 使い終わったら消える一時フォルダ（Python 版の `tempfile.TemporaryDirectory`）。
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> std::io::Result<Self> {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        let dir = std::env::temp_dir().join(format!(
            "snipsync-preview-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        rmtree_quiet(&self.0);
    }
}
