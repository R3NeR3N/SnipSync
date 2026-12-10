//! 字幕（.srt）を作る処理（Python 版 `core/subtitles.py`）。
//!
//! Whisper の語（単語・文字）の時刻から、カット点・文の切れ目・話者の切り替わりで区切った字幕を作り、
//! 日本語・中国語は文節（BudouX）の途中で改行しないように折り返す。時刻は、どれもカット後の秒。
//!
//! 移していないもの: GPU（CUDA）の確認（`add_cuda_dll_dirs`・`cuda_libs_ready`・`cuda_available`・
//! `resolve_device`）と、ファイルを読む `parse_v1_boundaries`。`chunks_to_boundaries` は [`crate::boundaries`]。

use std::collections::{HashMap, HashSet};

use crate::budoux::{self, Lang};
use crate::punctuation::{punctuate_words, strip_subtitle_punctuation};
use crate::pyround::{round_int, round_to};
use crate::{Cue, pystr, speaker_label};

/// Whisper の語 1 つ。時刻はカット後の秒。話者は、話者分離をしていなければ None。
///
/// Python 版の `(start, end, text)` と `(start, end, text, speaker)` の両方に当たる（3 つ組は話者が None）。
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub speaker: Option<i64>,
}

impl Word {
    pub fn new(start: f64, end: f64, text: impl Into<String>, speaker: Option<i64>) -> Self {
        Self { start, end, text: text.into(), speaker }
    }
}

/// 話者分離の区間 1 つ。[`normalize_turns`] の前は、speaker は話者分離が付けた番号のまま。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turn {
    pub start: f64,
    pub end: f64,
    pub speaker: i64,
}

impl Turn {
    pub const fn new(start: f64, end: f64, speaker: i64) -> Self {
        Self { start, end, speaker }
    }
}

/// Whisper のセグメント（自然な文の切れ目）1 つ。words が空なのは、Python 版の `None` と `[]` に当たる。
#[derive(Clone, Debug, PartialEq)]
pub struct TextSegment {
    pub start: f64,
    pub end: f64,
    pub text: String,
    pub words: Vec<Word>,
}

/// 秒 → SRT の時刻「HH:MM:SS,mmm」（Python 版 `format_timestamp`）。先にミリ秒へ丸める（.5 は偶数の側）。
pub fn format_timestamp(seconds: f64) -> String {
    let total_ms = round_int(seconds * 1000.0);
    let hrs = total_ms.div_euclid(3_600_000);
    let mins = total_ms.rem_euclid(3_600_000) / 60_000;
    let secs = total_ms.rem_euclid(60_000) / 1000;
    let ms = total_ms.rem_euclid(1000);
    format!("{hrs:02}:{mins:02}:{secs:02},{ms:03}")
}

/// SRT の時刻「HH:MM:SS,mmm」→ 秒（Python 版 `parse_timestamp`）。読めなければ None（Python 版の ValueError）。
///
/// 「.」は「,」とみなす。各部分は Python の `int()` と同じく、前後の空白・符号・全角の数字を受け付ける。
/// ミリ秒の部分は桁数を見ない（「,5」は 5 ミリ秒）。
pub fn parse_timestamp(ts: &str) -> Option<f64> {
    let s = pystr::strip(ts).replace('.', ",");
    let parts: Vec<&str> = s.split(':').collect();
    let [h, m, rest] = parts[..] else { return None };
    let secs_parts: Vec<&str> = rest.split(',').collect();
    let [sec, ms] = secs_parts[..] else { return None };
    let (h, m) = (pystr::parse_int(h)?, pystr::parse_int(m)?);
    let (sec, ms) = (pystr::parse_int(sec)?, pystr::parse_int(ms)?);
    Some(h as f64 * 3600.0 + m as f64 * 60.0 + sec as f64 + ms as f64 / 1000.0)
}

fn is_kana(c: char) -> bool {
    ('\u{3040}'..='\u{30FF}').contains(&c)
}

