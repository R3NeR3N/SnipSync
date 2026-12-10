//! 音声の読み込み（Python 版 `core/vad.py` の `_decode_track`・`_mix_into`・`decode_mix`）。
//!
//! 変換（サンプルレート・チャンネル・形式）は、PyAV の `AudioResampler` と同じく FFmpeg のフィルター
//! （abuffer → aformat → abuffersink）で行う。デコーダーの設定（pkt_timebase）も PyAV に合わせてある。

use std::fmt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc;
use std::thread;

use crate::ffmpeg::{self, ChannelLayout, Rational, codec, filter, format, frame, media};
use crate::open_input;

/// 文字起こし・VAD・波形に使うサンプルレート。
pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Debug)]
pub enum DecodeError {
    Ffmpeg(ffmpeg::Error),
    /// 止める印が立った。
    Cancelled,
    /// 途中で音声の形式（サンプルの形式・チャンネル・レート）が変わった。PyAV の `AudioResampler` と同じく扱わない。
    FormatChanged,
}

impl From<ffmpeg::Error> for DecodeError {
    fn from(e: ffmpeg::Error) -> Self {
        Self::Ffmpeg(e)
    }
}

impl fmt::Display for DecodeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Ffmpeg(e) => write!(f, "{e}"),
            Self::Cancelled => f.write_str("音声の読み込みを止めました"),
            Self::FormatChanged => f.write_str("音声の形式が途中で変わりました"),
        }
    }
}

impl std::error::Error for DecodeError {}

/// 音声ストリームの数。
pub fn audio_stream_count(path: &Path) -> Result<usize, ffmpeg::Error> {
    Ok(open_input(path)?
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Audio)
        .count())
}

/// 音声ストリーム idx（音声の中での番号）を、sr の mono 16bit にして返す。cancel が立ったら止める。
pub fn decode_track(
    path: &Path,
    idx: usize,
    sr: u32,
    cancel: &AtomicBool,
) -> Result<Vec<i16>, DecodeError> {
    decode_track_until(path, idx, sr, &|| cancel.load(Ordering::Relaxed))
}

fn decode_track_until(
    path: &Path,
    idx: usize,
    sr: u32,
    stop: &dyn Fn() -> bool,
) -> Result<Vec<i16>, DecodeError> {
    let mut input = open_input(path)?;
    let stream = input
        .streams()
        .filter(|s| s.parameters().medium() == media::Type::Audio)
        .nth(idx)
        .ok_or(ffmpeg::Error::StreamNotFound)?;
    let (index, time_base) = (stream.index(), stream.time_base());
    let mut decoder = codec::Context::from_parameters(stream.parameters())?.decoder();
    decoder.set_packet_time_base(time_base);
    let mut decoder = decoder.audio()?;
    let mut resampler = Resampler { sr, time_base, state: State::Unset };
    let mut out = Vec::new();
    let mut packet = ffmpeg::Packet::empty();
    loop {
        if stop() {
            return Err(DecodeError::Cancelled);
        }
        // PyAV と同じく、読み込みの誤りは（ffmpeg-next の packets() のように読み飛ばさず）誤りにする。
        match packet.read(&mut input) {
            Ok(()) => {}
            Err(ffmpeg::Error::Eof) => break,
            Err(e) => return Err(e.into()),
        }
        if packet.stream() == index {
            decoder.send_packet(&packet)?;
            receive(&mut decoder, &mut resampler, &mut out)?;
        }
    }
    decoder.send_eof()?;
    receive(&mut decoder, &mut resampler, &mut out)?;
    resampler.flush(&mut out)?;
    Ok(out)
}

