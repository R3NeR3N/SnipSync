//! 音程を変えずに、音の速さを変える（Python 版 `core/player.py` の `_tempo_stages`・`stretch`）。

use crate::ffmpeg;
use ffmpeg::{ChannelLayout, filter, format, frame};
use snipsync_core::pyround::round_int;

/// atempo が一度に扱える最大の倍率。これより速いと、FFmpeg が異常終了する（捕まえられない）。
pub const MAX_TEMPO: f64 = 4.0;

/// rate 倍速を、atempo の段に分ける（各段は [`MAX_TEMPO`] 以下。例: 16 → [4, 4]、12 → [4, 3]）。
pub fn tempo_stages(rate: f64) -> Vec<f64> {
    let mut stages = Vec::new();
    let mut rate = rate;
    while rate > MAX_TEMPO + 1e-9 {
        stages.push(MAX_TEMPO);
        rate /= MAX_TEMPO;
    }
    stages.push(rate);
    stages
}

/// 音程を変えずに rate 倍速にする（FFmpeg の atempo）。失敗したら、音程が変わる単純な方法（[`stretch_linear`]）で代える。
/// samples は sr のモノラル。速度がほぼ 1 倍か、音が空なら、そのまま返す。
pub fn stretch(samples: &[f32], sr: u32, rate: f64) -> Vec<f32> {
    if (rate - 1.0).abs() < 1e-6 || samples.is_empty() {
        return samples.to_vec();
    }
    match atempo(samples, sr, rate) {
        Ok(out) if !out.is_empty() => out,
        _ => stretch_linear(samples, rate),
    }
}

/// 長さを 1/rate にする、線形補間の伸縮（音程も変わる）。
/// Python 版の `np.interp(np.linspace(0, len - 1, n), np.arange(len), samples)` と同じ計算順で、同じ値を返す。
pub fn stretch_linear(samples: &[f32], rate: f64) -> Vec<f32> {
    let len = samples.len();
    if len == 0 {
        return Vec::new();
    }
    let n = round_int(len as f64 / rate).max(1) as usize;
    let stop = (len - 1) as f64;
    let step = if n > 1 { stop / (n - 1) as f64 } else { 0.0 };
    (0..n)
        .map(|i| {
            // np.linspace: i * step（step が 0 なら 0）、最後の点だけは stop ちょうど。
            let x = if n > 1 && i == n - 1 { stop } else { i as f64 * step };
            interp(samples, x) as f32
        })
        .collect()
}

/// np.interp（点は 0, 1, .., len-1）。x は 0..=len-1 の中。
fn interp(fp: &[f32], x: f64) -> f64 {
    let last = fp.len() - 1;
    let j = (x.floor() as usize).min(last);
    if j == last || j as f64 == x {
        return f64::from(fp[j]);
    }
    let (y0, y1) = (f64::from(fp[j]), f64::from(fp[j + 1]));
    let slope = y1 - y0; // numpy は (y1 - y0) / (x1 - x0)。点の間隔は 1 なので、割っても同じ値
    slope * (x - j as f64) + y0
}

/// FFmpeg の atempo で伸縮する（abuffer → atempo を 1 段以上 → abuffersink）。
fn atempo(samples: &[f32], sr: u32, rate: f64) -> Result<Vec<f32>, ffmpeg::Error> {
    ffmpeg::init()?;
    let mut graph = filter::Graph::new();
    let args = format!("time_base=1/{sr}:sample_rate={sr}:sample_fmt=flt:channel_layout=mono");
    graph.add(&filter::find("abuffer").ok_or(ffmpeg::Error::FilterNotFound)?, "in", &args)?;
    graph.add(&filter::find("abuffersink").ok_or(ffmpeg::Error::FilterNotFound)?, "out", "")?;
    let spec: Vec<String> = tempo_stages(rate).iter().map(|s| format!("atempo={s}")).collect();
    graph.output("in", 0)?.input("out", 0)?.parse(&spec.join(","))?;
    graph.validate()?;

    let mut out = Vec::with_capacity((samples.len() as f64 / rate) as usize + sr as usize);
    let block = sr.max(1) as usize; // Python 版と同じく、1 秒ずつ渡す
    for (i, part) in samples.chunks(block).enumerate() {
        let mut f = frame::Audio::new(
            format::Sample::F32(format::sample::Type::Packed),
            part.len(),
            ChannelLayout::MONO,
        );
        f.set_rate(sr);
        f.set_pts(Some((i * block) as i64));
        f.plane_mut::<f32>(0).copy_from_slice(part);
        graph.get("in").ok_or(ffmpeg::Error::FilterNotFound)?.source().add(&f)?;
        drain(&mut graph, &mut out)?;
    }
    graph.get("in").ok_or(ffmpeg::Error::FilterNotFound)?.source().flush()?;
    drain(&mut graph, &mut out)?;
    Ok(out)
}

/// 出口にたまった音を、取り出せるだけ取り出す。
fn drain(graph: &mut filter::Graph, out: &mut Vec<f32>) -> Result<(), ffmpeg::Error> {
    let mut pulled = frame::Audio::empty();
    loop {
        let mut ctx = graph.get("out").ok_or(ffmpeg::Error::FilterNotFound)?;
        match ctx.sink().frame(&mut pulled) {
            Ok(()) => {
                if !matches!(pulled.format(), format::Sample::F32(_)) || pulled.channels() != 1 {
                    return Err(ffmpeg::Error::InvalidData); // atempo は、受け取った形式（float・モノラル）のまま返すはず
                }
                out.extend_from_slice(&pulled.plane::<f32>(0)[..pulled.samples()]);
            }
            Err(ffmpeg::Error::Eof) => return Ok(()),
            Err(ffmpeg::Error::Other { errno }) if errno == ffmpeg::util::error::EAGAIN => {
                return Ok(());
            }
            Err(e) => return Err(e),
        }
    }
}
