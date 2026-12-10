//! 字幕の編集の途中経過（セッション）の保存形式（Python 版 `core/session.py`）。
//!
//! 出力のそばのファイル（`<名前>.snipsync.json`、形式 1）の中身の文字列と、[`Session`] を行き来する。ファイルの
//! 読み書き・パスの決め方・いまの日時は、呼ぶ側が受け持つ（[`read_session`] はファイルの中身を、[`write_session`] は
//! 保存の日時を受け取る）。壊れたファイル・別の形式のファイルは [`ReadError`] にして、落ちない。

pub mod pyjson;
pub mod pyunicode;

use std::cmp::Ordering;

use pyjson::{Dict, PyInt, Value, cmp_int, cmp_int_float, dumps, loads, py_str};

pub const FORMAT: i64 = 1;
pub const SUFFIX: &str = ".snipsync.json";
/// 想定より大きなファイルは、読まない（誤って別のファイルを開いたとき）。
pub const MAX_BYTES: usize = 256 * 1024 * 1024;
/// セッションに残す、カットの設定（再生のために、元の動画から同じカット区間を作り直す）。
pub const SETTING_KEYS: [&str; 7] =
    ["margin", "threshold", "cut_mode", "silence", "speed", "line_chars", "manual"];
pub const MAX_CHUNKS: usize = 200_000;
/// パスの区切り・ドライブ・NUL。
const FORBIDDEN_NAME_CHARS: [char; 4] = ['/', '\\', ':', '\0'];

/// セッションの中身（Python 版の `Session`）。settings・editor・timeline は、JSON の値をそのまま持つ
/// （キーの順も保つ。書き出すときに、Python 版と同じ文字列になるように）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Session {
    pub title: String,
    /// 元の動画のパス（無ければ空）。
    pub source: String,
    pub settings: Dict,
    /// `CueEditor.export_state()` の結果。
    pub editor: Dict,
    pub saved_at: String,
    /// 書き出したタイムライン: path・source・tb・chunks・export・markers（無いこともある）。
    pub timeline: Dict,
}

/// セッションを読めない理由。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReadError {
    /// Python 版の SessionError（利用者に見せる文。Python 版と同じ文面）。
    Session(String),
    /// 文字コード・JSON として読めない。Python 版も SessionError にするが、文面（Python の例外の文）は合わせていない。
    Decode(String),
    /// Python 版では SessionError にならず、例外がそのまま上がる入力（Python 版の不具合候補）。中身は Python の例外の名前
    /// （"TypeError"・"OverflowError"・"RecursionError"）。
    Uncaught(&'static str),
}

fn session_error(msg: &str) -> ReadError {
    ReadError::Session(msg.into())
}

/// Python 版 `is_session_path`（小文字にして、末尾が `.snipsync.json` か）。
pub fn is_session_path(path: &str) -> bool {
    path.to_lowercase().ends_with(SUFFIX)
}

/// Python 版 `pick_settings`。SETTING_KEYS にあるキーだけを、SETTING_KEYS の順に残す。
pub fn pick_settings(settings: &Dict) -> Dict {
    let mut out = Dict::new();
    for key in SETTING_KEYS {
        if let Some(v) = settings.get(key) {
            out.insert(key, v.clone());
        }
    }
    out
}

/// Python 版 `write_session` が書くファイルの中身。saved_at が空なら now（Python 版は
/// `datetime.now().isoformat(timespec="seconds")`）を入れる。
pub fn write_session(session: &Session, now: &str) -> String {
    let mut data = Dict::new();
    data.insert("format", Value::Int(PyInt::from(FORMAT)));
    data.insert("title", Value::Str(session.title.clone()));
    data.insert("source", Value::Str(session.source.clone()));
    data.insert("settings", Value::Dict(pick_settings(&session.settings)));
    data.insert("editor", Value::Dict(session.editor.clone()));
    data.insert("timeline", Value::Dict(session.timeline.clone()));
    let saved_at = if session.saved_at.is_empty() { now } else { &session.saved_at };
    data.insert("saved_at", Value::Str(saved_at.into()));
    dumps(&Value::Dict(data))
}

// ── Python の型と比較 ─────────────────────────────────────────────────────────────────────

/// `isinstance(x, (int, float))`（bool も int の仲間）。
fn is_number(v: &Value) -> bool {
    matches!(v, Value::Bool(_) | Value::Int(_) | Value::Float(_))
}

/// `isinstance(x, int)`（bool を含む）を、比べられる整数にする。
fn as_int(v: &Value) -> Option<PyInt> {
    match v {
        Value::Bool(b) => Some(PyInt::from(i64::from(*b))),
        Value::Int(i) => Some(i.clone()),
        _ => None,
    }
}

