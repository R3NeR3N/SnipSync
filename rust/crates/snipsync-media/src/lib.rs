//! 動画・音声の読み込み。FFmpeg（ffmpeg-next）をアプリに組み込んで使う。

pub use ffmpeg_next as ffmpeg;

use std::path::Path;

/// ファイルの長さ（秒）。長さの分からないファイルは None。
pub fn duration(path: &Path) -> Result<Option<f64>, ffmpeg::Error> {
    ffmpeg::init()?;
    let input = ffmpeg::format::input(path)?;
    let d = input.duration();
    Ok((d > 0).then(|| d as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE)))
}
