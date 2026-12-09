//! 手動のカット・倍速（Python 版 `core/manualcuts.py`）。
//!
//! 自動の判定（音量・声）に、利用者が指定した区間を重ねる。区間は元の動画の秒で持つ。プレビュー・タイムライン・
//! 字幕用の音声・字幕の時刻は、どれも同じ区間（chunks）から作るので、ここで重ねれば全部に届く。

use unicode_normalization::UnicodeNormalization;

use crate::pyround::{round_int, round_to};
use crate::{CUT_SPEED, Chunk};

pub const DEFAULT_SPEED: f64 = 8.0;
/// これより短い区間は無視する（誤ってドラッグした分）。
pub const MIN_SPAN: f64 = 0.05;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Cut,
    Speed,
}

impl Action {
    /// 保存形式の名前（"cut" / "speed"）から。知らない名前は None（Python 版の normalize が捨てるもの）。
    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "cut" => Some(Self::Cut),
            "speed" => Some(Self::Speed),
            _ => None,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Cut => "cut",
            Self::Speed => "speed",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ManualEdit {
    /// 元の動画の秒。
    pub start: f64,
    pub end: f64,
    pub action: Action,
    /// action が Speed のときの倍率。
    pub speed: f64,
}

impl ManualEdit {
    pub fn new(start: f64, end: f64, action: Action, speed: f64) -> Self {
        Self { start, end, action, speed }
    }
}

/// 開始が 0 秒以上で、MIN_SPAN 以上の長さの区間だけを、開始順に並べる。秒はミリ秒に丸める。
pub fn normalize(edits: &[ManualEdit]) -> Vec<ManualEdit> {
    let mut out: Vec<ManualEdit> = edits
        .iter()
        .filter_map(|e| {
            let (s, t) = (e.start.max(0.0), e.end);
            if t - s < MIN_SPAN || t.is_nan() {
                return None;
            }
            let speed = match e.action {
                Action::Speed if e.speed > 1.0 => e.speed,
                _ => DEFAULT_SPEED,
            };
            Some(ManualEdit::new(round_to(s, 3), round_to(t, 3), e.action, speed))
        })
        .collect();
    // Python の sorted と同じく、-0.0 と 0.0 は同じとみなす（安定ソート）。NaN はここまでに除いてある。
    out.sort_by(|a, b| {
        (a.start, a.end).partial_cmp(&(b.start, b.end)).unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// frame の位置で、どれかの区間を 2 つに割る（境目なら何もしない）。
fn split(chunks: &mut Vec<Chunk>, frame: i64) {
    if let Some(i) = chunks.iter().position(|c| c.start < frame && frame < c.end) {
        let c = chunks[i];
        chunks[i] = Chunk::new(c.start, frame, c.speed);
        chunks.insert(i + 1, Chunk::new(frame, c.end, c.speed));
    }
}

/// 区間に手動の区間を重ねる。
/// - カット: 自動の判定に関係なく、カット。
/// - 倍速: 残っている所だけをその倍率にする（すでにカットされた所はカットのまま）。
///
/// すべてがカットになるときは、重ねる前の区間を返す（何も残らない出力を作らない）。
pub fn apply_manual_edits(chunks: &[Chunk], tb: f64, edits: &[ManualEdit]) -> Vec<Chunk> {
    let edits = normalize(edits);
    if chunks.is_empty() || edits.is_empty() || tb <= 0.0 {
        return chunks.to_vec();
    }
    let mut work = chunks.to_vec();
    for e in &edits {
        let (fa, fb) = (round_int(e.start * tb), round_int(e.end * tb));
        if fb <= fa {
            continue;
        }
        split(&mut work, fa);
        split(&mut work, fb);
        for c in work.iter_mut().filter(|c| c.start >= fa && c.end <= fb) {
            match e.action {
                Action::Cut => c.speed = CUT_SPEED,
                Action::Speed if c.speed < CUT_SPEED => c.speed = e.speed,
                Action::Speed => {}
            }
        }
    }
    let mut merged: Vec<Chunk> = Vec::with_capacity(work.len());
    for c in work {
        match merged.last_mut() {
            Some(last) if last.speed == c.speed && last.end == c.start => last.end = c.end,
            _ => merged.push(c),
        }
    }
    if merged.iter().all(Chunk::is_cut) {
        return chunks.to_vec();
    }
    merged
}

/// Python の `float()` が読む数（前後の空白・数字の間の `_`・inf・nan を含む）。
fn py_float(text: &str) -> Option<f64> {
    let t = text.trim();
    let b = t.as_bytes();
    for (i, &ch) in b.iter().enumerate() {
        if ch == b'_'
            && !(i > 0 && i + 1 < b.len() && b[i - 1].is_ascii_digit() && b[i + 1].is_ascii_digit())
        {
            return None;
        }
    }
    t.replace('_', "").parse().ok()
}

/// 「90」「1:30」「0:01:30.250」などの時刻を秒にする。読めなければ None。全角の数字や記号も受け付ける。
/// 分・秒の部分は 60 未満。負の数・無限大・非数は受け付けない。
pub fn parse_time(text: &str) -> Option<f64> {
    let s: String = text.nfkc().collect::<String>().trim().replace('：', ":");
    if s.is_empty() {
        return None;
    }
    let parts: Vec<&str> = s.split(':').collect();
    if parts.len() > 3 {
        return None;
    }
    let nums = parts
        .iter()
        .map(|p| if p.trim().is_empty() { Some(0.0) } else { py_float(p) })
        .collect::<Option<Vec<f64>>>()?;
    if nums.iter().any(|n| *n < 0.0 || !n.is_finite()) || nums[1..].iter().any(|n| *n >= 60.0) {
        return None;
    }
    Some(nums.iter().fold(0.0, |sec, n| sec * 60.0 + n))
}

/// 秒を「H:MM:SS.mmm」にする（数値で指定する欄に出す）。
pub fn format_precise(sec: f64) -> String {
    let ms = round_int(sec.max(0.0) * 1000.0);
    let (h, rest) = (ms / 3_600_000, ms % 3_600_000);
    let (m, rest) = (rest / 60_000, rest % 60_000);
    let (s, milli) = (rest / 1000, rest % 1000);
    format!("{h}:{m:02}:{s:02}.{milli:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cut_inside_a_kept_chunk_splits_it() {
        let out = apply_manual_edits(
            &[Chunk::new(0, 300, 1.0)],
            30.0,
            &[ManualEdit::new(2.0, 4.0, Action::Cut, 8.0)],
        );
        assert_eq!(
            out,
            vec![Chunk::new(0, 60, 1.0), Chunk::new(60, 120, CUT_SPEED), Chunk::new(120, 300, 1.0)]
        );
    }

    #[test]
    fn cutting_everything_keeps_the_original() {
        let chunks = [Chunk::new(0, 300, 1.0)];
        assert_eq!(
            apply_manual_edits(&chunks, 30.0, &[ManualEdit::new(0.0, 10.0, Action::Cut, 8.0)]),
            chunks
        );
    }

    #[test]
    fn times_read_like_the_python_version() {
        assert_eq!(parse_time("１：３０"), Some(90.0));
        assert_eq!(parse_time("1_0"), Some(10.0));
        assert_eq!(parse_time("inf"), None);
        assert_eq!(format_precise(3600.0), "1:00:00.000");
    }
}
