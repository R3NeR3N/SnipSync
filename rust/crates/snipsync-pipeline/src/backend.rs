//! 外の世界とのつなぎ目。処理の流れ（[`crate::run`]・[`crate::preview`]）は、ここの trait だけを通して
//! auto-editor・FFmpeg・VAD・話者分離・文字起こしのエンジンを使う。テストは偽物に差し替える
//! （Python 版のテストが `subprocess.Popen`・`probe_fps`・`decode_mix`・`detect_speech`・`diarize` と
//! `transcribe` を差し替えるのと同じ所）。

use std::collections::HashMap;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, OnceLock};

use snipsync_autoeditor::LogLevel;
use snipsync_autoeditor::run::{Finished, run_streaming};
use snipsync_diarize::diarize::{AUTO_THRESHOLD, Turn};
use snipsync_whisper::models::{
    DownloadError, get_spec, model_path, needs_download, prepare_model,
};
use snipsync_whisper::options::host_cpu_threads;
use snipsync_whisper::whisper_cpp::{WhisperCpp, WordTiming};
use snipsync_whisper::{Stop, Transcriber};

use crate::text::Device;

/// auto-editor・FFmpeg・VAD・話者分離。話者分離は文字起こしと同時に別のスレッドで走るので、`Sync`。
pub trait Tools: Sync {
    /// 外部のプログラム（auto-editor）を起動し、出力を 1 行ずつ on_line に渡す。should_stop() が真になったら止める。
    /// プログラムが無ければ `ErrorKind::NotFound`（Python 版の `FileNotFoundError`）。
    fn run(
        &self,
        cmd: &[OsString],
        on_line: &mut dyn FnMut(&str, LogLevel),
        should_stop: &dyn Fn() -> bool,
    ) -> io::Result<Finished>;

    /// 動画の fps（読めなければ None）。
    fn probe_fps(&self, path: &Path) -> Option<f64>;
    /// 長さ（秒）。
    fn probe_duration(&self, path: &Path) -> Option<f64>;
    /// 映像の解像度。
    fn probe_resolution(&self, path: &Path) -> Option<(u32, u32)>;
    /// 映像のコーデック名（"h264"・"hevc" など。映像が無い・読めなければ None）。
    fn probe_video_codec(&self, path: &Path) -> Option<String>;
    /// 全音声ストリームを sr の mono にして足したもの（Python 版 `decode_mix`）。
    fn decode_mix(&self, path: &Path, sr: u32) -> Result<Vec<f32>, String>;
    /// 声のある区間（秒。16kHz mono。Python 版 `detect_speech`）。モデルを取るときは on_log で知らせる。
    fn detect_speech(
        &self,
        samples: &[f32],
        on_log: &mut dyn FnMut(&str),
    ) -> Result<Vec<(f64, f64)>, String>;
    /// 話者分離を使えるか（Python 版 `sherpa_available`）。
    fn diarizer_available(&self) -> bool;
    /// 話者分離（Python 版 `diarize`）。progress(0〜1) が true を返したら止めて、空を返す。
    fn diarize(
        &self,
        samples: &[f32],
        num_speakers: i32,
        on_log: &mut dyn FnMut(&str),
        progress: &mut dyn FnMut(f64) -> bool,
    ) -> Result<Vec<Turn>, String>;
    /// ラベルごとの声の特徴（Python 版 `label_embeddings`）。
    fn label_embeddings(
        &self,
        samples: &[f32],
        turns: &[Turn],
        on_log: &mut dyn FnMut(&str),
    ) -> Result<Vec<(i64, Vec<f32>)>, String>;
}

/// 本物（auto-editor は Job Object の中で起動、FFmpeg は組み込み、VAD・話者分離は sherpa-onnx）。
#[derive(Default)]
pub struct RealTools {
    vad_model: OnceLock<PathBuf>,
}

impl RealTools {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Tools for RealTools {
    fn run(
        &self,
        cmd: &[OsString],
        on_line: &mut dyn FnMut(&str, LogLevel),
        should_stop: &dyn Fn() -> bool,
    ) -> io::Result<Finished> {
        run_streaming(cmd, on_line, should_stop)
    }

    fn probe_fps(&self, path: &Path) -> Option<f64> {
        snipsync_media::probe::probe_fps(path)
    }

    fn probe_duration(&self, path: &Path) -> Option<f64> {
        snipsync_media::probe::probe_duration(path)
    }

    fn probe_resolution(&self, path: &Path) -> Option<(u32, u32)> {
        snipsync_media::probe::probe_resolution(path)
    }

    fn probe_video_codec(&self, path: &Path) -> Option<String> {
        snipsync_media::probe::probe_video_codec(path)
    }

    fn decode_mix(&self, path: &Path, sr: u32) -> Result<Vec<f32>, String> {
        // Python 版と同じく、読み込みの途中では止めない
        snipsync_media::decode::decode_mix(path, sr, &AtomicBool::new(false))
            .map_err(|e| e.to_string())
    }

    fn detect_speech(
        &self,
        samples: &[f32],
        on_log: &mut dyn FnMut(&str),
    ) -> Result<Vec<(f64, f64)>, String> {
        let model = match self.vad_model.get() {
            Some(p) => p.clone(),
            None => {
                let p = snipsync_diarize::models::ensure_vad_model(on_log)
                    .map_err(|e| e.to_string())?;
                self.vad_model.get_or_init(|| p).clone()
            }
        };
        snipsync_diarize::vad::detect_speech(samples, &model, &Default::default())
            .map_err(|e| e.to_string())
    }

    fn diarizer_available(&self) -> bool {
        true // sherpa-onnx はアプリに組み込んである
    }