/// `math.isfinite(x)`（x は数）。float にあふれる整数は、Python では OverflowError。
fn is_finite(v: &Value) -> Result<bool, ReadError> {
    match v {
        Value::Bool(_) => Ok(true),
        Value::Int(i) => i.to_f64().map(|_| true).ok_or(ReadError::Uncaught("OverflowError")),
        Value::Float(f) => Ok(f.is_finite()),
        _ => Ok(false),
    }
}

/// `isinstance(x, (int, float)) and math.isfinite(x)`。
fn finite_number(v: &Value) -> Result<bool, ReadError> {
    Ok(is_number(v) && is_finite(v)?)
}

/// 数どうしの比較（Python と同じく、整数と float は丸めずに比べる。NaN とは比べられない）。
fn cmp_numbers(a: &Value, b: &Value) -> Option<Ordering> {
    match (as_int(a), as_int(b), a, b) {
        (Some(x), Some(y), _, _) => Some(cmp_int(&x, &y)),
        (Some(x), None, _, Value::Float(f)) => cmp_int_float(&x, *f),
        (None, Some(y), Value::Float(f), _) => cmp_int_float(&y, *f).map(Ordering::reverse),
        (None, None, Value::Float(x), Value::Float(y)) => x.partial_cmp(y),
        _ => None,
    }
}

/// `data.get("format") != FORMAT`（Python では 1 == 1.0 == True）。
fn is_format(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Int(i)) => *i == PyInt::from(FORMAT),
        Some(Value::Float(f)) => *f == FORMAT as f64,
        Some(Value::Bool(b)) => i64::from(*b) == FORMAT,
        _ => false,
    }
}

/// `str(value or "")`。
fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(v) if v.truthy() => py_str(v),
        _ => String::new(),
    }
}

/// `str.isdigit()`（Unicode の数字。全角や「²」も真）。
fn py_isdigit(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| pyunicode::contains(pyunicode::ISDIGIT, c))
}

// ── 検査 ─────────────────────────────────────────────────────────────────────────────────

/// Python 版 `_check_cue_row`。行は [開始, 終了, 文, 話者]（with_ids なら、元の字幕の番号のリストが続く）。
fn check_cue_row(row: &Value, with_ids: bool) -> Result<(), ReadError> {
    let need = if with_ids { 5 } else { 4 };
    let r = match row {
        Value::List(r) if r.len() == need => r,
        _ => return Err(session_error("a subtitle row has an unexpected shape")),
    };
    let (start, end, text, speaker) = (&r[0], &r[1], &r[2], &r[3]);
    let ok = is_number(start)
        && is_number(end)
        && is_finite(start)?
        && is_finite(end)?
        && matches!(text, Value::Str(_))
        && match speaker {
            Value::Null => true,
            Value::Int(i) => !i.is_negative(),
            _ => false,
        };
    if !ok {
        return Err(session_error("a subtitle row has an unexpected value"));
    }
    if with_ids {
        let ids_ok = match &r[4] {
            Value::List(ids) => {
                !ids.is_empty() && ids.iter().all(|i| as_int(i).is_some_and(|n| !n.is_negative()))
            }
            _ => false,
        };
        if !ids_ok {
            return Err(session_error("a subtitle row has an unexpected origin"));
        }
    }
    Ok(())
}

/// 行の元の字幕の番号（row[4]）が、元の字幕の数 count 以上のものを含むか。
fn points_past(row: &Value, count: usize) -> bool {
    let count = PyInt::from(count);
    match row {
        Value::List(r) => match &r[4] {
            Value::List(ids) => {
                ids.iter().filter_map(as_int).any(|i| cmp_int(&i, &count) != Ordering::Less)
            }
            _ => false,
        },
        _ => false,
    }
}

/// `ed.get("dropped", [])` を、Python の for 文と同じに回す。文字列・辞書は、空なら 0 行、空でなければ、最初の要素
/// （1 文字・キー）が行の形でないので、形の誤り。None・数・真偽は、回せない（TypeError）。
fn dropped_rows(ed: &Dict) -> Result<&[Value], ReadError> {
    let shape = || session_error("a subtitle row has an unexpected shape");
    match ed.get("dropped") {
        None => Ok(&[]),
        Some(Value::List(rows)) => Ok(rows),
        Some(Value::Str(s)) if s.is_empty() => Ok(&[]),
        Some(Value::Dict(d)) if d.is_empty() => Ok(&[]),
        Some(Value::Str(_) | Value::Dict(_)) => Err(shape()),
        Some(_) => Err(ReadError::Uncaught("TypeError")),
    }
}

