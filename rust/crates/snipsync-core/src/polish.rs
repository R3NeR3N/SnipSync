//! 文字起こしの清書（LLM）の部品（Python 版 `core/polish.py`）。
//!
//! 文字起こしの段落を番号付きの行にし、LLM への依頼文を組み立て、返事から番号の合う行を取り出して、
//! 長さが元に近いものだけを受け入れる。PC 上の LLM（OpenAI 互換のローカル API）へは、この PC の中の宛先
//! （127.0.0.1・localhost・::1）にしか送らない。
//!
//! 移していないもの: HTTP の通信（Python 版 `LocalLLM._call`・`_default_open`・`_NoRedirect`）と、ファイルの読み書き
//! （`write_paste_set`・`load_settings`・`save_settings` の読み書きの部分。中身の文字列を作る所は、
//! [`paste_set`]・[`settings_from_text`]・[`settings_to_json`] に移した）。通信は、[`polish_local`] に関数として渡す。
//! 送る要求の中身（URL・ヘッダー・本文）は [`LocalLlm::models_request`]・[`LocalLlm::complete_request`] が作り、
//! 返ってきた本文は [`parse_models`]・[`parse_completion`] が読む。

use std::collections::BTreeMap;

use crate::pystr::{self, digit_value, is_space};
use crate::session::pyjson::{self, Value};
use crate::transcript::Passage;

/// Ollama の既定の宛先。
pub const DEFAULT_ENDPOINT: &str = "http://127.0.0.1:11434/v1";
/// PC 上の LLM に、1 回で渡す本文の文字数（これを超えない行の区切りで分ける）。
pub const CHUNK_CHARS: usize = 2500;
/// 貼り付け用ファイル 1 つの本文の文字数。
pub const PASTE_CHUNK_CHARS: usize = 5000;
/// 各塊の前に付ける、前の文脈（直さない）の行数。
pub const CONTEXT_LINES: usize = 2;
/// 直した文の長さが、元の何倍までなら受け入れるか（下限）。
pub const MIN_RATIO: f64 = 0.6;
/// 直した文の長さが、元の何倍までなら受け入れるか（上限）。
pub const MAX_RATIO: f64 = 1.6;
/// 1 回の要求の待ち時間（秒）。通信を足すときに使う。
pub const REQUEST_TIMEOUT: f64 = 600.0;
/// 接続してよい宛先（URL のホスト名を小文字にしたもの）。
pub const LOCAL_HOSTS: [&str; 3] = ["127.0.0.1", "localhost", "::1"];

const SYSTEM_PROMPT_JA: &str = "あなたは、会議・対談・セミナーの文字起こしを整える校正者です。入力は、1 行 1 件の「番号｜話者｜本文」です。\
次を守って、本文だけを直してください。\n\
1. 句読点（、。？）を補い、読みやすくする。\n\
2. 明らかな聞き間違い・誤変換だけを直す。専門用語や固有名詞は、自信がなければ、そのままにする。\n\
3. 「えーと」「あのー」などの言い淀みは、意味が変わらない範囲で、省いてよい。\n\
4. 要約しない。内容を足さない。行をまとめたり、分けたり、並べ替えたりしない。（）で入っているあいづちも、残す。\n\
5. 出力は、入力と同じ番号・同じ行数の「番号｜本文」だけにする。話者名は書かない。説明や前置きも書かない。\n\
「前の文脈」の行は、参考です。出力しないでください。";

const SYSTEM_PROMPT_EN: &str = "You are a proofreader for transcripts of meetings, talks and interviews. The input has one item per line: \
\"number | speaker | text\". Fix only the text, following these rules.\n\
1. Add punctuation so it reads well.\n\
2. Correct only obvious mishearings. If unsure about a term or a name, leave it as it is.\n\
3. You may drop fillers (\"um\", \"uh\") when the meaning does not change.\n\
4. Do not summarise or add content. Do not merge, split or reorder lines. Keep bracketed backchannels.\n\
5. Output only \"number | text\" lines with the same numbers and line count. No speaker names, no explanation.\n\
Lines under \"Previous context\" are for reference only. Do not output them.";

/// 言語の名前を、指示文のある "ja" か "en" にする（Python 版の `lang if lang in SYSTEM_PROMPTS else "ja"`）。
pub fn prompt_lang(lang: &str) -> &'static str {
    if lang == "en" { "en" } else { "ja" }
}

/// LLM への指示文（Python 版 `SYSTEM_PROMPTS`）。知らない言語は日本語。
pub fn system_prompt(lang: &str) -> &'static str {
    if prompt_lang(lang) == "en" { SYSTEM_PROMPT_EN } else { SYSTEM_PROMPT_JA }
}

fn context_head(lang: &str) -> &'static str {
    if lang == "en" {
        "[Previous context (reference only, do not output)]"
    } else {
        "【前の文脈（参考。出力しない）】"
    }
}

