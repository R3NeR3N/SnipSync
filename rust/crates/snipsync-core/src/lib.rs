//! SnipSync の画面を知らない処理。Python 版 `src/snipsync/core/` からの移植で、`rust/golden/` の正解データと
//! 同じ値を返すことを `tests/golden.rs` が確かめる。
//!
//! 区間（chunk）は、auto-editor の v1 JSON と同じ「開始フレーム・終了フレーム・速度」。速度 [`CUT_SPEED`] はカット。

pub mod boundaries;
pub mod budoux;
pub mod editor;
pub mod gapfill;
pub mod manualcuts;
pub mod mixedlang;
pub mod nle;
pub mod polish;
pub mod punctuation;
pub mod pyround;
pub mod pystr;
pub mod session;
pub mod speaker_cleanup;
pub mod subtitles;
pub mod timemap;
pub mod transcript;

/// この速度の区間は、カット（auto-editor の v1 JSON の決まり）。
pub const CUT_SPEED: f64 = 99999.0;

/// 区間。フレームは元の動画の、速度は 1.0 が等速、[`CUT_SPEED`] がカット。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chunk {
    pub start: i64,
    pub end: i64,
    pub speed: f64,
}

impl Chunk {
    pub const fn new(start: i64, end: i64, speed: f64) -> Self {
        Self { start, end, speed }
    }

    pub fn is_cut(&self) -> bool {
        self.speed >= CUT_SPEED
    }
}

/// 字幕 1 件。時刻は編集後（カット後）の秒。
#[derive(Clone, Debug, PartialEq)]
pub struct Cue {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub speaker: Option<i64>,
}

/// 話者の表示名（Python 版 `subtitles.speaker_label`）。names（番号 → 名前）に名前があればそれ、無ければ「話者N」。
/// lang が "ja" 以外なら「Speaker N」。
pub fn speaker_label(
    index: i64,
    lang: &str,
    names: Option<&std::collections::HashMap<i64, String>>,
) -> String {
    if let Some(name) = names.and_then(|n| n.get(&index)).filter(|n| !n.is_empty()) {
        return name.clone();
    }
    if lang == "ja" { format!("話者{}", index + 1) } else { format!("Speaker {}", index + 1) }
}
