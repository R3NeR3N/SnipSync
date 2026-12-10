//! Python の `json.loads`・`json.dumps(…, ensure_ascii=False, separators=(",", ":"))`・`str()` を、セッションの
//! ファイルに要る分だけ再現する。
//!
//! serde_json を使わない理由: Python の json は、NaN・Infinity を読み書きし、整数を桁数の上限なく（4300 桁まで）扱い、
//! 小数を Python の repr（`1e+16`・`1e-05`）で書き、同じキーが 2 度あれば、最初の位置に後の値を入れる。
//! セッションのファイルを Python 版と同じ文字列で書くには、これらを合わせる必要がある。

use std::cmp::Ordering;

use super::pyunicode::{NONPRINTABLE, contains};

/// Python の int（桁数に上限のない整数）。10 進の文字列で持つ（"-12"・"0"。先頭の 0 と "-0" は無い）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PyInt(String);

impl PyInt {
    /// 符号と数字の並びから（先頭の 0 を除き、0 は符号なし）。
    fn from_parts(negative: bool, digits: &str) -> Self {
        let digits = digits.trim_start_matches('0');
        if digits.is_empty() {
            Self("0".into())
        } else if negative {
            Self(format!("-{digits}"))
        } else {
            Self(digits.into())
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn is_negative(&self) -> bool {
        self.0.starts_with('-')
    }

    pub fn is_zero(&self) -> bool {
        self.0 == "0"
    }

    /// Python の `float(int)`（偶数丸めで最も近い値）。float にあふれるときは None（Python は OverflowError）。
    pub fn to_f64(&self) -> Option<f64> {
        self.0.parse::<f64>().ok().filter(|f| f.is_finite())
    }

    /// 整数の値を持つ float を、そのまま整数にする（`{:.0}` は、2 進数の値を正確に 10 進で書く）。
    fn from_integral_f64(f: f64) -> Self {
        let text = format!("{f:.0}");
        let (negative, digits) = match text.strip_prefix('-') {
            Some(d) => (true, d),
            None => (false, text.as_str()),
        };
        Self::from_parts(negative, digits)
    }
}

impl From<i64> for PyInt {
    fn from(n: i64) -> Self {
        Self(n.to_string())
    }
}

impl From<usize> for PyInt {
    fn from(n: usize) -> Self {
        Self(n.to_string())
    }
}

/// 2 つの整数を比べる（Python の int どうしの比較）。
pub fn cmp_int(a: &PyInt, b: &PyInt) -> Ordering {
    match (a.is_negative(), b.is_negative()) {
        (false, true) => Ordering::Greater,
        (true, false) => Ordering::Less,
        (negative, _) => {
            let (x, y) = (a.0.trim_start_matches('-'), b.0.trim_start_matches('-'));
            let magnitude = x.len().cmp(&y.len()).then_with(|| x.cmp(y));
            if negative { magnitude.reverse() } else { magnitude }
        }
    }
}

/// 整数と float を、丸めずに比べる（Python の int と float の比較は、値そのものを比べる）。NaN とは比べられない（None）。
pub fn cmp_int_float(i: &PyInt, f: f64) -> Option<Ordering> {
    if f.is_nan() {
        return None;
    }
    if f.is_infinite() {
        return Some(if f > 0.0 { Ordering::Less } else { Ordering::Greater });
    }
    let floor = f.floor();
    let fi = PyInt::from_integral_f64(floor);
    let ord = cmp_int(i, &fi);
    if floor == f {
        return Some(ord);
    }
    // floor < f < floor + 1: i が floor 以下なら f より小さく、それより大きければ f より大きい
    Some(if ord == Ordering::Greater { Ordering::Greater } else { Ordering::Less })
}

/// 順序を保つ辞書（Python の dict）。同じキーを入れ直すと、位置はそのままで値だけ替わる。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Dict(Vec<(String, Value)>);

impl Dict {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn insert(&mut self, key: impl Into<String>, value: Value) {
        let key = key.into();
        match self.0.iter_mut().find(|(k, _)| *k == key) {
            Some(slot) => slot.1 = value,
            None => self.0.push((key, value)),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = (&str, &Value)> {
        self.0.iter().map(|(k, v)| (k.as_str(), v))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// JSON の値（Python の json.loads が返す型）。
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(PyInt),
    Float(f64),
    Str(String),
    List(Vec<Value>),
    Dict(Dict),
}

impl Value {
    /// Python の真偽（`if value:`）。0・0.0・空の文字列・空のリスト・空の辞書・None・False が偽。NaN は真。
    pub fn truthy(&self) -> bool {
        match self {
            Self::Null => false,
            Self::Bool(b) => *b,
            Self::Int(i) => !i.is_zero(),
            Self::Float(f) => *f != 0.0,
            Self::Str(s) => !s.is_empty(),
            Self::List(l) => !l.is_empty(),
            Self::Dict(d) => !d.is_empty(),
        }
    }
}

// ── 読む（json.loads）─────────────────────────────────────────────────────────────────────

/// 入れ子の深さの上限。これより深いと、Python 版は RecursionError になる（Python 3.13・Windows で実測した値。
/// 呼び出し元の深さで、少し変わる）。
pub const MAX_DEPTH: usize = 2998;
/// Python が文字列から作れる整数の桁数の上限（`sys.get_int_max_str_digits()` の既定）。
pub const MAX_INT_DIGITS: usize = 4300;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ParseError {
    /// JSON として読めない（Python の JSONDecodeError・ValueError。文面は Python と違う）。
    Invalid(String),
    /// 入れ子が深すぎる（Python の RecursionError）。
    TooDeep,
}

/// Python の `json.loads(text)`。文字列の中の、対になっていないサロゲート（`\ud800`）は U+FFFD にする
/// （Python はそのまま持つが、Rust の文字列には入らない。その字を含むセッションは、Python 版でも保存できない）。
pub fn loads(text: &str) -> Result<Value, ParseError> {
    if text.starts_with('\u{feff}') {
        return Err(ParseError::Invalid("Unexpected UTF-8 BOM (decode using utf-8-sig)".into()));
    }
    let mut p = Parser { s: text.as_bytes(), i: 0 };
    p.skip_ws();
    let v = p.value()?;
    p.skip_ws();
    if p.i != p.s.len() {
        return Err(p.err("Extra data"));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
}

impl Parser<'_> {
    fn err(&self, msg: &str) -> ParseError {
        ParseError::Invalid(format!("{msg} (byte {})", self.i))
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.i += 1;
        }
    }

    fn eat(&mut self, word: &str) -> bool {
        if self.s[self.i..].starts_with(word.as_bytes()) {
            self.i += word.len();
            true
        } else {
            false
        }
    }

    /// リスト・辞書でない値。
    fn scalar(&mut self) -> Result<Value, ParseError> {
        match self.peek() {
            Some(b'"') => self.string().map(Value::Str),
            Some(b'n') if self.eat("null") => Ok(Value::Null),
            Some(b't') if self.eat("true") => Ok(Value::Bool(true)),
            Some(b'f') if self.eat("false") => Ok(Value::Bool(false)),
            Some(b'N') if self.eat("NaN") => Ok(Value::Float(f64::NAN)),
            Some(b'I') if self.eat("Infinity") => Ok(Value::Float(f64::INFINITY)),
            Some(b'-') if self.eat("-Infinity") => Ok(Value::Float(f64::NEG_INFINITY)),
            Some(b'-' | b'0'..=b'9') => self.number(),
            _ => Err(self.err("Expecting value")),
        }
    }

    fn number(&mut self) -> Result<Value, ParseError> {
        let start = self.i;
        let negative = self.peek() == Some(b'-');
        if negative {
            self.i += 1;
        }
        let digits_start = self.i;
        match self.peek() {
            Some(b'0') => self.i += 1,
            Some(b'1'..=b'9') => {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
            }
            _ => {
                self.i = start;
                return Err(self.err("Expecting value"));
            }
        }
        let digits_end = self.i;
        let mut is_float = false;
        if self.peek() == Some(b'.') && matches!(self.s.get(self.i + 1), Some(b'0'..=b'9')) {
            self.i += 2;
            while matches!(self.peek(), Some(b'0'..=b'9')) {
                self.i += 1;
            }
            is_float = true;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            let save = self.i;
            self.i += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.i += 1;
            }
            if matches!(self.peek(), Some(b'0'..=b'9')) {
                while matches!(self.peek(), Some(b'0'..=b'9')) {
                    self.i += 1;
                }
                is_float = true;
            } else {
                self.i = save; // 指数の数字が無い: 「e」より前までが数
            }
        }
        let text = std::str::from_utf8(&self.s[start..self.i]).unwrap_or_default();
        if is_float {
            return text.parse().map(Value::Float).map_err(|_| self.err("Bad number"));
        }
        let digits = std::str::from_utf8(&self.s[digits_start..digits_end]).unwrap_or_default();
        if digits.len() > MAX_INT_DIGITS {
            return Err(self.err("Exceeds the limit (4300 digits) for integer string conversion"));
        }
        Ok(Value::Int(PyInt::from_parts(negative, digits)))
    }

    fn hex4(&mut self) -> Result<u32, ParseError> {
        let h = self.s.get(self.i..self.i + 4).ok_or_else(|| self.err("Invalid \\uXXXX escape"))?;
        let text = std::str::from_utf8(h).map_err(|_| self.err("Invalid \\uXXXX escape"))?;
        if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(self.err("Invalid \\uXXXX escape"));
        }
        self.i += 4;
        Ok(u32::from_str_radix(text, 16).unwrap_or(0))
    }

    fn string(&mut self) -> Result<String, ParseError> {
        let begin = self.i;
        self.i += 1;
        let mut out = Vec::new();
        loop {
            let Some(b) = self.peek() else {
                self.i = begin;
                return Err(self.err("Unterminated string starting at"));
            };
            match b {
                b'"' => {
                    self.i += 1;
                    // 入力は正しい UTF-8 で、区切りは ASCII なので、つないだものも正しい UTF-8
                    return Ok(String::from_utf8(out).unwrap_or_default());
                }
                b'\\' => {
                    self.i += 1;
                    let esc = self.peek().ok_or_else(|| self.err("Unterminated string"))?;
                    self.i += 1;
                    let simple = match esc {
                        b'"' => Some('"'),
                        b'\\' => Some('\\'),
                        b'/' => Some('/'),
                        b'b' => Some('\u{8}'),
                        b'f' => Some('\u{c}'),
                        b'n' => Some('\n'),
                        b'r' => Some('\r'),
                        b't' => Some('\t'),
                        b'u' => None,
                        _ => return Err(self.err("Invalid \\escape")),
                    };
                    let ch = match simple {
                        Some(c) => c,
                        None => self.unicode_escape()?,
                    };
                    out.extend_from_slice(ch.encode_utf8(&mut [0; 4]).as_bytes());
                }
                0..=0x1f => return Err(self.err("Invalid control character")),
                _ => {
                    out.push(b);
                    self.i += 1;
                }
            }
        }
    }

    /// `\uXXXX`（`\u` の後ろから）。上位のサロゲートの直後に `\u` と下位のサロゲートが続けば、1 文字にする。
    fn unicode_escape(&mut self) -> Result<char, ParseError> {
        let hi = self.hex4()?;
        if (0xD800..0xDC00).contains(&hi) && self.s[self.i..].starts_with(b"\\u") {
            let save = self.i;
            self.i += 2;
            let lo = self.hex4()?;
            if (0xDC00..0xE000).contains(&lo) {
                let c = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
                return Ok(char::from_u32(c).unwrap_or('\u{fffd}'));
            }
            self.i = save;
        }
        Ok(char::from_u32(hi).unwrap_or('\u{fffd}'))
    }

    /// 辞書のキーと「:」（値の手前まで）。
    fn key(&mut self) -> Result<String, ParseError> {
        if self.peek() != Some(b'"') {
            return Err(self.err("Expecting property name enclosed in double quotes"));
        }
        let key = self.string()?;
        self.skip_ws();
        if self.peek() != Some(b':') {
            return Err(self.err("Expecting ':' delimiter"));
        }
        self.i += 1;
        self.skip_ws();
        Ok(key)
    }

    /// 「,」か閉じ括弧 close。閉じたら true。「,」の後ろに閉じ括弧が来たら、誤り（Python 3.13 と同じ）。
    fn after_item(&mut self, close: u8, what: &str) -> Result<bool, ParseError> {
        self.skip_ws();
        match self.peek() {
            Some(c) if c == close => {
                self.i += 1;
                Ok(true)
            }
            Some(b',') => {
                self.i += 1;
                self.skip_ws();
                if self.peek() == Some(close) {
                    return Err(self.err(&format!("Illegal trailing comma before end of {what}")));
                }
                Ok(false)
            }
            _ => Err(self.err("Expecting ',' delimiter")),
        }
    }

    /// 値 1 つ。入れ子は、再帰でなく、手元の積み重ね（stack）で読む（深い入れ子でも、スタックがあふれない）。
    fn value(&mut self) -> Result<Value, ParseError> {
        let mut stack: Vec<Frame> = Vec::new();
        loop {
            // 値の始まりを読む。リスト・辞書が空でなければ、積んで、中の最初の値へ進む
            let mut v = match self.peek() {
                Some(open @ (b'[' | b'{')) => {
                    if stack.len() + 1 > MAX_DEPTH {
                        return Err(ParseError::TooDeep);
                    }
                    self.i += 1;
                    self.skip_ws();
                    let close = if open == b'[' { b']' } else { b'}' };
                    if self.peek() == Some(close) {
                        self.i += 1;
                        if open == b'[' {
                            Value::List(Vec::new())
                        } else {
                            Value::Dict(Dict::new())
                        }
                    } else {
                        let frame = if open == b'[' {
                            Frame::List(Vec::new())
                        } else {
                            Frame::Dict(Dict::new(), self.key()?)
                        };
                        stack.push(frame);
                        continue;
                    }
                }
                _ => self.scalar()?,
            };
            // できた値を、親に入れる。親が閉じたら、その親を、さらに上へ
            loop {
                let closed = match stack.last_mut() {
                    None => return Ok(v),
                    Some(Frame::List(items)) => {
                        items.push(v);
                        self.after_item(b']', "array")?
                    }
                    Some(Frame::Dict(dict, key)) => {
                        dict.insert(std::mem::take(key), v);
                        let closed = self.after_item(b'}', "object")?;
                        if !closed {
                            *key = self.key()?;
                        }
                        closed
                    }
                };
                if !closed {
                    break;
                }
                v = match stack.pop() {
                    Some(Frame::List(items)) => Value::List(items),
                    Some(Frame::Dict(dict, _)) => Value::Dict(dict),
                    None => unreachable!("直前に stack.last_mut() があった"),
                };
            }
        }
    }
}

/// 読みかけのリスト・辞書（辞書は、次の値のキーも持つ）。
enum Frame {
    List(Vec<Value>),
    Dict(Dict, String),
}

// ── 書く（json.dumps）─────────────────────────────────────────────────────────────────────

/// Python の `json.dumps(value, ensure_ascii=False, separators=(",", ":"))`。NaN・無限大は `NaN`・`Infinity`。
pub fn dumps(value: &Value) -> String {
    let mut out = String::new();
    dump(value, &mut out);
    out
}

fn dump(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Int(i) => out.push_str(i.as_str()),
        Value::Float(f) if f.is_nan() => out.push_str("NaN"),
        Value::Float(f) if f.is_infinite() => {
            out.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" })
        }
        Value::Float(f) => out.push_str(&float_repr(*f)),
        Value::Str(s) => dump_str(s, out),
        Value::List(items) => {
            out.push('[');
            for (n, v) in items.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                dump(v, out);
            }
            out.push(']');
        }
        Value::Dict(d) => {
            out.push('{');
            for (n, (k, v)) in d.iter().enumerate() {
                if n > 0 {
                    out.push(',');
                }
                dump_str(k, out);
                out.push(':');
                dump(v, out);
            }
            out.push('}');
        }
    }
}