fn target_head(lang: &str) -> &'static str {
    if lang == "en" { "[Lines to fix]" } else { "【直す行】" }
}

/// 清書できなかった・やめた（Python 版の例外に当たる）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PolishError {
    /// 清書できなかった（Python 版 `PolishError`）。利用者に見せてよい原因が入っている。
    Failed(String),
    /// 利用者の「停止」で、清書をやめた（Python 版 `PolishCancelled`）。
    Cancelled,
    /// Python 版では `PolishError` ではない例外（`ValueError`・`TypeError`・`RecursionError`）が出る所
    /// （壊れた URL・4300 桁を超える番号・形の合わない設定やモデル一覧）。中身は Python の例外の文と同じとは限らない。
    PyException(String),
}

/// 清書する 1 行（Python 版 `Line`）。段落 1 つ。
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub id: i64,
    /// 話者の表示名（無ければ空）。
    pub label: String,
    pub start: f64,
    pub text: String,
}

/// LLM に 1 回で渡す塊（Python 版 `Chunk`。区間の [`crate::Chunk`] とは別物）。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Chunk<'a> {
    /// 前の文脈（直さない）。
    pub context: &'a [Line],
    /// 直す行。
    pub lines: &'a [Line],
}

/// 清書の結果（Python 版 `PolishResult`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PolishResult {
    /// 番号 → 直した文（受け入れたものだけ）。
    pub texts: BTreeMap<i64, String>,
    /// 元の文のままにした行の数。
    pub fallbacks: usize,
    pub chunks: usize,
}

/// 段落ごとに 1 行にする（Python 版 `lines_from_passages`）。番号は 1 から。speaker_name(話者の番号) は表示名を返す。
pub fn lines_from_passages(
    passages: &[Passage],
    mut speaker_name: impl FnMut(i64) -> String,
) -> Vec<Line> {
    let mut out = Vec::new();
    for p in passages {
        let label = p.speaker.map(&mut speaker_name).unwrap_or_default();
        for (start, text) in &p.paras {
            let id = out.len() as i64 + 1;
            out.push(Line { id, label: label.clone(), start: *start, text: text.clone() });
        }
    }
    out
}

/// 「番号｜話者｜本文」（Python 版 `format_line`）。
pub fn format_line(line: &Line) -> String {
    format!("{}｜{}｜{}", line.id, line.label, line.text)
}

/// 行の区切りで、本文が max_chars 字をこえない塊に分ける（Python 版 `split_chunks`）。1 行がこえるときは、
/// その行だけで 1 塊。2 つ目以降の塊には、直前の context 行を、前の文脈として付ける。
pub fn split_chunks(lines: &[Line], max_chars: usize, context: usize) -> Vec<Chunk<'_>> {
    let mut ranges: Vec<(usize, usize)> = Vec::new();
    let (mut begin, mut size) = (0, 0);
    for (i, ln) in lines.iter().enumerate() {
        let n = ln.text.chars().count();
        if i > begin && size + n > max_chars {
            ranges.push((begin, i));
            (begin, size) = (i, 0);
        }
        size += n;
    }
    if begin < lines.len() {
        ranges.push((begin, lines.len()));
    }
    ranges
        .into_iter()
        .map(|(a, b)| Chunk { context: &lines[a.saturating_sub(context)..a], lines: &lines[a..b] })
        .collect()
}

/// LLM に渡す本文（Python 版 `build_user_message`）。前の文脈と、直す行を、見出しで分ける。
pub fn build_user_message(chunk: &Chunk<'_>, lang: &str) -> String {
    let lang = prompt_lang(lang);
    let mut parts: Vec<String> = Vec::new();
    if !chunk.context.is_empty() {
        parts.push(context_head(lang).into());
        parts.extend(chunk.context.iter().map(format_line));
        parts.push(String::new());
    }
    parts.push(target_head(lang).into());
    parts.extend(chunk.lines.iter().map(format_line));
    parts.join("\n")
}

/// Python の `str.splitlines()`（改行を含めない）。
fn splitlines(s: &str) -> Vec<&str> {
    let is_break = |c: char| {
        matches!(
            c,
            '\n' | '\r'
                | '\u{0B}'
                | '\u{0C}'
                | '\u{1C}'
                | '\u{1D}'
                | '\u{1E}'
                | '\u{85}'
                | '\u{2028}'
                | '\u{2029}'
        )
    };
    let mut out = Vec::new();
    let mut start = 0;
    let mut it = s.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if is_break(c) {
            out.push(&s[start..i]);
            start = i + c.len_utf8();
            if c == '\r' && it.peek().is_some_and(|&(_, n)| n == '\n') {
                it.next();
                start += 1;
            }
        }
    }
    if start < s.len() {
        out.push(&s[start..]);
    }
    out
}

