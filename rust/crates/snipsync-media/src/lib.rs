//! 動画・音声の読み込み。FFmpeg（ffmpeg-next）をアプリに組み込んで使う。

pub use ffmpeg_next as ffmpeg;

pub mod audiocut;
pub mod decode;
pub mod probe;
pub mod waveform;

use std::path::Path;

/// メディアファイルを開く。FFmpeg の読み込みは、ローカルのファイルだけに制限する。
///
/// 制限しないと、ファイル名（`http://…`・`concat:…`）や、再生リスト（.m3u8 など）の中身に従って、
/// FFmpeg がネット上の URL を読みに行く。読み込みは、すべてこの関数を通す。
pub fn open_input(path: &Path) -> Result<ffmpeg::format::context::Input, ffmpeg::Error> {
    ffmpeg::init()?;
    let mut options = ffmpeg::Dictionary::new();
    options.set("protocol_whitelist", "file");
    ffmpeg::format::input_with_dictionary(path, options)
}

/// ファイルの長さ（秒）。長さの分からないファイルは None。
pub fn duration(path: &Path) -> Result<Option<f64>, ffmpeg::Error> {
    let input = open_input(path)?;
    let d = input.duration();
    Ok((d > 0).then(|| d as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE)))
}

// 再生（Phase 2C）
pub mod player;
pub mod stretch;
