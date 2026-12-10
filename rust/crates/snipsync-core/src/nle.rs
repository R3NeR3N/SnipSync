//! NLE のタイムライン（FCPXML・Premiere XML）へのマーカーと、FCPXML の後処理（Python 版 `core/markers.py` と、
//! `core/pipeline.py` の `_rewrite_fcpxml_track_paths`・`_reorder_fcpxml_tracks`）。
//!
//! Python 版はファイルを読み書きする。ここでは、XML の文字列を受け取って、書き換えた XML の文字列を返す（書き換えない
//! ときは `None`）。ファイルの読み書きは呼び出し側の仕事。Python 版は、テキストモードで書くので Windows では改行が
//! CRLF になる。ここで返す文字列は、その変換の前のもの（改行は LF）。
//!
//! XML の読み込みは、Python 版の `core/safexml.py`（defusedxml、DOCTYPE を拒む）と同じく、DOCTYPE があれば拒む。
//! DOCTYPE が無ければ、外部の実体も、実体の入れ子（billion laughs）も書けないので、攻撃の経路が無い。
//! 書き出しは、Python 標準の `xml.etree.ElementTree` の `write` と、1 文字も違わない形にする（宣言の引用符、
//! 空の要素の ` />`、属性の並び、エスケープの仕方、コメントと処理命令を落とすこと）。
//!
//! 時刻は、Python 版の `Fraction` と同じく、整数の分数で正確に計算する（[`Frac`]）。

use std::collections::{HashMap, HashSet};
use std::fmt;

use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;

use crate::Cue;
use crate::speaker_label;

// ── 誤り ───────────────────────────────────────────────────────────────────────

/// Python 版で例外になる所。どの例外かは区別しない（呼び出し側は、どれでも「書き換えない」にする）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NleError {
    /// XML として読めない（Python 版の `ParseError`）。
    Parse(String),
    /// DOCTYPE がある（Python 版の defusedxml の `DTDForbidden`）。外部実体・実体の入れ子を防ぐ。
    Forbidden,
    /// 数として読めない（`ValueError`）。
    Value(String),
    /// 0 で割った（`ZeroDivisionError`）。
    ZeroDivision,
    /// 整数が 128 ビットに収まらない。Python 版は多倍長の整数で計算を続ける（このときだけ結果が違う）。
    Overflow,
    /// 名前空間（`xmlns`・接頭辞）を使った XML。Python 版は `ns0:` に書き換えて書き出すが、ここでは扱わない。
    Namespace,
}

impl fmt::Display for NleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parse(m) => write!(f, "XML として読めない: {m}"),
            Self::Forbidden => f.write_str("DOCTYPE を含む XML は読まない"),
            Self::Value(m) => write!(f, "数として読めない: {m}"),
            Self::ZeroDivision => f.write_str("0 で割った"),
            Self::Overflow => f.write_str("整数が大きすぎる"),
            Self::Namespace => f.write_str("名前空間を使った XML は扱わない"),
        }
    }
}

impl std::error::Error for NleError {}

type Result<T> = std::result::Result<T, NleError>;

// ── 分数（Python 版の Fraction） ──────────────────────────────────────────────────

/// 約分した分数（分母は正）。Python の `fractions.Fraction` の、ここで使う分だけ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Frac {
    num: i128,
    den: i128,
}

fn gcd(mut a: i128, mut b: i128) -> i128 {
    a = a.abs();
    b = b.abs();
    while b != 0 {
        (a, b) = (b, a % b);
    }
    a
}

/// Python の `a // b` と `a % b`（商は小さい側へ切り捨て、余りは b と同じ符号）。
fn py_divmod(a: i128, b: i128) -> Result<(i128, i128)> {
    if b == 0 {
        return Err(NleError::ZeroDivision);
    }
    let (mut q, mut r) = (a / b, a % b);
    if r != 0 && ((r < 0) != (b < 0)) {
        q -= 1;
        r += b;
    }
    Ok((q, r))
}

fn mul(a: i128, b: i128) -> Result<i128> {
    a.checked_mul(b).ok_or(NleError::Overflow)
}

fn add(a: i128, b: i128) -> Result<i128> {
    a.checked_add(b).ok_or(NleError::Overflow)
}

impl Frac {
    /// `Fraction(num, den)`。約分し、符号を分子へ寄せる。
    pub fn new(num: i128, den: i128) -> Result<Self> {
        if den == 0 {
            return Err(NleError::ZeroDivision);
        }
        let g = gcd(num, den);
        let (mut n, mut d) = (num / g, den / g);
        if d < 0 {
            n = n.checked_neg().ok_or(NleError::Overflow)?;
            d = d.checked_neg().ok_or(NleError::Overflow)?;
        }
        Ok(Self { num: n, den: d })
    }

    pub const fn int(n: i128) -> Self {
        Self { num: n, den: 1 }
    }

    pub const fn numerator(self) -> i128 {
        self.num
    }

    pub const fn denominator(self) -> i128 {
        self.den
    }

    pub fn checked_add(self, o: Self) -> Result<Self> {
        Self::new(add(mul(self.num, o.den)?, mul(o.num, self.den)?)?, mul(self.den, o.den)?)
    }

    pub fn checked_sub(self, o: Self) -> Result<Self> {
        Self::new(add(mul(self.num, o.den)?, -mul(o.num, self.den)?)?, mul(self.den, o.den)?)
    }

    pub fn checked_mul(self, o: Self) -> Result<Self> {
        Self::new(mul(self.num, o.num)?, mul(self.den, o.den)?)
    }

    pub fn checked_div(self, o: Self) -> Result<Self> {
        if o.num == 0 {
            return Err(NleError::ZeroDivision);
        }
        Self::new(mul(self.num, o.den)?, mul(self.den, o.num)?)
    }

    /// Python の `round(Fraction)`（整数へ。ちょうど半分は偶数の側）。
    pub fn round(self) -> i128 {
        let (floor, rem) = py_divmod(self.num, self.den).expect("分母は 0 でない");
        match (rem * 2).cmp(&self.den) {
            std::cmp::Ordering::Less => floor,
            std::cmp::Ordering::Greater => floor + 1,
            std::cmp::Ordering::Equal if floor % 2 == 0 => floor,
            std::cmp::Ordering::Equal => floor + 1,
        }
    }

