//! 句読点（日本語。Python 版 `core/punctuation.py`）。字幕（.srt）には付けず、文字起こし（.txt / .md）を
//! 読みやすくするためのもの。
//!
//! Whisper は、会話の録音では、句読点をほとんど出さない。語と語の間の無音の長さと、文末の形（です・ます・ね…）
//! から、「、」「。」「？」を足す。字幕（.srt）は句読点を付けない慣習なので、書き出すときに「、。」を除く。

use crate::pystr;
use crate::subtitles::Word;

/// 日本語の見本文（Python 版 `PROMPTS["ja"]`。Whisper に渡すと、句読点が増える）。
pub const PROMPT_JA: &str =
    "はい、そうですね。今日は、対話について話します。私は、こう思います。皆さんは、どうですか？";

/// すでに句読点・文末記号が付いている語には、足さない。
pub const END_MARKS: &str = "、。，．！？!?";
/// 文末の形のあとに、これ以上の間があれば、文の終わり。
pub const SENTENCE_GAP: f64 = 0.35;
/// 文末の形でなくても、これ以上の間があれば、文の終わり。
pub const LONG_GAP: f64 = 1.0;
/// 文の途中で、これ以上の間があれば、読点。
pub const COMMA_GAP: f64 = 0.40;
/// 「けど」「ので」などの接続のあとは、これ以上の間で、読点。
pub const CLAUSE_GAP: f64 = 0.15;
/// 句読点が、これだけ続けて無いときは、短い間（RUN_GAP）でも読点を足す。
pub const LONG_RUN_CHARS: usize = 40;
pub const RUN_GAP: f64 = 0.20;

/// 文末の形（Python 版 `_FINAL`）。
const FINAL: [&str; 35] = [
    "です",
    "ます",
    "でした",
    "ました",
    "ません",
    "ませんでした",
    "でしょう",
    "ましょう",
    "ください",
    "ですね",
    "ますね",
    "ですよ",
    "ますよ",
    "ですよね",
    "ますよね",
    "だよ",
    "だね",
    "だな",
    "だよね",
    "よね",
    "かな",
    "かね",
    "ですか",
    "ますか",
    "でしたか",
    "ましたか",
    "だった",
    "である",
    "思う",
    "いる",
    "ある",
    "ない",
    "った",
    "ちゃう",
    "ですけどね",
];
/// 1 文字の文末の形（Python 版 `_FINAL` の残り）。
const FINAL_CHARS: [&str; 4] = ["よ", "ね", "ぞ", "わ"];
/// 間が無くても、文の終わりと分かる形（Python 版 `_STRONG_FINAL`）。
const STRONG_FINAL: [&str; 20] = [
    "です",
    "ます",
    "でした",
    "ました",
    "ません",
    "でしょう",
    "ください",
    "ですね",
    "ますね",
    "ですよ",
    "ますよ",
    "ですか",
    "ますか",
    "ですよね",
    "ますよね",
    "ございます",
    "でしたか",
    "ましたか",
    "だった",
    "ですけど",
];
/// 新しい文の頭に来やすい語。直前が文末の形なら、そこで文を切る（Python 版 `_STARTERS`）。
const STARTERS: [&str; 23] = [
    "はい",
    "あ、",
    "あの",
    "えっと",
    "えーと",
    "うん",
    "ああ",
    "じゃあ",
    "でも",
    "だって",
    "そうですね",
    "そうそう",
    "ありがとう",
    "すいません",
    "すみません",
    "私",
    "僕",
    "俺",
    "あと",
    "では",
    "それでは",
    "なので",
    "ちなみに",
];
/// 問いの形（Python 版 `_QUESTION`）。
const QUESTION: [&str; 9] =
    ["ですか", "ますか", "でしたか", "ましたか", "かな", "かね", "のか", "だろうか", "でしょうか"];
/// 接続の形（Python 版 `_CLAUSE`）。
const CLAUSE: [&str; 12] = [
    "けど",
    "けれど",
    "けれども",
    "ですが",
    "ますが",
    "ので",
    "から",
    "のに",
    "ですし",
    "ますし",
    "けども",
    "ながら",
];

fn ends_with_any(text: &str, forms: &[&str]) -> bool {
    forms.iter().any(|f| text.ends_with(f))
}

/// この言語で、句読点を増やす見本文（Python 版 `prompt_for`）。効果を確かめていない言語は None。
pub fn prompt_for(lang: Option<&str>) -> Option<&'static str> {
    (lang.unwrap_or("").to_lowercase() == "ja").then_some(PROMPT_JA)
}

/// 字幕から「、。」を除く（Python 版 `strip_subtitle_punctuation`）。「？」「！」は残す。
pub fn strip_subtitle_punctuation(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '、' | '。' | '，' | '．')).collect()
}