/// 長さ n のリストで、要素がすべて有限の数か（Python の `all(...)` と同じく、最初に偽になった所で止める）。
fn finite_row(v: &Value, n: usize) -> Result<bool, ReadError> {
    match v {
        Value::List(r) if r.len() == n => {
            for x in r {
                if !finite_number(x)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// item_src・dropped_src: 無いか None なら良い。あれば、count 行で、各行は None か [数, 数, 数]。
fn retiming_ok(rows: Option<&Value>, count: usize) -> Result<bool, ReadError> {
    match rows {
        None | Some(Value::Null) => Ok(true),
        Some(Value::List(rows)) if rows.len() == count => {
            for r in rows {
                if !matches!(r, Value::Null) && !finite_row(r, 3)? {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Some(_) => Ok(false),
    }
}

/// すべての行が `[数, 数]` か（original_src・cuts）。
fn pairs_ok(rows: &[Value]) -> Result<bool, ReadError> {
    for r in rows {
        if !finite_row(r, 2)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Python 版 `_clean_timeline` の `valid`: どの行も [開始, 終了, 速度] の有限の数で、終了 > 開始 >= 0。
fn valid_chunks(rows: &[Value]) -> Result<bool, ReadError> {
    let zero = Value::Int(PyInt::from(0_i64));
    for c in rows {
        if !finite_row(c, 3)? {
            return Ok(false);
        }
        let Value::List(c) = c else { return Ok(false) };
        if cmp_numbers(&c[1], &c[0]) != Some(Ordering::Greater)
            || !matches!(cmp_numbers(&c[0], &zero), Some(Ordering::Greater | Ordering::Equal))
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// 区間のリストとして使えるか（空でなく、MAX_CHUNKS 以下で、どの行も正しい）。
fn chunk_list(v: Option<&Value>) -> Result<Option<&Vec<Value>>, ReadError> {
    match v {
        Some(Value::List(rows)) if !rows.is_empty() && rows.len() <= MAX_CHUNKS => {
            Ok(valid_chunks(rows)?.then_some(rows))
        }
        _ => Ok(None),
    }
}

/// Python 版 `_clean_timeline`。タイムラインの情報を検査して返す。形が合わなければ、空（この機能だけが使えなくなる）。
fn clean_timeline(tl: Option<&Value>) -> Result<Dict, ReadError> {
    let Some(Value::Dict(tl)) = tl else { return Ok(Dict::new()) };
    let tb = match tl.get("tb") {
        Some(v @ (Value::Int(_) | Value::Float(_))) => v,
        _ => return Ok(Dict::new()),
    };
    if !is_finite(tb)? {
        return Ok(Dict::new());
    }
    let tb = match tb {
        Value::Int(i) if i.is_negative() || i.is_zero() => return Ok(Dict::new()),
        Value::Int(i) => i.to_f64().unwrap_or(f64::INFINITY), // 有限なのは確かめた
        Value::Float(f) if *f <= 0.0 => return Ok(Dict::new()),
        Value::Float(f) => *f,
        _ => return Ok(Dict::new()),
    };
    let Some(chunks) = chunk_list(tl.get("chunks"))? else { return Ok(Dict::new()) };
    let mut out = Dict::new();
    out.insert("chunks", Value::List(chunks.clone()));
    out.insert("tb", Value::Float(tb));
    // 自動の判定だけの区間。手動のカット・倍速を、あとから外す・変えるのに要る
    if let Some(base) = chunk_list(tl.get("base_chunks"))? {
        out.insert("base_chunks", Value::List(base.clone()));
    }
    // タイムラインの書き直しが、まだ済んでいない（次の保存でやり直す）
    if tl.get("export_pending") == Some(&Value::Bool(true)) {
        out.insert("export_pending", Value::Bool(true));
    }
    for key in ["path", "source", "export"] {
        if let Some(v @ Value::Str(_)) = tl.get(key) {
            out.insert(key, v.clone());
        }
    }
    out.insert("markers", Value::Bool(tl.get("markers").is_some_and(Value::truthy)));
    Ok(out)
}

/// Python 版 `_bare_name`。ファイル名として使える、名前だけの文字列にする。パスの区切り・ドライブ・「..」を含むときは、
/// 空（呼ぶ側が、ファイル名から決める）。セッションは、人から受け取ることもあるので、書き出し先の名前に、そのまま使わない。
fn bare_name(value: Option<&Value>) -> String {
    let name = str_or_empty(value);
    if name == "." || name == ".." || name.contains(FORBIDDEN_NAME_CHARS) {
        return String::new();
    }
    name
}

/// Python 版 `read_session`（ファイルを読んだ後の部分）。data はファイルの中身。形式が合わなければ ReadError。
pub fn read_session(data: &[u8]) -> Result<Session, ReadError> {
    if data.len() > MAX_BYTES {
        return Err(session_error("the file is too large to be a session"));
    }
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data); // utf-8-sig
    let text = std::str::from_utf8(data).map_err(|e| ReadError::Decode(e.to_string()))?;
    let data = match loads(text) {
        Ok(v) => v,
        Err(pyjson::ParseError::TooDeep) => return Err(ReadError::Uncaught("RecursionError")),
        Err(pyjson::ParseError::Invalid(msg)) => return Err(ReadError::Decode(msg)),
    };
    let data = match data {
        Value::Dict(d) if is_format(d.get("format")) => d,
        _ => return Err(session_error("this is not a SnipSync session of a supported version")),
    };
    let no_subtitles = || session_error("the session has no subtitles");
    let ed = match data.get("editor") {
        Some(Value::Dict(ed)) => ed,
        _ => return Err(no_subtitles()),
    };
    let (Some(Value::List(items)), Some(Value::List(original))) =
        (ed.get("items"), ed.get("original"))
    else {
        return Err(no_subtitles());
    };
    for row in original {
        check_cue_row(row, false)?;
    }
    let missing = || session_error("a subtitle points to a missing original");
    for row in items {
        check_cue_row(row, true)?;
        if points_past(row, original.len()) {
            return Err(missing());
        }
    }
    let dropped = dropped_rows(ed)?;
    for row in dropped {
        check_cue_row(row, true)?;
        if points_past(row, original.len()) {
            return Err(missing());
        }
    }
    let malformed = || session_error("the retiming data is malformed");
    for (key, count) in [("item_src", items.len()), ("dropped_src", dropped.len())] {
        if !retiming_ok(ed.get(key), count)? {
            return Err(malformed());
        }
    }
    match ed.get("original_src") {
        None => {}
        Some(Value::List(osrc)) if osrc.is_empty() || osrc.len() == original.len() => {
            if !pairs_ok(osrc)? {
                return Err(malformed());
            }
        }
        Some(_) => return Err(malformed()),
    }
    let names_ok = match ed.get("names") {
        None => true,
        Some(Value::Dict(names)) => {
            names.iter().all(|(k, v)| matches!(v, Value::Str(_)) && py_isdigit(k))
        }
        Some(_) => false,
    };
    if !names_ok {
        return Err(session_error("the speaker names are malformed"));
    }
    let cuts_ok = match ed.get("cuts") {
        None => true,
        Some(Value::List(cuts)) => pairs_ok(cuts)?,
        Some(_) => false,
    };
    if !cuts_ok {
        return Err(session_error("the pending cuts are malformed"));
    }
    // Python 版の Session(...) の引数と同じ順に作る（timeline の検査の例外が、先に出る）
    let timeline = clean_timeline(data.get("timeline"))?;
    let settings = match data.get("settings") {
        Some(Value::Dict(s)) => pick_settings(s),
        _ => Dict::new(),
    };
    Ok(Session {
        title: bare_name(data.get("title")),
        source: str_or_empty(data.get("source")),
        settings,
        editor: ed.clone(),
        saved_at: str_or_empty(data.get("saved_at")),
        timeline,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const EMPTY: &str = r#"{"format":1,"editor":{"original":[],"items":[]}}"#;

    #[test]
    fn a_file_larger_than_the_limit_is_refused() {
        let mut big = EMPTY.as_bytes().to_vec();
        big.resize(MAX_BYTES + 1, b' ');
        assert_eq!(read_session(&big), Err(session_error("the file is too large to be a session")));
    }

    #[test]
    fn too_many_chunks_drop_only_the_timeline() {
        let rows: Vec<String> = (0..=MAX_CHUNKS).map(|i| format!("[{i},{},1]", i + 1)).collect();
        let text = format!(
            r#"{{"format":1,"editor":{{"original":[],"items":[]}},"timeline":{{"tb":30,"chunks":[{}]}}}}"#,
            rows.join(",")
        );
        assert_eq!(read_session(text.as_bytes()).unwrap().timeline, Dict::new());
        let ok = text.replacen("[0,1,1],", "", 1);
        assert_eq!(read_session(ok.as_bytes()).unwrap().timeline.len(), 3);
    }

    #[test]
    fn written_sessions_read_back_the_same() {
        let s = read_session(EMPTY.as_bytes()).unwrap();
        let text = write_session(&s, "2026-12-10T09:00:00");
        assert_eq!(
            text,
            r#"{"format":1,"title":"","source":"","settings":{},"editor":{"original":[],"items":[]},"timeline":{},"saved_at":"2026-12-10T09:00:00"}"#
        );
        assert!(is_session_path("C:/a/Talk.SnipSync.JSON"));
    }
}
