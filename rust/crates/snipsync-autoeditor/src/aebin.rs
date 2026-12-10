//! auto-editor のバイナリの取得と検証（Python 版 `core/aebin.py`）。
//!
//! PyPI の auto-editor は 29.3.1 で止まっていて、31.x は GitHub Releases のバイナリでしか手に入らない。
//! 動作を確かめた版（[`AE_VERSION`]）に固定し、SHA-256 を照合してから使う。
//! - 配布版: アプリの exe の横に同梱する（[`bundled_path`]）。
//! - それ以外: 初回だけ `%APPDATA%/SnipSync/bin` に取得して使い回す（Python 版と同じ置き場・同じ名前）。
//!
//! ライセンスの注意（31.4.0 以降の公式仕様）: キー無しでも、単一入力のタイムライン出力は制限なし。
//! 書き出し（レンダリング）は 3200x1800 を超えると縮小される。複数入力の結合はキーが要る。

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use crate::LogLevel;

/// 固定している auto-editor の版。上げるときは、SHA-256 と、フラグ・カット結果・NLE の出力を同時に確かめ直す。
pub const AE_VERSION: &str = "31.7.2";
/// 取得先（GitHub Releases）。
pub const RELEASE: &str = "https://github.com/WyattBlue/auto-editor/releases/download/31.7.2";
/// CPU の種類 → (資産のファイル名, SHA-256)。SHA-256 は GitHub の asset の digest と、取得した実物で一致を確かめた。
pub const ASSETS: [(&str, &str, &str); 2] = [
    (
        "aarch64",
        "auto-editor-windows-aarch64.exe",
        "f88895ea55e7e8a6dc8146b68f499a0015b28d06c373b0397c67cc7e3547ca66",
    ),
    (
        "x86_64",
        "auto-editor-windows-x86_64.exe",
        "c5dd8d44a92e9b5fbce13aacea92d02436ea24f9f4c6177a6a9d851801fb74c3",
    ),
];
/// 同梱するときの名前。
pub const BUNDLED_NAME: &str = "auto-editor.exe";

/// 通信の待ち時間。Python 版の `urlopen(timeout=60)`（接続と、1 回ごとの読み取り）に合わせる。
const TIMEOUT: Duration = Duration::from_secs(60);

/// 取得する資産。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Asset {
    pub name: &'static str,
    pub url: String,
    pub sha256: &'static str,
}

/// CPU の名前（`platform.machine()` の値）→ 資産の種類。ARM64 だけ aarch64、ほかは x86_64。
pub fn arch_of(machine: &str) -> &'static str {
    let m = machine.to_lowercase();
    if m == "arm64" || m == "aarch64" { "aarch64" } else { "x86_64" }
}