/// 文字列を JSON に書く（ensure_ascii=False: 引用符・逆斜線・U+0000〜U+001F だけを、逃がす）。
fn dump_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Python の `repr(float)`（有限の値）。元の値に戻せる最短の数字で、指数が -5 以下か 16 以上なら、指数の形
/// （`1e+16`・`1e-05`）。整数の値なら「.0」を付ける。
pub fn float_repr(x: f64) -> String {
    let sci = format!("{x:e}"); // 最短の数字の指数の形（"-1.2345e-5"・"1e16"）
    let (mantissa, exp) = sci.split_once('e').unwrap_or((&sci, "0"));
    let exp: i32 = exp.parse().unwrap_or(0);
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(m) => ("-", m),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(|c| *c != '.').collect();
    if (-5 < exp) && (exp < 16) {
        let point = exp + 1; // 整数部の桁数（0 以下なら、小数点のすぐ後ろに 0 が並ぶ）
        if point <= 0 {
            return format!("{sign}0.{}{digits}", "0".repeat((-point) as usize));
        }
        let point = point as usize;
        if digits.len() <= point {
            return format!("{sign}{digits}{}.0", "0".repeat(point - digits.len()));
        }
        return format!("{sign}{}.{}", &digits[..point], &digits[point..]);
    }
    let (head, tail) = digits.split_at(1);
    let frac = if tail.is_empty() { String::new() } else { format!(".{tail}") };
    let esign = if exp < 0 { '-' } else { '+' };
    format!("{sign}{head}{frac}e{esign}{:02}", exp.abs())
}

