//! 版の比較（Python 版 `updater.is_newer`）。
//!
//! Python 版は `packaging.version.Version`（PEP 440。.venv の packaging 26.3）で読んで比べる。ここでは、その正規表現
//! （`\s*` ＋ `VERSION_PATTERN` ＋ `\s*` の完全一致。VERBOSE・IGNORECASE。所有的な量指定子つき）と、比較のキー
//! （`_cmpkey`）を、使う分だけ手で再現する。数は桁数の上限なく比べる（Python の int）。
//! 一致は `tests/golden.rs`（84 通りの版の、全部の組み合わせ）が確かめる。

use std::cmp::Ordering;

use snipsync_core::pystr::is_space;

/// 負でない整数（先頭の 0 を除いた 10 進の数字。0 は "0"）。桁数に上限が無い。
#[derive(Clone, Debug, PartialEq, Eq)]
struct Num(String);

impl Num {
    fn new(digits: &str) -> Self {
        let t = digits.trim_start_matches('0');
        Self(if t.is_empty() { "0".into() } else { t.into() })
    }

    fn zero() -> Self {
        Self("0".into())
    }

    fn is_zero(&self) -> bool {
        self.0 == "0"
    }
}

impl Ord for Num {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0.len().cmp(&other.0.len()).then_with(|| self.0.cmp(&other.0))
    }
}

impl PartialOrd for Num {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// ローカル版（`+` の後ろ）の 1 区切り。Python の比較のキーは、数を `(n, "")`、文字を `(-1, s)` にするので、
/// 文字は数より小さい。
#[derive(Clone, Debug, PartialEq, Eq)]
enum LocalSeg {
    Str(String),
    Int(Num),
}

impl Ord for LocalSeg {
    fn cmp(&self, other: &Self) -> Ordering {
        match (self, other) {
            (Self::Str(a), Self::Str(b)) => a.cmp(b),
            (Self::Int(a), Self::Int(b)) => a.cmp(b),
            (Self::Str(_), Self::Int(_)) => Ordering::Less,
            (Self::Int(_), Self::Str(_)) => Ordering::Greater,
        }
    }
}

impl PartialOrd for LocalSeg {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// 読んだ版（Python 版 `Version` の中身）。pre の種類は a=0・b=1・rc=2。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Version {
    epoch: Num,
    release: Vec<Num>,
    pre: Option<(u8, Num)>,
    post: Option<Num>,
    dev: Option<Num>,
    local: Option<Vec<LocalSeg>>,
}

impl Version {
    /// Python の `Version(text)`。読めなければ None（Python の InvalidVersion）。
    pub fn parse(text: &str) -> Option<Self> {
        Parser { c: text.chars().collect(), i: 0 }.version()
    }

    /// プレリリース（pre か dev がある）か。
    pub fn is_prerelease(&self) -> bool {
        self.pre.is_some() || self.dev.is_some()
    }

    /// Python の `_cmpkey`。
    fn key(&self) -> Key<'_> {
        let mut release = self.release.as_slice();
        while let [rest @ .., last] = release {
            if !last.is_zero() {
                break;
            }
            release = rest;
        }
        let (pre_rank, pre_n) = match (&self.pre, &self.post, &self.dev) {
            (None, None, Some(_)) => (-1, Num::zero()),
            (None, _, _) => (3, Num::zero()),
            (Some((kind, n)), _, _) => (i8::try_from(*kind).unwrap_or(0), n.clone()),
        };
        let (post_rank, post_n) = match &self.post {
            None => (0, Num::zero()),
            Some(n) => (1, n.clone()),
        };
        let (dev_rank, dev_n) = match &self.dev {
            None => (1, Num::zero()),
            Some(n) => (0, n.clone()),
        };
        Key {
            epoch: &self.epoch,
            release,
            suffix: (pre_rank, pre_n, post_rank, post_n, dev_rank, dev_n),
            local: self.local.as_deref(),
        }
    }
}

/// 比較のキー。項目の順に比べる（Python のタプルの比較）。ローカル版が無いものは、あるものより小さい。
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Key<'a> {
    epoch: &'a Num,
    release: &'a [Num],
    suffix: (i8, Num, u8, Num, u8, Num),
    local: Option<&'a [LocalSeg]>,
}

impl PartialOrd for Version {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Version {
    fn cmp(&self, other: &Self) -> Ordering {
        self.key().cmp(&other.key())
    }
}

/// remote が local より新しい正式版なら true。読めない版は false（更新を促さない側に倒す）。
/// Python 版と同じく、どちらも先頭の「v」を（いくつでも）外してから読む。
pub fn is_newer(remote: &str, local: &str) -> bool {
    match (
        Version::parse(remote.trim_start_matches('v')),
        Version::parse(local.trim_start_matches('v')),
    ) {
        (Some(r), Some(l)) => !r.is_prerelease() && r > l,
        _ => false,
    }
}

/// 正規表現の代わりの、前から読むだけの読み取り。Python の正規表現は、区切り（`[._-]?+`）と各部分の
/// グループが所有的（読んだら戻さない）なので、前から貪欲に読み、部分が成り立たなければ、その部分の頭に戻す。
struct Parser {
    c: Vec<char>,
    i: usize,
}

impl Parser {
    fn peek(&self) -> Option<char> {
        self.c.get(self.i).copied()
    }

    fn digits(&mut self) -> Option<String> {
        let start = self.i;
        while self.peek().is_some_and(|c| c.is_ascii_digit()) {
            self.i += 1;
        }
        (self.i > start).then(|| self.c[start..self.i].iter().collect())
    }

