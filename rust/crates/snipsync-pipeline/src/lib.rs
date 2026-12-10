//! SnipSync の処理の流れ（Python 版 `core/pipeline.py` の `run_pipeline` と周辺）と、カットの確認
//! （Python 版 `core/preview.py` の `compute_preview`）。画面（Tauri）を知らない。
//!
//! - [`params`] は、処理の設定（`PipelineParams`）と、結果（`PipelineResult`）。
//! - [`text`] は、計算だけの部分（`_output_ext`・`settings_lines`・`run_folder_name`）。突き合わせは `tests/golden.rs`。
//! - [`backend`] は、外の世界とのつなぎ目。auto-editor の起動・動画の探査・音声の読み込み・声の検出・話者分離は
//!   [`backend::Tools`]、文字起こしのエンジン（モデルの取得・読み込み・使い回し）は [`backend::Engines`]。
//!   本物は [`backend::RealTools`] と [`backend::WhisperEngines`]。テストは偽物に差し替える。
//! - [`run`]: [`run::run_pipeline`]。入力 1 本を処理する。
//! - [`preview`]: [`preview::compute_preview`]。設定だけ変えた再計算のため、音声を [`preview::PreviewCache`] に残す。
//!
//! 画面とのやり取りは [`Callbacks`] で行う。ログ（[`Level`] つき）・停止の問い合わせ・文言の翻訳（`tr`）・進み具合。
//! 文言はキーと引数（[`TrArg`]）で渡し、画面の言語で組み立てるのは画面の側（Python 版の `tr`）。

pub mod backend;
pub mod params;
pub mod preview;
mod pyio;
pub mod run;
pub mod text;

use std::fmt;
use std::sync::Arc;

pub use snipsync_whisper::Stop;

/// ログ 1 行の種類（Python 版の `on_log(msg, level)` の level）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Level {
    /// level を付けない行（Python の ""。auto-editor の出力など）。
    Plain,
    /// "info"（処理の段階の始まり）。
    Info,
    /// "muted"（目立たせない補足）。
    Muted,
    /// "success"（書き出しの完了）。
    Success,
    /// "warn"。
    Warn,
    /// "error"。
    Error,
}

impl Level {
    /// Python 版の文字列。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "",
            Self::Info => "info",
            Self::Muted => "muted",
            Self::Success => "success",
            Self::Warn => "warn",
            Self::Error => "error",
        }
    }
}

/// 文言の引数（Python 版の `tr(key, *args)` の args）。画面は、文言の `{}` に差し込む。
#[derive(Clone, Debug, PartialEq)]
pub enum TrArg {
    Str(String),
    Int(i64),
    Float(f64),
}

impl fmt::Display for TrArg {
    /// Python の `str()` と同じ書き方（浮動小数は `repr`）。
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Str(s) => f.write_str(s),
            Self::Int(i) => write!(f, "{i}"),
            Self::Float(x) => f.write_str(&snipsync_core::session::pyjson::float_repr(*x)),
        }
    }
}

impl From<&str> for TrArg {
    fn from(s: &str) -> Self {
        Self::Str(s.to_string())
    }
}

impl From<String> for TrArg {
    fn from(s: String) -> Self {
        Self::Str(s)
    }
}

impl From<i64> for TrArg {
    fn from(i: i64) -> Self {
        Self::Int(i)
    }
}

impl From<usize> for TrArg {
    fn from(i: usize) -> Self {
        Self::Int(i64::try_from(i).unwrap_or(i64::MAX))
    }
}

impl From<u32> for TrArg {
    fn from(i: u32) -> Self {
        Self::Int(i64::from(i))
    }
}

impl From<f64> for TrArg {
    fn from(x: f64) -> Self {
        Self::Float(x)
    }
}

/// 文言の翻訳（キー・引数 → 画面の言語の文）。
pub type Tr = dyn Fn(&str, &[TrArg]) -> String + Send + Sync;

/// 進み具合（Python 版の `on_progress(kind, done, total)`）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// モデルの取得（バイト）。Python 版の `("model", done, total)`。
    Model { done: u64, total: u64 },
    /// モデルの読み込み中（`("load", 0, 0)`）。終わりは [`Progress::LoadDone`]。
    Load,
    /// 読み込みの終わり（`("load", None, None)`）。
    LoadDone,
    /// 文字起こし（秒）。Python 版の `("transcribe", done, total)`。
    Transcribe { done: f64, total: f64 },
    /// 文字起こしの終わり（`("transcribe", None, None)`。失敗・停止でも来る）。
    TranscribeDone,
}

type LogFn = dyn Fn(&str, Level) + Send + Sync;
type ProgressFn = dyn Fn(Progress) + Send + Sync;

/// 画面とのやり取り。処理は別のスレッドで走るので、どれもスレッドをまたいで呼べる形にする
/// （話者分離は、文字起こしと同時に、さらに別のスレッドで走り、ログと停止の問い合わせを呼ぶ）。
#[derive(Clone)]
pub struct Callbacks {
    pub on_log: Arc<LogFn>,
    /// 停止の問い合わせ（真になったら、できるだけ早く止める）。
    pub stop: Stop,
    pub tr: Arc<Tr>,
    pub on_progress: Option<Arc<ProgressFn>>,
}

impl Callbacks {
    pub fn new(
        on_log: impl Fn(&str, Level) + Send + Sync + 'static,
        stop: Stop,
        tr: impl Fn(&str, &[TrArg]) -> String + Send + Sync + 'static,
    ) -> Self {
        Self { on_log: Arc::new(on_log), stop, tr: Arc::new(tr), on_progress: None }
    }

    pub fn with_progress(mut self, f: impl Fn(Progress) + Send + Sync + 'static) -> Self {
        self.on_progress = Some(Arc::new(f));
        self
    }

    pub fn log(&self, msg: &str, level: Level) {
        (self.on_log)(msg, level);
    }

    pub fn t(&self, key: &str, args: &[TrArg]) -> String {
        (self.tr)(key, args)
    }

    pub fn stopped(&self) -> bool {
        self.stop.requested()
    }

    pub fn progress(&self, p: Progress) {
        if let Some(f) = &self.on_progress {
            f(p);
        }
    }
}