/// 日本語の文にまじった半角の「,」「.」「?」「!」を、全角にする（Python 版 `normalize_marks`）。
/// 「,」「.」は、前後が数字・英字（半角）のときは、そのまま。
pub fn normalize_marks(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let alnum =
        |i: Option<usize>| i.and_then(|i| chars.get(i)).is_some_and(char::is_ascii_alphanumeric);
    chars
        .iter()
        .enumerate()
        .map(|(i, &c)| {
            let lone = || !alnum(i.checked_sub(1)) && !alnum(Some(i + 1));
            match c {
                ',' if lone() => '、',
                '.' if lone() => '。',
                '?' => '？',
                '!' => '！',
                _ => c,
            }
        })
        .collect()
}

fn ends_with_mark(text: &str) -> bool {
    pystr::rstrip(text).chars().last().is_some_and(|c| END_MARKS.contains(c))
}

/// かな・カタカナ・漢字（Python 版 `_JAPANESE`）。
fn is_japanese(c: char) -> bool {
    ('\u{3040}'..='\u{30FF}').contains(&c) || ('\u{4E00}'..='\u{9FFF}').contains(&c)
}

fn is_kana(c: char) -> bool {
    ('\u{3040}'..='\u{30FF}').contains(&c)
}

/// 文字列の最後の n 文字（n は 1 以上。Python の `s[-n:]`）。
fn last_chars(s: &str, n: usize) -> &str {
    s.char_indices().rev().nth(n - 1).map_or(s, |(b, _)| &s[b..])
}

/// 語列に、「、」「。」「？」を足して返す（Python 版 `punctuate_words`）。語の数・時刻・話者は変えない。
/// 日本語（lang が ja、または、かな・カタカナを含む）のときだけ働く。Whisper がすでに付けた句読点は残す。
pub fn punctuate_words(words: &[Word], lang: Option<&str>) -> Vec<Word> {
    if words.is_empty() {
        return Vec::new();
    }
    if lang.unwrap_or("").to_lowercase() != "ja"
        && !words.iter().any(|w| w.text.chars().any(is_kana))
    {
        return words.to_vec();
    }
    let mut out: Vec<Word> =
        words.iter().map(|w| Word { text: normalize_marks(&w.text), ..w.clone() }).collect();
    let n = out.len();
    let mut tail = String::new(); // 直前の文の切れ目から、ここまでの文字（文末の形の判定用。最後の 12 文字）
    let mut run = 0usize; // 最後の句読点から、ここまでの文字数
    for i in 0..n {
        let joined = format!("{tail}{}", pystr::strip(&out[i].text));
        tail = last_chars(&joined, 12).to_string();
        run += out[i].text.chars().count();
        let nxt = out.get(i + 1);
        let marked = ends_with_mark(&out[i].text);
        if !marked && !out[i].text.chars().any(is_japanese) {
            continue; // 日本語にまじった英語の語には、「、。」を付けない
        }
        let gap = nxt.map_or(0.0, |x| 0.0f64.max(x.start - out[i].end));
        let turn_end = nxt.is_none_or(|x| x.speaker != out[i].speaker);
        if marked {
            tail.clear();
            run = 0;
            continue;
        }
        let is_final = ends_with_any(&tail, &FINAL) || ends_with_any(&tail, &FINAL_CHARS);
        let ahead: String = out[i + 1..n.min(i + 4)].iter().map(|x| x.text.as_str()).collect();
        let starts_sentence =
            ends_with_any(&tail, &STRONG_FINAL) && STARTERS.iter().any(|s| ahead.starts_with(s));
        if turn_end || (is_final && gap >= SENTENCE_GAP) || gap >= LONG_GAP || starts_sentence {
            let mark = if ends_with_any(&tail, &QUESTION) { '？' } else { '。' };
            out[i].text.push(mark);
            tail.clear();
            run = 0;
        } else if gap >= COMMA_GAP
            || (gap >= CLAUSE_GAP && ends_with_any(&tail, &CLAUSE))
            || (run >= LONG_RUN_CHARS && gap >= RUN_GAP)
        {
            out[i].text.push('、');
            run = 0;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn marks_between_letters_stay_half_width() {
        assert_eq!(normalize_marks("3.5,a,b はい.そう?"), "3.5,a,b はい。そう？");
        assert_eq!(strip_subtitle_punctuation("はい、そう。です？"), "はいそうです？");
    }

    #[test]
    fn last_chars_counts_code_points() {
        assert_eq!(last_chars("あいうえお", 2), "えお");
        assert_eq!(last_chars("あ", 12), "あ");
    }
}