    /// `Fraction(x).limit_denominator(max_den)`。x は浮動小数のまま（2 進数の値そのもの）を、分母が max_den 以下の
    /// いちばん近い分数にする。Python と同じ連分数の手順。
    pub fn limit_denominator_f64(x: f64, max_den: i128) -> Result<Self> {
        if !x.is_finite() {
            return Err(NleError::Value(format!("{x}")));
        }
        let bits = x.to_bits();
        let negative = bits >> 63 == 1;
        let exp_bits = ((bits >> 52) & 0x7ff) as i32;
        let frac_bits = (bits & ((1u64 << 52) - 1)) as i128;
        let (mut m, mut e) = if exp_bits == 0 {
            (frac_bits, -1074)
        } else {
            (frac_bits | (1i128 << 52), exp_bits - 1075)
        };
        if m == 0 {
            return Ok(Self::int(0));
        }
        while m % 2 == 0 && e < 0 {
            m /= 2;
            e += 1;
        }
        if negative {
            m = -m;
        }
        if e >= 0 {
            // 整数。分母は 1 なので、そのまま
            if e > 126 - 53 {
                return Err(NleError::Overflow);
            }
            return Ok(Self::int(m << e));
        }
        if -e > 100 {
            // |x| < 2^-47。分母 max_den（ここでは 10 万）以下で、いちばん近いのは 0（Python と同じ結果）
            debug_assert!(max_den < 1 << 40);
            return Ok(Self::int(0));
        }
        Self { num: m, den: 1i128 << -e }.limit_denominator(max_den)
    }

    /// `Fraction.limit_denominator`（Python 3.13 の手順そのまま）。
    pub fn limit_denominator(self, max_den: i128) -> Result<Self> {
        if self.den <= max_den {
            return Ok(self);
        }
        let (mut p0, mut q0, mut p1, mut q1) = (0i128, 1i128, 1i128, 0i128);
        let (mut n, mut d) = (self.num, self.den);
        loop {
            let a = py_divmod(n, d)?.0;
            let q2 = add(q0, mul(a, q1)?)?;
            if q2 > max_den {
                break;
            }
            (p0, q0, p1, q1) = (p1, q1, add(p0, mul(a, p1)?)?, q2);
            (n, d) = (d, add(n, -mul(a, d)?)?);
        }
        let k = py_divmod(max_den - q0, q1)?.0;
        let bound = add(q0, mul(k, q1)?)?;
        // 2*d*bound <= 分母 なら p1/q1（掛け算が溢れたら、明らかに分母より大きい）
        let closer_to_p1 = mul(mul(2, d)?, bound).map(|v| v <= self.den).unwrap_or(false);
        if closer_to_p1 { Self::new(p1, q1) } else { Self::new(add(p0, mul(k, p1)?)?, bound) }
    }
}

// ── Python の文字列・数の読み方 ─────────────────────────────────────────────────────