/// BudouX が使える言語（Python 版 `detect_cjk_lang`）。hint（Whisper が判定した言語）があればそれで決め、
/// 無ければ（None・空）、かな・カタカナを含むなら日本語。使えなければ None。
pub fn detect_cjk_lang(text: &str, hint: Option<&str>) -> Option<Lang> {
    match hint.filter(|h| !h.is_empty()) {
        Some(h) => match h.to_lowercase().as_str() {
            "ja" => Some(Lang::Ja),
            "zh" | "zh-hans" | "zh-cn" => Some(Lang::ZhHans),
            "zh-hant" => Some(Lang::ZhHant),
            _ => None,
        },
        None => text.chars().any(is_kana).then_some(Lang::Ja),
    }
}

/// 半角 = 1・全角 = 2 で数えた表示幅（Python 版 `display_width`）。
pub fn display_width(text: &str) -> usize {
    text.chars().map(|c| if pystr::is_wide(c) { 2 } else { 1 }).sum()
}

/// 文節（BudouX）または空白区切りの塊に分ける（Python 版 `_phrases`）。つなげると元の text に戻る。
/// 空白区切りの言語は、空白（半角スペース）を直前の語に付ける。
fn phrases<'a>(text: &'a str, lang: Option<&str>) -> Vec<&'a str> {
    if let Some(cjk) = detect_cjk_lang(text, lang) {
        return budoux::parse(text, cjk);
    }
    let mut out = Vec::new();
    let mut start = 0;
    for (b, c) in text.char_indices() {
        if c == ' ' {
            out.push(&text[start..=b]);
            start = b + 1;
        }
    }
    if start < text.len() {
        out.push(&text[start..]);
    }
    out
}

/// 文節の終わりの位置（文字数で数えた、先頭からの位置）。
fn phrase_ends(text: &str, lang: Option<&str>) -> Vec<usize> {
    let mut pos = 0;
    phrases(text, lang)
        .into_iter()
        .map(|ph| {
            pos += ph.chars().count();
            pos
        })
        .collect()
}

/// text を、1 行 max_chars 全角文字（表示幅 max_chars * 2）以内に改行する（Python 版 `wrap_text`）。
///
/// 前後の空白は除く。max_chars が 0 以下なら折り返さない。文節の途中では改行しない
/// （1 文節が 1 行を超えるときだけ、文字の単位で切る）。
pub fn wrap_text(text: &str, max_chars: i64, lang: Option<&str>) -> String {
    let text = pystr::strip(text);
    let limit = max_chars * 2;
    let width = |s: &str| display_width(s) as i64;
    if max_chars <= 0 || width(text) <= limit {
        return text.to_string();
    }
    let mut lines: Vec<String> = Vec::new();
    let mut cur = String::new();
    for ph in phrases(text, lang) {
        let mut ph = ph;
        if !cur.is_empty() && width(&cur) + width(ph) > limit {
            lines.push(pystr::strip(&cur).to_string());
            cur.clear();
        }
        while width(ph) > limit {
            // 1 文節が 1 行を超える: 入るだけの文字を、この行にする
            let mut head_width = 0;
            let mut split = ph.len();
            for (b, c) in ph.char_indices() {
                let w = if pystr::is_wide(c) { 2 } else { 1 };
                if head_width + w > limit {
                    split = b;
                    break;
                }
                head_width += w;
            }
            cur.push_str(&ph[..split]);
            lines.push(pystr::strip(&cur).to_string());
            cur.clear();
            ph = &ph[split..];
        }
        cur.push_str(ph);
    }
    if !pystr::strip(&cur).is_empty() {
        lines.push(pystr::strip(&cur).to_string());
    }
    lines.join("\n")
}

// ── 話者 ────────────────────────────────────────────────────────────────────────

/// 話者分離の区間を開始順に並べ、話者番号を、登場順の 0, 1, 2… に振り直す（Python 版 `normalize_turns`）。
pub fn normalize_turns(turns: &[Turn]) -> Vec<Turn> {
    let mut ordered = turns.to_vec();
    ordered.sort_by(|a, b| {
        (a.start, a.end).partial_cmp(&(b.start, b.end)).unwrap_or(std::cmp::Ordering::Equal)
    });
    let mut mapping: Vec<i64> = Vec::new(); // 登場順の、元の番号
    ordered
        .into_iter()
        .map(|t| {
            let index = mapping.iter().position(|&raw| raw == t.speaker).unwrap_or_else(|| {
                mapping.push(t.speaker);
                mapping.len() - 1
            });
            Turn::new(t.start, t.end, index as i64)
        })
        .collect()
}