// ── str()・repr() ───────────────────────────────────────────────────────────────────────

/// Python の `str(value)`。文字列はそのまま、ほかは repr（リスト・辞書の中の文字列は、引用符つき）。
pub fn py_str(value: &Value) -> String {
    match value {
        Value::Str(s) => s.clone(),
        v => {
            let mut out = String::new();
            repr(v, &mut out);
            out
        }
    }
}

fn repr(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("None"),
        Value::Bool(b) => out.push_str(if *b { "True" } else { "False" }),
        Value::Int(i) => out.push_str(i.as_str()),
        Value::Float(f) if f.is_nan() => out.push_str("nan"),
        Value::Float(f) if f.is_infinite() => out.push_str(if *f > 0.0 { "inf" } else { "-inf" }),
        Value::Float(f) => out.push_str(&float_repr(*f)),
        Value::Str(s) => repr_str(s, out),
        Value::List(items) => {
            out.push('[');
            for (n, v) in items.iter().enumerate() {
                if n > 0 {
                    out.push_str(", ");
                }
                repr(v, out);
            }
            out.push(']');
        }
        Value::Dict(d) => {
            out.push('{');
            for (n, (k, v)) in d.iter().enumerate() {
                if n > 0 {
                    out.push_str(", ");
                }
                repr_str(k, out);
                out.push_str(": ");
                repr(v, out);
            }
            out.push('}');
        }
    }
}

