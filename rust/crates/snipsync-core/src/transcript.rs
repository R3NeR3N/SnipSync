//! 字幕の列を、読みやすい文字起こし（.txt / .md）にする。SRT の文字列を字幕の列に読み戻す
//! （Python 版 `core/transcript.py`）。
//!
//! 移していないもの: ファイルに書き出す `write_transcripts`（呼び出し側が [`cues_to_txt`]・[`cues_to_md`] の
//! 文字列を書く）。

use std::collections::{BTreeSet, HashMap};

use crate::subtitles::parse_timestamp;
use crate::{Cue, pystr, speaker_label};

/// 秒 → 「HH:MM:SS」（Python 版 `hms`。秒の小数は切り捨て）。
pub fn hms(seconds: f64) -> String {
    let total = seconds.trunc() as i64;
    let (h, m, s) = (total.div_euclid(3600), total.rem_euclid(3600) / 60, total.rem_euclid(60));
    format!("{h:02}:{m:02}:{s:02}")
}

/// 2 つの本文をつなぐ（Python 版 `join_text`）。日本語など全角の続きは詰め、空白区切りの言語は半角スペースで。
pub fn join_text(a: &str, b: &str) -> String {
    let wide = |c: Option<char>| c.is_some_and(|c| c >= '\u{3000}');
    if a.is_empty() {
        b.to_string()
    } else if wide(a.chars().last()) || wide(b.chars().next()) {
        format!("{a}{b}")
    } else {
        format!("{a} {b}")
    }
}

/// 字幕の本文の改行を空白にし、前後の空白を除く。
fn one_line(text: &str) -> String {
    pystr::strip(&text.replace('\n', " ")).to_string()
}

/// 続けて同じ話者の字幕を、1 つの発話にまとめる（Python 版 `merge_turns`）。話者の無い字幕は、1 字幕 = 1 発話。
pub fn merge_turns(cues: &[Cue]) -> Vec<Cue> {
    let mut turns: Vec<Cue> = Vec::new();
    for c in cues {
        let text = one_line(&c.text);
        match turns.last_mut() {
            Some(last) if c.speaker.is_some() && last.speaker == c.speaker => {
                last.text = join_text(&last.text, &text);
                last.end = c.end;
            }
            _ => turns.push(Cue { start: c.start, end: c.end, text, speaker: c.speaker }),
        }
    }
    turns
}

/// 読みやすく整えた発言（Python 版 `Passage`）。同じ話者の続きの字幕と、間に挟まれたあいづちを 1 つにまとめたもの。
#[derive(Clone, Debug, PartialEq)]
pub struct Passage {
    pub speaker: Option<i64>,
    pub start: f64,
    pub end: f64,
    /// 段落の列（段落の開始秒, 本文）。
    pub paras: Vec<(f64, String)>,
}

/// あいづちの扱い（Python 版 `BACKCHANNELS`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Backchannel {
    /// （）で本文に入れる。
    Bracket,
    /// 省く。
    Drop,
    /// 特別扱いしない（別の発言のまま）。
    Keep,
}

impl Backchannel {
    /// 保存形式の名前（"bracket" / "drop" / "keep"）から。Python 版は、知らない名前を "drop" と同じに扱う。
    pub fn from_name(name: &str) -> Self {
        match name {
            "bracket" => Self::Bracket,
            "keep" => Self::Keep,
            _ => Self::Drop,
        }
    }
}

/// 文の終わりの記号（段落を分けてよい所）。
pub const SENTENCE_END: &str = "。？！?!";

/// [`reading_turns`] の設定（Python 版のキーワード引数と同じ名前・既定値）。
#[derive(Clone, Copy, Debug)]
pub struct ReadingOptions<'a> {
    pub names: Option<&'a HashMap<i64, String>>,
    pub ui_lang: &'a str,
    pub backchannel: Backchannel,
    /// これ以下の文字数の、挟まれた別の話者の発言を、あいづちとみなす。
    pub interject_chars: usize,
    /// 段落の文字数が、これ以上たまったら、文の終わりで段落を分ける。
    pub para_chars: usize,
    /// 字幕の間が、これ以上（秒）あいたら、文の終わりで段落を分ける。
    pub para_gap: f64,
}

impl Default for ReadingOptions<'_> {
    fn default() -> Self {
        Self {
            names: None,
            ui_lang: "ja",
            backchannel: Backchannel::Bracket,
            interject_chars: 8,
            para_chars: 240,
            para_gap: 2.0,
        }
    }
}

