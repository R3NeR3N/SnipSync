//! SnipSync の文字起こし。Python 版（faster-whisper）を、whisper.cpp（whisper-rs）へ移した。
//!
//! Python 版が正解の参照で、次のものを移した（突き合わせは `tests/golden.rs`）。
//! - [`transcriber`]: 文字起こしのエンジンの共通の形（[`Transcriber`]）。あとで ONNX のエンジン（sherpa-onnx の
//!   Parakeet など）を足せるように、音声（16kHz・モノラル・f32）→ 行と語の時刻、だけを約束する。
//! - [`options`]: `core/pipeline.py` の `transcribe_kwargs`・`_hotwords`・`_cpu_kwargs` と、抜けの埋め直し・
//!   混在言語に渡す引数の整え方。エンジンに依存しない、faster-whisper の引数の名前のまま持つ。
//! - [`words`]: faster-whisper の語の区切り（`split_to_word_tokens`）と句読点の併合（`merge_punctuations`）。
//! - [`models`]: `core/models.py` のモデルの一覧・置き場・取得・更新の確認・`lang_hint` を、GGML のモデルに合わせた。
//! - [`whisper_cpp`]: whisper.cpp のエンジン。faster-whisper の引数を whisper.cpp の設定へ写す。
//! - [`decode`]: `core/pipeline.py` の `_decode`（言語の判定・混在言語・抜けの埋め直し）を、[`Transcriber`] でつなぐ。
//!
//! GPU（Vulkan）は feature `vulkan` で足せる（ビルドに Vulkan SDK が要る）。配布物は Vulkan 版。

/// GPU（Vulkan）で文字起こしできるビルドか（feature `vulkan`）。設定の「GPU を使う」を出すかどうか
/// （Python 版の `cuda_available`）。PC に使える GPU があるかは、文字起こしのときに whisper.cpp が決める。
pub const GPU_BUILD: bool = cfg!(feature = "vulkan");

pub mod decode;
pub mod models;
pub mod options;
pub mod transcriber;
pub mod whisper_cpp;
pub mod words;

pub use transcriber::{Stop, TranscribeError, Transcriber, Transcript, TranscriptInfo};
