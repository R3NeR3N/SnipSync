//! GitHub の「最新リリース」の読み取り（Python 版 `parse_release`・`_clean_digest`・`_check_asset_url`・`fetch_latest`）。
//!
//! 返事は Python の `json.loads` と同じに読む（snipsync-core の pyjson。NaN・桁の多い整数・同じキーの 2 度目も同じ）。
//! 取得先の URL は、Python の `urllib.parse.urlparse`（3.13）と同じに分けて確かめる。

use std::sync::Arc;
use std::time::Duration;

use snipsync_core::pystr;
use snipsync_core::session::pyjson::{self, Dict, Value, py_str};
use unicode_normalization::UnicodeNormalization;

use crate::{API_TIMEOUT, API_URL, REPO, UpdateError, installer_name};

/// 最新の正式版（Python 版 `Release`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Release {
    /// "0.3.0"（先頭の v は付けない）
    pub version: String,
    /// "v0.3.0"
    pub tag: String,
    pub notes: String,
    /// リリースのページ
    pub page_url: String,
    /// 更新に使う配布物（その版の NSIS のインストーラー）の取得先（無ければ None）
    pub asset_url: Option<String>,
    pub size: i64,
    /// 取得したファイルを照合する値（無ければ None = 自動では入れ替えない）
    pub sha256: Option<String>,
}

/// `parse_release` の失敗。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseError {
    /// 辞書でない・tag_name が無い（Python 版の UpdateError「unexpected response from GitHub」）。
    Unexpected,
    /// 形が崩れている（Python 版では UpdateError 以外の例外。fetch_latest が UpdateError に包む）。
    Malformed(String),
}

impl ReleaseError {
    /// fetch_latest が利用者に見せる文。
    pub fn message(&self) -> String {
        match self {
            Self::Unexpected => "unexpected response from GitHub".into(),
            Self::Malformed(m) => m.clone(),
        }
    }
}

/// GitHub の asset の `digest`（"sha256:<64 桁の 16 進>"）から、16 進の小文字を取り出す。形が違えば None。
pub fn clean_digest(value: Option<&Value>) -> Option<String> {
    let Some(Value::Str(s)) = value else { return None };
    let hexa = s.strip_prefix("sha256:")?.to_lowercase();
    (hexa.chars().count() == 64 && hexa.chars().all(|c| matches!(c, '0'..='9' | 'a'..='f')))
        .then_some(hexa)
}

/// 取得先の確認の失敗。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UrlError {
    /// https・github.com・このリポジトリのリリースの置き場、のどれかでない（Python 版の UpdateError の文）。
    Unexpected(String),
    /// URL として分けられない（Python 版の urlparse が出す ValueError）。
    Malformed,
}

/// 取得先が `https://github.com/<REPO>/releases/download/` の下か。
pub fn check_asset_url(url: &str) -> Result<(), UrlError> {
    let u = urlsplit(url).ok_or(UrlError::Malformed)?;
    let prefix = format!("/{REPO}/releases/download/");
    if u.scheme != "https"
        || hostname(&u.netloc).as_deref() != Some("github.com")
        || !u.path.starts_with(&prefix)
    {
        return Err(UrlError::Unexpected(format!("unexpected download address: {url}")));
    }
    Ok(())
}

struct Split {
    scheme: String,
    netloc: String,
    path: String,
}