/// 先頭の空白（Python の `\s*`）を除いた残り。
fn skip_space(s: &str) -> &str {
    s.trim_start_matches(is_space)
}

/// 区切り（「｜」「|」タブ）と、その後の空白を読む。Python の正規表現 `\s*[｜|\t]\s*` の照合と同じ結果で、
/// 読めたら残りを返す。`\s*` は欲張りなので、空白の後に「｜」「|」が無ければ、空白の中の最後のタブを区切りとする。
fn after_separator(s: &str) -> Option<&str> {
    let rest = skip_space(s);
    let run = &s[..s.len() - rest.len()];
    match rest.chars().next() {
        Some(c @ ('｜' | '|')) => Some(skip_space(&rest[c.len_utf8()..])),
        _ => run.rfind('\t').map(|t| skip_space(&s[t + 1..])),
    }
}

/// Python の `int()` が読める桁数の上限（`sys.get_int_max_str_digits()` の既定）。
const INT_MAX_STR_DIGITS: usize = 4300;

/// 返事の 1 行を、正規表現 `^\s*(\d+)\s*[｜|\t]\s*(.*?)\s*$` で読む（Python 版 `_LINE`）。
/// 読めたら（番号, 本文）。番号は i64 に収まらなければ None（どの行の番号とも合わない）。
fn parse_line(raw: &str) -> Result<Option<(Option<i64>, &str)>, PolishError> {
    let s = skip_space(raw);
    let digits_end = s.find(|c| digit_value(c).is_none()).unwrap_or(s.len());
    if digits_end == 0 {
        return Ok(None);
    }
    let Some(body) = after_separator(&s[digits_end..]) else {
        return Ok(None);
    };
    let digits = &s[..digits_end];
    if digits.chars().count() > INT_MAX_STR_DIGITS {
        return Err(PolishError::PyException(format!(
            "Exceeds the limit ({INT_MAX_STR_DIGITS} digits) for integer string conversion"
        )));
    }
    let num = digits.chars().try_fold(0i64, |acc, c| {
        acc.checked_mul(10)?.checked_add(i64::from(digit_value(c).unwrap_or(0)))
    });
    Ok(Some((num, pystr::rstrip(body))))
}

/// 返ってきた文から、「番号｜本文」の行を取り出す（Python 版 `parse_response`）。欲しい番号のものだけ、同じ番号は
/// 最初のもの。話者名つき（番号｜話者｜本文）は、話者名を本文に残したまま返す（外すのは [`merge_result`]）。
/// 4300 桁を超える番号の行があると、Python 版と同じく失敗する（[`PolishError::PyException`]）。
pub fn parse_response(text: &str, wanted: &[i64]) -> Result<BTreeMap<i64, String>, PolishError> {
    let mut out = BTreeMap::new();
    for raw in splitlines(text) {
        let Some((num, body)) = parse_line(raw)? else { continue };
        if let Some(num) = num.filter(|n| wanted.contains(n)) {
            out.entry(num).or_insert_with(|| body.to_string());
        }
    }
    Ok(out)
}

/// 直した文を、受け入れてよいか（Python 版 `acceptable`）。空でなく、長さが元に近いこと（要約や、付け足しを、はじく）。
pub fn acceptable(original: &str, fixed: &str) -> bool {
    if pystr::strip(fixed).is_empty() {
        return false;
    }
    let n = original.chars().count().max(1);
    let ratio = fixed.chars().count() as f64 / n as f64;
    (MIN_RATIO..=MAX_RATIO).contains(&ratio)
}

/// 返事の頭に付いた話者名と区切りを外す。Python 版の `re.match(rf"\s*{re.escape(label)}\s*[｜|\t]\s*", fixed)` と同じ所で
/// 切る（先頭の `\s*` は欲張りなので、空白を多く読む方から試す）。
fn strip_echoed_label<'a>(fixed: &'a str, label: &str) -> &'a str {
    let rest = skip_space(fixed);
    let lead = fixed.len() - rest.len();
    let starts = fixed[..lead].char_indices().map(|(i, _)| i).chain([lead]);
    let mut starts: Vec<usize> = starts.collect();
    starts.reverse();
    for p in starts {
        if let Some(after) = fixed[p..].strip_prefix(label).and_then(after_separator) {
            return after;
        }
    }
    fixed
}

/// LLM の返事を検査して、受け入れる行だけを返す（Python 版 `merge_result`）。(番号 → 直した文, 受け入れなかった行の数)。
/// 返事が、話者名を頭に付けて返してきたときは、それを外す。
pub fn merge_result(lines: &[Line], raw: &BTreeMap<i64, String>) -> (BTreeMap<i64, String>, usize) {
    let mut accepted = BTreeMap::new();
    let mut fallback = 0;
    for ln in lines {
        let fixed = raw.get(&ln.id).map(|f| {
            if ln.label.is_empty() { f.as_str() } else { strip_echoed_label(f, &ln.label) }
        });
        match fixed {
            Some(f) if acceptable(&ln.text, f) => {
                accepted.insert(ln.id, f.to_string());
            }
            _ => fallback += 1,
        }
    }
    (accepted, fallback)
}

