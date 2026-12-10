//! 試験用の手元のサーバー（`http://127.0.0.1:<ポート>`）から、確認と取得をする口。
//!
//! テスト・デバッグのビルドと、feature `test-server` を付けたビルドにだけ入る（lib.rs の `cfg`）。製品版
//! （build-release.ps1 の既定）には入らないので、製品版は api.github.com と github.com 以外を読まない。
//! 手元のサーバーは、GitHub と同じ形の返事（`/repos/<REPO>/releases/latest`）と、インストーラーを返す。

use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use crate::install::{Net, download_with};
use crate::release::{Release, fetch_from};
use crate::{REPO, UpdateError};

/// base が `http://127.0.0.1:<ポート>`（後ろに何も付かない）か。
pub fn check_base(base: &str) -> Result<(), UpdateError> {
    let port = base.strip_prefix("http://127.0.0.1:").unwrap_or_default();
    if port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit()) || port.parse::<u16>().is_err()
    {
        return Err(UpdateError::Failed(format!("not a local test server: {base}")));
    }
    Ok(())
}

/// 手元のサーバーから、最新の版を読む（[`crate::release::fetch_latest`] の代わり）。
pub fn fetch_latest(base: &str, version: &str) -> Result<Release, UpdateError> {
    check_base(base)?;
    fetch_from(&format!("{base}/repos/{REPO}/releases/latest"), version, false)
}

/// 手元のサーバーから、インストーラーを取得する（[`crate::install::download`] の代わり）。
/// 取得先は base の下だけ。大きさと SHA-256 の照合は、本番と同じ。
pub fn download(
    base: &str,
    release: &Release,
    dest: &Path,
    version: &str,
    on_progress: &mut dyn FnMut(Option<(u64, i64)>),
    stop: &AtomicBool,
) -> Result<PathBuf, UpdateError> {
    check_base(base)?;
    let url = release.asset_url.as_deref().unwrap_or_default();
    if !url.starts_with(&format!("{base}/")) {
        return Err(UpdateError::Failed(format!("unexpected download address: {url}")));
    }
    download_with(
        release,
        dest,
        version,
        on_progress,
        stop,
        Net { check_url: false, https_only: false },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_loopback_address_with_a_port_is_accepted() {
        assert!(check_base("http://127.0.0.1:8123").is_ok());
        for bad in [
            "https://github.com",
            "http://localhost:8123",
            "http://127.0.0.1",
            "http://127.0.0.1:",
            "http://127.0.0.1:8123/",
            "http://127.0.0.1:8123/x",
            "http://127.0.0.1:99999",
            "http://127.0.0.1:80@evil.example",
            "http://127.0.0.1.evil.example:80",
            "https://127.0.0.1:8123",
            "http://10.0.0.1:8123",
        ] {
            assert!(check_base(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_download_must_come_from_the_same_server() {
        let r = Release {
            version: "0.4.0".into(),
            tag: "v0.4.0".into(),
            notes: String::new(),
            page_url: String::new(),
            asset_url: Some(
                "https://github.com/R3NeR3N/SnipSync/releases/download/v0.4.0/x".into(),
            ),
            size: 1,
            sha256: Some("a".repeat(64)),
        };
        let dir = std::env::temp_dir().join(format!("snipsync-test-server-{}", std::process::id()));
        let err = download(
            "http://127.0.0.1:1",
            &r,
            &dir.join("a"),
            "0.3.0",
            &mut |_| {},
            &AtomicBool::new(false),
        )
        .unwrap_err();
        assert!(
            matches!(err, UpdateError::Failed(m) if m.starts_with("unexpected download address"))
        );
        assert!(!dir.exists());
    }
}