    fn sep(&mut self) {
        if matches!(self.peek(), Some('.' | '_' | '-')) {
            self.i += 1;
        }
    }

    /// 英字の綴り（大文字・小文字を区別しない。ASCII だけ）。合えば進めて true。
    fn word(&mut self, w: &str) -> bool {
        let n = w.chars().count();
        let ok = self.c.len() >= self.i + n
            && self.c[self.i..self.i + n]
                .iter()
                .zip(w.chars())
                .all(|(a, b)| a.eq_ignore_ascii_case(&b));
        if ok {
            self.i += n;
        }
        ok
    }

    fn version(&mut self) -> Option<Version> {
        while self.peek().is_some_and(is_space) {
            self.i += 1;
        }
        if matches!(self.peek(), Some('v' | 'V')) {
            self.i += 1;
        }
        // epoch: 数字と「!」
        let save = self.i;
        let epoch = match self.digits() {
            Some(d) if self.peek() == Some('!') => {
                self.i += 1;
                Num::new(&d)
            }
            _ => {
                self.i = save;
                Num::zero()
            }
        };
        let mut release = vec![Num::new(&self.digits()?)];
        while self.peek() == Some('.') && self.c.get(self.i + 1).is_some_and(char::is_ascii_digit) {
            self.i += 1;
            release.push(Num::new(&self.digits()?));
        }
        let pre = self.pre();
        let post = self.post();
        let dev = self.dev();
        let local = self.local();
        while self.peek().is_some_and(is_space) {
            self.i += 1;
        }
        (self.i == self.c.len()).then_some(Version { epoch, release, pre, post, dev, local })
    }

    /// `[._-]?+ (alpha|a|beta|b|preview|pre|c|rc) [._-]?+ ([0-9]+)?`（綴りは、この順に試す）。
    fn pre(&mut self) -> Option<(u8, Num)> {
        let save = self.i;
        self.sep();
        let kinds = [
            ("alpha", 0),
            ("a", 0),
            ("beta", 1),
            ("b", 1),
            ("preview", 2),
            ("pre", 2),
            ("c", 2),
            ("rc", 2),
        ];
        let Some(kind) = kinds.iter().find_map(|(w, k)| self.word(w).then_some(*k)) else {
            self.i = save;
            return None;
        };
        self.sep();
        Some((kind, self.digits().map_or_else(Num::zero, |d| Num::new(&d))))
    }

    /// `-([0-9]+)` か `[._-]? (post|rev|r) [._-]? ([0-9]+)?`。
    fn post(&mut self) -> Option<Num> {
        let save = self.i;
        if self.peek() == Some('-') {
            self.i += 1;
            if let Some(d) = self.digits() {
                return Some(Num::new(&d));
            }
            self.i = save;
        }
        self.sep();
        if !["post", "rev", "r"].iter().any(|w| self.word(w)) {
            self.i = save;
            return None;
        }
        self.sep();
        Some(self.digits().map_or_else(Num::zero, |d| Num::new(&d)))
    }

    /// `[._-]?+ dev [._-]?+ ([0-9]+)?`。
    fn dev(&mut self) -> Option<Num> {
        let save = self.i;
        self.sep();
        if !self.word("dev") {
            self.i = save;
            return None;
        }
        self.sep();
        Some(self.digits().map_or_else(Num::zero, |d| Num::new(&d)))
    }

    /// `\+ [a-z0-9]+ ([._-][a-z0-9]+)*`（ASCII。大文字も可）。区切りごとに、数字だけなら数、ほかは小文字の文字。
    fn local(&mut self) -> Option<Vec<LocalSeg>> {
        if self.peek() != Some('+') {
            return None;
        }
        let alnum = |c: Option<&char>| c.is_some_and(char::is_ascii_alphanumeric);
        if !alnum(self.c.get(self.i + 1)) {
            return None;
        }
        self.i += 1;
        let mut segs = Vec::new();
        loop {
            let start = self.i;
            while alnum(self.c.get(self.i)) {
                self.i += 1;
            }
            let part: String = self.c[start..self.i].iter().collect();
            segs.push(if part.bytes().all(|b| b.is_ascii_digit()) {
                LocalSeg::Int(Num::new(&part))
            } else {
                LocalSeg::Str(part.to_ascii_lowercase())
            });
            if matches!(self.peek(), Some('.' | '_' | '-')) && alnum(self.c.get(self.i + 1)) {
                self.i += 1;
            } else {
                return Some(segs);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordering_follows_pep_440() {
        let order = [
            "1.0.dev1",
            "1.0a1.dev1",
            "1.0a1",
            "1.0b2",
            "1.0rc1",
            "1.0",
            "1.0+abc",
            "1.0+1",
            "1.0.post1.dev1",
            "1.0.post1",
            "1.1",
            "1!0.1",
        ];
        for w in order.windows(2) {
            let (a, b) = (Version::parse(w[0]).unwrap(), Version::parse(w[1]).unwrap());
            assert!(a < b, "{} < {}", w[0], w[1]);
        }
        assert_eq!(
            Version::parse("1.0.0").unwrap().cmp(&Version::parse("1").unwrap()),
            Ordering::Equal
        );
    }

    #[test]
    fn newer_only_for_final_releases() {
        assert!(is_newer("v0.4.0", "0.3.0"));
        assert!(!is_newer("0.4.0rc1", "0.3.0"));
        assert!(!is_newer("0.3.0", "0.3.0"));
        assert!(!is_newer("abc", "0.3.0"));
        assert!(is_newer("99999999999999999999.0", "99999999999999999998.9"));
    }
}
