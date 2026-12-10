//! 文字起こしの抜けを埋める（Python 版 `core/gapfill.py`）。
//!
//! Whisper は、長い音声で、ある区間を、まとめて飛ばすことがある。声がある（VAD）のに字幕が無い区間を探し、その区間だけを
//! 切り出して、見本文なしで、文字起こしをやり直して足す。文字起こしそのものは、呼ぶ側が関数で渡す。

/// 声があるのに字幕が無い時間が、合計でこれ（秒）以上の区間だけ、やり直す。
pub const MIN_UNEXPLAINED: f64 = 3.0;
/// 抜けた区間どうしが、これ（秒）以内なら、ひとつの区間として、まとめてやり直す。
pub const JOIN: f64 = 1.5;
/// 字幕の前後これ（秒）は、字幕のある所とみなす（時刻のずれ・語の切れ目で、小さな抜けを作らない）。
pub const PAD_COVER: f64 = 0.4;
/// やり直す区間の前後に、これ（秒）足す（語の頭・尻が切れないように）。
pub const PAD_WINDOW: f64 = 0.3;
/// 1 回のやり直しで、これ（秒）も進まなかったら、そこで諦める。
pub const MIN_PROGRESS: f64 = 0.5;
/// 文字になった所の後ろに、声があって字幕が無い時間が、これ（秒）以上あれば、続けてやり直す。
pub const MIN_REMAIN: f64 = 1.5;
/// 1 つの窓のやり直しは、多くてもこの回数まで。
pub const MAX_ROUNDS: usize = 12;
/// 抜けた区間は、声の切れ目で、この長さ（秒）以上、
pub const PIECE_MIN: f64 = 5.0;
/// この長さ以下の窓に分けて、1 つずつ文字起こしする（長い窓ほど、Whisper が飛ばしやすい）。
pub const PIECE_MAX: f64 = 12.0;
/// 窓の前後に足す（語の頭・尻が切れないように）。
pub const PIECE_PAD: f64 = 0.2;
/// やり直しの結果のうち、「声ではない」確率がこれより高く、
pub const MAX_NO_SPEECH: f64 = 0.6;
/// かつ、文の自信（平均の対数確率）がこれより低い行は、足さない（Whisper 自身の判定と同じ）。
pub const MIN_LOGPROB: f64 = -1.0;

/// 語 1 つと、その時刻（秒）。
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub word: String,
}

/// 文字起こしの 1 行（faster-whisper の Segment のうち、使う属性）。words が無ければ空。
#[derive(Clone, Debug, PartialEq)]
pub struct Seg {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub words: Vec<Word>,
    pub no_speech_prob: f64,
    pub avg_logprob: f64,
}

/// Python の `max(a, b)`（b が a より大きいときだけ b）。
pub(crate) fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

/// Python の `min(a, b)`（b が a より小さいときだけ b）。
pub(crate) fn py_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// Python 3.12 以降の `sum()`（float の並び）。誤差を補う足し方（Neumaier 法）で、単純に足した値と最後の桁が違うことがある。
pub(crate) fn py_sum(values: impl IntoIterator<Item = f64>) -> f64 {
    let mut it = values.into_iter();
    let Some(first) = it.next() else { return 0.0 };
    let (mut total, mut c) = (0.0 + first, 0.0);
    for x in it {
        let t = total + x;
        c += if total.abs() >= x.abs() { (total - t) + x } else { (x - t) + total };
        total = t;
    }
    if c != 0.0 && c.is_finite() {
        total += c;
    }
    total
}

/// タプルの並び替え（Python の sorted と同じく安定。NaN は無いものとして扱う）。
pub(crate) fn sort_pairs(pairs: &mut [(f64, f64)]) {
    pairs.sort_by(|x, y| x.partial_cmp(y).unwrap_or(std::cmp::Ordering::Equal));
}

/// Python の `str.strip()` で空になるか（Python の空白は、Unicode の空白と U+001C〜U+001F）。
fn blank(text: &str) -> bool {
    text.chars().all(|c| c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c))
}

/// Python 版 `_not_speech`。Whisper が、声ではない（雑音・無音への思い込み）と判断した行か。
fn not_speech(seg: &Seg) -> bool {
    seg.no_speech_prob > MAX_NO_SPEECH && seg.avg_logprob < MIN_LOGPROB
}

