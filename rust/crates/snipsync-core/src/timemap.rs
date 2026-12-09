//! 編集後の時刻 ⇔ 元の動画の時刻の対応（Python 版 `core/timemap.py` と `core/player.py` の `segments_from_chunks`）。
//!
//! 字幕の時刻はカット後の時間軸。カットを足すと、それより後の字幕は前へ詰まる。

use crate::pyround::{round_int, round_to};
use crate::{Chunk, Cue};

/// 付け直したあと、これより短くなった字幕は消す（もともと短い字幕は、カットに触れていなければ残す）。
pub const MIN_CUE_LENGTH: f64 = 0.05;

/// 付け直したあとも字幕として残すか。カットで短くなって、短すぎるものだけを消す。
pub fn survives_retime(old_length: f64, new_length: f64) -> bool {
    new_length >= MIN_CUE_LENGTH || new_length >= old_length - 1e-6
}

/// 残る区間 1 つの、編集後と元の時刻。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Segment {
    pub edited_start: f64,
    pub edited_end: f64,
    pub source_start: f64,
    pub source_end: f64,
    pub speed: f64,
}

/// 区間から、残る所の対応を作る（カットした所は除く）。
pub fn segments_from_chunks(chunks: &[Chunk], tb: f64) -> Vec<Segment> {
    let mut out = Vec::new();
    let mut acc = 0.0;
    for c in chunks.iter().filter(|c| !c.is_cut()) {
        let sp = if c.speed > 0.0 { c.speed } else { 1.0 };
        let frames = (c.end - c.start) as f64 / sp;
        out.push(Segment {
            edited_start: acc / tb,
            edited_end: (acc + frames) / tb,
            source_start: c.start as f64 / tb,
            source_end: c.end as f64 / tb,
            speed: sp,
        });
        acc += frames;
    }
    out
}

#[derive(Clone, Debug)]
pub struct TimeMap {
    pub segments: Vec<Segment>,
}

impl TimeMap {
    pub fn new(chunks: &[Chunk], tb: f64) -> Self {
        Self { segments: segments_from_chunks(chunks, tb) }
    }

    /// 編集後の長さ（秒）。
    pub fn duration(&self) -> f64 {
        self.segments.last().map_or(0.0, |s| s.edited_end)
    }

    /// 編集後の時刻 → 元の時刻。end=true は字幕の「終わり」の時刻で、区間の継ぎ目（カットの直前）ちょうどなら、
    /// 次の区間の頭（カットの向こう側）ではなく、手前の区間の終わりとみなす。
    pub fn edited_to_source(&self, t: f64, end: bool) -> f64 {
        if self.segments.is_empty() {
            return 0.0;
        }
        let i = self.segments.partition_point(|s| s.edited_start <= t).saturating_sub(1);
        if end && i > 0 && (t - self.segments[i].edited_start).abs() < 1e-9 {
            return self.segments[i - 1].source_end;
        }
        let s = &self.segments[i];
        s.source_end.min(s.source_start + (t - s.edited_start).max(0.0) * s.speed)
    }

    /// 元の時刻 → 編集後の時刻。切られた所を指していたら、次に残る所の頭へ送る。
    pub fn source_to_edited(&self, t: f64) -> f64 {
        for s in &self.segments {
            if t < s.source_start {
                return s.edited_start;
            }
            if t < s.source_end {
                return s.edited_start + (t - s.source_start) / s.speed;
            }
        }
        self.duration()
    }
}

/// カットを足す前の時間軸（old）の字幕を、足したあと（new）に付け直す。短くなりすぎた字幕は除く。
pub fn retime_cues(cues: &[Cue], old: &TimeMap, new: &TimeMap) -> Vec<Cue> {
    cues.iter()
        .filter_map(|c| {
            let s = new.source_to_edited(old.edited_to_source(c.start, false));
            let e = new.source_to_edited(old.edited_to_source(c.end, true));
            survives_retime(c.end - c.start, e - s).then(|| Cue {
                start: round_to(s, 3),
                end: round_to(e, 3),
                text: c.text.clone(),
                speaker: c.speaker,
            })
        })
        .collect()
}

/// 秒を、タイムラインの目盛りの形（時:分:秒:フレーム）にする。fps が分からなければ（None・0 以下）、時:分:秒.1。
pub fn timecode(seconds: f64, fps: Option<f64>) -> String {
    let seconds = seconds.max(0.0);
    match fps {
        Some(fps) if fps > 0.0 => {
            let base = round_int(fps).max(1);
            let total = round_int(seconds * base as f64);
            let (h, rest) = (total / (3600 * base), total % (3600 * base));
            let (m, rest) = (rest / (60 * base), rest % (60 * base));
            format!("{h:02}:{m:02}:{:02}:{:02}", rest / base, rest % base)
        }
        _ => {
            let tenths = round_int(seconds * 10.0);
            let (whole, tenth) = (tenths / 10, tenths % 10);
            let (h, rest) = (whole / 3600, whole % 3600);
            format!("{h:02}:{:02}:{:02}.{tenth}", rest / 60, rest % 60)
        }
    }
}