/// [`speaker_for_span`] の既定の max_gap（秒）。
pub const SPEAKER_MAX_GAP: f64 = 1.0;

/// [start, end] といちばん長く重なる話者（Python 版 `speaker_for_span`）。重なりが無ければ、
/// 真ん中の時刻から max_gap 秒以内でいちばん近い話者（同じ近さなら、後の区間）。それも無ければ None。
pub fn speaker_for_span(start: f64, end: f64, turns: &[Turn], max_gap: f64) -> Option<i64> {
    let (mut best, mut best_ov) = (None, 0.0);
    for t in turns {
        let ov = end.min(t.end) - start.max(t.start);
        if ov > best_ov {
            (best, best_ov) = (Some(t.speaker), ov);
        }
    }
    if best.is_some() {
        return best;
    }
    let mid = (start + end) / 2.0;
    let (mut near, mut near_d) = (None, max_gap);
    for t in turns {
        let d = if t.start <= mid && mid <= t.end {
            0.0
        } else {
            (mid - t.start).abs().min((mid - t.end).abs())
        };
        if d <= near_d {
            (near, near_d) = (Some(t.speaker), d);
        }
    }
    near
}

/// 前後を同じ話者に挟まれた、これより短い（秒）話者の入れ替わりは、元の話者に戻す。
pub const SMOOTH_SANDWICH_SECONDS: f64 = 0.5;

/// 語列の話者を、なめらかにして返す（Python 版 `smooth_word_speakers`）。
///
/// 話者分離の区間の境目は、語や文節の途中に来ることがあり、そのままだと 1 語が 2 人に分かれて、
/// 字幕が語の途中で切れる。
/// 1. 文節（BudouX）の中は、いちばん長く話した話者にそろえる（日本語・中国語のとき）。
/// 2. 前後を同じ話者に挟まれた、[`SMOOTH_SANDWICH_SECONDS`] 秒に満たない入れ替わりは、その話者に戻す。
pub fn smooth_word_speakers(words: &[Word], lang: Option<&str>) -> Vec<Word> {
    if words.is_empty() {
        return Vec::new();
    }
    let text: String = words.iter().map(|w| w.text.as_str()).collect();
    // 空白で区切る言語は、語がもう単位なので、文節にそろえる処理は要らない
    let ends =
        if detect_cjk_lang(&text, lang).is_some() { phrase_ends(&text, lang) } else { vec![] };
    let mut speakers: Vec<Option<i64>> = words.iter().map(|w| w.speaker).collect();
    let (mut i, mut offset) = (0, 0);
    for end in ends {
        let mut j = i;
        let mut weight: Vec<(Option<i64>, f64)> = Vec::new(); // 話者 → 話した長さ（初めて出た順）
        while j < words.len() && offset < end {
            let d = words[j].end - words[j].start;
            let span = if d > 0.0 { d } else { 1e-3 };
            match weight.iter_mut().find(|(s, _)| *s == speakers[j]) {
                Some((_, total)) => *total += span,
                None => weight.push((speakers[j], span)),
            }
            offset += words[j].text.chars().count().max(1);
            j += 1;
        }
        if j > i {
            // いちばん長い話者（同じ長さなら、先に出た話者。Python の max と同じ）
            let mut pick = weight[0];
            for &w in &weight[1..] {
                if w.1 > pick.1 {
                    pick = w;
                }
            }
            speakers[i..j].fill(pick.0);
        }
        i = j;
    }
    // [話者, 最初の語, 最後の語]
    let mut runs: Vec<(Option<i64>, usize, usize)> = Vec::new();
    for (k, &s) in speakers.iter().enumerate() {
        match runs.last_mut() {
            Some(last) if last.0 == s => last.2 = k,
            _ => runs.push((s, k, k)),
        }
    }
    for r in 1..runs.len().saturating_sub(1) {
        let (before, mid, after) = (runs[r - 1], runs[r], runs[r + 1]);
        if before.0 == after.0
            && mid.0 != before.0
            && words[mid.2].end - words[mid.1].start < SMOOTH_SANDWICH_SECONDS
        {
            speakers[mid.1..=mid.2].fill(before.0);
        }
    }
    words.iter().zip(speakers).map(|(w, speaker)| Word { speaker, ..w.clone() }).collect()
}