/// Python の `str.isspace()`。Rust の `char::is_whitespace` に、区切り文字 U+001C〜U+001F を足したもの。
fn py_isspace(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn py_strip(s: &str) -> &str {
    s.trim_matches(py_isspace)
}

/// ASCII の数字の並び（`_` は数字と数字の間に 1 つずつだけ）。`_` を除いた数字を返す。
fn digits_with_underscores(s: &str) -> Option<String> {
    let b = s.as_bytes();
    if b.is_empty() || !b[0].is_ascii_digit() || !b[b.len() - 1].is_ascii_digit() {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    for (i, &c) in b.iter().enumerate() {
        if c == b'_' {
            if !b[i - 1].is_ascii_digit() || !b[i + 1].is_ascii_digit() {
                return None;
            }
        } else if c.is_ascii_digit() {
            out.push(c as char);
        } else {
            return None;
        }
    }
    Some(out)
}

fn parse_digits(d: &str) -> Result<i128> {
    d.parse::<i128>().map_err(|_| NleError::Overflow)
}

/// Python の `int(s)`（10 進。前後の空白・符号・数字の間の `_` を許す）。全角などの ASCII 以外の数字は読まない。
fn py_int(s: &str) -> Result<i128> {
    let t = py_strip(s);
    let (neg, body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let digits = digits_with_underscores(body)
        .ok_or_else(|| NleError::Value(format!("invalid literal for int(): {s:?}")))?;
    let v = parse_digits(&digits)?;
    Ok(if neg { -v } else { v })
}

/// Python の `Fraction("1.5")`（`/` を含まない形: 符号・整数部・小数部・指数）。
fn py_fraction_str(s: &str) -> Result<Frac> {
    let bad = || NleError::Value(format!("Invalid literal for Fraction: {s:?}"));
    let t = py_strip(s);
    let (neg, body) = match t.as_bytes().first() {
        Some(b'-') => (true, &t[1..]),
        Some(b'+') => (false, &t[1..]),
        _ => (false, t),
    };
    let (mantissa, exp) = match body.find(['e', 'E']) {
        Some(i) => (&body[..i], Some(&body[i + 1..])),
        None => (body, None),
    };
    let (int_part, dec_part) = match mantissa.find('.') {
        Some(i) => (&mantissa[..i], Some(&mantissa[i + 1..])),
        None => (mantissa, None),
    };
    // 整数部か小数部のどちらかに、数字が要る（"." や "" は読めない）
    let int_digits = if int_part.is_empty() {
        String::new()
    } else {
        digits_with_underscores(int_part).ok_or_else(bad)?
    };
    let dec_digits = match dec_part {
        None | Some("") => String::new(),
        Some(d) => digits_with_underscores(d).ok_or_else(bad)?,
    };
    if int_digits.is_empty() && dec_digits.is_empty() {
        return Err(bad());
    }
    if int_digits.is_empty() && dec_part.is_none() {
        return Err(bad());
    }
    let mut num = if int_digits.is_empty() { 0 } else { parse_digits(&int_digits)? };
    let mut den: i128 = 1;
    if !dec_digits.is_empty() {
        let scale = 10i128.checked_pow(dec_digits.len() as u32).ok_or(NleError::Overflow)?;
        num = add(mul(num, scale)?, parse_digits(&dec_digits)?)?;
        den = scale;
    }
    if let Some(e) = exp {
        let (eneg, ebody) = match e.as_bytes().first() {
            Some(b'-') => (true, &e[1..]),
            Some(b'+') => (false, &e[1..]),
            _ => (false, e),
        };
        let ed = digits_with_underscores(ebody).ok_or_else(bad)?;
        let ev: u32 = ed.parse().map_err(|_| NleError::Overflow)?;
        let p = 10i128.checked_pow(ev).ok_or(NleError::Overflow)?;
        if eneg {
            den = mul(den, p)?;
        } else {
            num = mul(num, p)?;
        }
    }
    Frac::new(if neg { -num } else { num }, den)
}

/// Python の `float(s)`（前後の空白と、数字の間の `_` を許す）。
fn py_float(s: &str) -> Result<f64> {
    let t = py_strip(s);
    let b = t.as_bytes();
    let mut cleaned = String::with_capacity(t.len());
    for (i, &c) in b.iter().enumerate() {
        if c == b'_' {
            let ok =
                i > 0 && i + 1 < b.len() && b[i - 1].is_ascii_digit() && b[i + 1].is_ascii_digit();
            if !ok {
                return Err(NleError::Value(format!("could not convert string to float: {s:?}")));
            }
        } else {
            cleaned.push(c as char);
        }
    }
    if !t.is_ascii() {
        return Err(NleError::Value(format!("could not convert string to float: {s:?}")));
    }
    cleaned
        .parse::<f64>()
        .map_err(|_| NleError::Value(format!("could not convert string to float: {s:?}")))
}

/// FCPXML の時間表記 `31/30s` / `5s` を分数（秒）にする（Python 版 `markers._frac`）。
pub fn frac(text: &str) -> Result<Frac> {
    let t = py_strip(text).trim_end_matches('s');
    if t.contains('/') {
        let parts: Vec<&str> = t.split('/').collect();
        if parts.len() != 2 {
            return Err(NleError::Value(format!("too many values to unpack: {text:?}")));
        }
        return Frac::new(py_int(parts[0])?, py_int(parts[1])?);
    }
    py_fraction_str(t)
}

/// フレーム数 → auto-editor が書くのと同じ「N/fps s」の形（約分しない。Python 版 `markers._fmt_frames`）。
pub fn fmt_frames(frames: i128, fd: Frac) -> Result<String> {
    Ok(format!("{}/{}s", mul(frames, fd.num)?, fd.den))
}

// ── XML の木（ElementTree と同じ持ち方） ─────────────────────────────────────────────

/// 要素 1 つ。text は開始タグの直後の文字、tail は終了タグの直後の文字（ElementTree と同じ。空は「無し」）。
#[derive(Clone, Debug, Default)]
struct Node {
    tag: String,
    attrs: Vec<(String, String)>,
    text: String,
    tail: String,
    children: Vec<usize>,
}

/// 読み込んだ XML。要素は番号で指す（並べ替えても、要素そのものは動かさない）。
#[derive(Clone, Debug)]
struct Doc {
    nodes: Vec<Node>,
    root: usize,
}

/// XML 1.0 の文字として使えるか。
fn is_xml_char(c: char) -> bool {
    matches!(c, '\t' | '\n' | '\r' | '\u{20}'..='\u{D7FF}' | '\u{E000}'..='\u{FFFD}' | '\u{10000}'..)
}

fn is_name_start(c: char) -> bool {
    matches!(c, ':' | 'A'..='Z' | '_' | 'a'..='z' | '\u{C0}'..='\u{D6}' | '\u{D8}'..='\u{F6}'
        | '\u{F8}'..='\u{2FF}' | '\u{370}'..='\u{37D}' | '\u{37F}'..='\u{1FFF}' | '\u{200C}'..='\u{200D}'
        | '\u{2070}'..='\u{218F}' | '\u{2C00}'..='\u{2FEF}' | '\u{3001}'..='\u{D7FF}'
        | '\u{F900}'..='\u{FDCF}' | '\u{FDF0}'..='\u{FFFD}' | '\u{10000}'..='\u{EFFFF}')
}

fn is_name_char(c: char) -> bool {
    is_name_start(c)
        || matches!(c, '-' | '.' | '0'..='9' | '\u{B7}' | '\u{300}'..='\u{36F}' | '\u{203F}'..='\u{2040}')
}

fn check_name(name: &str) -> Result<()> {
    let mut cs = name.chars();
    let ok = cs.next().is_some_and(is_name_start) && cs.all(is_name_char);
    if ok {
        Ok(())
    } else {
        Err(NleError::Parse(format!("not well-formed (invalid token): {name:?}")))
    }
}

/// `&name;` の name（`amp`・`#10`・`#x41`）を文字にする。DOCTYPE を読まないので、定義済みの 5 つと文字参照だけ。
fn resolve_ref(name: &str) -> Result<char> {
    let c = match name {
        "lt" => '<',
        "gt" => '>',
        "amp" => '&',
        "quot" => '"',
        "apos" => '\'',
        _ => {
            let code = if let Some(h) = name.strip_prefix("#x") {
                (!h.is_empty() && h.bytes().all(|b| b.is_ascii_hexdigit()))
                    .then(|| u32::from_str_radix(h, 16).ok())
                    .flatten()
            } else if let Some(d) = name.strip_prefix('#') {
                (!d.is_empty() && d.bytes().all(|b| b.is_ascii_digit()))
                    .then(|| d.parse().ok())
                    .flatten()
            } else {
                return Err(NleError::Parse(format!("undefined entity: &{name};")));
            };
            return code.and_then(char::from_u32).filter(|&c| is_xml_char(c)).ok_or_else(|| {
                NleError::Parse(format!("reference to invalid character number: &{name};"))
            });
        }
    };
    Ok(c)
}

/// 属性の値（引用符の中の生の文字列）を、XML の決まりどおりに読む: タブ・改行は空白にしてから、参照を文字にする。
fn attr_value(raw: &str) -> Result<String> {
    if raw.contains('<') {
        return Err(NleError::Parse("not well-formed (invalid token): '<' in attribute".into()));
    }
    let mut out = String::with_capacity(raw.len());
    let mut rest = raw;
    while let Some(i) = rest.find('&') {
        out.extend(
            rest[..i].chars().map(|c| if matches!(c, '\t' | '\n' | '\r') { ' ' } else { c }),
        );
        let after = &rest[i + 1..];
        let end = after
            .find(';')
            .ok_or_else(|| NleError::Parse("not well-formed (invalid token): bare '&'".into()))?;
        out.push(resolve_ref(&after[..end])?);
        rest = &after[end + 1..];
    }
    out.extend(rest.chars().map(|c| if matches!(c, '\t' | '\n' | '\r') { ' ' } else { c }));
    Ok(out)
}

/// 名前空間は扱わない（`xml:` で始まる属性だけは、ElementTree も同じ名前で書き戻すので通す）。
fn check_no_namespace(name: &str, is_attr: bool) -> Result<()> {
    let xmlns = name == "xmlns" || name.starts_with("xmlns:");
    let prefixed = name.contains(':') && !(is_attr && name.starts_with("xml:"));
    if xmlns || prefixed { Err(NleError::Namespace) } else { Ok(()) }
}

/// XML の空白（ルート要素の外に置いてよい文字）。
fn is_xml_space(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b' ' | b'\t' | b'\r' | b'\n'))
}

impl Doc {
    /// XML を読む（Python 版 `safexml.parse`）。DOCTYPE は拒む。コメントと処理命令は読み捨てる（ElementTree と同じ）。
    fn parse(src: &str) -> Result<Self> {
        let src = src.strip_prefix('\u{feff}').unwrap_or(src);
        if let Some(c) = src.chars().find(|&c| !is_xml_char(c)) {
            return Err(NleError::Parse(format!("not well-formed (invalid token): {c:?}")));
        }
        // 改行の正規化（XML の決まり: CRLF と CR は LF として読む）。文字参照 &#13; は、このあとで CR になる。
        let src = src.replace("\r\n", "\n").replace('\r', "\n");
        let mut reader = Reader::from_str(&src);
        reader.config_mut().check_comments = true;

        let mut nodes: Vec<Node> = Vec::new();
        let mut stack: Vec<usize> = Vec::new();
        let mut root: Option<usize> = None;
        let mut data = String::new();
        // 直前に開いた／閉じた要素と、閉じたかどうか（ElementTree の TreeBuilder と同じ持ち方）
        let mut last: Option<(usize, bool)> = None;
        let mut first_event = true;

        let flush = |nodes: &mut Vec<Node>, data: &mut String, last: Option<(usize, bool)>| {
            if !data.is_empty() {
                if let Some((id, closed)) = last {
                    let slot = if closed { &mut nodes[id].tail } else { &mut nodes[id].text };
                    *slot = std::mem::take(data);
                }
                data.clear();
            }
        };
        let open = |nodes: &mut Vec<Node>, e: &BytesStart| -> Result<usize> {
            let tag = e.name().as_ref().to_string();
            check_name(&tag)?;
            check_no_namespace(&tag, false)?;
            let mut attrs = Vec::new();
            for a in e.attributes() {
                let a = a.map_err(|err| NleError::Parse(err.to_string()))?;
                let key = a.key.as_ref().to_string();
                check_name(&key)?;
                check_no_namespace(&key, true)?;
                attrs.push((key, attr_value(&a.value)?));
            }
            nodes.push(Node { tag, attrs, ..Node::default() });
            Ok(nodes.len() - 1)
        };

        loop {
            let ev = reader.read_event().map_err(|e| NleError::Parse(e.to_string()))?;
            let is_first = std::mem::replace(&mut first_event, false);
            let inside = !stack.is_empty();
            match ev {
                Event::Eof => break,
                Event::DocType(_) => return Err(NleError::Forbidden),
                Event::Decl(_) if is_first => {}
                Event::Decl(_) => {
                    return Err(NleError::Parse(
                        "XML or text declaration not at start of entity".into(),
                    ));
                }
                Event::PI(p) => {
                    let target = p.split(|c: char| c.is_ascii_whitespace()).next().unwrap_or("");
                    if target.eq_ignore_ascii_case("xml") {
                        return Err(NleError::Parse("reserved processing instruction".into()));
                    }
                }
                Event::Comment(_) => {}
                Event::Start(e) | Event::Empty(e) if root.is_some() && !inside => {
                    let _ = e;
                    return Err(NleError::Parse("junk after document element".into()));
                }
                Event::Start(e) => {
                    flush(&mut nodes, &mut data, last);
                    let id = open(&mut nodes, &e)?;
                    if let Some(&parent) = stack.last() {
                        nodes[parent].children.push(id);
                    } else {
                        root = Some(id);
                    }
                    stack.push(id);
                    last = Some((id, false));
                }
                Event::Empty(e) => {
                    flush(&mut nodes, &mut data, last);
                    let id = open(&mut nodes, &e)?;
                    if let Some(&parent) = stack.last() {
                        nodes[parent].children.push(id);
                    } else {
                        root = Some(id);
                    }
                    last = Some((id, true));
                }
                Event::End(_) => {
                    flush(&mut nodes, &mut data, last);
                    let id = stack.pop().ok_or_else(|| NleError::Parse("mismatched tag".into()))?;
                    last = Some((id, true));
                }
                Event::Text(t) if inside => data.push_str(&t),
                Event::CData(t) if inside => data.push_str(&t),
                Event::GeneralRef(r) if inside => data.push(resolve_ref(&r)?),
                Event::Text(t) if is_xml_space(&t) => {}
                Event::Text(_) | Event::CData(_) | Event::GeneralRef(_) => {
                    let what =
                        if root.is_some() { "junk after document element" } else { "syntax error" };
                    return Err(NleError::Parse(what.into()));
                }
            }
        }
        if !stack.is_empty() {
            return Err(NleError::Parse("no element found".into()));
        }
        let root = root.ok_or_else(|| NleError::Parse("no element found".into()))?;
        Ok(Self { nodes, root })
    }

    fn tag(&self, id: usize) -> &str {
        &self.nodes[id].tag
    }

    fn get(&self, id: usize, key: &str) -> Option<&str> {
        self.nodes[id].attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn get_or<'a>(&'a self, id: usize, key: &str, default: &'a str) -> &'a str {
        self.get(id, key).unwrap_or(default)
    }

    /// 直下の子のうち、名前が tag のもの（`elem.findall(tag)`）。
    fn children_named(&self, id: usize, tag: &str) -> Vec<usize> {
        self.nodes[id].children.iter().copied().filter(|&c| self.nodes[c].tag == tag).collect()
    }

    /// `elem.find(tag)`。
    fn child(&self, id: usize, tag: &str) -> Option<usize> {
        self.nodes[id].children.iter().copied().find(|&c| self.nodes[c].tag == tag)
    }

    /// 子孫（自分は含めない）を、文書の順（深さ優先）に。
    fn descendants(&self, id: usize) -> Vec<usize> {
        let mut out = Vec::new();
        let mut todo: Vec<usize> = self.nodes[id].children.iter().rev().copied().collect();
        while let Some(n) = todo.pop() {
            out.push(n);
            todo.extend(self.nodes[n].children.iter().rev().copied());
        }
        out
    }

    /// `elem.findall(".//parent/tag")`。ElementTree と同じく、parent ごとにまとめて、parent の文書順に並ぶ。
    fn findall_desc(&self, id: usize, parent: &str, tag: &str) -> Vec<usize> {
        self.descendants(id)
            .into_iter()
            .filter(|&p| self.nodes[p].tag == parent)
            .flat_map(|p| self.children_named(p, tag))
            .collect()
    }

    /// `elem.find(".//parent/tag")`。
    fn find_desc(&self, id: usize, parent: &str, tag: &str) -> Option<usize> {
        self.findall_desc(id, parent, tag).into_iter().next()
    }

    /// `elem.find(".//tag")`。
    fn find_desc1(&self, id: usize, tag: &str) -> Option<usize> {
        self.descendants(id).into_iter().find(|&n| self.nodes[n].tag == tag)
    }

    fn new_node(&mut self, tag: &str, attrs: Vec<(String, String)>, text: &str) -> usize {
        self.nodes.push(Node { tag: tag.into(), attrs, text: text.into(), ..Node::default() });
        self.nodes.len() - 1
    }

    /// `tree.write(path, encoding="utf-8", xml_declaration=True)` が書く文字列（改行は LF のまま）。
    fn serialize(&self) -> String {
        let mut out = String::from("<?xml version='1.0' encoding='utf-8'?>\n");
        self.write_node(self.root, &mut out);
        out
    }

    fn write_node(&self, id: usize, out: &mut String) {
        let n = &self.nodes[id];
        out.push('<');
        out.push_str(&n.tag);
        for (k, v) in &n.attrs {
            out.push(' ');
            out.push_str(k);
            out.push_str("=\"");
            escape_attrib(v, out);
            out.push('"');
        }
        if !n.text.is_empty() || !n.children.is_empty() {
            out.push('>');
            escape_cdata(&n.text, out);
            for &c in &n.children {
                self.write_node(c, out);
            }
            out.push_str("</");
            out.push_str(&n.tag);
            out.push('>');
        } else {
            out.push_str(" />");
        }
        escape_cdata(&n.tail, out);
    }
}

/// ElementTree の `_escape_cdata`。
fn escape_cdata(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
}

/// ElementTree の `_escape_attrib`（Python 3.13）。
fn escape_attrib(s: &str, out: &mut String) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\r' => out.push_str("&#13;"),
            '\n' => out.push_str("&#10;"),
            '\t' => out.push_str("&#09;"),
            _ => out.push(c),
        }
    }
}

