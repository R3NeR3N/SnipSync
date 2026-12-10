//! カット区間（v1 chunks）から、字幕用のカット後音声を組み立てる（Python 版 `core/audiocut.py`）。
//!
//! chunks はタイムラインそのものなので、字幕の時刻が厳密にそろう。numpy の `interp`・`linspace` と
//! Python の `round()`（偶数丸め）を、同じ値になるように写してある。

use std::fs;
use std::io;
use std::path::Path;

use snipsync_core::pyround::round_int;
use snipsync_core::{CUT_SPEED, Chunk};

/// 元音声 samples（サンプルレート sr、mono）に chunks を当てた音声を返す。
///
/// 速度 [`CUT_SPEED`] 以上は除く。速度が 1 でない区間は、線形補間で長さを 1/速度 にする。区間の位置は、
/// 小数のまま累積したタイムライン上のフレームをサンプルへ丸めて決める（誤差が溜まらない）。
pub fn render_cut_audio(samples: &[f32], chunks: &[Chunk], tb: f64, sr: u32) -> Vec<f32> {
    let n = samples.len() as i64;
    let sr = f64::from(sr);
    let mut out = Vec::new();
    let mut acc = 0.0; // タイムライン上の累積フレーム数（小数）
    for c in chunks {
        if c.speed >= CUT_SPEED {
            continue;
        }
        let sp = if c.speed > 0.0 { c.speed } else { 1.0 };
        let frames = (c.end - c.start) as f64 / sp;
        let out_a = round_int(acc / tb * sr);
        let out_b = round_int((acc + frames) / tb * sr);
        acc += frames;
        let want = out_b - out_a;
        if want < 1 {
            continue;
        }
        let want = want as usize;
        let a = n.min(0.max(round_int(c.start as f64 / tb * sr)));
        let b = n.min(a.max(round_int(c.end as f64 / tb * sr)));
        let seg = &samples[a as usize..b as usize];
        if sp != 1.0 {
            if seg.len() > 1 {
                out.extend(interp_stretch(seg, want));
            } else {
                out.resize(out.len() + want, 0.0);
            }
        } else if seg.len() >= want {
            // 等速: ±数サンプルの丸めは切り詰め、元音声が短いときは無音で埋める（引き伸ばすと字幕がずれる）。
            out.extend_from_slice(&seg[..want]);
        } else {
            out.extend_from_slice(seg);
            out.resize(out.len() + want - seg.len(), 0.0);
        }
    }
    out
}

/// `np.interp(np.linspace(0, len(seg) - 1, want), np.arange(len(seg)), seg).astype(np.float32)`。seg は 2 つ以上。
fn interp_stretch(seg: &[f32], want: usize) -> impl Iterator<Item = f32> + '_ {
    // linspace: i 番目は i * step、最後はちょうど stop。1 点だけなら 0。
    let stop = (seg.len() - 1) as f64;
    let step = stop / want.saturating_sub(1).max(1) as f64;
    (0..want).map(move |i| {
        let x = if want > 1 && i == want - 1 { stop } else { i as f64 * step };
        interp_at(seg, x) as f32
    })
}

/// numpy の `interp`（xp が 0, 1, 2, ..、fp が seg）の 1 点。式は numpy の `arr_interp` と同じ。
fn interp_at(seg: &[f32], x: f64) -> f64 {
    let last = seg.len() - 1;
    let dy = |k: usize| f64::from(seg[k]);
    if x.is_nan() {
        return x;
    }
    if x > last as f64 {
        return dy(last);
    }
    if x < 0.0 {
        return dy(0);
    }
    let j = x.floor() as usize;
    if j == last || j as f64 == x {
        return dy(j);
    }
    let (xj, xj1) = (j as f64, (j + 1) as f64);
    let slope = (dy(j + 1) - dy(j)) / (xj1 - xj);
    let mut r = slope * (x - xj) + dy(j);
    if r.is_nan() {
        r = slope * (x - xj1) + dy(j + 1);
        if r.is_nan() && dy(j) == dy(j + 1) {
            r = dy(j);
        }
    }
    r
}

/// float32（-1..1）の mono 音声を 16bit PCM の WAV に書く（Python の `wave` と同じ 44 バイトの見出し）。
pub fn write_wav(path: &Path, samples: &[f32], sr: u32) -> io::Result<()> {
    let data_len = u32::try_from(samples.len() * 2)
        .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "WAV に入らない長さ"))?;
    let mut b = Vec::with_capacity(44 + samples.len() * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // モノラル
    b.extend_from_slice(&sr.to_le_bytes());
    b.extend_from_slice(&(sr * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    for &s in samples {
        // numpy と同じく、掛け算は float32 のまま、整数へは 0 の側へ切り捨てる。
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        b.extend_from_slice(&v.to_le_bytes());
    }
    fs::write(path, b)
}