/// lines を、塊ごとに complete(指示文, 本文) へ渡して、直した文を集める（Python 版 `polish_local`）。
/// complete は LLM に問い合わせる関数（通信は、呼び出し側が持つ）。on_progress(終わった塊, 全体の塊)。
/// 塊を送る前ごとに should_stop() を見て、真なら [`PolishError::Cancelled`]。1 塊でも complete が失敗したら、
/// その失敗を返す（途中までの結果は、返さない）。
pub fn polish_local(
    lines: &[Line],
    mut complete: impl FnMut(&str, &str) -> Result<String, PolishError>,
    lang: &str,
    max_chars: usize,
    mut on_progress: impl FnMut(usize, usize),
    mut should_stop: impl FnMut() -> bool,
) -> Result<PolishResult, PolishError> {
    let system = system_prompt(lang);
    let chunks = split_chunks(lines, max_chars, CONTEXT_LINES);
    let mut texts = BTreeMap::new();
    let mut fallbacks = 0;
    for (i, chunk) in chunks.iter().enumerate() {
        if should_stop() {
            return Err(PolishError::Cancelled);
        }
        let reply = complete(system, &build_user_message(chunk, lang))?;
        let wanted: Vec<i64> = chunk.lines.iter().map(|ln| ln.id).collect();
        let got = parse_response(&reply, &wanted)?;
        let (ok, bad) = merge_result(chunk.lines, &got);
        texts.extend(ok);
        fallbacks += bad;
        on_progress(i + 1, chunks.len());
    }
    Ok(PolishResult { texts, fallbacks, chunks: chunks.len() })
}

/// 直した文を、段落に戻す（Python 版 `apply_to_passages`）。直っていない行は、元のまま。lines は
/// [`lines_from_passages`] の結果（段落より少ないと、Python 版の IndexError と同じく止まる）。
pub fn apply_to_passages(
    passages: &[Passage],
    lines: &[Line],
    texts: &BTreeMap<i64, String>,
) -> Vec<Passage> {
    let mut k = 0;
    passages
        .iter()
        .map(|p| {
            let paras = p
                .paras
                .iter()
                .map(|(start, text)| {
                    let id = lines[k].id;
                    k += 1;
                    (*start, texts.get(&id).unwrap_or(text).clone())
                })
                .collect();
            Passage { paras, ..p.clone() }
        })
        .collect()
}

// ── 接続先は、この PC だけ ───────────────────────────────────────────────────────────

/// URL を読めない（Python の `urlparse` が `ValueError` を出す）。
fn bad_url(msg: &str) -> PolishError {
    PolishError::PyException(msg.into())
}

/// Python 3.13 の `urllib.parse.urlsplit` のうち、スキームと netloc（`//` の後ろ、最初の `/?#` まで）を取り出す所。
/// 壊れた netloc（括弧の対が合わない・括弧の中が IP アドレスでない・NFKC で区切りの文字に化ける）は失敗。
fn split_scheme_netloc(url: &str) -> Result<(String, String), PolishError> {
    let url = url.trim_start_matches(|c: char| c <= ' ');
    let url: String = url.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    let mut scheme = String::new();
    let mut rest = url.as_str();
    if let Some(i) = url.find(':')
        && i > 0
        && url.as_bytes()[0].is_ascii_alphabetic()
        && url[..i].chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
    {
        scheme = url[..i].to_ascii_lowercase();
        rest = &url[i + 1..];
    }
    let mut netloc = "";
    if let Some(after) = rest.strip_prefix("//") {
        netloc = &after[..after.find(['/', '?', '#']).unwrap_or(after.len())];
        if netloc.contains('[') != netloc.contains(']') {
            return Err(bad_url("Invalid IPv6 URL"));
        }
        if netloc.contains('[') {
            check_bracketed_netloc(netloc)?;
        }
    }
    check_netloc(netloc)?;
    Ok((scheme, netloc.to_string()))
}

/// `@` より後ろ（Python の `rpartition('@')[2]`）。
fn host_and_port(netloc: &str) -> &str {
    netloc.rsplit_once('@').map_or(netloc, |(_, h)| h)
}

/// Python 版 `urllib.parse._check_bracketed_netloc`。
fn check_bracketed_netloc(netloc: &str) -> Result<(), PolishError> {
    let hp = host_and_port(netloc);
    let hostname = match hp.split_once('[') {
        Some((before, bracketed)) => {
            if !before.is_empty() {
                return Err(bad_url("Invalid IPv6 URL"));
            }
            let (host, port) = bracketed.split_once(']').unwrap_or((bracketed, ""));
            if !port.is_empty() && !port.starts_with(':') {
                return Err(bad_url("Invalid IPv6 URL"));
            }
            host
        }
        None => hp.split_once(':').map_or(hp, |(h, _)| h),
    };
    check_bracketed_host(hostname)
}

