//! 文字起こしのエンジンの共通の形。
//!
//! 音声は 16kHz・モノラル・f32（-1.0〜1.0）。結果は、行（[`Seg`]）と、行の中の語の時刻（秒）。時刻は、渡した音声の頭を 0 秒とする。
//! 行・語の型は、抜けの埋め直し・混在言語（`snipsync-core`）と同じものを使う。

use std::fmt;
use std::sync::Arc;

pub use snipsync_core::gapfill::{Seg, Word};

use crate::options::DecodeOptions;

/// 音声の標本の速さ（Whisper が受け取る速さ）。
pub const SAMPLE_RATE: usize = 16000;

/// 録音全体の情報（faster-whisper の `TranscriptionInfo` のうち、使うもの）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TranscriptInfo {
    /// 音声の長さ（秒）。
    pub duration: f64,
    /// 文字にした言語（判定したか、指定したもの）。
    pub language: Option<String>,
    /// 判定の確からしさ（言語を指定したときは 1.0）。
    pub language_probability: f64,
    /// 言語ごとの確からしさ（高い順）。判定しなかったときは空。
    pub all_language_probs: Vec<(String, f64)>,
}

/// 文字起こしの結果。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    pub segments: Vec<Seg>,
    pub info: TranscriptInfo,
}

/// 「停止」の問い合わせ。エンジンの中（whisper.cpp の計算の途中）からも呼ぶので、スレッドをまたいで持てる形にする。
#[derive(Clone)]
pub struct Stop(Arc<dyn Fn() -> bool + Send + Sync>);

impl Stop {
    pub fn new(f: impl Fn() -> bool + Send + Sync + 'static) -> Self {
        Self(Arc::new(f))
    }

    /// 止めない。
    pub fn never() -> Self {
        Self::new(|| false)
    }

    pub fn requested(&self) -> bool {
        (self.0)()
    }
}

impl fmt::Debug for Stop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Stop")
    }
}

/// 文字起こしの失敗。
#[derive(Debug)]
pub enum TranscribeError {
    /// 利用者の「停止」でやめた（Python 版の `Stopped`）。
    Stopped,
    /// モデルを読めない（壊れている・形式が違う・無い）。
    Model(String),
    /// エンジンの計算の失敗。
    Engine(String),
}

impl fmt::Display for TranscribeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Stopped => f.write_str("停止しました"),
            Self::Model(m) => write!(f, "モデルを読めません: {m}"),
            Self::Engine(m) => write!(f, "文字起こしに失敗しました: {m}"),
        }
    }
}

impl std::error::Error for TranscribeError {}

/// 文字起こしのエンジン。
///
/// 引数は faster-whisper の名前で渡す（[`DecodeOptions`]）。エンジンが写せない引数は、そのエンジンの説明に書く。
pub trait Transcriber {
    /// 音声を文字にする。`opts.language` が None なら、冒頭 30 秒から言語を判定して、その言語で文字にする
    /// （判定の結果は `info` に入る）。`stop` が真になったら、できるだけ早く [`TranscribeError::Stopped`] を返す。
    fn transcribe(
        &mut self,
        samples: &[f32],
        opts: &DecodeOptions,
        stop: &Stop,
    ) -> Result<Transcript, TranscribeError>;

    /// 冒頭 30 秒から言語を判定する。(言語, 確からしさ)。
    fn detect_language(&mut self, samples: &[f32]) -> Result<(String, f64), TranscribeError>;

    /// 直前の文字起こしを、GPU で計算したか（エンジンが実際に選んだ装置。頼んだ装置ではない）。
    fn ran_on_gpu(&self) -> bool {
        false
    }

    /// GPU を頼んだのに、直前の文字起こしを CPU で計算したときの理由（エンジンの言葉のまま。Python 版の
    /// `log_gpu_fallback` に、例外の文をそのまま出すのと同じ）。GPU で計算した・GPU を頼んでいなければ None。
    fn gpu_unavailable_reason(&self) -> Option<String> {
        None
    }
}