fn receive(
    decoder: &mut codec::decoder::Audio,
    resampler: &mut Resampler,
    out: &mut Vec<i16>,
) -> Result<(), DecodeError> {
    let mut frame = frame::Audio::empty();
    loop {
        match decoder.receive_frame(&mut frame) {
            Ok(()) => resampler.push(&frame, out)?,
            Err(e) if again_or_eof(&e) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
}

fn again_or_eof(e: &ffmpeg::Error) -> bool {
    matches!(e, ffmpeg::Error::Eof) || *e == (ffmpeg::Error::Other { errno: ffmpeg::error::EAGAIN })
}

/// 最初のフレームの形式（PyAV の `AudioResampler.template`）。
#[derive(Clone, Copy, PartialEq)]
struct Template {
    format: format::Sample,
    layout: ChannelLayout,
    rate: u32,
}

impl Template {
    fn of(frame: &frame::Audio) -> Self {
        Self { format: frame.format(), layout: frame.channel_layout(), rate: frame.rate() }
    }
}

enum State {
    Unset,
    /// 最初から sr の mono 16bit（変換しない）。
    Passthrough(Template),
    Graph(Template, filter::Graph),
}

/// PyAV の `AudioResampler(format="s16", layout="mono", rate=sr)`。
struct Resampler {
    sr: u32,
    time_base: Rational,
    state: State,
}

impl Resampler {
    fn push(&mut self, frame: &frame::Audio, out: &mut Vec<i16>) -> Result<(), DecodeError> {
        if let State::Unset = self.state {
            let t = Template::of(frame);
            self.state = if t.format == format::Sample::I16(format::sample::Type::Packed)
                && t.layout == ChannelLayout::MONO
                && t.rate == self.sr
            {
                State::Passthrough(t)
            } else {
                State::Graph(t, self.graph(t)?)
            };
        }
        match &mut self.state {
            State::Unset => unreachable!("直前で決めた"),
            State::Passthrough(t) => {
                if Template::of(frame) != *t {
                    return Err(DecodeError::FormatChanged);
                }
                out.extend_from_slice(frame.plane::<i16>(0));
                Ok(())
            }
            State::Graph(t, graph) => {
                if Template::of(frame) != *t {
                    return Err(DecodeError::FormatChanged);
                }
                graph.get("in").expect("abuffer がある").source().add(frame)?;
                drain(graph, out)
            }
        }
    }

    fn flush(&mut self, out: &mut Vec<i16>) -> Result<(), DecodeError> {
        if let State::Graph(_, graph) = &mut self.state {
            graph.get("in").expect("abuffer がある").source().flush()?;
            drain(graph, out)?;
        }
        Ok(())
    }

    fn graph(&self, t: Template) -> Result<filter::Graph, ffmpeg::Error> {
        let find = |name| filter::find(name).ok_or(ffmpeg::Error::FilterNotFound);
        let mut graph = filter::Graph::new();
        let src = format!(
            "time_base={}/{}:sample_rate={}:sample_fmt={}:channel_layout={}",
            self.time_base.numerator(),
            self.time_base.denominator(),
            t.rate,
            t.format.name(),
            layout_name(t.layout),
        );
        graph.add(&find("abuffer")?, "in", &src)?;
        let fmt = format!("sample_rates={}:sample_fmts=s16:channel_layouts=mono", self.sr);
        graph.add(&find("aformat")?, "fmt", &fmt)?;
        graph.add(&find("abuffersink")?, "out", "")?;
        let mut aformat = graph.get("fmt").expect("足した");
        graph.get("in").expect("足した").link(0, &mut aformat, 0);
        aformat.link(0, &mut graph.get("out").expect("足した"), 0);
        graph.validate()?;
        Ok(graph)
    }
}

/// abuffer に渡すチャンネル配置。PyAV は名前（`stereo` など）を渡すが、同じ配置に読まれる書き方にする。
/// 並びの決まった配置（NATIVE）は bit の 16 進、それ以外は「N チャンネル（並びなし）」。
/// 並びを個別に持つ配置（CUSTOM）は、unsafe を使わずには中身を読めないため、並びなしとして扱う（PyAV と違いうる）。
fn layout_name(layout: ChannelLayout) -> String {
    if layout.0.order == ffmpeg::ffi::AVChannelOrder::AV_CHANNEL_ORDER_NATIVE {
        format!("0x{:x}", layout.bits())
    } else {
        format!("{}c", layout.channels())
    }
}

fn drain(graph: &mut filter::Graph, out: &mut Vec<i16>) -> Result<(), DecodeError> {
    let mut frame = frame::Audio::empty();
    let mut sink = graph.get("out").expect("abuffersink がある");
    loop {
        match sink.sink().frame(&mut frame) {
            Ok(()) => out.extend_from_slice(frame.plane::<i16>(0)),
            Err(e) if again_or_eof(&e) => return Ok(()),
            Err(e) => return Err(e.into()),
        }
    }
}

/// track（16bit）を mix（float32、足りなければ伸ばす）に加える。
pub fn mix_into(mix: &mut Vec<f32>, track: &[i16]) {
    if track.len() > mix.len() {
        mix.resize(track.len(), 0.0);
    }
    for (m, &t) in mix.iter_mut().zip(track) {
        *m += f32::from(t) / 32768.0;
    }
}

/// 全音声ストリームを sr の mono float32 にして加算する（-1..1 にクリップ）。cancel が立ったら止める。
///
/// 多トラック収録（マイク別録り等）で、どのトラックの声も拾うため。2 本以上なら、トラックごとにスレッドで読む。
/// 足す順は終わった順だが、値は 16bit の整数 / 32768 なので、256 本までの和は float32 で丸めが起きず、順に依らない。
pub fn decode_mix(path: &Path, sr: u32, cancel: &AtomicBool) -> Result<Vec<f32>, DecodeError> {
    let count = audio_stream_count(path)?;
    let cpus = thread::available_parallelism().map_or(2, |n| n.get());
    let workers = if count < 2 { count } else { (cpus / 2).min(count).clamp(2, 4) };
    let next = AtomicUsize::new(0);
    let failed = AtomicBool::new(false);
    let stop = || cancel.load(Ordering::Relaxed) || failed.load(Ordering::Relaxed);
    let mut mix = Vec::new();
    thread::scope(|scope| {
        let (tx, rx) = mpsc::channel();
        for _ in 0..workers {
            let tx = tx.clone();
            let (next, stop) = (&next, &stop);
            scope.spawn(move || {
                loop {
                    let idx = next.fetch_add(1, Ordering::Relaxed);
                    if idx >= count {
                        break;
                    }
                    let result = decode_track_until(path, idx, sr, stop);
                    let ok = result.is_ok();
                    if tx.send(result).is_err() || !ok {
                        break;
                    }
                }
            });
        }
        drop(tx);
        let mut first_error = None;
        for result in rx {
            match result {
                Ok(track) => mix_into(&mut mix, &track),
                Err(e) => {
                    failed.store(true, Ordering::Relaxed); // ほかのトラックも止める
                    first_error.get_or_insert(e);
                }
            }
        }
        first_error.map_or(Ok(()), Err)
    })?;
    for m in &mut mix {
        *m = m.clamp(-1.0, 1.0);
    }
    Ok(mix)
}