/// 語列に話者番号を付ける（Python 版 `tag_words`）。words の話者は見ない。
/// 話者の切り替わりが、語や文節の途中に来ないよう、なめらかにする（[`smooth_word_speakers`]）。
pub fn tag_words(words: &[Word], turns: &[Turn], lang: Option<&str>) -> Vec<Word> {
    let tagged: Vec<Word> = words
        .iter()
        .map(|w| Word {
            speaker: speaker_for_span(w.start, w.end, turns, SPEAKER_MAX_GAP),
            ..w.clone()
        })
        .collect();
    smooth_word_speakers(&tagged, lang)
}

// ── 字幕（Cue）の生成 ───────────────────────────────────────────────────────────

fn joined(words: &[Word]) -> String {
    words.iter().map(|w| w.text.as_str()).collect()
}

/// 続けて同じ話者の語を、1 つの組にする（Python 版 `_group_by_speaker`）。
fn group_by_speaker(words: &[Word]) -> Vec<&[Word]> {
    words.chunk_by(|a, b| a.speaker == b.speaker).collect()
}

/// 1 つの字幕が長すぎるとき、文節の境目を優先して、語列を複数の字幕に分ける（Python 版 `_split_words_by_length`）。
///
/// 1 字幕の上限は「max_chars 全角文字で文節改行して、max_lines 行に収まる長さ」。上限を超える直前で、
/// 直近の文節の終わりで切る。ただし、極端に短い字幕を作らないよう、文節の終わりが、いまの長さの 1/3 未満の
/// 位置にしか無いときは、語の境目で切る。
fn split_words_by_length<'a>(
    words: &'a [Word],
    max_chars: i64,
    max_lines: i64,
    lang: Option<&str>,
) -> Vec<&'a [Word]> {
    if max_chars <= 0 {
        return vec![words];
    }
    // 改行の数 + 1（行数）が max_lines 以下
    let fits = |ws: &[Word]| {
        (wrap_text(&joined(ws), max_chars, lang).matches('\n').count() as i64) < max_lines
    };
    if fits(words) {
        return vec![words];
    }
    let ends: HashSet<usize> = phrase_ends(&joined(words), lang).into_iter().collect();
    let mut pos = 0;
    let offs: Vec<usize> = words
        .iter()
        .map(|w| {
            pos += w.text.chars().count();
            pos
        })
        .collect();
    let mut groups = Vec::new();
    let (mut start_i, mut last_ok, mut i): (usize, Option<usize>, usize) = (0, None, 0);
    while i < words.len() {
        if i > start_i && !fits(&words[start_i..=i]) {
            let cut = match last_ok {
                Some(ok) if (ok - start_i) * 3 >= i - start_i => ok,
                _ => i,
            };
            groups.push(&words[start_i..cut]);
            (start_i, last_ok, i) = (cut, None, cut);
            continue;
        }
        if ends.contains(&offs[i]) {
            last_ok = Some(i + 1);
        }
        i += 1;
    }
    groups.push(&words[start_i..]);
    groups
}

/// 語の組の列 → 字幕の列（Python 版 `_cues_from_word_groups`）。最初の組の字幕だけ開始を first_start にそろえ、
/// 終わりは hard_end を超えない。重なりを除き、長さが 0 以下になった字幕は捨てる。
fn cues_from_word_groups(groups: &[&[Word]], first_start: f64, hard_end: f64) -> Vec<Cue> {
    let mut cues: Vec<Cue> = Vec::new();
    for (idx, g) in groups.iter().enumerate() {
        let text = joined(g);
        let text = pystr::strip(&text);
        if text.is_empty() {
            continue;
        }
        let start = if idx == 0 { first_start } else { g[0].start };
        let last = g[1..].iter().fold(g[0].end, |m, w| if w.end > m { w.end } else { m });
        let end = if hard_end < last { hard_end } else { last };
        cues.push(Cue { start, end, text: text.to_string(), speaker: g[0].speaker });
    }
    for k in 1..cues.len() {
        if cues[k - 1].end > cues[k].start {
            cues[k - 1].end = cues[k].start;
        }
    }
    cues.retain(|c| c.start < c.end);
    cues
}