// ── マーカーの組み立て ───────────────────────────────────────────────────────────

/// マーカー 1 つ。color は Resolve の EDL 用の色（Python 版の 3 要素のタプル）。None は 2 要素のタプル。
#[derive(Clone, Debug, PartialEq)]
pub struct Mark {
    pub time: f64,
    pub name: String,
    pub color: Option<String>,
}

impl Mark {
    pub fn new(time: f64, name: impl Into<String>) -> Self {
        Self { time, name: name.into(), color: None }
    }

    pub fn with_color(time: f64, name: impl Into<String>, color: impl Into<String>) -> Self {
        Self { time, name: name.into(), color: Some(color.into()) }
    }
}

/// 時刻順に並べる（同じ時刻は元の順。Python の `sorted(key=...)` と同じ安定な並べ替え）。
fn sort_by_time(marks: &mut [Mark]) {
    marks.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
}

/// タイムライン上のカット点をマーカーにする。先頭（0 秒）と終端はカット点ではないので除く
/// （Python 版 `cut_point_markers`）。
pub fn cut_point_markers(boundaries: &[f64], label: &str) -> Vec<Mark> {
    let mut ordered: Vec<f64> = Vec::new();
    for &b in boundaries {
        if !ordered.contains(&b) {
            ordered.push(b);
        }
    }
    ordered.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    ordered.pop();
    ordered
        .into_iter()
        .filter(|&b| b > 0.0)
        .enumerate()
        .map(|(i, b)| Mark::new(b, format!("{label} {}", i + 1)))
        .collect()
}

