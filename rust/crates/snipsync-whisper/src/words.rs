//! トークンから語を組み立てる（faster-whisper の `Tokenizer.split_to_word_tokens` と `merge_punctuations`）。
//!
//! whisper.cpp はトークンごとの時刻しか返さないので、faster-whisper と同じ区切り方で語にまとめる。区切り方が同じなら、
//! 字幕の改行・句読点の補い・話者の割り当て（語の単位で働く）が、Python 版と同じ単位で動く。
//! トークンは、語彙のバイト列（UTF-8 の途中で切れていることがある）で受け取る。

use snipsync_core::pyround::round_to;
use snipsync_core::pystr::strip;

use crate::transcriber::Word;

/// 空白で語を区切らない言語（faster-whisper と同じ）。トークンを、文字として読める所で区切る。
pub const NO_SPACE_LANGS: [&str; 6] = ["zh", "ja", "th", "lo", "my", "yue"];
/// 後ろの語に付ける記号（faster-whisper の `prepend_punctuations` の既定）。
pub const PREPEND_PUNCTUATIONS: &str = "\"'“¿([{-";
/// 前の語に付ける記号（faster-whisper の `append_punctuations` の既定）。
pub const APPEND_PUNCTUATIONS: &str = "\"'.。,，!！?？:：”)]}、";
/// Python の `string.punctuation`。
const ASCII_PUNCTUATION: &str = "!\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~";

/// 区切った語 1 つ: 文字列と、元のトークンの位置の範囲。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordTokens {
    pub word: String,
    pub tokens: Vec<usize>,
}

/// faster-whisper の `decode_with_timestamps`（テキストのトークン）: バイト列をつなぎ、読めない所は U+FFFD にする。
fn decode<'a>(tokens: impl IntoIterator<Item = &'a [u8]>) -> String {
    let bytes: Vec<u8> = tokens.into_iter().flatten().copied().collect();
    String::from_utf8_lossy(&bytes).into_owned()
}

/// `split_tokens_on_unicode`。トークンを足していき、文字として読める（U+FFFD を含まない）所で区切る。
/// 元の全体でも U+FFFD になる所（本当に読めないバイト）は、そこで区切ってよい。
pub fn split_on_unicode(tokens: &[&[u8]]) -> Vec<WordTokens> {
    const REPLACEMENT: char = '\u{FFFD}';
    let full: Vec<char> = decode(tokens.iter().copied()).chars().collect();
    let mut out = Vec::new();
    let mut current: Vec<usize> = Vec::new();
    let mut offset = 0usize;
    for i in 0..tokens.len() {
        current.push(i);
        let decoded = decode(current.iter().map(|&k| tokens[k]));
        let bad = decoded.chars().position(|c| c == REPLACEMENT).map(|p| p + offset);
        if bad.is_none_or(|p| p < full.len() && full[p] == REPLACEMENT) {
            offset += decoded.chars().count();
            out.push(WordTokens { word: decoded, tokens: std::mem::take(&mut current) });
        }
    }
    out
}

/// `split_tokens_on_spaces`。文字の単位に区切ってから、空白で始まるもの・記号・特別なトークンで、新しい語にする。
/// special\[i\] は、i 番目のトークンが特別なもの（文の終わり以降の番号）か。
pub fn split_on_spaces(tokens: &[&[u8]], special: &[bool]) -> Vec<WordTokens> {
    let mut words: Vec<WordTokens> = Vec::new();
    for sub in split_on_unicode(tokens) {
        let is_special = special[sub.tokens[0]];
        let with_space = sub.word.starts_with(' ');
        // Python の `in` は部分文字列の判定（空の文字列も含まれる）
        let punctuation = ASCII_PUNCTUATION.contains(strip(&sub.word));
        match words.last_mut() {
            Some(last) if !(is_special || with_space || punctuation) => {
                last.word.push_str(&sub.word);
                last.tokens.extend(sub.tokens);
            }
            _ => words.push(sub),
        }
    }
    words
}

/// `split_to_word_tokens`。言語で区切り方を選ぶ。
pub fn split_to_word_tokens(
    language: Option<&str>,
    tokens: &[&[u8]],
    special: &[bool],
) -> Vec<WordTokens> {
    if language.is_some_and(|l| NO_SPACE_LANGS.contains(&l)) {
        split_on_unicode(tokens)
    } else {
        split_on_spaces(tokens, special)
    }
}

/// 句読点の併合に使う、語 1 つ（語と、何でもよい付属の値の列。faster-whisper ではトークンの列）。
pub trait Mergeable {
    fn word(&self) -> &str;
    /// 後ろの語 `next` の前に、この語をつなぐ（この語は空になる）。
    fn prepend_to(&mut self, next: &mut Self);
    /// この語の後ろに、後ろの語 `next` をつなぐ（`next` は空になる）。
    fn append(&mut self, next: &mut Self);
}