/// 字幕を区切る長さの設定（Python 版のキーワード引数 `max_chars`・`max_lines`・`lang`）。
#[derive(Clone, Copy, Debug)]
pub struct SplitOptions<'a> {
    /// 1 行の全角文字数。0 以下なら、長さでは分けない。
    pub max_chars: i64,
    pub max_lines: i64,
    /// Whisper が判定した言語（"ja" など）。
    pub lang: Option<&'a str>,
}

impl Default for SplitOptions<'_> {
    fn default() -> Self {
        Self { max_chars: 0, max_lines: 2, lang: None }
    }
}

/// 語列を「カット点 ∪ 文の切れ目」で区切り直した字幕の列（Python 版 `build_cut_aligned_cues`）。
///
/// 区間 [b_i, b_{i+1}) に開始が入る語を、1 つの字幕にまとめる。カット点の b_i は、字幕の開始にちょうど一致する。
/// 話者が変わる所でも分ける。max_chars > 0 なら、長い字幕を文節の境目で分ける。
/// boundaries か words が空なら空（呼び出し側で、別の作り方に切り替える）。
pub fn build_cut_aligned_cues(
    words: &[Word],
    natural_segments: &[(f64, f64)],
    boundaries: &[f64],
    opts: SplitOptions,
) -> Vec<Cue> {
    if boundaries.is_empty() || words.is_empty() {
        return Vec::new();
    }
    let last_word_end =
        words[1..].iter().fold(words[0].end, |m, w| if w.end > m { w.end } else { m });
    let mut breaks: Vec<f64> = boundaries
        .iter()
        .chain(natural_segments.iter().map(|(s, _)| s))
        .chain([&last_word_end])
        .map(|&b| round_to(b, 3))
        .collect();
    breaks.sort_by(f64::total_cmp);
    breaks.dedup();

    let mut cues = Vec::new();
    for pair in breaks.windows(2) {
        let (b0, b1) = (pair[0], pair[1]);
        let seg_words: Vec<Word> = words
            .iter()
            .filter(|w| {
                let s = round_to(w.start, 3);
                b0 <= s && s < b1
            })
            .cloned()
            .collect();
        if seg_words.is_empty() {
            continue;
        }
        let groups: Vec<&[Word]> = group_by_speaker(&seg_words)
            .into_iter()
            .flat_map(|sg| split_words_by_length(sg, opts.max_chars, opts.max_lines, opts.lang))
            .collect();
        cues.extend(cues_from_word_groups(&groups, b0, b1));
    }
    cues
}

/// [`refine_cue_times`] の調整の幅（秒。Python 版のキーワード引数と同じ名前・既定値）。
#[derive(Clone, Copy, Debug)]
pub struct RefineOptions {
    pub onset_slack: f64,
    pub extend_slack: f64,
    pub shrink_slack: f64,
    pub gap_join: f64,
    pub clipped_gap_join: f64,
    pub tail_max: f64,
    pub min_dur: f64,
}

impl Default for RefineOptions {
    fn default() -> Self {
        Self {
            onset_slack: 0.15,
            extend_slack: 0.15,
            shrink_slack: 0.3,
            gap_join: 0.25,
            clipped_gap_join: 0.6,
            tail_max: 0.4,
            min_dur: 0.3,
        }
    }
}