    fn diarize(
        &self,
        samples: &[f32],
        num_speakers: i32,
        on_log: &mut dyn FnMut(&str),
        progress: &mut dyn FnMut(f64) -> bool,
    ) -> Result<Vec<Turn>, String> {
        snipsync_diarize::diarize::diarize(samples, num_speakers, AUTO_THRESHOLD, on_log, progress)
            .map_err(|e| e.to_string())
    }

    fn label_embeddings(
        &self,
        samples: &[f32],
        turns: &[Turn],
        on_log: &mut dyn FnMut(&str),
    ) -> Result<Vec<(i64, Vec<f32>)>, String> {
        snipsync_diarize::diarize::label_embeddings(samples, turns, on_log)
            .map_err(|e| e.to_string())
    }
}

/// モデルの用意・読み込みの失敗。
#[derive(Debug)]
pub enum EngineError {
    /// 停止でやめた（Python 版の `DownloadCancelled`）。
    Cancelled,
    /// 取得が進まなくなった（Python 版の `DownloadFailed("stalled")`）。
    Stalled,
    /// 取得の失敗（Python 版の `DownloadFailed`）。
    Download(String),
    /// 読み込みの失敗。
    Load(String),
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("停止しました"),
            Self::Stalled => f.write_str("stalled"),
            Self::Download(m) | Self::Load(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for EngineError {}

/// 文字起こしの進み具合（いま文字にしている音声のうち、終わった割合 0〜1）。
pub type EngineProgress = Arc<dyn Fn(f64) + Send + Sync>;

/// 文字起こしのエンジン（モデルの取得・読み込み・使い回し）。バッチでは同じものを渡し続けて、モデルを使い回す
/// （Python 版の `model_cache`）。
pub trait Engines {
    /// GPU で文字起こしできるか（Python 版 `resolve_device` の判定）。
    fn gpu_available(&self) -> bool;
    /// モデルが未取得か（取得のログを出すため）。
    fn needs_download(&self, model: &str) -> bool;
    /// モデルを用意する（未取得なら取得する。Python 版 `prepare_model`）。
    fn prepare(
        &mut self,
        model: &str,
        on_progress: &mut dyn FnMut(u64, u64),
        stop: &Stop,
    ) -> Result<(), EngineError>;
    /// その装置でモデルを読み込み済みか（読み込みの進み具合を出すかどうか）。
    fn is_loaded(&self, model: &str, device: Device) -> bool;
    /// その装置のエンジン（無ければ読み込む）。progress は、このあとの文字起こしの進み具合を受け取る。
    fn load(
        &mut self,
        model: &str,
        device: Device,
        progress: Option<EngineProgress>,
    ) -> Result<&mut dyn Transcriber, EngineError>;
}

/// 読み込んだモデルの使い回しの鍵。モデルと装置の組で決める（Python 版の不具合 #1: モデル名だけで判定して、
/// 装置を替えたときに取り違えた。ここでは型で区別する）。
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ModelCacheKey {
    pub model: String,
    pub device: Device,
}

/// whisper.cpp のエンジン（CPU と、Vulkan 版なら GPU）。読み込んだモデルを、装置ごとに使い回す。
pub struct WhisperEngines {
    cache: HashMap<ModelCacheKey, WhisperCpp>,
    paths: HashMap<String, PathBuf>,
    timing: WordTiming,
}

impl Default for WhisperEngines {
    fn default() -> Self {
        Self { cache: HashMap::new(), paths: HashMap::new(), timing: WordTiming::Dtw }
    }
}

impl WhisperEngines {
    pub fn new() -> Self {
        Self::default()
    }
}

impl Engines for WhisperEngines {
    fn gpu_available(&self) -> bool {
        // Vulkan 版のビルドなら GPU を頼める。PC に使える GPU が無ければ、whisper.cpp が CPU に落ちる
        // （Transcriber::gpu_unavailable_reason で分かる）
        snipsync_whisper::GPU_BUILD
    }

    fn needs_download(&self, model: &str) -> bool {
        needs_download(model)
    }

    fn prepare(
        &mut self,
        model: &str,
        on_progress: &mut dyn FnMut(u64, u64),
        stop: &Stop,
    ) -> Result<(), EngineError> {
        let path = prepare_model(model, on_progress, stop).map_err(|e| match e {
            DownloadError::Cancelled => EngineError::Cancelled,
            DownloadError::Stalled => EngineError::Stalled,
            other => EngineError::Download(other.to_string()),
        })?;
        self.paths.insert(model.to_string(), path);
        Ok(())
    }

    fn is_loaded(&self, model: &str, device: Device) -> bool {
        self.cache.contains_key(&ModelCacheKey { model: model.into(), device })
    }

    fn load(
        &mut self,
        model: &str,
        device: Device,
        progress: Option<EngineProgress>,
    ) -> Result<&mut dyn Transcriber, EngineError> {
        let key = ModelCacheKey { model: model.into(), device };
        if !self.cache.contains_key(&key) {
            let path = self.paths.get(model).cloned().unwrap_or_else(|| model_path(model));
            let engine = WhisperCpp::load(
                &path,
                get_spec(model),
                host_cpu_threads(),
                self.timing,
                device == Device::Gpu,
            )
            .map_err(|e| EngineError::Load(e.to_string()))?;
            self.cache.insert(key.clone(), engine);
        }
        let engine = self.cache.get_mut(&key).expect("いま入れた");
        match progress {
            Some(p) => engine.set_progress(move |pct| p(f64::from(pct) / 100.0)),
            None => engine.set_progress(|_| {}),
        }
        Ok(engine)
    }
}