impl Mergeable for WordTokens {
    fn word(&self) -> &str {
        &self.word
    }
    fn prepend_to(&mut self, next: &mut Self) {
        next.word = std::mem::take(&mut self.word) + &next.word;
        let mut tokens = std::mem::take(&mut self.tokens);
        tokens.append(&mut next.tokens);
        next.tokens = tokens;
    }
    fn append(&mut self, next: &mut Self) {
        self.word.push_str(&std::mem::take(&mut next.word));
        self.tokens.append(&mut next.tokens);
    }
}

/// faster-whisper の `merge_punctuations`。開きかっこ・引用符は後ろの語へ、句読点・閉じかっこは前の語へ付ける。
/// 付けた側は空の語として残る（使う側で捨てる）。
pub fn merge_punctuations<T: Mergeable>(alignment: &mut [T], prepended: &str, appended: &str) {
    let n = alignment.len();
    // 後ろの語へ付ける（後ろから）
    if n >= 2 {
        let mut j = n - 1;
        for i in (0..n - 1).rev() {
            let w = alignment[i].word();
            if w.starts_with(' ') && prepended.contains(strip(w)) {
                let (left, right) = alignment.split_at_mut(j);
                left[i].prepend_to(&mut right[0]);
            } else {
                j = i;
            }
        }
    }
    // 前の語へ付ける（前から）
    let mut i = 0;
    for j in 1..n {
        let (left, right) = alignment.split_at_mut(j);
        if !left[i].word().ends_with(' ') && appended.contains(right[0].word()) {
            left[i].append(&mut right[0]);
        } else {
            i = j;
        }
    }
}

/// 文の終わりの記号（faster-whisper の `sentence_end_marks`）。
pub const SENTENCE_END_MARKS: &str = ".。!！?？";

/// DTW で時刻を付けた語 1 つ（faster-whisper の `find_alignment` の結果。時刻は窓の頭からの秒）。
/// tokens はトークンの数（併合で、付けた側から受け取った側へ移る）。
#[derive(Clone, Debug, PartialEq)]
pub struct Aligned {
    pub word: String,
    pub tokens: usize,
    pub start: f64,
    pub end: f64,
}

/// 併合では時刻を動かさない（受け取った側の時刻のまま。faster-whisper と同じ）。
impl Mergeable for Aligned {
    fn word(&self) -> &str {
        &self.word
    }
    fn prepend_to(&mut self, next: &mut Self) {
        next.word = std::mem::take(&mut self.word) + &next.word;
        next.tokens += std::mem::take(&mut self.tokens);
    }
    fn append(&mut self, next: &mut Self) {
        self.word.push_str(&std::mem::take(&mut next.word));
        self.tokens += std::mem::take(&mut next.tokens);
    }
}

/// 窓の中の 1 行（faster-whisper の subsegment）。start / end は通しの秒、n_tokens はテキストのトークンの数。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Line {
    pub start: f64,
    pub end: f64,
    pub n_tokens: usize,
}