/// Whisper が付けた字幕の時刻を、実際に声がある区間（VAD）に合わせて補正する（Python 版 `refine_cue_times`）。
///
/// Whisper の語の開始時刻は、直前の字幕の終わりに張り付きやすく、間に無音があると字幕が声より早く出る。
/// また、字幕はカット点で区切るため、カット点をまたいで続く声の後半が、字幕なしになる（PITFALLS 2026-10-04・
/// 2026-10-05）。入力の字幕は、時刻順で重ならないものとする。
/// - 開始: 声が onset_slack 秒以上あとに始まるなら、声の開始へ遅らせる。カット点に一致する開始は動かさない。
///   字幕の頭に、直前の字幕の声の端（tail_max 秒未満）が食い込み、無音をはさんで声が続くなら、次の声へ遅らせる。
/// - 終了: 声が extend_slack 秒以上あとまで続くなら延ばし、shrink_slack 秒以上早く終わるなら縮める。
///   延ばすのは、次の字幕の（補正後の）開始まで、最後の字幕は total まで。声の途切れが gap_join 秒以内なら
///   続いているとみなす（終了がカット点に重なる字幕は clipped_gap_join 秒）。
/// - 声が重ならない字幕、補正で長さが min_dur 未満になる字幕は、そのまま。
///
/// speech は声のある区間（秒）、boundaries はカット点（秒）、total はカット後の音声の長さ（秒）。
pub fn refine_cue_times(
    cues: &[Cue],
    speech: &[(f64, f64)],
    boundaries: &[f64],
    total: Option<f64>,
    opts: &RefineOptions,
) -> Vec<Cue> {
    if cues.is_empty() || speech.is_empty() {
        return cues.to_vec();
    }
    let mut ranges: Vec<(f64, f64)> = speech.iter().copied().filter(|(a, b)| b > a).collect();
    ranges.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let at_cut = |t: f64| boundaries.iter().any(|b| (t - b).abs() < 0.01);

    // この字幕の声: 字幕と 0.12 秒以上重なる区間（わずかに食い込んでいるだけのものは除く）
    let inside: Vec<Vec<(f64, f64)>> = cues
        .iter()
        .map(|c| {
            ranges.iter().copied().filter(|r| r.1.min(c.end) - r.0.max(c.start) >= 0.12).collect()
        })
        .collect();

    // 1 巡目: 開始を決める（終了の延ばす範囲が、次の字幕の補正後の開始に依るため、先に）
    let starts: Vec<f64> = cues
        .iter()
        .zip(&inside)
        .map(|(c, rs)| {
            let s = c.start;
            let Some(&first) = rs.first() else { return s };
            // 直前の字幕の声の端: 数えない
            let first = if rs.len() > 1 && first.0 < s && first.1 - s < opts.tail_max {
                rs[1]
            } else {
                first
            };
            if !at_cut(s) && first.0 - s > opts.onset_slack { first.0 } else { s }
        })
        .collect();

    let mut out: Vec<Cue> = Vec::with_capacity(cues.len());
    for (i, (c, rs)) in cues.iter().zip(&inside).enumerate() {
        let (s, e) = (c.start, c.end);
        let mut ns = starts[i];
        let Some(&last) = rs.last() else {
            out.push(c.clone());
            continue;
        };
        let nxt = if i + 1 < cues.len() { Some(starts[i + 1]) } else { total };
        let limit = nxt.unwrap_or_else(|| {
            let r = ranges[ranges.len() - 1].1;
            if r > e { r } else { e }
        });
        let mut off = last.1;
        let join = if at_cut(e) { opts.clipped_gap_join } else { opts.gap_join };
        for r in &ranges {
            // 声が、この字幕のあとへ続くなら、たどる
            if r.0 >= limit {
                break;
            }
            if r.1 > off && r.0 <= off + join {
                off = r.1.min(limit);
            }
        }
        let mut ne = if off - e > opts.extend_slack {
            off.min(limit)
        } else if e - off > opts.shrink_slack {
            off
        } else {
            e
        };
        if ne - ns < opts.min_dur || ne <= ns {
            (ns, ne) = (s, e);
        }
        out.push(if (ns, ne) != (s, e) {
            Cue { start: round_to(ns, 3), end: round_to(ne, 3), ..c.clone() }
        } else {
            c.clone()
        });
    }
    // 補正を取りやめた字幕が、前の字幕の延びと重ならないように、前の字幕の終了を、次の開始までに収める
    for i in 0..out.len().saturating_sub(1) {
        if out[i].end > out[i + 1].start && out[i + 1].start > out[i].start {
            out[i].end = out[i + 1].start;
        }
    }
    out
}

