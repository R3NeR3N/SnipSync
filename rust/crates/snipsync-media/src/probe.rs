//! 動画・音声の情報（fps・長さ・解像度・映像のコーデック）。Python 版 `core/autoeditor.py` の PyAV を使う探査
//! （`_probe_fps_av`・`probe_duration`・`probe_resolution`・`probe_video_codec`）。読めないときは、どれも None（Python 版は例外を握りつぶす）。

use std::path::Path;

use crate::ffmpeg::{self, Rational, codec, format, media};
use crate::open_input;

/// 動画の fps。PyAV の `stream.average_rate or stream.guessed_rate` と同じ決め方（[`fps_from_rates`]）。
pub fn probe_fps(path: &Path) -> Option<f64> {
    let input = open_input(path).ok()?;
    let stream = first_video(&input)?;
    let params = stream.parameters();
    let codec_id = params.id();
    let codec_rate = codec::Context::from_parameters(params).ok()?.frame_rate();
    let avg = stream.avg_frame_rate();
    fps_from_rates(avg, guess_frame_rate(stream.rate(), avg, codec_id, codec_rate))
}

/// 平均の fps が読めればそれ、無ければ推定の fps。分子か分母が 0 の値は「無い」（PyAV の `avrational_to_fraction`）。
pub fn fps_from_rates(average: Rational, guessed: Rational) -> Option<f64> {
    [average, guessed]
        .into_iter()
        .find(|r| r.numerator() != 0 && r.denominator() != 0)
        .map(|r| f64::from(r.numerator()) / f64::from(r.denominator()))
}

/// FFmpeg の `av_guess_frame_rate`（libavformat/avformat.c）を写したもの。ffmpeg-next に包みが無く、unsafe を使わずには
/// 呼べないため。`codec_rate` は、FFmpeg の内部のデコーダーの framerate の代わりに、ストリームの情報の framerate を使う
/// （`avformat_find_stream_info` の終わりに、内部の値が写される）。
pub fn guess_frame_rate(
    r_frame_rate: Rational,
    avg: Rational,
    codec_id: codec::Id,
    codec_rate: Rational,
) -> Rational {
    let valid = |r: Rational| r.numerator() > 0 && r.denominator() > 0;
    let mut fr = r_frame_rate;
    if valid(avg) && valid(fr) && q2d(avg) < 70.0 && q2d(fr) > 210.0 {
        fr = avg;
    }
    if has_fields(codec_id)
        && valid(codec_rate)
        && (fr.numerator() == 0
            || q2d(codec_rate) < q2d(fr) * 0.7 && (1.0 - q2d(avg / fr)).abs() > 0.1)
    {
        fr = codec_rate;
    }
    fr
}

/// `av_q2d`。
fn q2d(r: Rational) -> f64 {
    f64::from(r.numerator()) / f64::from(r.denominator())
}

/// コーデックの記述子に `AV_CODEC_PROP_FIELDS` があるか（FFmpeg 8.1 の codec_desc.c。PyAV の Codec.properties で確認）。
fn has_fields(id: codec::Id) -> bool {
    matches!(id, codec::Id::H264 | codec::Id::MPEG1VIDEO | codec::Id::MPEG2VIDEO | codec::Id::VC1)
}

/// メディア全体の長さ（秒）。Python 版と同じく、長さが分からない・0 のときだけ None（負の値もそのまま返す）。
pub fn probe_duration(path: &Path) -> Option<f64> {
    let d = open_input(path).ok()?.duration();
    (d != ffmpeg::ffi::AV_NOPTS_VALUE && d != 0)
        .then(|| d as f64 / f64::from(ffmpeg::ffi::AV_TIME_BASE))
}

/// 動画の (幅, 高さ)。映像が無い・読めない場合は None。
pub fn probe_resolution(path: &Path) -> Option<(u32, u32)> {
    let input = open_input(path).ok()?;
    let stream = first_video(&input)?;
    let video =
        codec::Context::from_parameters(stream.parameters()).ok()?.decoder().video().ok()?;
    Some((video.width(), video.height()))
}

/// 最初の映像のコーデック名（"h264"・"hevc"・"mpeg4" など）。映像が無い・読めない場合は None。
///
/// PyAV の `codec_context.name` と同じく、FFmpeg がそのコーデックに選ぶデコーダーの名前（AV1 は "libdav1d"）。
pub fn probe_video_codec(path: &Path) -> Option<String> {
    let input = open_input(path).ok()?;
    let stream = first_video(&input)?;
    Some(codec::decoder::find(stream.parameters().id())?.name().to_string())
}

/// 最初の映像ストリーム（PyAV の `container.streams.video[0]`。カバー画像も映像に数える）。
fn first_video(input: &format::context::Input) -> Option<format::stream::Stream<'_>> {
    input.streams().find(|s| s.parameters().medium() == media::Type::Video)
}