/// 話者が切り替わる字幕の開始時刻をマーカーにする（最初の発話も含む。Python 版 `speaker_turn_markers`）。
pub fn speaker_turn_markers(
    cues: &[Cue],
    ui_lang: &str,
    names: Option<&HashMap<i64, String>>,
) -> Vec<Mark> {
    let mut out = Vec::new();
    // 直前の字幕の話者。最初は「どの話者とも違う」印（None）
    let mut prev: Option<Option<i64>> = None;
    for c in cues {
        if let Some(sp) = c.speaker
            && prev != Some(Some(sp))
        {
            out.push(Mark::new(c.start, speaker_label(sp, ui_lang, names)));
        }
        prev = Some(c.speaker);
    }
    out
}

/// 最初の字幕の開始時刻のマーカー。字幕が無ければ空（Python 版 `subtitle_head_marker`）。
pub fn subtitle_head_marker(cues: &[Cue], label: &str) -> Vec<Mark> {
    let mut starts = cues.iter().map(|c| c.start);
    let Some(first) = starts.next() else { return Vec::new() };
    let min = starts.fold(first, |m, s| if s < m { s } else { m });
    vec![Mark::new(min, label)]
}

/// marks に head の目印を足す。同じ時刻にマーカーがあれば、名前をつなげて 1 つにする（Python 版 `merge_head_marker`）。
/// color（空でないもの）を渡すと、足した目印の色にする。
pub fn merge_head_marker(marks: &[Mark], head: &[Mark], color: Option<&str>) -> Vec<Mark> {
    let color = color.filter(|c| !c.is_empty());
    let mut out = marks.to_vec();
    for h in head {
        if let Some(m) = out.iter_mut().find(|m| (m.time - h.time).abs() < 1e-6) {
            *m = Mark {
                time: h.time,
                name: format!("{} / {}", h.name, m.name),
                color: color.map(str::to_string).or(m.color.take()),
            };
        } else {
            out.push(Mark { time: h.time, name: h.name.clone(), color: color.map(str::to_string) });
        }
    }
    sort_by_time(&mut out);
    out
}

pub const RESOLVE_CUT_COLOR: &str = "ResolveColorBlue";
pub const RESOLVE_SPEAKER_COLOR: &str = "ResolveColorYellow";
pub const RESOLVE_HEAD_COLOR: &str = "ResolveColorGreen";

/// カット点・話者交代・字幕の先頭のマーカーを、色つきで、時刻順に並べる（Resolve の EDL 用。Python 版 `resolve_marks`）。
pub fn resolve_marks(cut: &[Mark], speaker: &[Mark], head: &[Mark]) -> Vec<Mark> {
    let mut marks: Vec<Mark> = cut
        .iter()
        .map(|m| Mark::with_color(m.time, m.name.clone(), RESOLVE_CUT_COLOR))
        .chain(
            speaker.iter().map(|m| Mark::with_color(m.time, m.name.clone(), RESOLVE_SPEAKER_COLOR)),
        )
        .collect();
    sort_by_time(&mut marks);
    merge_head_marker(&marks, head, Some(RESOLVE_HEAD_COLOR))
}

/// フレーム番号 → HH:MM:SS:FF（ノンドロップ。Python 版 `markers._timecode`）。
fn timecode(frames: i128, nominal_fps: i128) -> Result<String> {
    let (s, ff) = py_divmod(frames, nominal_fps)?;
    let (m, ss) = py_divmod(s, 60)?;
    let (h, mm) = py_divmod(m, 60)?;
    Ok(format!("{h:02}:{mm:02}:{ss:02}:{ff:02}"))
}

/// マーカーの秒を、フレームの格子の分数にする前の値（`Fraction(t).limit_denominator(100000)`）。
fn mark_time(t: f64) -> Result<Frac> {
    Frac::limit_denominator_f64(t, 100_000)
}