/// Whisper のセグメントから字幕を作る（Python 版 `cues_from_segments`。カット点にそろえない作り方）。
///
/// turns があれば話者を付ける。話者も長さでの分割も要らないなら、セグメントをそのまま 1 字幕にする。
/// punctuate なら、句読点を足す（[`punctuate_words`]）。
pub fn cues_from_segments(
    segments: &[TextSegment],
    turns: &[Turn],
    opts: SplitOptions,
    punctuate: bool,
) -> Vec<Cue> {
    let mut cues = Vec::new();
    for seg in segments {
        let mut text = pystr::strip(&seg.text).to_string();
        if text.is_empty() {
            continue;
        }
        let words = &seg.words;
        if !words.is_empty() && (!turns.is_empty() || opts.max_chars > 0) {
            let mut w4 =
                if turns.is_empty() { words.clone() } else { tag_words(words, turns, opts.lang) };
            if punctuate {
                w4 = punctuate_words(&w4, opts.lang);
            }
            let groups: Vec<&[Word]> = group_by_speaker(&w4)
                .into_iter()
                .flat_map(|sg| split_words_by_length(sg, opts.max_chars, opts.max_lines, opts.lang))
                .collect();
            let made = cues_from_word_groups(&groups, seg.start, seg.end);
            if !made.is_empty() {
                cues.extend(made);
                continue;
            }
        }
        if !words.is_empty() && punctuate {
            // 区切りも話者も要らないとき: 時刻はセグメントのまま、句読点だけ付ける
            let marked = joined(&punctuate_words(words, opts.lang));
            let marked = pystr::strip(&marked);
            if !marked.is_empty() {
                text = marked.to_string();
            }
        }
        let speaker = if turns.is_empty() {
            None
        } else {
            speaker_for_span(seg.start, seg.end, turns, SPEAKER_MAX_GAP)
        };
        cues.push(Cue { start: seg.start, end: seg.end, text, speaker });
    }
    cues
}

/// SRT に書き出す設定（Python 版 `format_srt` のキーワード引数と同じ名前・既定値）。
#[derive(Clone, Copy, Debug)]
pub struct SrtOptions<'a> {
    /// 1 行の全角文字数。0 より大きければ、文節で改行する。
    pub max_chars: i64,
    pub lang: Option<&'a str>,
    /// 話者名を本文の頭に付ける（話者の無い字幕には付けない）。
    pub speaker_labels: bool,
    /// 画面の言語。"ja" なら「話者1：」、それ以外は「Speaker 1: 」。
    pub ui_lang: &'a str,
    /// 話者の番号 → 利用者が付けた名前。
    pub names: Option<&'a HashMap<i64, String>>,
    /// 「、。」を除く（字幕には句読点を付けない慣習）。
    pub strip_punct: bool,
}

impl Default for SrtOptions<'_> {
    fn default() -> Self {
        Self {
            max_chars: 0,
            lang: None,
            speaker_labels: false,
            ui_lang: "ja",
            names: None,
            strip_punct: false,
        }
    }
}

/// 字幕の列 → SRT の文字列（Python 版 `format_srt`）。
pub fn format_srt(cues: &[Cue], opts: &SrtOptions) -> String {
    let mut out: Vec<String> = Vec::with_capacity(cues.len() * 4);
    for (idx, c) in cues.iter().enumerate() {
        let mut text = if opts.max_chars > 0 {
            wrap_text(&c.text, opts.max_chars, opts.lang)
        } else {
            c.text.clone()
        };
        if opts.strip_punct {
            text = strip_subtitle_punctuation(&text);
        }
        if let Some(speaker) = c.speaker.filter(|_| opts.speaker_labels) {
            let sep = if opts.ui_lang == "ja" { "：" } else { ": " };
            text = format!("{}{sep}{text}", speaker_label(speaker, opts.ui_lang, opts.names));
        }
        out.push((idx + 1).to_string());
        out.push(format!("{} --> {}", format_timestamp(c.start), format_timestamp(c.end)));
        out.push(text);
        out.push(String::new());
    }
    out.join("\n")
}

/// [`build_cut_aligned_cues`] を SRT の文字列にしたもの（Python 版 `build_cut_aligned_srt`）。
pub fn build_cut_aligned_srt(
    words: &[Word],
    natural_segments: &[(f64, f64)],
    boundaries: &[f64],
) -> String {
    format_srt(
        &build_cut_aligned_cues(words, natural_segments, boundaries, SplitOptions::default()),
        &SrtOptions::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamps_round_trip() {
        assert_eq!(format_timestamp(3661.5), "01:01:01,500");
        assert_eq!(parse_timestamp(" 01:01:01.500 "), Some(3661.5));
        assert_eq!(parse_timestamp("01:01"), None);
    }

    #[test]
    fn long_japanese_wraps_between_phrases() {
        let out = wrap_text("今日はとても良い天気ですね", 6, Some("ja"));
        assert!(out.lines().all(|l| display_width(l) <= 12), "{out}");
        assert_eq!(out.replace('\n', ""), "今日はとても良い天気ですね");
    }
}