/// Python 3.13 の `urlparse(url)` のうち、scheme・netloc・path（params を除く）。ValueError になるものは None。
fn urlsplit(url: &str) -> Option<Split> {
    // 先頭の C0 制御文字と空白を除き、タブ・改行はどこにあっても消す（WHATWG）
    let mut rest: String = url
        .trim_start_matches(|c: char| c <= ' ')
        .chars()
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let mut scheme = String::new();
    if let Some(i) = rest.find(':') {
        let first_alpha = rest.chars().next().is_some_and(|c| c.is_ascii_alphabetic());
        if i > 0
            && first_alpha
            && rest[..i].chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
        {
            scheme = rest[..i].to_ascii_lowercase();
            rest = rest[i + 1..].to_string();
        }
    }
    let mut netloc = String::new();
    if let Some(after) = rest.strip_prefix("//") {
        let end = after.find(['/', '?', '#']).unwrap_or(after.len());
        netloc = after[..end].to_string();
        rest = after[end..].to_string();
        let (open, close) = (netloc.contains('['), netloc.contains(']'));
        if open != close {
            return None;
        }
        if open {
            check_bracketed_netloc(&netloc)?;
        }
    }
    if let Some(i) = rest.find('#') {
        rest.truncate(i);
    }
    if let Some(i) = rest.find('?') {
        rest.truncate(i);
    }
    check_netloc(&netloc)?;
    // urlparse は、https などで、最後の「/」より後ろの「;」から先を params として外す
    const USES_PARAMS: [&str; 16] = [
        "", "ftp", "hdl", "prospero", "http", "imap", "https", "shttp", "rtsp", "rtsps", "rtspu",
        "sip", "sips", "mms", "sftp", "tel",
    ];
    if USES_PARAMS.contains(&scheme.as_str()) && rest.contains(';') {
        let cut = match rest.rfind('/') {
            Some(slash) => rest[slash..].find(';').map(|j| slash + j),
            None => rest.find(';'),
        };
        if let Some(i) = cut {
            rest.truncate(i);
        }
    }
    Some(Split { scheme, netloc, path: rest })
}

/// Python の `_check_bracketed_netloc`。
fn check_bracketed_netloc(netloc: &str) -> Option<()> {
    let hostport = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = match hostport.split_once('[') {
        Some((before, bracketed)) => {
            if !before.is_empty() {
                return None;
            }
            let (host, port) = bracketed.split_once(']').unwrap_or((bracketed, ""));
            if !port.is_empty() && !port.starts_with(':') {
                return None;
            }
            host
        }
        None => hostport.split_once(':').map_or(hostport, |(h, _)| h),
    };
    check_bracketed_host(host)
}

/// Python の `_check_bracketed_host`: IPvFuture（`v<16 進>.<何か>`）か、IPv6 のアドレス（IPv4 は不可）。
fn check_bracketed_host(host: &str) -> Option<()> {
    if let Some(rest) = host.strip_prefix('v') {
        let hex = rest.chars().take_while(char::is_ascii_hexdigit).count();
        let tail = &rest[hex..];
        return (hex > 0 && tail.starts_with('.') && tail.len() > 1 && !tail.contains('\n'))
            .then_some(());
    }
    if host.parse::<std::net::Ipv4Addr>().is_ok() {
        return None;
    }
    // Python の IPv6Address は「%」の後ろをスコープ（空でなく、「%」を含まない）として受け付ける
    let addr = match host.split_once('%') {
        Some((a, scope)) if !scope.is_empty() && !scope.contains('%') => a,
        Some(_) => return None,
        None => host,
    };
    addr.parse::<std::net::Ipv6Addr>().ok().map(|_| ())
}

/// Python の `_checknetloc`: NFKC で「/?#@:」が現れる文字（例: U+2100「℀」→「a/c」）を断る。
fn check_netloc(netloc: &str) -> Option<()> {
    if netloc.is_empty() || netloc.is_ascii() {
        return Some(());
    }
    let n: String = netloc.chars().filter(|c| !matches!(c, '@' | ':' | '#' | '?')).collect();
    let normalized: String = n.nfkc().collect();
    if n == normalized || !normalized.contains(['/', '?', '#', '@', ':']) { Some(()) } else { None }
}

/// Python の `SplitResult.hostname`（小文字。空なら None）。
fn hostname(netloc: &str) -> Option<String> {
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = match hostinfo.split_once('[') {
        Some((_, bracketed)) => bracketed.split_once(']').map_or(bracketed, |(h, _)| h),
        None => hostinfo.split_once(':').map_or(hostinfo, |(h, _)| h),
    };
    if host.is_empty() {
        return None;
    }
    // スコープ（「%」の後ろ）は小文字にしない
    Some(match host.split_once('%') {
        Some((h, zone)) => format!("{}%{zone}", h.to_lowercase()),
        None => host.to_lowercase(),
    })
}