/// 発言の中身の 1 つ。
enum Piece {
    /// 字幕（開始秒, 本文, 終了秒）。
    Text(f64, String, f64),
    /// 本文に入れる、あいづち。
    Interjection(String),
}

struct Draft {
    speaker: Option<i64>,
    start: f64,
    end: f64,
    pieces: Vec<Piece>,
}

/// 字幕を、読み物として整えた発言の列にする（Python 版 `reading_turns`。.txt / .md 用で、.srt には使わない）。
///
/// - 同じ話者の字幕は、つなげる。
/// - 別の話者の短い発言（interject_chars 字以下）が、同じ話者の発言に挟まれているときは、あいづちとみなす。
///   Bracket は、挟まれた位置の本文に「（話者2：はい）」と入れる。Drop は省く。Keep は特別扱いしない。
/// - 長い発言は、文の終わり（。？！）で段落に分ける。文字数が para_chars 以上たまったとき、または、字幕の間が
///   para_gap 秒以上あいたとき。
pub fn reading_turns(cues: &[Cue], opts: &ReadingOptions) -> Vec<Passage> {
    struct Item {
        start: f64,
        end: f64,
        text: String,
    }
    let mut runs: Vec<(Option<i64>, Vec<Item>)> = Vec::new();
    for c in cues.iter().filter(|c| !pystr::strip(&c.text).is_empty()) {
        let item = Item { start: c.start, end: c.end, text: one_line(&c.text) };
        match runs.last_mut() {
            Some((speaker, items)) if *speaker == c.speaker => items.push(item),
            _ => runs.push((c.speaker, vec![item])),
        }
    }
    let mut inter = vec![false; runs.len()];
    if opts.backchannel != Backchannel::Keep {
        for k in 1..runs.len().saturating_sub(1) {
            let (before, mid, after) = (&runs[k - 1], &runs[k], &runs[k + 1]);
            inter[k] = before.0.is_some()
                && before.0 == after.0
                && mid.0 != before.0
                && mid.1.iter().map(|x| x.text.chars().count()).sum::<usize>()
                    <= opts.interject_chars;
        }
    }

    let sep = if opts.ui_lang == "ja" { "：" } else { ": " };
    let mut turns: Vec<Draft> = Vec::new();
    for (k, (speaker, group)) in runs.into_iter().enumerate() {
        let (first, last) = (&group[0], &group[group.len() - 1]);
        if inter[k] {
            if let Some(t) = turns.last_mut() {
                if opts.backchannel == Backchannel::Bracket {
                    let text = group.iter().map(|x| x.text.as_str()).collect::<Vec<_>>().join(" ");
                    let label = speaker
                        .map_or(String::new(), |s| speaker_label(s, opts.ui_lang, opts.names));
                    t.pieces.push(Piece::Interjection(if opts.ui_lang == "ja" {
                        format!("（{label}{sep}{text}）")
                    } else {
                        format!(" ({label}{sep}{text})")
                    }));
                }
                if last.end > t.end {
                    t.end = last.end;
                }
            }
            continue;
        }
        let (start, end) = (first.start, last.end);
        match turns.last_mut() {
            Some(t) if t.speaker == speaker => t.end = end,
            _ => turns.push(Draft { speaker, start, end, pieces: Vec::new() }),
        }
        let pieces = &mut turns.last_mut().expect("直前で足した").pieces;
        pieces.extend(group.into_iter().map(|x| Piece::Text(x.start, x.text, x.end)));
    }

    turns
        .into_iter()
        .map(|t| {
            let mut paras: Vec<(f64, String)> = Vec::new();
            let (mut last_text, mut last_end, mut chars) = (String::new(), 0.0, 0usize);
            for piece in t.pieces {
                let (start, text, end) = match piece {
                    Piece::Interjection(text) => {
                        if let Some(p) = paras.last_mut() {
                            p.1.push_str(&text);
                        }
                        continue;
                    }
                    Piece::Text(start, text, end) => (start, text, end),
                };
                let sentence_end =
                    last_text.chars().last().is_some_and(|c| SENTENCE_END.contains(c));
                match paras.last_mut() {
                    Some(_)
                        if sentence_end
                            && (chars >= opts.para_chars || start - last_end >= opts.para_gap) =>
                    {
                        paras.push((start, text.clone()));
                        chars = 0;
                    }
                    Some(p) => p.1 = join_text(&p.1, &text),
                    None => paras.push((start, text.clone())),
                }
                chars += text.chars().count();
                (last_text, last_end) = (text, end);
            }
            Passage { speaker: t.speaker, start: t.start, end: t.end, paras }
        })
        .collect()
}