/// Resolve の「Timeline Markers from EDL」で読める EDL の中身（Python 版 `write_marker_edl`）。
///
/// marks の色は必須（Python 版は 3 要素のタプルを受け取る）。書かないとき（marks が空、タイムラインに format か
/// sequence が無い）は `None`。Python 版がファイルに書くバイト列は、この文字列の UTF-8（改行は CRLF で、変換しない）。
pub fn marker_edl(timeline_xml: &str, marks: &[Mark], title: &str) -> Result<Option<String>> {
    if marks.is_empty() {
        return Ok(None);
    }
    let doc = Doc::parse(timeline_xml)?;
    let fmt = doc.find_desc(doc.root, "resources", "format");
    let seq = doc.find_desc1(doc.root, "sequence");
    let (Some(fmt), Some(seq)) = (fmt, seq) else { return Ok(None) };
    let fd_text = doc.get_or(fmt, "frameDuration", "");
    if fd_text.is_empty() {
        return Ok(None);
    }
    let fd = frac(fd_text)?;
    let nominal = Frac::int(1).checked_div(fd)?.round();
    let base = frac(doc.get_or(seq, "tcStart", "0s"))?.checked_div(fd)?.round();
    let title = if title.is_empty() { "SnipSync markers" } else { title };
    let mut lines = vec![format!("TITLE: {title}"), "FCM: NON-DROP FRAME".into(), String::new()];
    for (n, m) in marks.iter().enumerate() {
        let frame = add(base, mark_time(m.time)?.checked_div(fd)?.round())?;
        let (a, b) = (timecode(frame, nominal)?, timecode(add(frame, 1)?, nominal)?);
        // 区切りの | と改行は、名前に入れない
        let label: Vec<&str> = m.name.split(py_isspace).filter(|w| !w.is_empty()).collect();
        let label = label.join(" ").replace('|', "/");
        // Python 版は (秒, 名前, 色) に分ける。色の無いマーカーは、そこで例外になる
        let color = m
            .color
            .as_deref()
            .ok_or_else(|| NleError::Value("not enough values to unpack".into()))?;
        lines.push(format!("{:03}  001      V     C        {a} {b} {a} {b} ", n + 1));
        lines.push(format!(" |C:{color} |M:{label} |D:1"));
        lines.push(String::new());
    }
    Ok(Some(lines.join("\r\n")))
}

/// マーカーを足した結果。xml は書き換えた XML（書き換えないときは `None`。Python 版がファイルを書かないとき）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Added {
    pub count: usize,
    pub xml: Option<String>,
}

impl Added {
    const NONE: Self = Self { count: 0, xml: None };
}

/// FCPXML の asset-clip に marker を足す（Python 版 `add_fcpxml_markers`）。
pub fn add_fcpxml_markers(xml: &str, markers: &[(f64, String)]) -> Result<Added> {
    let mut doc = Doc::parse(xml)?;
    let root = doc.root;
    let fmt = doc.find_desc(root, "resources", "format");
    let spine = doc.find_desc(root, "sequence", "spine");
    let (Some(fmt), Some(spine)) = (fmt, spine) else { return Ok(Added::NONE) };
    let fd_text = doc.get_or(fmt, "frameDuration", "");
    if fd_text.is_empty() {
        return Ok(Added::NONE);
    }
    let fd = frac(fd_text)?;
    let video_ids: HashSet<Option<&str>> = doc
        .findall_desc(root, "resources", "asset")
        .into_iter()
        .filter(|&a| doc.get(a, "hasVideo") == Some("1"))
        .map(|a| doc.get(a, "id"))
        .collect();
    let clips: Vec<usize> = doc
        .children_named(spine, "asset-clip")
        .into_iter()
        .filter(|&c| video_ids.is_empty() || video_ids.contains(&doc.get(c, "ref")))
        .collect();
    if clips.is_empty() {
        return Ok(Added::NONE);
    }
    let mut spans = Vec::with_capacity(clips.len());
    for &c in &clips {
        let off = frac(doc.get_or(c, "offset", "0s"))?;
        let dur = frac(doc.get_or(c, "duration", "0s"))?;
        spans.push((off, off.checked_add(dur)?, c));
    }

    let mut new_markers: Vec<(usize, Vec<(String, String)>)> = Vec::new();
    for (t, name) in markers {
        // 境界の秒数は丸め済み（例: 523/30 が 17.433333）で、クリップの境目ぴったりの値がわずかに小さくなり、
        // 直前のクリップに入ってしまう。先にフレームの格子へ丸める。
        let mut tf = Frac::int(mark_time(*t)?.checked_div(fd)?.round()).checked_mul(fd)?;
        // 倍速モードでは、境界の計算値がクリップ位置と 1 フレームずれることがある。
        // クリップ末尾の 1 フレーム以内なら、次のクリップの先頭（本来のカット点）へ寄せる。
        for &(off, _, _) in &spans {
            if off.checked_sub(fd)?.le(tf)? && tf.lt(off)? {
                tf = off;
                break;
            }
        }
        for &(off, end, clip) in &spans {
            if !(off.le(tf)? && tf.lt(end)?) {
                continue;
            }
            let k = tf.checked_sub(off)?.checked_div(fd)?.round();
            if doc.child(clip, "timeMap").is_some() && k != 0 {
                break; // 速度を変えたクリップの中の位置は、元の時刻へ素直に写せないので付けない
            }
            let start_frames =
                add(frac(doc.get_or(clip, "start", "0s"))?.checked_div(fd)?.round(), k)?;
            let attrs = vec![
                ("start".to_string(), fmt_frames(start_frames, fd)?),
                ("duration".to_string(), fmt_frames(1, fd)?),
                ("value".to_string(), name.clone()),
            ];
            new_markers.push((clip, attrs));
            break;
        }
    }
    let count = new_markers.len();
    if count == 0 {
        return Ok(Added::NONE);
    }
    for (clip, attrs) in new_markers {
        let m = doc.new_node("marker", attrs, "");
        doc.nodes[clip].children.push(m);
    }
    Ok(Added { count, xml: Some(doc.serialize()) })
}

impl Frac {
    fn cmp_frac(self, o: Self) -> Result<std::cmp::Ordering> {
        Ok(mul(self.num, o.den)?.cmp(&mul(o.num, self.den)?))
    }

    fn le(self, o: Self) -> Result<bool> {
        Ok(self.cmp_frac(o)?.is_le())
    }

    fn lt(self, o: Self) -> Result<bool> {
        Ok(self.cmp_frac(o)?.is_lt())
    }
}