/// Python の `repr(str)`。引用符は「'」（中に「'」があって「"」が無ければ「"」）。印字できない字は `\xNN`・`\uNNNN`・`\UNNNNNNNN`。
fn repr_str(s: &str, out: &mut String) {
    let quote = if s.contains('\'') && !s.contains('"') { '"' } else { '\'' };
    out.push(quote);
    for c in s.chars() {
        let n = c as u32;
        match c {
            c if c == quote || c == '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ if n < 0x20 || n == 0x7f => out.push_str(&format!("\\x{n:02x}")),
            _ if n < 0x7f => out.push(c),
            _ if !contains(NONPRINTABLE, c) => out.push(c),
            _ if n <= 0xff => out.push_str(&format!("\\x{n:02x}")),
            _ if n <= 0xffff => out.push_str(&format!("\\u{n:04x}")),
            _ => out.push_str(&format!("\\U{n:08x}")),
        }
    }
    out.push(quote);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floats_are_written_like_python_repr() {
        let cases = [
            (1e16, "1e+16"),
            (1e-5, "1e-05"),
            (1e15, "1000000000000000.0"),
            (0.0001, "0.0001"),
            (-0.0, "-0.0"),
            (0.1, "0.1"),
            (1.5, "1.5"),
            (123.456, "123.456"),
            (5e-324, "5e-324"),
            (1.7976931348623157e308, "1.7976931348623157e+308"),
            (-2.5e-7, "-2.5e-07"),
            (12345678901234567.0, "1.2345678901234568e+16"),
        ];
        for (x, want) in cases {
            assert_eq!(float_repr(x), want, "{x}");
        }
    }

    #[test]
    fn duplicate_keys_keep_the_first_place_and_the_last_value() {
        let v = loads(r#"{"a":1,"b":2,"a":3}"#).unwrap();
        assert_eq!(dumps(&v), r#"{"a":3,"b":2}"#);
    }

    #[test]
    fn nesting_up_to_the_python_limit_is_read_written_and_dropped() {
        let deep = format!("{}{}", "[".repeat(MAX_DEPTH), "]".repeat(MAX_DEPTH));
        let v = loads(&deep).unwrap();
        assert_eq!(dumps(&v), deep);
        assert_eq!(py_str(&v).len(), deep.len());
        drop(v);
        let deeper = format!("[{deep}]");
        assert_eq!(loads(&deeper), Err(ParseError::TooDeep));
        let dict = format!("{}1{}", r#"{"a":"#.repeat(MAX_DEPTH + 1), "}".repeat(MAX_DEPTH + 1));
        assert_eq!(loads(&dict), Err(ParseError::TooDeep));
    }

    #[test]
    fn a_lone_surrogate_becomes_the_replacement_character() {
        assert_eq!(loads(r#""\ud800x""#).unwrap(), Value::Str("\u{fffd}x".into()));
        assert_eq!(loads(r#""😀""#).unwrap(), Value::Str("😀".into()));
    }

    #[test]
    fn ints_and_floats_compare_exactly() {
        let big = PyInt::from_parts(false, "9007199254740993");
        assert_eq!(cmp_int_float(&big, 9007199254740992.0), Some(Ordering::Greater));
        assert_eq!(cmp_int_float(&PyInt::from(1_i64), 1.5), Some(Ordering::Less));
        assert_eq!(cmp_int_float(&PyInt::from(-2_i64), -1.5), Some(Ordering::Less));
        assert_eq!(cmp_int_float(&PyInt::from(0_i64), -0.0), Some(Ordering::Equal));
        assert_eq!(cmp_int_float(&PyInt::from(0_i64), f64::NAN), None);
    }
}
