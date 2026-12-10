//! 日本語・中国語の文節区切り（BudouX）。Python 版が使う PyPI の `budoux` 0.9.3 の `Parser.parse` の移植。
//!
//! モデル（`models/budoux/*.json`、Apache-2.0、Copyright 2021 Google LLC）は、Python 版と同じものを同梱する。
//! crates.io の移植（budouy 0.2.2 など）は、同梱の日本語モデルが Python 版と違い、区切りが変わるので使わない。
//!
//! 推論は、文字の前後の 1〜3 文字の並びごとの重みを足すだけ。足した値が、全部の重みの合計の半分を超えたら、
//! その文字の前で区切る。

use std::collections::HashMap;
use std::sync::LazyLock;

/// BudouX のモデルがある言語。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ja,
    ZhHans,
    ZhHant,
}

impl Lang {
    /// Python 版の言語コード（"ja" / "zh-hans" / "zh-hant"）。
    pub fn code(self) -> &'static str {
        match self {
            Self::Ja => "ja",
            Self::ZhHans => "zh-hans",
            Self::ZhHant => "zh-hant",
        }
    }
}

/// 重みの組の名前。U は 1 文字、B は 2 文字、T は 3 文字の並び。
const GROUPS: [&str; 13] =
    ["UW1", "UW2", "UW3", "UW4", "UW5", "UW6", "BW1", "BW2", "BW3", "TW1", "TW2", "TW3", "TW4"];

struct Model {
    /// GROUPS の順の、並び → 重み。
    groups: Vec<HashMap<String, i64>>,
    /// 全部の重みの合計（Python 版の `_base_score` の -2 倍）。
    total: i64,
}

impl Model {
    fn from_json(text: &str) -> Self {
        let mut raw: HashMap<String, HashMap<String, i64>> =
            serde_json::from_str(text).expect("同梱の BudouX モデルが読めない");
        let total = raw.values().flat_map(HashMap::values).sum();
        let groups = GROUPS.iter().map(|g| raw.remove(*g).unwrap_or_default()).collect();
        Self { groups, total }
    }
}

static JA: LazyLock<Model> =
    LazyLock::new(|| Model::from_json(include_str!("../models/budoux/ja.json")));
static ZH_HANS: LazyLock<Model> =
    LazyLock::new(|| Model::from_json(include_str!("../models/budoux/zh-hans.json")));
static ZH_HANT: LazyLock<Model> =
    LazyLock::new(|| Model::from_json(include_str!("../models/budoux/zh-hant.json")));

/// 文を文節に分ける。つなげると元の文に戻る。空の文は空。
pub fn parse(sentence: &str, lang: Lang) -> Vec<&str> {
    let model: &Model = match lang {
        Lang::Ja => &JA,
        Lang::ZhHans => &ZH_HANS,
        Lang::ZhHant => &ZH_HANT,
    };
    // pos[k] は k 文字目の、バイトの位置（最後に、文の長さを足す）
    let mut pos: Vec<usize> = sentence.char_indices().map(|(b, _)| b).collect();
    let n = pos.len();
    if n == 0 {
        return Vec::new();
    }
    pos.push(sentence.len());
    let sub = |a: usize, b: usize| &sentence[pos[a]..pos[b]];
    let w = |g: usize, key: &str| model.groups[g].get(key).copied().unwrap_or(0);

    let mut out = Vec::new();
    let mut start = 0;
    for i in 1..n {
        let mut score = 0;
        if i > 2 {
            score += w(0, sub(i - 3, i - 2));
        }
        if i > 1 {
            score += w(1, sub(i - 2, i - 1));
        }
        score += w(2, sub(i - 1, i));
        score += w(3, sub(i, i + 1));
        if i + 1 < n {
            score += w(4, sub(i + 1, i + 2));
        }
        if i + 2 < n {
            score += w(5, sub(i + 2, i + 3));
        }
        if i > 1 {
            score += w(6, sub(i - 2, i));
        }
        score += w(7, sub(i - 1, i + 1));
        if i + 1 < n {
            score += w(8, sub(i, i + 2));
        }
        if i > 2 {
            score += w(9, sub(i - 3, i));
        }
        if i > 1 {
            score += w(10, sub(i - 2, i + 1));
        }
        if i + 1 < n {
            score += w(11, sub(i - 1, i + 2));
        }
        if i + 2 < n {
            score += w(12, sub(i, i + 3));
        }
        // Python 版の「-合計/2 + score > 0」を、2 倍して整数のまま比べる（値はどれも整数なので、同じ結果）
        if 2 * score > model.total {
            out.push(sub(start, i));
            start = i;
        }
    }
    out.push(sub(start, n));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn japanese_splits_into_phrases() {
        assert_eq!(parse("今日は天気です。", Lang::Ja), ["今日は", "天気です。"]);
        assert!(parse("", Lang::Ja).is_empty());
    }
}
