//! 更新の設定（自動確認の有無・最後に確認した日時・通知しない版）。`%APPDATA%/SnipSync/update.json`。
//!
//! Python 版 `load_state`・`save_state`・`check_due` と同じファイルを、同じ形で読み書きする（Python 版と Rust 版で
//! 共有できる）。読むときは、キーごとに既定と同じ型の値だけを採る（last_check は小数だけ。整数は捨てる）。
//! 書くときは `json.dumps(state, ensure_ascii=False, indent=2)` と同じ文字列を、Windows の Python と同じく CRLF で書く。

use std::ffi::OsStr;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use snipsync_core::session::pyjson::{self, Dict, Value};

use crate::CHECK_INTERVAL;

#[derive(Clone, Debug, PartialEq)]
pub struct UpdateState {
    pub check_enabled: bool,
    /// 最後に確認した時刻（UNIX 時刻の秒）。
    pub last_check: f64,
    /// 「この版は通知しない」と決めた版。
    pub skip_version: String,
    /// モデルの key → 通知しないと決めた置き場の値（Python 版と同じく、値の型は問わない）。
    pub skip_models: Dict,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            check_enabled: true,
            last_check: 0.0,
            skip_version: String::new(),
            skip_models: Dict::new(),
        }
    }
}

impl UpdateState {
    /// ファイルの中身から読む（None はファイルが無い）。読めなければ、既定。
    pub fn from_file(content: Option<&[u8]>) -> Self {
        let mut state = Self::default();
        let Some(text) = content.and_then(|b| std::str::from_utf8(b).ok()) else { return state };
        let Ok(Value::Dict(d)) = pyjson::loads(text) else { return state };
        if let Some(Value::Bool(b)) = d.get("check_enabled") {
            state.check_enabled = *b;
        }
        if let Some(Value::Float(f)) = d.get("last_check") {
            state.last_check = *f;
        }
        if let Some(Value::Str(s)) = d.get("skip_version") {
            state.skip_version.clone_from(s);
        }
        if let Some(Value::Dict(m)) = d.get("skip_models") {
            state.skip_models = m.clone();
        }
        state
    }

    /// ファイルに書く中身（Windows の Python の `save_state` と同じ。改行は CRLF）。
    pub fn to_text(&self) -> String {
        let mut d = Dict::new();
        d.insert("check_enabled", Value::Bool(self.check_enabled));
        d.insert("last_check", Value::Float(self.last_check));
        d.insert("skip_version", Value::Str(self.skip_version.clone()));
        d.insert("skip_models", Value::Dict(self.skip_models.clone()));
        let mut out = String::new();
        dump_indent(&Value::Dict(d), 0, &mut out);
        if cfg!(windows) { out.replace('\n', "\r\n") } else { out }
    }

    /// この PC の設定を読む。
    pub fn load() -> Self {
        Self::from_file(fs::read(state_path()).ok().as_deref())
    }

    /// この PC の設定に書く。
    pub fn save(&self) -> io::Result<()> {
        let path = state_path();
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir)?;
        }
        fs::write(path, self.to_text())
    }
}

/// `json.dumps(value, ensure_ascii=False, indent=2)`。空のリスト・辞書は `[]`・`{}`。
fn dump_indent(value: &Value, level: usize, out: &mut String) {
    let pad = |n: usize| "  ".repeat(n);
    match value {
        Value::List(items) if !items.is_empty() => {
            out.push('[');
            for (n, v) in items.iter().enumerate() {
                out.push_str(if n > 0 { ",\n" } else { "\n" });
                out.push_str(&pad(level + 1));
                dump_indent(v, level + 1, out);
            }
            out.push('\n');
            out.push_str(&pad(level));
            out.push(']');
        }
        Value::Dict(d) if !d.is_empty() => {
            out.push('{');
            for (n, (k, v)) in d.iter().enumerate() {
                out.push_str(if n > 0 { ",\n" } else { "\n" });
                out.push_str(&pad(level + 1));
                out.push_str(&pyjson::dumps(&Value::Str(k.into())));
                out.push_str(": ");
                dump_indent(v, level + 1, out);
            }
            out.push('\n');
            out.push_str(&pad(level));
            out.push('}');
        }
        other => out.push_str(&pyjson::dumps(other)),
    }
}

/// 自動確認をしてよいか（オンで、前回から 1 日以上たっている）。now は UNIX 時刻の秒。
pub fn check_due(state: &UpdateState, now: f64) -> bool {
    state.check_enabled && now - state.last_check >= CHECK_INTERVAL
}

/// 設定の置き場。APPDATA が空でなければ `%APPDATA%/SnipSync`、なければ `~/.snipsync`。
pub fn data_dir_from(appdata: Option<&OsStr>, home: &Path) -> PathBuf {
    match appdata {
        Some(base) if !base.is_empty() => Path::new(base).join("SnipSync"),
        _ => home.join(".snipsync"),
    }
}

pub fn state_path() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    data_dir_from(std::env::var_os("APPDATA").as_deref(), &home).join("update.json")
}

/// いまの UNIX 時刻（秒。Python の `time.time()`）。
pub fn now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_place_follows_appdata() {
        let home = Path::new("C:/Users/x");
        assert_eq!(data_dir_from(Some(OsStr::new("C:/AD")), home), Path::new("C:/AD/SnipSync"));
        assert_eq!(data_dir_from(Some(OsStr::new("")), home), home.join(".snipsync"));
        assert_eq!(data_dir_from(None, home), home.join(".snipsync"));
    }

    #[test]
    fn due_once_a_day_when_enabled() {
        let mut s = UpdateState { last_check: 1000.0, ..UpdateState::default() };
        assert!(!check_due(&s, 1000.0 + CHECK_INTERVAL - 0.001));
        assert!(check_due(&s, 1000.0 + CHECK_INTERVAL));
        s.check_enabled = false;
        assert!(!check_due(&s, 1e18));
    }
}