/// Python 版 `urllib.parse._check_bracketed_host`。`v` で始まれば IPvFuture の形、それ以外は IPv6 のアドレス。
fn check_bracketed_host(hostname: &str) -> Result<(), PolishError> {
    if let Some(rest) = hostname.strip_prefix('v') {
        // 正規表現 \Av[a-fA-F0-9]+\..+\Z
        let hex_end = rest.find(|c: char| !c.is_ascii_hexdigit()).unwrap_or(rest.len());
        let tail = rest[hex_end..].strip_prefix('.');
        let ok = hex_end > 0 && tail.is_some_and(|t| !t.is_empty() && !t.contains('\n'));
        return if ok { Ok(()) } else { Err(bad_url("IPvFuture address is invalid")) };
    }
    if is_ipv4(hostname) {
        Err(bad_url("An IPv4 address cannot be in brackets"))
    } else if is_ipv6(hostname) {
        Ok(())
    } else {
        Err(bad_url("does not appear to be an IPv4 or IPv6 address"))
    }
}

/// Python 版 `ipaddress.IPv4Address(s)` が読めるか。
fn is_ipv4(s: &str) -> bool {
    let octets: Vec<&str> = s.split('.').collect();
    !s.is_empty()
        && !s.contains('/')
        && octets.len() == 4
        && octets.iter().all(|o| {
            !o.is_empty()
                && o.len() <= 3
                && o.bytes().all(|b| b.is_ascii_digit())
                && (*o == "0" || !o.starts_with('0'))
                && o.parse::<u32>().is_ok_and(|v| v <= 255)
        })
}

/// Python 版 `ipaddress.IPv6Address(s)` が読めるか（`%` の後ろのスコープ ID も含む）。
fn is_ipv6(s: &str) -> bool {
    if s.contains('/') {
        return false;
    }
    let addr = match s.split_once('%') {
        Some((_, scope)) if scope.is_empty() || scope.contains('%') => return false,
        Some((addr, _)) => addr,
        None => s,
    };
    if addr.is_empty() || addr.chars().count() > 45 {
        return false;
    }
    let mut parts: Vec<&str> = addr.splitn(10, ':').collect();
    if parts.len() < 3 {
        return false;
    }
    if parts.last().is_some_and(|p| p.contains('.')) {
        if !parts.pop().is_some_and(is_ipv4) {
            return false;
        }
        parts.extend(["0", "0"]); // IPv4 の 2 つの 16 ビット（値は、読めるかの判定に関わらない）
    }
    if parts.len() > 9 {
        return false;
    }
    let n = parts.len();
    let empties: Vec<usize> = (1..n - 1).filter(|&i| parts[i].is_empty()).collect();
    let (hi, lo) = match empties.as_slice() {
        [] => {
            if n != 8 || parts[0].is_empty() || parts[n - 1].is_empty() {
                return false;
            }
            (n, 0)
        }
        [skip] => {
            let (mut hi, mut lo) = (*skip, n - skip - 1);
            if parts[0].is_empty() {
                hi -= 1;
                if hi != 0 {
                    return false;
                }
            }
            if parts[n - 1].is_empty() {
                lo -= 1;
                if lo != 0 {
                    return false;
                }
            }
            if hi + lo > 7 {
                return false;
            }
            (hi, lo)
        }
        _ => return false,
    };
    let hextet =
        |p: &&str| !p.is_empty() && p.len() <= 4 && p.bytes().all(|b| b.is_ascii_hexdigit());
    parts[..hi].iter().all(hextet) && parts[n - lo..].iter().all(hextet)
}

/// Python 版 `urllib.parse._checknetloc`。NFKC で正規化すると区切りの文字（`/?#@:`）が現れる netloc を拒む。
fn check_netloc(netloc: &str) -> Result<(), PolishError> {
    use unicode_normalization::UnicodeNormalization;
    if netloc.is_ascii() {
        return Ok(());
    }
    let n: String = netloc.chars().filter(|c| !matches!(c, '@' | ':' | '#' | '?')).collect();
    let normalized: String = n.nfkc().collect();
    if n != normalized && normalized.contains(['/', '?', '#', '@', ':']) {
        return Err(bad_url("netloc contains invalid characters under NFKC normalization"));
    }
    Ok(())
}

