//! SnipSync の声のある区間の検出（Silero VAD）と話者分離（pyannote segmentation-3.0＋3D-Speaker CAM++）。
//!
//! Python 版が正解の参照で、次のものを移した。
//! - [`vad`]: `core/vad.py` の `detect_speech`・`speech_to_chunks`・`write_v1`・`read_v1_chunks`
//!   （音声の読み込み `decode_mix` は snipsync-media にある）。
//! - [`models`]: `core/diarize.py` のモデルの取得と SHA-256 の検証（`ensure_models` ほか）と、Silero VAD のモデルの取得。
//! - [`diarize`]: `core/diarize.py` の `diarize`・`label_embeddings`・`merge_similar_small_labels`・`worker_threads`。
//!
//! 推論は公式の sherpa-onnx クレート（k2-fsa、onnxruntime を含む静的ライブラリをビルド時に取る）で行う。
//! 突き合わせ: 計算だけの部分は `tests/golden.rs`（ちょうど一致）、モデルを使う部分は `tests/models.rs`
//! （同じ音声で Python 版と比べる。ignore）。

pub mod diarize;
pub mod models;
pub mod vad;

/// 使っている sherpa-onnx の版。
pub fn sherpa_version() -> &'static str {
    sherpa_onnx::version()
}
