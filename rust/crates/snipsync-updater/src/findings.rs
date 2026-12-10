//! 確認の結果のまとめと、リリースの説明文（Python 版 `gui/update_logic.py` の `collect`・`notes_for` と、
//! `gui/dialogs.py` の説明文の切り詰め）。通信は呼び出し側が渡す関数がする。

use snipsync_core::pystr;
use snipsync_core::session::pyjson::Value;

use crate::NOTES_LIMIT;
use crate::release::Release;
use crate::state::UpdateState;
use crate::version::is_newer;

/// 置き場に新しい版がある AI モデル（Python 版 `models.ModelUpdate` の、画面が使う所）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelFinding {
    pub key: String,
    /// 置き場の最新の値（通知しない、と決めるときに覚える）。
    pub remote: String,
    pub size: u64,
}

/// モデルの確認の結果（Python 版 `models.ModelCheck`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelsCheck {
    pub updates: Vec<ModelFinding>,
    pub checked: usize,
    pub failed: usize,
}

/// 確認の結果。release・model_updates は、利用者に知らせるもの（通知しないと決めた版を除く）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Findings {
    pub release: Option<Release>,
    /// 見つかった最新版（新しくなくても入る。確認できなければ空）。
    pub latest: String,
    pub app_error: String,
    pub model_updates: Vec<ModelFinding>,
    pub models_checked: usize,
    pub models_failed: usize,
}

impl Findings {
    pub fn has_news(&self) -> bool {
        self.release.is_some() || !self.model_updates.is_empty()
    }
}

/// 本体とモデルの更新を確認する（Python 版 `collect`）。manual が false のときは、「通知しない」と決めた版を除く。
/// current はいまの版。fetch の Err は、利用者に見せる失敗の文。
pub fn collect(
    state: &UpdateState,
    manual: bool,
    current: &str,
    fetch: impl FnOnce() -> Result<Release, String>,
    check_models: impl FnOnce() -> ModelsCheck,
) -> Findings {
    let mut out = Findings::default();
    match fetch() {
        Ok(latest) => {
            out.latest.clone_from(&latest.version);
            if is_newer(&latest.version, current)
                && (manual || state.skip_version != latest.version)
            {
                out.release = Some(latest);
            }
        }
        Err(e) => out.app_error = e,
    }
    let check = check_models();
    out.models_checked = check.checked;
    out.models_failed = check.failed;
    out.model_updates = check
        .updates
        .into_iter()
        .filter(|m| manual || state.skip_models.get(&m.key) != Some(&Value::Str(m.remote.clone())))
        .collect();
    out
}

/// リリースの説明文を、画面に出せる形にする。「## 日本語」「## English」の 2 部構成なら、いまの言語の側だけを取り、
/// Markdown の記号（見出し・強調・コード・リンク）を外す。
pub fn notes_for(text: &str, lang: &str) -> String {
    let text = match text.split_once("## English") {
        Some((head, tail)) => {
            if lang == "en" {
                tail.to_string()
            } else {
                head.replace("## 日本語", "")
            }
        }
        None => text.to_string(),
    };
    let text = strip_links(&text.chars().collect::<Vec<_>>());
    let text = strip_headings(&text);
    let text = strip_marks(&text);
    let text = squeeze_newlines(&text);
    pystr::strip(&text).to_string()
}

/// 画面に出す説明文（Python 版 dialogs.py の `_render_app`）。長ければ NOTES_LIMIT 文字で切って「…」、空ならタグ。
pub fn notes_shown(text: &str, tag: &str, lang: &str) -> String {
    let notes = notes_for(text, lang);
    if notes.chars().count() > NOTES_LIMIT {
        let mut cut: String = notes.chars().take(NOTES_LIMIT).collect();
        cut.push('…');
        cut
    } else if notes.is_empty() {
        tag.to_string()
    } else {
        notes
    }
}

/// `re.sub(r"\[([^\]]+)\]\([^)]*\)", r"\1", text)`: [名前](URL) を、名前だけにする。
fn strip_links(c: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(c.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] == '[' {
            // 「]」までの 1 文字以上、すぐ後ろに「(」、その後ろの最初の「)」まで
            let close = (i + 1..c.len()).find(|&k| c[k] == ']');
            if let Some(j) = close.filter(|&j| j > i + 1 && c.get(j + 1) == Some(&'('))
                && let Some(k) = (j + 2..c.len()).find(|&k| c[k] == ')')
            {
                out.extend_from_slice(&c[i + 1..j]);
                i = k + 1;
                continue;
            }
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// `re.sub(r"^#{1,6}\s*", "", text, flags=re.M)`: 行頭の「#」（6 つまで）と、続く空白（改行も含む）を消す。
fn strip_headings(c: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(c.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] == '#' && (i == 0 || c[i - 1] == '\n') {
            let mut j = i;
            while j < c.len() && j - i < 6 && c[j] == '#' {
                j += 1;
            }
            while j < c.len() && pystr::is_space(c[j]) {
                j += 1;
            }
            i = j;
            continue;
        }
        out.push(c[i]);
        i += 1;
    }
    out
}

/// `re.sub(r"(\*\*|`)", "", text)`: 「**」と「`」を消す。
fn strip_marks(c: &[char]) -> Vec<char> {
    let mut out = Vec::with_capacity(c.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] == '*' && c.get(i + 1) == Some(&'*') {
            i += 2;
        } else if c[i] == '`' {
            i += 1;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

/// `re.sub(r"\n{3,}", "\n\n", text)`。
fn squeeze_newlines(c: &[char]) -> String {
    let mut out = String::with_capacity(c.len());
    let mut i = 0;
    while i < c.len() {
        if c[i] == '\n' {
            let run = c[i..].iter().take_while(|&&x| x == '\n').count();
            out.push_str(if run >= 3 { "\n\n" } else { &"\n\n"[..run] });
            i += run;
        } else {
            out.push(c[i]);
            i += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_pick_the_language_and_drop_markdown() {
        let text = "## 日本語\n\n### 使い方\n\n**太字** と [README](https://x) を `code`\n\n\n\n終わり\n\n## English\n\n# Use\nok";
        assert_eq!(notes_for(text, "ja"), "使い方\n\n太字 と README を code\n\n終わり");
        assert_eq!(notes_for(text, "en"), "Use\nok");
        assert_eq!(notes_shown("", "v1.0.0", "ja"), "v1.0.0");
        let long = "あ".repeat(NOTES_LIMIT + 1);
        assert_eq!(notes_shown(&long, "v", "ja").chars().count(), NOTES_LIMIT + 1);
    }
}