/// 宛先が、この PC か（Python 版 `is_local_endpoint`）。http / https で、ホスト名が 127.0.0.1・localhost・::1 のどれか。
/// URL が壊れていて Python の `urlparse` が `ValueError` を出す形なら [`PolishError::PyException`]。
pub fn is_local_endpoint(url: &str) -> Result<bool, PolishError> {
    let (scheme, netloc) = split_scheme_netloc(pystr::strip(url))?;
    if scheme != "http" && scheme != "https" {
        return Ok(false);
    }
    // Python 版 `hostname`: @ の後ろの、[...] の中か、: の前。空なら None（"" として比べる）
    let hp = host_and_port(&netloc);
    let host = match hp.split_once('[') {
        Some((_, bracketed)) => bracketed.split_once(']').map_or(bracketed, |(h, _)| h),
        None => hp.split_once(':').map_or(hp, |(h, _)| h),
    };
    Ok(LOCAL_HOSTS.contains(&host.to_lowercase().as_str()))
}

// ── PC 上の LLM に送る要求 ───────────────────────────────────────────────────────────

/// 送る HTTP の要求の中身（Python 版 `LocalLLM._call` が作る `urllib.request.Request`）。
/// 通信の層が足すもの（Host・Content-Length など）は含まない。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: &'static str,
    /// 実際に要求する URL（urllib と同じく、最後の `#` から後ろは除く）。
    pub url: String,
    /// ヘッダー。名前は urllib の書き方（`Content-type` のように、先頭だけ大文字）。
    pub headers: Vec<(&'static str, String)>,
    /// 本文（JSON。Python の `json.dumps` の既定と同じ書き方で、ASCII 以外は `\uXXXX`）。GET では None。
    pub body: Option<String>,
}

/// PC 上の LLM の接続先（Python 版 `LocalLLM` の、通信しない部分）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LocalLlm {
    /// 宛先（前後の空白と、末尾の `/` を除いたもの）。
    pub endpoint: String,
    pub model: String,
}

impl LocalLlm {
    /// 宛先が、この PC でなければ [`PolishError::Failed`]（Python 版 `LocalLLM.__init__`）。
    pub fn new(endpoint: &str, model: &str) -> Result<Self, PolishError> {
        if !is_local_endpoint(endpoint)? {
            return Err(PolishError::Failed(
                "not a local address (only 127.0.0.1 / localhost is allowed)".into(),
            ));
        }
        Ok(Self {
            endpoint: pystr::strip(endpoint).trim_end_matches('/').into(),
            model: pystr::strip(model).into(),
        })
    }

    fn request(&self, path: &str, body: Option<String>, app_version: &str) -> HttpRequest {
        let full = format!("{}{}", self.endpoint, path);
        let url = full.rsplit_once('#').map_or(full.as_str(), |(u, _)| u).to_string();
        HttpRequest {
            method: if body.is_some() { "POST" } else { "GET" },
            url,
            headers: vec![
                ("Content-type", "application/json".into()),
                ("User-agent", format!("SnipSync/{app_version}")),
            ],
            body,
        }
    }

    /// 使えるモデルの一覧を尋ねる要求（Python 版 `LocalLLM.models` が送るもの）。app_version は Python 版の `APP_VERSION`。
    pub fn models_request(&self, app_version: &str) -> HttpRequest {
        self.request("/models", None, app_version)
    }

    /// 清書を頼む要求（Python 版 `LocalLLM.complete` が送るもの）。
    pub fn complete_request(&self, system: &str, user: &str, app_version: &str) -> HttpRequest {
        let body = format!(
            "{{\"model\": {}, \"temperature\": 0.2, \"stream\": false, \"messages\": [{{\"role\": \"system\", \"content\": {}}}, {{\"role\": \"user\", \"content\": {}}}]}}",
            json_str(&self.model, true),
            json_str(system, true),
            json_str(user, true)
        );
        self.request("/chat/completions", Some(body), app_version)
    }
}

/// 返ってきた本文を JSON として読む（Python 版 `LocalLLM._call` の `json.loads(resp.read().decode("utf-8"))`）。
/// 読めなければ [`PolishError::Failed`]（文は Python と違う）。入れ子が深すぎれば Python と同じく RecursionError。
fn read_reply(body: &[u8]) -> Result<Value, PolishError> {
    let text = std::str::from_utf8(body).map_err(|e| PolishError::Failed(e.to_string()))?;
    pyjson::loads(text).map_err(|e| match e {
        pyjson::ParseError::Invalid(msg) => PolishError::Failed(msg),
        pyjson::ParseError::TooDeep => {
            PolishError::PyException("maximum recursion depth exceeded".into())
        }
    })
}

/// モデルの一覧の返事から、名前を取り出す（Python 版 `LocalLLM.models` の後半）。`data` の中の、`id` を持つ辞書だけ。
/// `data` が数・真偽値だと、Python 版は TypeError（[`PolishError::PyException`]）。
pub fn parse_models(body: &[u8]) -> Result<Vec<String>, PolishError> {
    let data = read_reply(body)?;
    let items = match &data {
        Value::Dict(d) => d.get("data").filter(|v| v.truthy()),
        _ => None,
    };
    match items {
        None | Some(Value::Str(_) | Value::Dict(_)) => Ok(Vec::new()),
        Some(Value::List(list)) => Ok(list
            .iter()
            .filter_map(|m| match m {
                Value::Dict(d) => d.get("id").filter(|id| id.truthy()).map(pyjson::py_str),
                _ => None,
            })
            .collect()),
        Some(_) => Err(PolishError::PyException("object is not iterable".into())),
    }
}