/// 文字起こしの書き出しの設定（Python 版 `cues_to_txt`・`cues_to_md` のキーワード引数と同じ名前・既定値）。
#[derive(Clone, Copy, Debug)]
pub struct TranscriptOptions<'a> {
    pub timestamps: bool,
    pub speakers: bool,
    pub ui_lang: &'a str,
    pub names: Option<&'a HashMap<i64, String>>,
    /// 読みやすく整える（[`reading_turns`]）。
    pub reading: bool,
    pub backchannel: Backchannel,
    /// 渡すと、字幕からではなく、これ（読みやすく整えたあと、清書したものなど）をそのまま書く。
    pub passages: Option<&'a [Passage]>,
}

impl Default for TranscriptOptions<'_> {
    fn default() -> Self {
        Self {
            timestamps: true,
            speakers: true,
            ui_lang: "ja",
            names: None,
            reading: false,
            backchannel: Backchannel::Bracket,
            passages: None,
        }
    }
}

impl TranscriptOptions<'_> {
    /// 書き出す発言の列。passages を渡したか、読みやすく整えるなら、その発言（段落ごと）。
    /// そうでなければ、字幕をまとめた発話（[`merge_turns`]）を、段落 1 つの発言とみなす。
    fn blocks(&self, cues: &[Cue]) -> Vec<Passage> {
        match self.passages {
            Some(ps) => ps.to_vec(),
            None if self.reading => reading_turns(cues, &self.reading_options()),
            None => merge_turns(cues)
                .into_iter()
                .map(|t| Passage {
                    speaker: t.speaker,
                    start: t.start,
                    end: t.end,
                    paras: vec![(t.start, t.text)],
                })
                .collect(),
        }
    }

    fn reading_options(&self) -> ReadingOptions<'_> {
        ReadingOptions {
            names: self.names,
            ui_lang: self.ui_lang,
            backchannel: self.backchannel,
            ..ReadingOptions::default()
        }
    }

    fn label(&self, speaker: i64) -> String {
        speaker_label(speaker, self.ui_lang, self.names)
    }
}

/// 字幕 → 文字起こしの .txt（Python 版 `cues_to_txt`）。1 行 1 発言（読みやすく整えるなら 1 行 1 段落）。
/// 話者名は、毎行つける（どの行だけを写しても、誰の発言か分かる）。
pub fn cues_to_txt(cues: &[Cue], opts: &TranscriptOptions) -> String {
    let sep = if opts.ui_lang == "ja" { "：" } else { ": " };
    let mut lines: Vec<String> = Vec::new();
    for t in opts.blocks(cues) {
        for (start, text) in t.paras {
            let mut head =
                if opts.timestamps { format!("[{}] ", hms(start)) } else { String::new() };
            if let Some(s) = t.speaker.filter(|_| opts.speakers) {
                head.push_str(&format!("{}{sep}", opts.label(s)));
            }
            lines.push(head + &text);
        }
    }
    let mut out = lines.join("\n");
    if !lines.is_empty() {
        out.push('\n');
    }
    out
}

/// 字幕 → 文字起こしの .md（Python 版 `cues_to_md`）。
pub fn cues_to_md(cues: &[Cue], title: &str, opts: &TranscriptOptions) -> String {
    let blocks = opts.blocks(cues);
    let ids: BTreeSet<i64> = blocks.iter().filter_map(|b| b.speaker).collect();
    let ja = opts.ui_lang == "ja";
    let mut out = vec![format!("# {title}"), String::new()];
    if opts.speakers && !ids.is_empty() {
        let who = ids.iter().map(|&n| opts.label(n)).collect::<Vec<_>>().join("、");
        out.push(if ja { format!("- 話者: {who}") } else { format!("- Speakers: {who}") });
    }
    out.push(if ja {
        format!("- 字幕数: {}", cues.len())
    } else {
        format!("- Cues: {}", cues.len())
    });
    out.push(String::new());
    for t in blocks {
        let stamp = if opts.timestamps { format!("`{}`", hms(t.start)) } else { String::new() };
        let texts = t.paras.into_iter().map(|(_, text)| text);
        match t.speaker.filter(|_| opts.speakers) {
            Some(s) => {
                out.push(pystr::rstrip(&format!("## {} {stamp}", opts.label(s))).to_string());
                for text in texts {
                    out.push(String::new());
                    out.push(text);
                }
                out.push(String::new());
            }
            None => {
                for (k, text) in texts.enumerate() {
                    let head = if k == 0 { stamp.as_str() } else { "" };
                    out.push(pystr::strip(&format!("{head} {text}")).to_string());
                    out.push(String::new());
                }
            }
        }
    }
    format!("{}\n", pystr::rstrip(&out.join("\n")))
}