/// Python の `max(a, b)`: b が a より大きいときだけ b（等しければ a）。
fn py_max(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

/// Python の `min(a, b)`: b が a より小さいときだけ b。
fn py_min(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// numpy の `median`（0 の長さを除いたもの）。偶数個なら真ん中の 2 つの平均。
fn median(mut xs: Vec<f64>) -> f64 {
    xs.sort_by(f64::total_cmp);
    let n = xs.len();
    if n % 2 == 1 { xs[n / 2] } else { (xs[n / 2 - 1] + xs[n / 2]) / 2.0 }
}

/// faster-whisper の `add_word_timestamps` のうち、DTW の結果を受け取ったあとの手直し（窓 1 つ分）。
///
/// 1. 語の長さ（0 を除く）の中央値（0.7 秒まで）を出し、その 2 倍より長い文末の記号の語は縮め、文末の記号の直後の語は
///    始まりを遅らせる。2. 句読点を併合する。3. トークンの数で語を行へ配る（時刻は time_offset を足して小数 2 桁に丸める）。
/// 4. 間（中央値の 4 倍より長い）のあとの最初の語が長すぎれば縮める。5. 行の始まり・終わりを語に合わせる。ただし最初
///    （最後）の語が行の外へ 0.5 秒より大きくはみ出すなら、語の側を行に合わせる。
///
/// lines の start / end を書き換え、行ごとの語を返す。last_speech は、語のある最後の行の終わりへ進む。
pub fn place_words(
    mut alignment: Vec<Aligned>,
    lines: &mut [Line],
    time_offset: f64,
    last_speech: &mut f64,
) -> Vec<Vec<Word>> {
    let durations: Vec<f64> =
        alignment.iter().map(|w| w.end - w.start).filter(|&d| d != 0.0).collect();
    let has_durations = !durations.is_empty();
    let median_duration = py_min(0.7, if has_durations { median(durations) } else { 0.0 });
    let max_duration = median_duration * 2.0;
    if has_durations {
        for i in 1..alignment.len() {
            if alignment[i].end - alignment[i].start > max_duration {
                // Python の `in` は部分文字列の判定
                if SENTENCE_END_MARKS.contains(alignment[i].word.as_str()) {
                    alignment[i].end = alignment[i].start + max_duration;
                } else if SENTENCE_END_MARKS.contains(alignment[i - 1].word.as_str()) {
                    alignment[i].start = alignment[i].end - max_duration;
                }
            }
        }
    }
    merge_punctuations(&mut alignment, PREPEND_PUNCTUATIONS, APPEND_PUNCTUATIONS);

    let mut out = Vec::with_capacity(lines.len());
    let mut index = 0;
    for line in lines.iter_mut() {
        let mut saved = 0;
        let mut words: Vec<Word> = Vec::new();
        while index < alignment.len() && saved < line.n_tokens {
            let a = &alignment[index];
            if !a.word.is_empty() {
                words.push(Word {
                    start: round_to(time_offset + a.start, 2),
                    end: round_to(time_offset + a.end, 2),
                    word: a.word.clone(),
                });
            }
            saved += a.tokens;
            index += 1;
        }
        if !words.is_empty() {
            let after_pause = words[0].end - *last_speech > median_duration * 4.0;
            let first_too_long = words[0].end - words[0].start > max_duration
                || (words.len() > 1 && words[1].end - words[0].start > max_duration * 2.0);
            if after_pause && first_too_long {
                if words.len() > 1 && words[1].end - words[1].start > max_duration {
                    let boundary = py_max(words[1].end / 2.0, words[1].end - max_duration);
                    words[0].end = boundary;
                    words[1].start = boundary;
                }
                words[0].start = py_max(0.0, words[0].end - max_duration);
            }
            if line.start < words[0].end && line.start - 0.5 > words[0].start {
                words[0].start = py_max(0.0, py_min(words[0].end - median_duration, line.start));
            } else {
                line.start = words[0].start;
            }
            let last = words.len() - 1;
            if line.end > words[last].start && line.end + 0.5 < words[last].end {
                words[last].end = py_max(words[last].start + median_duration, line.end);
            } else {
                line.end = words[last].end;
            }
            *last_speech = line.end;
        }
        out.push(words);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_full_stop_is_cut_to_twice_the_median_and_lines_follow_the_words() {
        let a = |word: &str, start, end| Aligned { word: word.into(), tokens: 1, start, end };
        let alignment =
            vec![a(" One", 0.0, 0.3), a(" two", 0.3, 0.6), a(".", 0.6, 2.6), a(" Three", 2.6, 3.0)];
        let mut lines = [
            Line { start: 10.0, end: 12.0, n_tokens: 3 },
            Line { start: 12.0, end: 13.4, n_tokens: 1 },
        ];
        let mut last = 0.0;
        let got = place_words(alignment, &mut lines, 10.0, &mut last);
        assert_eq!(
            got,
            [
                vec![
                    Word { start: 10.0, end: 10.3, word: " One".into() },
                    Word { start: 10.3, end: 10.6, word: " two.".into() },
                ],
                vec![Word { start: 12.6, end: 13.0, word: " Three".into() }],
            ]
        );
        assert_eq!(lines.map(|l| (l.start, l.end)), [(10.0, 10.6), (12.6, 13.0)]);
        assert_eq!(last, 13.0);
    }

    #[test]
    fn japanese_is_split_where_the_bytes_become_a_character() {
        let a = "こ".as_bytes();
        let tokens: Vec<&[u8]> = vec![&a[..1], &a[1..], "ん".as_bytes()];
        let got = split_to_word_tokens(Some("ja"), &tokens, &[false; 3]);
        assert_eq!(got.iter().map(|w| w.word.as_str()).collect::<Vec<_>>(), ["こ", "ん"]);
        assert_eq!(got[0].tokens, [0, 1]);
    }

    #[test]
    fn english_words_start_at_spaces_and_punctuation() {
        let tokens: Vec<&[u8]> = vec![b" Hel", b"lo", b",", b" world"];
        let got = split_to_word_tokens(Some("en"), &tokens, &[false; 4]);
        assert_eq!(
            got.iter().map(|w| w.word.as_str()).collect::<Vec<_>>(),
            [" Hello", ",", " world"]
        );
        let mut got = got;
        merge_punctuations(&mut got, PREPEND_PUNCTUATIONS, APPEND_PUNCTUATIONS);
        assert_eq!(
            got.iter().map(|w| w.word.as_str()).collect::<Vec<_>>(),
            [" Hello,", "", " world"]
        );
        assert_eq!(got[0].tokens, [0, 1, 2]);
    }
}