/// 清書の返事から、返事の文を取り出す（Python 版 `LocalLLM.complete` の後半。`choices[0].message.content` の `str()`）。
pub fn parse_completion(body: &[u8]) -> Result<String, PolishError> {
    let data = read_reply(body)?;
    let content = match &data {
        Value::Dict(d) => match d.get("choices") {
            Some(Value::List(choices)) => match choices.first() {
                Some(Value::Dict(first)) => match first.get("message") {
                    Some(Value::Dict(message)) => message.get("content"),
                    _ => None,
                },
                _ => None,
            },
            _ => None,
        },
        _ => None,
    };
    content
        .map(pyjson::py_str)
        .ok_or_else(|| PolishError::Failed("unexpected response from the model server".into()))
}

/// Python の `json.dumps(文字列)`。ascii が真なら `ensure_ascii=True`（ASCII 以外と DEL を `\uXXXX`）。
fn json_str(s: &str, ascii: bool) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0C}' => out.push_str("\\f"),
            c if c < ' ' || (ascii && !(' '..='~').contains(&c)) => {
                let mut units = [0u16; 2];
                for u in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{u:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

// ── 貼り付け用の出力セット ───────────────────────────────────────────────────────────

const HOWTO_JA: &str = "# 清書の貼り付けセット

この中の `01.txt`、`02.txt`… を、順番に、普段使っているチャット（Claude・ChatGPT など）へ貼って、返事を受け取ってください。
各ファイルは、指示文と本文が入っていて、そのまま貼れます。

- 返事は、「番号｜本文」の行です。番号は、元の文字起こしの行の番号です。
- 返事を、番号の順につなげると、清書した文字起こしになります。
- 長い文字起こしは、複数のファイルに分けています。ファイルごとに、新しい会話にしても、続けて貼っても構いません。
- 文字起こしの文章が、チャットのサービスへ送られます。送ってよい内容か、確認してから貼ってください。

全体: {total} 行、{count} 個のファイル
";

const HOWTO_EN: &str = "# Polish paste set

Paste `01.txt`, `02.txt`... one by one into the chat you normally use (Claude, ChatGPT, ...) and take the replies.
Each file holds the instructions and the text, so it can be pasted as it is.

- Each reply is made of \"number | text\" lines. The number is the line number of the original transcript.
- Join the replies in order of the numbers to get the polished transcript.
- A long transcript is split into several files. Use a new conversation per file, or paste them one after another.
- The text of the transcript is sent to the chat service. Check that it is fine to send before pasting.

Total: {total} lines, {count} files
";

/// 貼り付け用の出力セットの、ファイル名と中身（Python 版 `write_paste_set` が書くもの。先頭が使い方）。
/// 書き込みは呼び出し側（Python 版は、文字列の `\n` を OS の改行にして書く）。
pub fn paste_set(lines: &[Line], lang: &str, max_chars: usize) -> Vec<(String, String)> {
    let lang = prompt_lang(lang);
    let chunks = split_chunks(lines, max_chars, CONTEXT_LINES);
    let (name, howto) =
        if lang == "ja" { ("00_使い方.md", HOWTO_JA) } else { ("00_howto.md", HOWTO_EN) };
    let howto = howto
        .replace("{total}", &lines.len().to_string())
        .replace("{count}", &chunks.len().to_string());
    let mut out = vec![(name.to_string(), howto)];
    let width = chunks.len().to_string().len().max(2);
    for (i, chunk) in chunks.iter().enumerate() {
        let text = format!("{}\n\n{}\n", system_prompt(lang), build_user_message(chunk, lang));
        out.push((format!("{:0width$}.txt", i + 1), text));
    }
    out
}

// ── 「PC 上の LLM」の設定方法を調べる ───────────────────────────────────────────────────

const GUIDE_QUERY_JA: &str =
    "Ollama Windows インストール 日本語 モデル 使い方 初心者 OpenAI互換API";
const GUIDE_QUERY_EN: &str =
    "Ollama Windows install run a local LLM beginner OpenAI compatible API";
const GUIDE_PROMPT_JA: &str = "Windows で Ollama をインストールし、日本語の文字起こしの校正に使える LLM（例: Qwen2.5 の 7B〜14B）を、\
OpenAI 互換 API（http://127.0.0.1:11434/v1）として使えるようにする手順を、初心者向けに 1 ステップずつ、\
確認方法つきで教えて。PC のメモリ・GPU に合うモデルの選び方も。";
const GUIDE_PROMPT_EN: &str = "On a Windows PC, how do I install Ollama, run an LLM that is good at proofreading Japanese transcripts \
(for example Qwen2.5 7B to 14B), and expose it as an OpenAI-compatible API (http://127.0.0.1:11434/v1) that \
another app can use? Explain step by step for a beginner, with a way to check each step worked, and how to \
choose a model that fits my PC's memory and GPU.";

/// Python の `urllib.parse.quote(s)`（safe は `/`）。
fn quote(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// 設定方法を調べるための URL（Python 版 `guide_links`）。[("browser", 検索), ("claude", …), ("chatgpt", …)]。
/// claude / chatgpt は、質問を入れた状態で AI の画面を開く。質問には、個人の情報も文字起こしも入れない。
pub fn guide_links(lang: &str) -> [(&'static str, String); 3] {
    let (query, prompt) = if prompt_lang(lang) == "en" {
        (GUIDE_QUERY_EN, GUIDE_PROMPT_EN)
    } else {
        (GUIDE_QUERY_JA, GUIDE_PROMPT_JA)
    };
    let prompt = quote(prompt);
    [
        ("browser", format!("https://www.google.com/search?q={}", quote(query))),
        ("claude", format!("https://claude.ai/new?q={prompt}")),
        ("chatgpt", format!("https://chatgpt.com/?q={prompt}")),
    ]
}

// ── 設定 ────────────────────────────────────────────────────────────────────────────

/// 清書の設定（Python 版 `load_settings` の返す dict）。
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// "local"（PC 上の LLM）か "paste"（貼り付け用の出力セット）。
    pub mode: String,
    pub endpoint: String,
    pub model: String,
    /// 整数（[`Value::Int`]）。Python の `isinstance(x, int)` は真偽値も通すので、[`Value::Bool`] もありうる。
    /// 画面は使っていない。
    pub chunk: Value,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            mode: "paste".into(),
            endpoint: DEFAULT_ENDPOINT.into(),
            model: String::new(),
            chunk: Value::Int((CHUNK_CHARS as i64).into()),
        }
    }
}

/// 設定ファイルの中身を読む（Python 版 `load_settings` の、ファイルを読んだ後の部分）。JSON として読めなければ既定。
/// 型の合う項目だけ使い、mode が "local" / "paste" でなければ "paste"。ファイルを読めなかったとき（Python の
/// OSError・UnicodeDecodeError）は、呼び出し側が [`Settings::default`] にする。入れ子が深すぎる JSON は、
/// Python 版と同じく失敗する（RecursionError。[`PolishError::PyException`]）。
pub fn settings_from_text(text: &str) -> Result<Settings, PolishError> {
    let mut out = Settings::default();
    let data = match pyjson::loads(text) {
        Ok(v) => v,
        Err(pyjson::ParseError::Invalid(_)) => return Ok(out),
        Err(pyjson::ParseError::TooDeep) => {
            return Err(PolishError::PyException("maximum recursion depth exceeded".into()));
        }
    };
    if let Value::Dict(d) = &data {
        let text = |key: &str| match d.get(key) {
            Some(Value::Str(s)) => Some(s.clone()),
            _ => None,
        };
        if let Some(v) = text("mode") {
            out.mode = v;
        }
        if let Some(v) = text("endpoint") {
            out.endpoint = v;
        }
        if let Some(v) = text("model") {
            out.model = v;
        }
        if let Some(v @ (Value::Int(_) | Value::Bool(_))) = d.get("chunk") {
            out.chunk = v.clone();
        }
    }
    if out.mode != "local" && out.mode != "paste" {
        out.mode = "paste".into();
    }
    Ok(out)
}

/// 保存する設定の JSON（Python 版 `save_settings` の `json.dumps(settings, ensure_ascii=False, indent=2)`）。
/// Python 版は、これを OS の改行にして書く。
pub fn settings_to_json(s: &Settings) -> String {
    let chunk = match &s.chunk {
        Value::Bool(b) => b.to_string(),
        v => pyjson::py_str(v),
    };
    format!(
        "{{\n  \"mode\": {},\n  \"endpoint\": {},\n  \"model\": {},\n  \"chunk\": {chunk}\n}}",
        json_str(&s.mode, false),
        json_str(&s.endpoint, false),
        json_str(&s.model, false),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splitlines_matches_python() {
        assert_eq!(splitlines(""), Vec::<&str>::new());
        assert_eq!(splitlines("a\r\nb\u{1c}\u{85}c\n"), ["a", "b", "", "c"]);
    }

    #[test]
    fn a_tab_inside_the_spaces_is_the_separator() {
        assert_eq!(parse_line("1 \t x ").unwrap(), Some((Some(1), "x")));
        assert_eq!(parse_line("1 ｜\t").unwrap(), Some((Some(1), "")));
        assert_eq!(parse_line("1 x").unwrap(), None);
    }
}