/// この PC の CPU の名前。Python 版の `platform.machine()` は、先に WMI を問い合わせ、だめなら環境変数を見る。
/// ここでは環境変数だけを見る（x64 の Windows・ARM64 の Windows で、同じ答えになる。違うのは、
/// ARM64 の PC で x64 版のアプリをエミュレーションで動かすときで、そのときは x86_64 版の auto-editor を取る）。
fn host_machine() -> String {
    ["PROCESSOR_ARCHITEW6432", "PROCESSOR_ARCHITECTURE"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
}

/// その種類の資産。
pub fn asset_for(arch: &str) -> Asset {
    let (_, name, sha256) =
        ASSETS.iter().find(|(a, _, _)| *a == arch).copied().unwrap_or(ASSETS[1]);
    Asset { name, url: format!("{RELEASE}/{name}"), sha256 }
}

/// この PC で使う資産。
pub fn asset() -> Asset {
    asset_for(arch_of(&host_machine()))
}

/// ファイルの SHA-256（16 進の小文字）。
pub fn sha256_of(path: &Path) -> io::Result<String> {
    let mut file = File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// 取得した auto-editor の置き場。APPDATA が空でなければ `%APPDATA%/SnipSync/bin`、なければ `~/.snipsync/bin`。
pub fn bin_dir_from(appdata: Option<&OsStr>, home: &Path) -> PathBuf {
    let root = match appdata {
        Some(base) if !base.is_empty() => Path::new(base).join("SnipSync"),
        _ => home.join(".snipsync"),
    };
    root.join("bin")
}

/// この PC の置き場（[`bin_dir_from`] に環境変数を渡す）。
pub fn bin_dir() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    bin_dir_from(std::env::var_os("APPDATA").as_deref(), &home)
}

/// 置き場の中の、版つきの名前。
pub fn cached_path_in(bin_dir: &Path) -> PathBuf {
    bin_dir.join(format!("auto-editor-{AE_VERSION}.exe"))
}

/// 取得した auto-editor のパス。
pub fn cached_path() -> PathBuf {
    cached_path_in(&bin_dir())
}

/// 照合済みの結果（パス・更新時刻・大きさ → 一致したか）。毎回 45MB を読み直さないため。
static VERIFIED: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(Default::default);

fn is_valid(path: &Path, expected: &str) -> io::Result<bool> {
    let meta = fs::metadata(path)?;
    let mtime = meta.modified()?.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    let key = format!("{}:{mtime}:{}", path.display(), meta.len());
    if let Some(ok) = VERIFIED.lock().expect("照合の記録").get(&key) {
        return Ok(*ok);
    }
    let ok = sha256_of(path)? == expected;
    VERIFIED.lock().expect("照合の記録").insert(key, ok);
    Ok(ok)
}

/// 取得の失敗。
#[derive(Debug)]
pub enum FetchError {
    /// https 以外の URL（取得しない）。
    NotHttps(String),
    /// 取得したファイルの SHA-256 が合わない（取得したものは捨てた）。
    HashMismatch { name: String },
    /// 通信の失敗（つながらない・404・途中で切れた、など）。
    Http(ureq::Error),
    /// ファイルの読み書きの失敗。
    Io(io::Error),
}

impl fmt::Display for FetchError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotHttps(url) => write!(f, "https 以外の URL は取得しません: {url}"),
            Self::HashMismatch { name } => write!(
                f,
                "auto-editor のハッシュが一致しません（{name}）。ダウンロードを破棄しました。"
            ),
            Self::Http(e) => write!(f, "auto-editor を取得できません: {e}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for FetchError {}

impl From<io::Error> for FetchError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<ureq::Error> for FetchError {
    fn from(e: ureq::Error) -> Self {
        Self::Http(e)
    }
}

/// 通信の設定。https_only は本番で true（リダイレクト先が http でも断る）。試験用の手元のサーバーだけ false。
// rustls 0.23.48 は ring を「耐量子の鍵交換が無い」として非推奨にした。耐量子の鍵交換が使える aws-lc-rs は、
// ビルドに cmake・NASM が要る。取得した中身は固定した SHA-256 で確かめるので、通信路の将来の解読は
// 改ざんにつながらない。ring のまま使う。
#[allow(deprecated)]
fn agent(https_only: bool) -> ureq::Agent {
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(crypto)
        .build();
    ureq::Agent::config_builder()
        .https_only(https_only)
        .timeout_connect(Some(TIMEOUT))
        .timeout_recv_response(Some(TIMEOUT))
        .timeout_per_read(Some(TIMEOUT))
        .tls_config(tls)
        .build()
        .new_agent()
}

/// 公式リリースから固定版を取得し、SHA-256 が一致したときだけ dest に置く。
///
/// `dest` と同じフォルダーの `<名前>.part` に書き、照合してから置き換える。途中で失敗しても、
/// 書きかけのファイルは残さず、前からある dest も壊さない。
pub fn download(
    dest: &Path,
    on_log: &mut dyn FnMut(&str, LogLevel),
) -> Result<PathBuf, FetchError> {
    let a = asset();
    fetch_verified(&a.url, a.name, a.sha256, dest, on_log, true)
}

fn fetch_verified(
    url: &str,
    name: &str,
    expected: &str,
    dest: &Path,
    on_log: &mut dyn FnMut(&str, LogLevel),
    https_only: bool,
) -> Result<PathBuf, FetchError> {
    if https_only && !url.starts_with("https://") {
        return Err(FetchError::NotHttps(url.into()));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_name = dest.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".part");
    let tmp = dest.with_file_name(tmp_name);
    on_log(
        &format!("  auto-editor {AE_VERSION} を取得しています（約45MB・初回のみ）..."),
        LogLevel::Muted,
    );
    let result = (|| {
        let resp = agent(https_only).get(url).call()?;
        let mut body = resp.into_body().into_reader(); // 大きさの上限なし（into_reader の既定）
        let mut out = File::create(&tmp)?;
        io::copy(&mut body, &mut out)?; // Content-Length より早く切れたら、ここで失敗する
        out.sync_all()?;
        drop(out);
        if sha256_of(&tmp)? != expected {
            return Err(FetchError::HashMismatch { name: name.into() });
        }
        fs::rename(&tmp, dest)?; // 同じフォルダーの中なので、置き換えは一度に起きる
        Ok(dest.to_path_buf())
    })();
    let _ = fs::remove_file(&tmp); // 成功していれば、もう無い
    VERIFIED.lock().expect("照合の記録").clear();
    result
}

/// 配布版に同梱した auto-editor（アプリの exe と同じフォルダー）。ビルド時に版と SHA-256 を確かめる前提。
///
/// Python 版は PyInstaller の展開先（`sys._MEIPASS`）を見る。Rust 版の配布の形（Tauri の resources など）が
/// 決まったら、ここを合わせる。
pub fn bundled_path() -> Option<PathBuf> {
    let path = std::env::current_exe().ok()?.parent()?.join(BUNDLED_NAME);
    path.exists().then_some(path)
}

/// 使う auto-editor のパス。同梱版 → 取得済み（SHA-256 が合うもの）→ 新しく取得、の順。
pub fn get_auto_editor_path(on_log: &mut dyn FnMut(&str, LogLevel)) -> Result<PathBuf, FetchError> {
    if let Some(bundled) = bundled_path() {
        return Ok(bundled);
    }
    let cached = cached_path();
    if cached.exists() {
        if is_valid(&cached, asset().sha256)? {
            return Ok(cached);
        }
        let _ = fs::remove_file(&cached); // 壊れている・改ざんされている版は使わない
    }
    download(&cached, on_log)
}

#[cfg(test)]
mod tests {
    //! 取得の確かめ。本物の GitHub には毎回つながず、手元の試験用サーバー（TcpListener）で、
    //! 成功・SHA-256 の不一致・途中で切れる・404・リダイレクトを確かめる。本物からの取得は `real_download`（ignore）。
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread;

    const BODY: &[u8] = b"pretend this is auto-editor.exe";

    fn sha_hex(data: &[u8]) -> String {
        Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// 受けた接続ごとに、順に responses を 1 つずつ返して閉じる。戻り値は "http://127.0.0.1:ポート"。
    fn serve(responses: Vec<Vec<u8>>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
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
                let _ = stream.write_all(&resp);
                let _ = stream.flush();
            }
        });
        base
    }

    fn ok_response(body: &[u8], declared_len: usize) -> Vec<u8> {
        let mut r = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
        )
        .into_bytes();
        r.extend_from_slice(body);
        r
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("snipsync-aebin-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn fetch(url: &str, expected: &str, dest: &Path) -> Result<PathBuf, FetchError> {
        let mut logs = Vec::new();
        let r = fetch_verified(
            url,
            "x.exe",
            expected,
            dest,
            &mut |m, l| logs.push((m.to_string(), l)),
            false,
        );
        assert_eq!(logs.len(), 1);
        assert_eq!(logs[0].1, LogLevel::Muted);
        r
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    #[test]
    fn success_places_the_verified_file() {
        let dir = temp_dir("ok");
        let dest = dir.join("sub").join("auto-editor-31.7.2.exe");
        let base = serve(vec![ok_response(BODY, BODY.len())]);
        let got = fetch(&format!("{base}/ae.exe"), &sha_hex(BODY), &dest).unwrap();
        assert_eq!(got, dest);
        assert_eq!(fs::read(&dest).unwrap(), BODY);
        assert_eq!(leftovers(dest.parent().unwrap()), ["auto-editor-31.7.2.exe"]);
    }

    #[test]
    fn hash_mismatch_discards_the_download_and_keeps_the_old_file() {
        let dir = temp_dir("mismatch");
        let dest = dir.join("ae.exe");
        fs::write(&dest, b"old").unwrap();
        let base = serve(vec![ok_response(BODY, BODY.len())]);
        let err = fetch(&format!("{base}/ae.exe"), &sha_hex(b"something else"), &dest).unwrap_err();
        assert!(matches!(err, FetchError::HashMismatch { .. }), "{err}");
        assert_eq!(
            err.to_string(),
            "auto-editor のハッシュが一致しません（x.exe）。ダウンロードを破棄しました。"
        );
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        assert_eq!(leftovers(&dir), ["ae.exe"]);
    }

    #[test]
    fn connection_cut_midway_fails_and_leaves_nothing() {
        let dir = temp_dir("cut");
        let dest = dir.join("ae.exe");
        // 本文の長さを 1000 と言いながら、一部だけ送って切る
        let base = serve(vec![ok_response(BODY, 1000)]);
        let err = fetch(&format!("{base}/ae.exe"), &sha_hex(BODY), &dest).unwrap_err();
        assert!(matches!(err, FetchError::Io(_) | FetchError::Http(_)), "{err:?}");
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn not_found_fails_and_leaves_nothing() {
        let dir = temp_dir("404");
        let dest = dir.join("ae.exe");
        let base = serve(vec![
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        ]);
        let err = fetch(&format!("{base}/ae.exe"), &sha_hex(BODY), &dest).unwrap_err();
        assert!(matches!(err, FetchError::Http(ureq::Error::StatusCode(404))), "{err:?}");
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn follows_a_redirect_like_github_releases() {
        let dir = temp_dir("redirect");
        let dest = dir.join("ae.exe");
        let listener_base = {
            // 1 本目は別のパスへ転送、2 本目で本体を返す（GitHub は objects.githubusercontent.com へ転送する）
            let redirect = b"HTTP/1.1 302 Found\r\nLocation: /real.exe\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            serve(vec![redirect.to_vec(), ok_response(BODY, BODY.len())])
        };
        fetch(&format!("{listener_base}/ae.exe"), &sha_hex(BODY), &dest).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), BODY);
    }

    #[test]
    fn plain_http_is_refused_in_production() {
        let dir = temp_dir("http");
        let err = fetch_verified(
            "http://example.com/x.exe",
            "x",
            "00",
            &dir.join("a.exe"),
            &mut |_, _| {},
            true,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "https 以外の URL は取得しません: http://example.com/x.exe");
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn is_valid_remembers_and_notices_changes() {
        let dir = temp_dir("valid");
        let path = dir.join("ae.exe");
        fs::write(&path, BODY).unwrap();
        assert!(is_valid(&path, &sha_hex(BODY)).unwrap());
        assert!(is_valid(&path, &sha_hex(BODY)).unwrap()); // 2 回目は記録から
        fs::write(&path, b"tampered, and a different size").unwrap();
        assert!(!is_valid(&path, &sha_hex(BODY)).unwrap());
    }

    /// 本物の取得先（GitHub Releases）から 1 回だけ取得して、SHA-256 が合うことを確かめる（約 45MB）。
    /// `cargo test -p snipsync-autoeditor real_download -- --ignored --nocapture`
    #[test]
    #[ignore = "本物の GitHub につなぐ"]
    fn real_download() {
        let dir = temp_dir("real");
        let dest = dir.join(format!("auto-editor-{AE_VERSION}.exe"));
        let a = asset();
        let got = download(&dest, &mut |m, _| println!("{m}")).unwrap();
        let sha = sha256_of(&got).unwrap();
        println!(
            "取得: {} ← {}\nSHA-256: {sha}\n大きさ: {} バイト",
            got.display(),
            a.url,
            fs::metadata(&got).unwrap().len()
        );
        assert_eq!(sha, a.sha256);
        if let Ok(keep) = std::env::var("SNIPSYNC_KEEP_AE") {
            fs::copy(&got, keep).unwrap();
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