/// 本文の頭の「話者N：」/「Speaker N: 」を、(話者の番号（0 始まり）, 残りの本文) にする
/// （Python 版 `split_speaker_prefix`）。無ければ (None, text)。
///
/// Python 版の正規表現 `^(?:話者|Speaker )(\d+)(?:：|: ?)`（大文字小文字を区別しない）と同じ文字を受け付ける。
/// 数字は全角も読み、"Speaker" の s・k は、Python と同じく U+017F（ſ）・U+212A（ケルビン記号）にも当たる。
pub fn split_speaker_prefix(text: &str) -> (Option<i64>, &str) {
    let rest = text.strip_prefix("話者").or_else(|| strip_speaker_word(text));
    let Some(rest) = rest else { return (None, text) };
    let digits_end = rest.find(|c| pystr::digit_value(c).is_none()).unwrap_or(rest.len());
    if digits_end == 0 {
        return (None, text);
    }
    let after = &rest[digits_end..];
    let after = match after.strip_prefix('：') {
        Some(a) => a,
        None => match after.strip_prefix(':') {
            Some(a) => a.strip_prefix(' ').unwrap_or(a),
            None => return (None, text),
        },
    };
    let number = rest[..digits_end]
        .chars()
        .try_fold(0i64, |n, c| n.checked_mul(10)?.checked_add(i64::from(pystr::digit_value(c)?)));
    match number {
        Some(n) if n >= 1 => (Some(n - 1), after),
        _ => (None, text),
    }
}

/// 頭の "Speaker "（大文字小文字を区別しない）を外す。
fn strip_speaker_word(text: &str) -> Option<&str> {
    let mut chars = text.char_indices();
    for want in "speaker ".chars() {
        let (_, c) = chars.next()?;
        let ok = match want {
            's' => matches!(c, 's' | 'S' | '\u{17F}'),
            'k' => matches!(c, 'k' | 'K' | '\u{212A}'),
            _ => c.to_ascii_lowercase() == want,
        };
        if !ok {
            return None;
        }
    }
    Some(chars.next().map_or("", |(b, _)| &text[b..]))
}

/// SRT の文字列 → 字幕の列（Python 版 `parse_srt`）。
///
/// speakers が false（プレビュー用）なら、本文をそのまま保つ。true なら、本文の頭の「話者N：」を話者として読み、
/// 本文から外す（書き出した字幕を開き直して、続きを編集する用）。名前を付けた話者（「山田：」など）は、
/// 番号に戻せないので、本文のまま。連番の無い SRT も読む。読めない塊は飛ばす。
pub fn parse_srt(text: &str, speakers: bool) -> Vec<Cue> {
    let text = text.replace("\r\n", "\n");
    let mut cues = Vec::new();
    for block in pystr::strip(&text).split("\n\n") {
        let lines: Vec<&str> =
            block.split('\n').filter(|ln| !pystr::strip(ln).is_empty()).collect();
        if lines.len() < 2 {
            continue;
        }
        // 1 行目が連番、2 行目が時刻。連番の無い SRT も許す
        let time_idx = usize::from(!lines[0].contains("-->") && lines.len() > 2);
        let times: Vec<&str> = lines[time_idx].split("-->").collect();
        let [a, b] = times[..] else { continue };
        let (Some(start), Some(end)) = (parse_timestamp(a), parse_timestamp(b)) else { continue };
        let body = lines[time_idx + 1..].join("\n");
        let (speaker, body) = if speakers {
            let (speaker, rest) = split_speaker_prefix(&body);
            (speaker, rest.to_string())
        } else {
            (None, body)
        };
        cues.push(Cue { start, end, text: body, speaker });
    }
    cues
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speaker_prefixes_read_like_python() {
        assert_eq!(split_speaker_prefix("話者2：はい"), (Some(1), "はい"));
        assert_eq!(split_speaker_prefix("SPEAKER 1: yes"), (Some(0), "yes"));
        assert_eq!(split_speaker_prefix("話者１:はい"), (Some(0), "はい"));
        assert_eq!(split_speaker_prefix("話者0：はい"), (None, "話者0：はい"));
        assert_eq!(split_speaker_prefix("山田：はい"), (None, "山田：はい"));
    }

    #[test]
    fn join_text_spaces_only_between_half_width() {
        assert_eq!(join_text("hello", "world"), "hello world");
        assert_eq!(join_text("はい", "そう"), "はいそう");
        assert_eq!(join_text("", "x"), "x");
    }
}