/// Python の `int(value)`（`int(x or 0)` の x）。数・真偽・文字列（前後の空白・符号・「_」・全角の数字）を読む。
fn py_int(value: Option<&Value>) -> Result<i64, ReleaseError> {
    let bad = |m: &str| ReleaseError::Malformed(m.into());
    let Some(v) = value.filter(|v| v.truthy()) else { return Ok(0) };
    match v {
        Value::Bool(_) => Ok(1), // 真のときだけ、ここに来る
        Value::Int(i) => i.as_str().parse().map_err(|_| bad("size is too large")),
        Value::Float(f) if f.is_finite() => {
            let t = f.trunc();
            if t.abs() < 9.2e18 { Ok(t as i64) } else { Err(bad("size is too large")) }
        }
        Value::Float(_) => Err(bad("cannot convert float NaN or infinity to integer")),
        Value::Str(s) => pystr::parse_int(s)
            .and_then(|n| i64::try_from(n).ok())
            .ok_or_else(|| bad(&format!("invalid literal for int() with base 10: {s:?}"))),
        Value::List(_) | Value::Dict(_) | Value::Null => {
            Err(bad("int() argument must be a string or a number"))
        }
    }
}

/// assets の中の、名前が name の最初のもの。Python 版は、見つかるまでの要素の `.get` で、
/// 辞書でない要素があれば例外になる（見つかった後ろの要素は見ない）。
fn find_asset<'a>(assets: Option<&'a Value>, name: &str) -> Result<Option<&'a Dict>, ReleaseError> {
    let Some(v) = assets.filter(|v| v.truthy()) else { return Ok(None) };
    let Value::List(items) = v else {
        return Err(ReleaseError::Malformed("assets is not a list".into()));
    };
    for a in items {
        let Value::Dict(d) = a else {
            return Err(ReleaseError::Malformed("an asset is not an object".into()));
        };
        if matches!(d.get("name"), Some(Value::Str(n)) if n == name) {
            return Ok(Some(d));
        }
    }
    Ok(None)
}

/// GitHub の「最新リリース」の JSON（json.loads のあと）から Release を作る。更新に使う asset は、その版の
/// NSIS のインストーラー（[`installer_name`]。例 `SnipSync_0.3.1_x64-setup.exe`）だけ。
///
/// Python 版と違う所:
/// - Python 版は `SnipSync.exe`（PyInstaller の単一 exe）を選ぶ。名前が重ならないので、Rust 版が Python 版の exe を
///   拾うことも、Python 版が Rust 版のインストーラーを拾うこともない。
/// - asset の `browser_download_url` が文字列でも null でもないとき、Python 版はその値をそのまま持ち（入れ替えの
///   ときに例外で止まる）、こちらは None（取得先なし = ページを案内する）にする。GitHub の API では常に文字列。
pub fn parse_release(data: &Value) -> Result<Release, ReleaseError> {
    parse_release_with(data, &installer_name)
}

/// [`parse_release`] の、asset の名前の決め方（版 → 名前）を渡せる形。正解データとの照合は、Python 版の
/// 名前（`SnipSync.exe`）を渡して、選び方のほかが Python 版と同じであることを確かめる。
pub fn parse_release_with(
    data: &Value,
    asset_name: &dyn Fn(&str) -> String,
) -> Result<Release, ReleaseError> {
    let Value::Dict(d) = data else { return Err(ReleaseError::Unexpected) };
    let Some(tag) = d.get("tag_name").filter(|v| v.truthy()) else {
        return Err(ReleaseError::Unexpected);
    };
    let tag = py_str(tag);
    let version = tag.trim_start_matches('v').to_string();
    let asset = find_asset(d.get("assets"), &asset_name(&version))?;
    let text_or =
        |key: &str, default: String| d.get(key).filter(|v| v.truthy()).map_or(default, py_str);
    Ok(Release {
        version,
        notes: text_or("body", String::new()),
        page_url: text_or("html_url", format!("https://github.com/{REPO}/releases/latest")),
        asset_url: match asset.and_then(|a| a.get("browser_download_url")) {
            Some(Value::Str(s)) => Some(s.clone()),
            _ => None,
        },
        size: match asset {
            Some(a) => py_int(a.get("size"))?,
            None => 0,
        },
        sha256: asset.and_then(|a| clean_digest(a.get("digest"))),
        tag,
    })
}