/// 行の中で、実際に話した最後の語の終わり（語の時刻が無ければ、行の終わり）。Whisper は、1 語だけの行に、区間全体の
/// 長さを付けて返すことがあるので、行の終わりは、当てにしない。
pub fn spoken_end(seg: &Seg) -> f64 {
    match seg.words.split_first() {
        Some((first, rest)) => rest.iter().fold(first.end, |m, w| py_max(m, w.end)),
        None => seg.end,
    }
}

fn merge(mut intervals: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
    sort_pairs(&mut intervals);
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (a, b) in intervals {
        match out.last_mut() {
            Some(last) if a <= last.1 => last.1 = py_max(last.1, b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// 声がある区間のうち、字幕（の前後 pad 秒）に覆われていない部分。
pub fn uncovered_speech(speech: &[(f64, f64)], segments: &[Seg], pad: f64) -> Vec<(f64, f64)> {
    let covers = merge(segments.iter().map(|s| (s.start - pad, s.end + pad)).collect());
    let mut pieces = Vec::new();
    for &(a, b) in speech {
        let mut cur = a;
        for &(ca, cb) in &covers {
            if cb <= cur {
                continue;
            }
            if ca >= b {
                break;
            }
            if ca > cur {
                pieces.push((cur, py_min(ca, b)));
            }
            cur = py_max(cur, cb);
            if cur >= b {
                break;
            }
        }
        if cur < b {
            pieces.push((cur, b));
        }
    }
    pieces
}

/// 字幕が抜けた疑いのある区間 [(開始秒, 終了秒)]。声のあるのに字幕の無い時間が、合計で min_unexplained 以上のもの。
/// Python 版の既定値は、MIN_UNEXPLAINED・JOIN・PAD_WINDOW。
pub fn find_gaps(
    speech: &[(f64, f64)],
    segments: &[Seg],
    total: f64,
    min_unexplained: f64,
    join: f64,
    pad: f64,
) -> Vec<(f64, f64)> {
    let mut groups: Vec<[f64; 3]> = Vec::new(); // [開始, 終了, 字幕の無い時間の合計]
    for (a, b) in uncovered_speech(speech, segments, PAD_COVER) {
        match groups.last_mut() {
            Some(g) if a - g[1] <= join => {
                g[1] = b;
                g[2] += b - a;
            }
            _ => groups.push([a, b, b - a]),
        }
    }
    groups
        .into_iter()
        .filter(|g| g[2] >= min_unexplained)
        .map(|[a, b, _]| (py_max(0.0, a - pad), py_min(total, b + pad)))
        .collect()
}

/// 区間 [a, b] に入る声の区間を、[a, b] で切り詰める。
fn clip(speech: &[(f64, f64)], a: f64, b: f64) -> Vec<(f64, f64)> {
    speech
        .iter()
        .filter(|&&(x, y)| y > a && x < b)
        .map(|&(x, y)| (py_max(x, a), py_min(y, b)))
        .collect()
}

/// 区間 [a, b] のうち、声があって、字幕が無い時間の合計（秒）。
fn speech_length(speech: &[(f64, f64)], a: f64, b: f64, segments: &[Seg]) -> f64 {
    py_sum(uncovered_speech(&clip(speech, a, b), segments, PAD_COVER).iter().map(|(x, y)| y - x))
}

/// 区間 [a, b] を、声の切れ目で、PIECE_MIN〜PIECE_MAX 秒ほどの窓に分ける。声が無ければ、そのまま 1 つ。
pub fn split_pieces(a: f64, b: f64, speech: &[(f64, f64)]) -> Vec<(f64, f64)> {
    let inside = clip(speech, a, b);
    let Some(&(mut start, mut end)) = inside.first() else { return vec![(a, b)] };
    let mut pieces = Vec::new();
    for &(x, y) in &inside[1..] {
        if y - start > PIECE_MAX && end - start >= PIECE_MIN {
            // この声を足すと長すぎる: ここまでで 1 つの窓にする
            pieces.push((start, end));
            start = x;
        }
        end = y;
    }
    pieces.push((start, end));
    pieces.into_iter().map(|(p, q)| (py_max(a, p - PIECE_PAD), py_min(b, q + PIECE_PAD))).collect()
}

/// segments の抜けを、transcribe_window(開始秒, 終了秒) でやり直して足す。(新しい segments, 足した行数, 足した秒数)。
///
/// transcribe_window は、その区間の音声だけを文字起こしし、区間の頭を 0 秒とした行を返す関数。Err を返すと
/// （停止など）、そこでやめて、その Err を返す。
///
/// 抜けた区間は、声の切れ目で、短い窓に分けて、1 つずつ文字起こしする。それでも、窓の終わりまで文字にならなかった
/// ときは、窓の先頭を、直前に実際に話した最後の語の後ろへ進めて、残りが無くなるまで繰り返す。
pub fn fill_gaps<E>(
    segments: &[Seg],
    speech: &[(f64, f64)],
    total: f64,
    mut transcribe_window: impl FnMut(f64, f64) -> Result<Vec<Seg>, E>,
) -> Result<(Vec<Seg>, usize, f64), E> {
    let segments = segments.to_vec();
    let mut added: Vec<Seg> = Vec::new();
    for (gap_a, gap_b) in find_gaps(speech, &segments, total, MIN_UNEXPLAINED, JOIN, PAD_WINDOW) {
        for (a, b) in split_pieces(gap_a, gap_b, speech) {
            let mut start = a;
            for _ in 0..MAX_ROUNDS {
                let raw = transcribe_window(start, b)?;
                let Some(first) = raw.first() else { break };
                for s in &raw {
                    if blank(&s.text) || not_speech(s) {
                        continue;
                    }
                    let (seg_start, seg_end) = (start + s.start, py_min(b, start + spoken_end(s)));
                    let mid = (seg_start + seg_end) / 2.0;
                    // すでに字幕のある所は、足さない
                    if segments.iter().chain(&added).any(|o| o.start <= mid && mid <= o.end) {
                        continue;
                    }
                    let words = s
                        .words
                        .iter()
                        .map(|w| Word {
                            start: start + w.start,
                            end: start + w.end,
                            word: w.word.clone(),
                        })
                        .collect();
                    added.push(Seg {
                        start: seg_start,
                        end: seg_end,
                        words,
                        text: s.text.clone(),
                        ..*s
                    });
                }
                let last = raw[1..].iter().fold(spoken_end(first), |m, s| py_max(m, spoken_end(s)));
                let last_end = start + last;
                let both: Vec<Seg> = segments.iter().chain(&added).cloned().collect();
                if last_end - start < MIN_PROGRESS
                    || speech_length(speech, last_end, b, &both) < MIN_REMAIN
                {
                    break;
                }
                start = last_end;
            }
        }
    }
    if added.is_empty() {
        return Ok((segments, 0, 0.0));
    }
    let (count, seconds) = (added.len(), py_sum(added.iter().map(|a| a.end - a.start)));
    let mut merged: Vec<Seg> = segments.into_iter().chain(added).collect();
    merged.sort_by(|x, y| x.start.partial_cmp(&y.start).unwrap_or(std::cmp::Ordering::Equal));
    Ok((merged, count, seconds))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seg(start: f64, end: f64, text: &str) -> Seg {
        Seg { start, end, text: text.into(), words: vec![], no_speech_prob: 0.0, avg_logprob: -0.2 }
    }

    #[test]
    fn skipped_speech_is_transcribed_again_and_shifted_to_the_timeline() {
        let existing = [seg(0.0, 1.0, "最初"), seg(30.0, 32.0, "最後")];
        let speech = [(0.0, 1.0), (5.0, 28.0), (30.0, 32.0)];
        let mut calls = vec![];
        let (merged, count, _) = fill_gaps::<()>(&existing, &speech, 40.0, |a, b| {
            calls.push((a, b));
            Ok(if a > 5.0 {
                vec![]
            } else {
                vec![seg(0.5, 3.0, "台詞1"), seg(4.0, 20.0, "台詞2")]
            })
        })
        .unwrap();
        assert_eq!(count, 2);
        assert_eq!(
            merged.iter().map(|s| s.text.as_str()).collect::<Vec<_>>(),
            ["最初", "台詞1", "台詞2", "最後"]
        );
        assert!((calls[0].0 - 4.8).abs() < 1e-9 && (calls[0].1 - 28.2).abs() < 1e-9);
    }

    #[test]
    fn python_whitespace_includes_the_separator_controls() {
        assert!(blank(" \u{3000}\u{1c}\t"));
        assert!(!blank(" a "));
    }
}