/// Premiere（xmeml）の sequence の直下に marker を足す（Python 版 `add_xmeml_markers`）。
pub fn add_xmeml_markers(xml: &str, markers: &[(f64, String)]) -> Result<Added> {
    let mut doc = Doc::parse(xml)?;
    let Some(seq) = doc.child(doc.root, "sequence") else { return Ok(Added::NONE) };
    let Some(rate) = doc.child(seq, "rate") else { return Ok(Added::NONE) };
    let Some(timebase) = doc.child(rate, "timebase") else { return Ok(Added::NONE) };
    let mut fps = py_float(&doc.nodes[timebase].text)?;
    let ntsc = doc.child(rate, "ntsc").map(|n| doc.nodes[n].text.to_uppercase());
    if ntsc.as_deref() == Some("TRUE") {
        fps = fps * 1000.0 / 1001.0;
    }
    let media = doc.child(seq, "media");
    let insert_at = match media {
        Some(m) => doc.nodes[seq].children.iter().position(|&c| c == m).unwrap_or(0) + 1,
        None => doc.nodes[seq].children.len(),
    };
    let mut new_nodes = Vec::with_capacity(markers.len());
    for (t, name) in markers {
        let x = (t * fps).round_ties_even();
        // Python の int(round(x)) は桁の制限が無い。ここでは 128 ビットに収まる範囲だけ
        if !x.is_finite() || x.abs() >= 2f64.powi(126) {
            return Err(if x.is_finite() {
                NleError::Overflow
            } else {
                NleError::Value(format!("{x}"))
            });
        }
        let frame = x as i128;
        new_nodes.push((frame, name));
    }
    for (n, (frame, name)) in new_nodes.into_iter().enumerate() {
        let m = doc.new_node("marker", Vec::new(), "");
        let kids = [
            doc.new_node("name", Vec::new(), name),
            doc.new_node("in", Vec::new(), &frame.to_string()),
            doc.new_node("out", Vec::new(), &(frame + 1).to_string()), // 公式仕様: in < out
        ];
        doc.nodes[m].children.extend(kids);
        doc.nodes[seq].children.insert(insert_at + n, m);
    }
    if markers.is_empty() {
        return Ok(Added::NONE);
    }
    Ok(Added { count: markers.len(), xml: Some(doc.serialize()) })
}

/// 根要素から形式を判断して足す。読めない・対応しない・途中で失敗したときは 0 件で、書き換えない
/// （タイムラインは壊さない。Python 版 `add_markers`）。
pub fn add_markers(xml: &str, markers: &[(f64, String)]) -> Added {
    if markers.is_empty() {
        return Added::NONE;
    }
    let Ok(doc) = Doc::parse(xml) else { return Added::NONE };
    let result = match doc.tag(doc.root) {
        "fcpxml" => add_fcpxml_markers(xml, markers),
        "xmeml" => add_xmeml_markers(xml, markers),
        _ => return Added::NONE,
    };
    result.unwrap_or(Added::NONE)
}

/// 字幕（編集後のもの）から話者交代のマーカーを作って足す（Python 版 `add_speaker_markers`）。
pub fn add_speaker_markers(
    xml: &str,
    cues: &[Cue],
    ui_lang: &str,
    names: Option<&HashMap<i64, String>>,
) -> Added {
    let marks: Vec<(f64, String)> =
        speaker_turn_markers(cues, ui_lang, names).into_iter().map(|m| (m.time, m.name)).collect();
    add_markers(xml, &marks)
}

// ── FCPXML の後処理（Python 版 pipeline.py） ────────────────────────────────────────