/// 返事の本文（JSON の文字列）から Release を作る（Python 版 fetch_latest の `json.loads` → `parse_release`）。
pub fn release_from_json(text: &str) -> Result<Release, ReleaseError> {
    release_from_json_with(text, &installer_name)
}

/// [`release_from_json`] の、asset の名前の決め方を渡せる形（[`parse_release_with`]）。
pub fn release_from_json_with(
    text: &str,
    asset_name: &dyn Fn(&str) -> String,
) -> Result<Release, ReleaseError> {
    let value = pyjson::loads(text).map_err(|e| ReleaseError::Malformed(format!("{e:?}")))?;
    parse_release_with(&value, asset_name)
}

/// 通信の設定。https_only は本番で true（リダイレクト先が http でも断る）。試験用の手元のサーバーだけ false。
// rustls 0.23.48 は ring を非推奨にした（耐量子の鍵交換が無い）。snipsync-autoeditor の aebin.rs と同じ理由で ring のまま使う。
// 取得した exe は SHA-256 で確かめるので、通信路の将来の解読は改ざんにつながらない。
#[allow(deprecated)]
pub(crate) fn agent(https_only: bool, timeout: Duration) -> ureq::Agent {
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(crypto)
        .build();
    ureq::Agent::config_builder()
        .https_only(https_only)
        .timeout_connect(Some(timeout))
        .timeout_recv_response(Some(timeout))
        .timeout_per_read(Some(timeout))
        .tls_config(tls)
        .build()
        .new_agent()
}

/// 最新の正式版を GitHub から 1 回読む（Python 版 `fetch_latest`）。プレリリースは、GitHub の「最新」に含まれない。
/// 通信できなければ UpdateError。version は User-Agent に入れる、いまの版。
pub fn fetch_latest(version: &str) -> Result<Release, UpdateError> {
    fetch_from(API_URL, version, true)
}

