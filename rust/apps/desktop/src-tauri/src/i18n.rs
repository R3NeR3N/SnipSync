//! Rust の側で組み立てる文言（処理の流れのログ）。画面の文言ファイル（`../src/i18n/ja.json`・`en.json`）を
//! そのまま埋め込み、画面の側（`src/i18n/index.ts` の `t`・`format`）と同じ規則で組み立てる。
//!
//! 処理は別のスレッドで走り、文言をその場で返す必要がある（`Callbacks::tr`）ので、画面へ問い合わせずにここで作る。

use std::collections::HashMap;
use std::sync::OnceLock;

use snipsync_pipeline::TrArg;

static JA: &str = include_str!("../../src/i18n/ja.json");
static EN: &str = include_str!("../../src/i18n/en.json");

type Table = HashMap<String, String>;

/// 文字列の値だけを取り出す（選択肢の一覧は、処理のログでは使わない）。
fn parse(raw: &str) -> Table {
    let value: serde_json::Value = serde_json::from_str(raw).expect("文言ファイルは JSON");
    value
        .as_object()
        .expect("文言ファイルはオブジェクト")
        .iter()
        .filter_map(|(k, v)| v.as_str().map(|s| (k.clone(), s.to_owned())))
        .collect()
}

fn table(lang: &str) -> &'static Table {
    static TABLES: OnceLock<(Table, Table)> = OnceLock::new();
    let (ja, en) = TABLES.get_or_init(|| (parse(JA), parse(EN)));
    if lang == "en" { en } else { ja }
}

/// lang の文言。args があれば書式に当てはめる（無ければそのまま。Python 版の `tr` と同じ）。無いキーは、キーをそのまま返す。
pub fn t(lang: &str, key: &str, args: &[TrArg]) -> String {
    let Some(s) = table(lang).get(key).or_else(|| table("ja").get(key)) else {
        return key.to_owned();
    };
    if args.is_empty() { s.clone() } else { format(s, args) }
}

/// Python の `str.format` のうち、文言で使う形だけ: `{}`（順に）・`{0}`（番号）・`{:.Nf}`（小数 N 桁）・`{{` `}}`。
/// 引数が足りないときは、その部分をそのまま残す（処理のスレッドを止めない）。
pub fn format(template: &str, args: &[TrArg]) -> String {
    let mut out = String::with_capacity(template.len() + 16);
    let mut auto = 0;
    let mut rest = template;
    while let Some(i) = rest.find(['{', '}']) {
        out.push_str(&rest[..i]);
        let tail = &rest[i..];
        if let Some(after) = tail.strip_prefix("{{") {
            out.push('{');
            rest = after;
            continue;
        }
        if let Some(after) = tail.strip_prefix("}}").or_else(|| tail.strip_prefix('}')) {
            out.push('}');
            rest = after;
            continue;
        }
        let Some(end) = tail.find('}') else {
            out.push_str(tail);
            return out;
        };
        let field = &tail[1..end];
        let (index, spec) = field.split_once(':').unwrap_or((field, ""));
        let digits = spec
            .strip_prefix('.')
            .and_then(|d| d.strip_suffix('f'))
            .and_then(|d| d.parse::<usize>().ok());
        let position = if index.is_empty() {
            auto += 1;
            auto - 1
        } else {
            index.parse().unwrap_or(usize::MAX)
        };
        match args.get(position) {
            Some(arg) => out.push_str(&render(arg, digits)),
            None => out.push_str(&tail[..=end]),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    out
}

/// 引数 1 つ。`{:.Nf}` は小数 N 桁（Rust の書式は、Python と同じく、2 進の値をそのまま丸める）。
fn render(arg: &TrArg, digits: Option<usize>) -> String {
    match (arg, digits) {
        (TrArg::Float(x), Some(n)) => format!("{x:.n$}"),
        (TrArg::Int(i), Some(n)) => format!("{:.n$}", *i as f64),
        _ => arg.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(x: f64) -> TrArg {
        TrArg::Float(x)
    }

    #[test]
    fn format_matches_python_str_format() {
        // 期待値は src/i18n/i18n.test.ts と同じ（Python 3 で "...".format(...) を評価したもの）
        assert_eq!(format("{:.0f}% / {}", &[f(12.5), TrArg::Int(3)]), "12% / 3");
        assert_eq!(format("{:.0f}", &[f(13.5)]), "14");
        assert_eq!(format("{:.1f}", &[f(0.25)]), "0.2");
        assert_eq!(format("{:.2f}", &[f(2.675)]), "2.67");
        assert_eq!(format("{:.3f}", &[f(1.0005)]), "1.000");
        assert_eq!(format("{{x}} {0} {0}", &["a".into()]), "{x} a a");
        assert_eq!(format("{} {}", &["1.5".into(), "b".into()]), "1.5 b");
        // 浮動小数を {} に入れると、Python の repr（2.0 は "2.0"）
        assert_eq!(format("{}", &[f(2.0)]), "2.0");
    }

    #[test]
    fn missing_args_keep_the_placeholder() {
        assert_eq!(format("{} {}", &["a".into()]), "a {}");
    }

    #[test]
    fn looks_up_both_languages_and_falls_back_to_the_key() {
        assert_eq!(t("ja", "log_start", &[]), "処理を開始します");
        assert_ne!(t("en", "log_start", &[]), t("ja", "log_start", &[]));
        assert_eq!(
            t("ja", "log_batch_item", &[TrArg::Int(1), TrArg::Int(3), "a.mp4".into()]),
            "[1/3] a.mp4"
        );
        assert_eq!(t("ja", "no_such_key", &[]), "no_such_key");
    }
}