/// Python の `urllib.parse.quote(s, safe="/:")`（UTF-8 のバイトごとに %XX。英数字と `_.-~/:` はそのまま）。
fn quote(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~/:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// `_tracks` フォルダを動かしたあと、FCPXML の中の参照パスを移動先へ書き換える（Python 版
/// `_rewrite_fcpxml_track_paths`）。書き換えたら新しい中身、どの形でも見つからなければ `None`。
///
/// old_dir・new_dir は、Python の `str(Path)` と同じ文字列（Windows ならバックスラッシュ区切り）。
/// auto-editor は参照を file:// の URL で書く（スペースは %20、日本語などは %XX）ので、URL の形を先に試し、
/// 生の形・バックスラッシュの形も試す。置き換え後の形は、見つかった形に合わせる。
pub fn rewrite_fcpxml_track_paths(text: &str, old_dir: &str, new_dir: &str) -> Option<String> {
    let old_fwd = old_dir.replace('\\', "/");
    let new_fwd = new_dir.replace('\\', "/");
    let candidates = [
        (quote(&old_fwd), quote(&new_fwd)), // file:///G:/…/2026-06-20%2011-04-28_tracks
        (old_fwd, new_fwd),                 // 生の形
        (old_dir.to_string(), new_dir.to_string()), // バックスラッシュの形
    ];
    candidates
        .into_iter()
        .find(|(old, _)| text.contains(old.as_str()))
        .map(|(old, new)| text.replace(&old, &new))
}

/// 数字だけの名前の末尾（`stem_N` の N）を、数としての大小で比べられる形にする（先頭の 0 を除く）。
fn digit_key(s: &str) -> Option<String> {
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let t = s.trim_start_matches('0');
    Some(if t.is_empty() { "0".into() } else { t.into() })
}

/// 多トラックの FCPXML の spine を、元のストリームの順へ並べ替える（Python 版 `_reorder_fcpxml_tracks`）。
/// 並べ替えたら新しい XML、対象外（単トラック・構造が違う・読めない）なら `None`。
///
/// auto-editor は、トラックごとに、全カットのクリップを時系列に並べたブロックを、spine の直下に続けて書く。
/// Resolve はこのブロックの出現順でトラックを割り当てる（逆順に展開する）ので、WAV の番号の大きい順 → 映像の順に置く。
pub fn reorder_fcpxml_tracks(xml: &str, stem: &str) -> Option<String> {
    let mut doc = Doc::parse(xml).ok()?;
    let root = doc.root;
    let mut video_id: Option<String> = None;
    // ストリームの番号（数字の文字列）→ asset の id。同じ番号が後から来たら上書き（dict と同じ。位置は最初のまま）
    let mut wavs: Vec<(String, Option<String>)> = Vec::new();
    let prefix = format!("{stem}_");
    for asset in doc.findall_desc(root, "resources", "asset") {
        let aid = doc.get(asset, "id").map(str::to_string);
        let name = doc.get_or(asset, "name", "");
        if doc.get(asset, "hasVideo") == Some("1") && video_id.is_none() {
            video_id = aid;
        } else if let Some(suffix) = name.strip_prefix(&prefix)
            && let Some(key) = digit_key(suffix)
        {
            match wavs.iter_mut().find(|(k, _)| *k == key) {
                Some(slot) => slot.1 = aid,
                None => wavs.push((key, aid)),
            }
        }
    }
    // 単トラック（wav 無し）や、構造が分からないものは何もしない
    let video_id = video_id?;
    if wavs.is_empty() {
        return None;
    }
    let spine = doc.find_desc(root, "sequence", "spine")?;
    if doc.children_named(spine, "asset-clip").is_empty() {
        return None;
    }
    // トラックごとの要素の列（dict と同じく、最初に入れた順を保つ）
    let video_key = Some(video_id.clone());
    let mut tracks: Vec<(Option<String>, Vec<usize>)> = vec![(video_key.clone(), Vec::new())];
    for (_, ref_id) in &wavs {
        match tracks.iter_mut().find(|(k, _)| k == ref_id) {
            Some(slot) => slot.1.clear(),
            None => tracks.push((ref_id.clone(), Vec::new())),
        }
    }
    let slot_of = |tracks: &[(Option<String>, Vec<usize>)], key: &Option<String>| {
        tracks.iter().position(|(k, _)| k == key)
    };
    let video_slot = slot_of(&tracks, &video_key).expect("映像の列は最初に入れた");
    for child in doc.nodes[spine].children.clone() {
        if doc.tag(child) != "asset-clip" {
            tracks[video_slot].1.push(child); // gap など、asset-clip 以外は映像（主）の列へ
            continue;
        }
        let r = doc.get(child, "ref").map(str::to_string);
        if r == video_key {
            tracks[video_slot].1.push(child);
        } else {
            // どの列か分からない asset-clip（例: vid_1 と vid_01 が同じ番号になる）は、並べ替えると消えるので触らない
            let i = slot_of(&tracks, &r)?;
            tracks[i].1.push(child);
        }
    }
    // どの列も、asset-clip の数が映像の列と同じでなければ、何もしない
    let clip_count = |ids: &[usize]| ids.iter().filter(|&&c| doc.tag(c) == "asset-clip").count();
    let expected = clip_count(&tracks[video_slot].1);
    if tracks.iter().any(|(_, ids)| clip_count(ids) != expected) {
        return None;
    }
    // spine を空にして（ElementTree の clear と同じく、属性と前後の空白も消える）、WAV の番号の大きい順 → 映像の順に置く
    let mut order: Vec<&(String, Option<String>)> = wavs.iter().collect();
    order.sort_by(|a, b| (a.0.len(), &a.0).cmp(&(b.0.len(), &b.0)).reverse());
    let mut children = Vec::new();
    for (_, ref_id) in order {
        let i = slot_of(&tracks, ref_id).expect("wav の列は入れた");
        children.extend(tracks[i].1.iter().copied());
    }
    children.extend(tracks[video_slot].1.iter().copied());
    let s = &mut doc.nodes[spine];
    s.attrs.clear();
    s.text.clear();
    s.tail.clear();
    s.children = children;
    Some(doc.serialize())
}

#[cfg(test)]
mod tests {
    use super::*;

    const XXE: &str = "<?xml version=\"1.0\"?>\n<!DOCTYPE foo [<!ENTITY xxe SYSTEM \"file:///C:/Windows/win.ini\">]>\n<fcpxml version=\"1.11\"><resources><format id=\"r1\" frameDuration=\"1/30s\"/></resources>&xxe;</fcpxml>\n";
    const BILLION_LAUGHS: &str = "<?xml version=\"1.0\"?>\n<!DOCTYPE lolz [<!ENTITY a \"aaaaaaaaaa\"><!ENTITY b \"&a;&a;&a;&a;&a;&a;&a;&a;&a;&a;\">]>\n<xmeml version=\"5\"><sequence><name>&b;</name></sequence></xmeml>\n";

    #[test]
    fn doctype_external_entities_and_entity_bombs_are_refused() {
        // 外部の実体（XXE）も、実体の入れ子（billion laughs）も、DOCTYPE が要る。DOCTYPE の時点で拒む。
        for evil in [XXE, BILLION_LAUGHS] {
            assert_eq!(Doc::parse(evil).unwrap_err(), NleError::Forbidden);
            assert_eq!(add_markers(evil, &[(1.0, "x".into())]), Added::NONE);
            assert_eq!(reorder_fcpxml_tracks(evil, "clip"), None);
            assert_eq!(
                marker_edl(evil, &[Mark::with_color(1.0, "x", "c")], ""),
                Err(NleError::Forbidden)
            );
        }
        // DOCTYPE が無ければ、定義されていない実体は読めない（外のファイルを読みに行かない）
        let undefined = "<fcpxml>&xxe;</fcpxml>";
        assert!(matches!(Doc::parse(undefined), Err(NleError::Parse(_))));
    }

    #[test]
    fn written_xml_matches_elementtree_byte_for_byte() {
        let doc = Doc::parse("<a x='1'>t<b/>u<!-- c -->v<c></c><d> </d></a>\n").unwrap();
        assert_eq!(
            doc.serialize(),
            "<?xml version='1.0' encoding='utf-8'?>\n<a x=\"1\">t<b />uv<c /><d> </d></a>"
        );
    }

    #[test]
    fn fractions_round_half_to_even_and_limit_denominator_like_python() {
        assert_eq!(Frac::new(5, 2).unwrap().round(), 2);
        assert_eq!(Frac::new(7, 2).unwrap().round(), 4);
        assert_eq!(Frac::new(-5, 2).unwrap().round(), -2);
        // Python 3.13 の実測: Fraction(17.433333).limit_denominator(100000) == Fraction(1743281, 99997)
        assert_eq!(
            Frac::limit_denominator_f64(17.433333, 100_000).unwrap(),
            Frac::new(1743281, 99997).unwrap()
        );
        assert_eq!(Frac::limit_denominator_f64(-1e-300, 100_000).unwrap(), Frac::int(0));
        assert_eq!(Frac::limit_denominator_f64(0.1, 100_000).unwrap(), Frac::new(1, 10).unwrap());
        assert_eq!(Frac::limit_denominator_f64(1e-300, 100_000).unwrap(), Frac::int(0));
        assert_eq!(frac("31/30s").unwrap(), Frac::new(31, 30).unwrap());
        assert_eq!(frac(" 1_000s ").unwrap(), Frac::int(1000));
        assert_eq!(frac("0.04s").unwrap(), Frac::new(1, 25).unwrap());
        assert!(frac("abc").is_err() && frac("1/0s").is_err() && frac("1/2/3s").is_err());
    }

    #[test]
    fn quote_matches_python_urllib() {
        assert_eq!(
            quote("C:/録画 テスト/a~b_c.d-e%"),
            "C:/%E9%8C%B2%E7%94%BB%20%E3%83%86%E3%82%B9%E3%83%88/a~b_c.d-e%25"
        );
    }
}