pub(crate) fn fetch_from(
    url: &str,
    version: &str,
    https_only: bool,
) -> Result<Release, UpdateError> {
    let fail = |m: String| UpdateError::Failed(m);
    let resp = agent(https_only, Duration::from_secs(API_TIMEOUT))
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", crate::user_agent(version))
        .call()
        .map_err(|e| fail(e.to_string()))?;
    // Python は本文を UTF-8 として読む（壊れていれば UnicodeDecodeError → UpdateError）
    let bytes = resp
        .into_body()
        .with_config()
        .limit(16 << 20)
        .read_to_vec()
        .map_err(|e| fail(e.to_string()))?;
    let text = String::from_utf8(bytes).map_err(|e| fail(e.to_string()))?;
    release_from_json(&text).map_err(|e| fail(e.message()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    /// 受けた接続ごとに、順に responses を 1 つずつ返して閉じる。受けた要求の頭（ヘッダーまで）を返す受け口も返す。
    fn serve(responses: Vec<Vec<u8>>) -> (String, std::sync::mpsc::Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for resp in responses {
                let (mut stream, _) = listener.accept().unwrap();
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                }
                let _ = tx.send(String::from_utf8_lossy(&req).into_owned());
                let _ = stream.write_all(&resp);
            }
        });
        (base, rx)
    }

    fn json_response(status: &str, body: &[u8]) -> Vec<u8> {
        let mut r = format!(
            "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        r.extend_from_slice(body);
        r
    }

    const SAMPLE: &str = include_str!("../../../golden/updater_release_sample.json");

    #[test]
    fn fetch_reads_the_real_shape_and_sends_the_headers() {
        let (base, rx) = serve(vec![json_response("200 OK", SAMPLE.as_bytes())]);
        let r = fetch_from(&format!("{base}/repos/x/releases/latest"), "0.3.0", false).unwrap();
        assert_eq!(r.version, "0.2.0");
        assert_eq!(r.tag, "v0.2.0");
        // v0.2.0 は Python 版（SnipSync.exe だけ）。Rust 版のインストーラーが無いので、取得先を作らない
        assert_eq!((r.asset_url, r.size, r.sha256), (None, 0, None));
        let req = rx.recv().unwrap().to_ascii_lowercase();
        assert!(req.contains("accept: application/vnd.github+json"), "{req}");
        assert!(req.contains("user-agent: snipsync/0.3.0"), "{req}");
    }

    fn release_json(tag: &str, names: &[&str]) -> String {
        let assets: Vec<String> = names
            .iter()
            .enumerate()
            .map(|(i, n)| {
                format!(
                    r#"{{"name": "{n}", "size": {size}, "digest": "sha256:{hex}", "browser_download_url": "https://github.com/R3NeR3N/SnipSync/releases/download/{tag}/{n}"}}"#,
                    size = 100 + i,
                    hex = format!("{i:x}").repeat(64),
                )
            })
            .collect();
        format!(r#"{{"tag_name": "{tag}", "assets": [{}]}}"#, assets.join(", "))
    }

    #[test]
    fn the_installer_of_that_version_is_the_only_asset_used() {
        let setup = "SnipSync_0.3.1_x64-setup.exe";
        let text = release_json(
            "v0.3.1",
            &["SnipSync.exe", "SnipSync_0.3.1_x64-portable.zip", setup, "SHA256SUMS.txt"],
        );
        let r = release_from_json(&text).unwrap();
        assert_eq!(
            r.asset_url.as_deref(),
            Some(
                "https://github.com/R3NeR3N/SnipSync/releases/download/v0.3.1/SnipSync_0.3.1_x64-setup.exe"
            )
        );
        assert_eq!((r.size, r.sha256), (102, Some("2".repeat(64))));
        // 別の版のインストーラー・Python 版の exe・持ち運び版の zip だけなら、取得先なし（ページを案内する）
        for names in [
            &["SnipSync_0.3.0_x64-setup.exe"][..],
            &["SnipSync.exe"],
            &["SnipSync_0.3.1_x64-portable.zip"],
            &["snipsync_0.3.1_x64-setup.exe"],
            &[],
        ] {
            let r = release_from_json(&release_json("v0.3.1", names)).unwrap();
            assert_eq!((&r.asset_url, r.size, &r.sha256), (&None, 0, &None), "{names:?}");
        }
        assert_eq!(crate::installer_name("0.3.1"), setup);
    }

    #[test]
    fn fetch_failures_become_update_errors() {
        let (base, _rx) = serve(vec![
            json_response("403 Forbidden", b"{\"message\": \"API rate limit exceeded\"}"),
            json_response("200 OK", b"{not json"),
            json_response("200 OK", b"{\"name\": \"no tag\"}"),
            json_response("200 OK", b"{\"tag_name\": \"v1\", \"x\": \"\xff\"}"),
        ]);
        let url = format!("{base}/latest");
        let err = |e: UpdateError| match e {
            UpdateError::Failed(m) => m,
            UpdateError::Cancelled => panic!("止めていない"),
        };
        assert!(err(fetch_from(&url, "0.3.0", false).unwrap_err()).contains("403"));
        assert!(!err(fetch_from(&url, "0.3.0", false).unwrap_err()).is_empty());
        assert_eq!(
            err(fetch_from(&url, "0.3.0", false).unwrap_err()),
            "unexpected response from GitHub"
        );
        assert!(!err(fetch_from(&url, "0.3.0", false).unwrap_err()).is_empty());
    }

    #[test]
    fn plain_http_is_refused_in_production() {
        let (base, _rx) = serve(vec![]);
        assert!(matches!(fetch_from(&base, "0.3.0", true), Err(UpdateError::Failed(_))));
    }

    /// 本物の api.github.com に 1 回だけ問い合わせる（読み取りのみ・認証なし）。
    /// `cargo test -p snipsync-updater real_fetch_latest -- --ignored --nocapture`
    #[test]
    #[ignore = "本物の GitHub につなぐ"]
    fn real_fetch_latest() {
        let r = fetch_latest("0.3.0").unwrap();
        println!("{r:#?}");
        assert!(!r.version.is_empty());
    }
}
