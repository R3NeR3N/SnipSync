//! 取得と、NSIS のインストーラーの起動（Python 版 `download`・`can_install`。入れ替えは Python 版と違う）。
//!
//! - 取得: リリースのインストーラー（[`crate::installer_name`]）を、一時フォルダー（[`update_dir`]）の
//!   `<名前>.part` に書き、大きさと SHA-256（GitHub が付けた digest）を照合してから `<名前>` に置く。照合できる値
//!   （digest）が無いリリースは取得しない（Python 版と同じ）。
//! - 入れ替え: インストーラーを [`INSTALLER_ARGS`]（進み具合だけを出す・更新として入れる・入れ終わったら起動する）で
//!   起動し、呼び出し側はアプリを閉じる。動いているアプリが残っていれば、インストーラーが閉じる（Tauri の NSIS の
//!   CheckIfAppIsRunning）。Python 版の、exe を `.old` に改名して置き換えるやり方は使わない（Rust 版はインストーラー
//!   で入れ、exe の横に DLL と auto-editor がある）。
//! - 入れられるのは、インストーラーで入れた版（exe の横に `uninstall.exe` がある）だけ。持ち運び版（zip）と開発中の
//!   起動は、ダウンロードのページを案内する。

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::release::{Release, UrlError, agent, check_asset_url};
use crate::{CHUNK, READ_TIMEOUT, UpdateError, installer_name};

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(suffix);
    path.with_file_name(name)
}

/// インストーラーに渡す引数（Tauri の公式の更新 tauri-plugin-updater の、既定の passive と同じ）。
/// `/P` は進み具合だけを出して利用者に尋ねない、`/UPDATE` は設定を消さずショートカットを作り直さない、
/// `/R` は入れ終わったらアプリを起動する。
pub const INSTALLER_ARGS: [&str; 3] = ["/P", "/UPDATE", "/R"];

/// インストーラーで入れたときに、exe の横に置かれる削除の道具（Tauri の NSIS の `$INSTDIR/uninstall.exe`）。
const UNINSTALLER: &str = "uninstall.exe";

/// 取得したインストーラーの置き場（利用者ごとの一時フォルダーの `SnipSync-update`）。
pub fn update_dir() -> PathBuf {
    std::env::temp_dir().join("SnipSync-update")
}

/// その版のインストーラーを置くパス。
pub fn installer_path(dir: &Path, release: &Release) -> PathBuf {
    dir.join(installer_name(&release.version))
}

/// exe がインストーラーで入れたものか（横に uninstall.exe がある）。持ち運び版（zip）は false。
pub fn is_installed(exe: &Path) -> bool {
    exe.parent().is_some_and(|d| d.join(UNINSTALLER).is_file())
}

/// この場で更新できるか。取得先と照合できる値があり、インストーラーで入れた版で動いているときだけ。
/// 配布版かどうか（Python 版の `frozen()`）は、呼び出し側が決める。
pub fn can_install(release: &Release, exe: &Path) -> bool {
    release.asset_url.as_deref().is_some_and(|u| !u.is_empty())
        && release.sha256.is_some()
        && is_installed(exe)
}

/// 取得の設定。本番は取得先の確認あり・https のみ。試験用の手元のサーバーだけ、どちらも外す。
#[derive(Clone, Copy)]
pub(crate) struct Net {
    pub check_url: bool,
    pub https_only: bool,
}

const NET: Net = Net { check_url: true, https_only: true };

/// インストーラーを dest へ取得する（置き場のフォルダーが無ければ作る）。大きさとハッシュが合わなければ捨てて
/// UpdateError。
/// on_progress(Some((取得済みバイト, 全体バイト))) を読むたびに呼び、終わったら（失敗でも）None で呼ぶ。
/// stop が真になると、次の読み取りの前に UpdateError::Cancelled で止める。version は User-Agent に入れる、いまの版。
pub fn download(
    release: &Release,
    dest: &Path,
    version: &str,
    on_progress: &mut dyn FnMut(Option<(u64, i64)>),
    stop: &AtomicBool,
) -> Result<PathBuf, UpdateError> {
    download_with(release, dest, version, on_progress, stop, NET)
}

pub(crate) fn download_with(
    release: &Release,
    dest: &Path,
    version: &str,
    on_progress: &mut dyn FnMut(Option<(u64, i64)>),
    stop: &AtomicBool,
    net: Net,
) -> Result<PathBuf, UpdateError> {
    let (Some(url), Some(expected)) =
        (release.asset_url.as_deref().filter(|u| !u.is_empty()), &release.sha256)
    else {
        return Err(UpdateError::Failed("this release has no verifiable download".into()));
    };
    if net.check_url {
        // Python 版は urlparse の ValueError を例外のまま投げる（画面の背景の処理が黙って止まる）。こちらは失敗として返す。
        check_asset_url(url).map_err(|e| match e {
            UrlError::Unexpected(m) => UpdateError::Failed(m),
            UrlError::Malformed => {
                UpdateError::Failed(format!("unexpected download address: {url}"))
            }
        })?;
    }
    let part = with_suffix(dest, ".part");
    let result = (|| {
        let fail = |e: &dyn std::fmt::Display| UpdateError::Failed(e.to_string());
        if let Some(dir) = dest.parent() {
            fs::create_dir_all(dir).map_err(|e| fail(&e))?;
        }
        let resp = agent(net.https_only, Duration::from_secs(READ_TIMEOUT))
            .get(url)
            .header("User-Agent", crate::user_agent(version))
            .call()
            .map_err(|e| fail(&e))?;
        let mut body = resp.into_body().into_reader(); // 大きさの上限なし（Python 版と同じ。照合で確かめる）
        let mut out = File::create(&part).map_err(|e| fail(&e))?;
        let mut sha = Sha256::new();
        let mut done: u64 = 0;
        let mut buf = vec![0u8; CHUNK];
        loop {
            if stop.load(Ordering::SeqCst) {
                return Err(UpdateError::Cancelled);
            }
            let n = body.read(&mut buf).map_err(|e| fail(&e))?;
            if n == 0 {
                break;
            }
            out.write_all(&buf[..n]).map_err(|e| fail(&e))?;
            sha.update(&buf[..n]);
            done += n as u64;
            on_progress(Some((done, release.size)));
        }
        out.sync_all().map_err(|e| fail(&e))?;
        drop(out);
        let hex: String = sha.finalize().iter().map(|b| format!("{b:02x}")).collect();
        let size_ok = release.size == 0 || i64::try_from(done).is_ok_and(|d| d == release.size);
        if !size_ok || hex != *expected {
            return Err(UpdateError::Failed(
                "the downloaded file does not match the release (discarded)".into(),
            ));
        }
        fs::rename(&part, dest).map_err(|e| fail(&e))?; // 同じフォルダーの中なので、置き換えは一度に起きる
        Ok(dest.to_path_buf())
    })();
    let _ = fs::remove_file(&part); // 成功していれば、もう無い
    on_progress(None);
    result
}

/// 取得したインストーラーを [`INSTALLER_ARGS`] で起動する。呼んだあと、呼び出し側はアプリを終了する
/// （インストーラーが入れ終わったら、新しい版を起動する）。
pub fn run_installer(installer: &Path) -> Result<(), UpdateError> {
    run_with(installer, spawn_detached)
}

pub(crate) fn run_with(
    installer: &Path,
    spawn: impl FnOnce(&Path, &[&str]) -> io::Result<()>,
) -> Result<(), UpdateError> {
    spawn(installer, &INSTALLER_ARGS)
        .map_err(|e| UpdateError::Failed(format!("could not start the installer: {e}")))
}

/// インストーラーを、この窓から切り離して起動する（Python 版の DETACHED_PROCESS・CREATE_NEW_PROCESS_GROUP）。
fn spawn_detached(program: &Path, args: &[&str]) -> io::Result<()> {
    let mut cmd = std::process::Command::new(program);
    cmd.args(args);
    if let Some(dir) = program.parent() {
        cmd.current_dir(dir);
    }
    cmd.stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    cmd.spawn().map(|_| ())
}

/// 前回の更新で取得したインストーラーを消す（まだ動いていれば消えず、次の起動に回す）。配布版のときだけ呼ぶ。
pub fn cleanup(dir: &Path) {
    let _ = fs::remove_dir_all(dir);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::thread;

    const BODY: &[u8] = b"pretend this is the installer";
    const TEST_NET: Net = Net { check_url: false, https_only: false };

    fn sha_hex(data: &[u8]) -> String {
        Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
    }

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
            }
        });
        base
    }

    fn ok_response(body: &[u8]) -> Vec<u8> {
        let mut r = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
            body.len()
        )
        .into_bytes();
        r.extend_from_slice(body);
        r
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("snipsync-updater-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    fn release(url: &str, size: i64, sha: Option<&str>) -> Release {
        Release {
            version: "0.4.0".into(),
            tag: "v0.4.0".into(),
            notes: String::new(),
            page_url: String::new(),
            asset_url: Some(url.into()),
            size,
            sha256: sha.map(String::from),
        }
    }

    /// on_progress に渡された値（取得済みバイト・全体バイト。終わりは None）。
    type Calls = Vec<Option<(u64, i64)>>;

    fn fetch(r: &Release, dest: &Path, stop: &AtomicBool) -> (Result<PathBuf, UpdateError>, Calls) {
        let mut calls = Vec::new();
        let res = download_with(r, dest, "0.3.0", &mut |p| calls.push(p), stop, TEST_NET);
        (res, calls)
    }

    #[test]
    fn success_places_the_verified_exe_and_reports_progress() {
        let dir = temp_dir("ok");
        let dest = dir.join("SnipSync_0.4.0_x64-setup.exe");
        let base = serve(vec![ok_response(BODY)]);
        let r = release(&format!("{base}/x.exe"), BODY.len() as i64, Some(&sha_hex(BODY)));
        let (res, calls) = fetch(&r, &dest, &AtomicBool::new(false));
        assert_eq!(res.unwrap(), dest);
        assert_eq!(fs::read(&dest).unwrap(), BODY);
        assert_eq!(leftovers(&dir), ["SnipSync_0.4.0_x64-setup.exe"]);
        assert_eq!(calls.last(), Some(&None));
        assert_eq!(calls[calls.len() - 2], Some((BODY.len() as u64, BODY.len() as i64)));
    }

    #[test]
    fn hash_or_size_mismatch_discards_the_download() {
        let mismatch = "the downloaded file does not match the release (discarded)";
        for (size, sha) in
            [(BODY.len() as i64, sha_hex(b"other")), (BODY.len() as i64 + 1, sha_hex(BODY))]
        {
            let dir = temp_dir(&format!("mismatch{size}"));
            let dest = dir.join("SnipSync_0.4.0_x64-setup.exe");
            let base = serve(vec![ok_response(BODY)]);
            let (res, calls) = fetch(
                &release(&format!("{base}/x.exe"), size, Some(&sha)),
                &dest,
                &AtomicBool::new(false),
            );
            assert_eq!(res.unwrap_err(), UpdateError::Failed(mismatch.into()));
            assert!(leftovers(&dir).is_empty());
            assert_eq!(calls.last(), Some(&None));
        }
        // 大きさ 0 は、大きさを確かめない（Python 版と同じ）。ハッシュは確かめる
        let dir = temp_dir("size0");
        let base = serve(vec![ok_response(BODY)]);
        let (res, _) = fetch(
            &release(&format!("{base}/x.exe"), 0, Some(&sha_hex(BODY))),
            &dir.join("a"),
            &AtomicBool::new(false),
        );
        assert!(res.is_ok());
    }

    #[test]
    fn nothing_is_fetched_without_a_digest_or_from_another_place() {
        let dir = temp_dir("nodigest");
        let (res, calls) = fetch(
            &release("https://github.com/x", 1, None),
            &dir.join("a"),
            &AtomicBool::new(false),
        );
        assert_eq!(
            res.unwrap_err(),
            UpdateError::Failed("this release has no verifiable download".into())
        );
        assert!(calls.is_empty());
        let r = release("http://127.0.0.1:1/x.exe", 1, Some(&sha_hex(BODY)));
        let res = download(&r, &dir.join("a"), "0.3.0", &mut |_| {}, &AtomicBool::new(false));
        assert_eq!(
            res.unwrap_err(),
            UpdateError::Failed("unexpected download address: http://127.0.0.1:1/x.exe".into())
        );
        assert!(leftovers(&dir).is_empty());
    }

    #[test]
    fn stop_cancels_and_leaves_nothing() {
        let dir = temp_dir("stop");
        let base = serve(vec![ok_response(BODY)]);
        let r = release(&format!("{base}/x.exe"), BODY.len() as i64, Some(&sha_hex(BODY)));
        let (res, calls) = fetch(&r, &dir.join("a"), &AtomicBool::new(true));
        assert_eq!(res.unwrap_err(), UpdateError::Cancelled);
        assert!(leftovers(&dir).is_empty());
        assert_eq!(calls, [None]);
    }

    #[test]
    fn not_found_fails_and_a_redirect_is_followed() {
        let dir = temp_dir("404");
        let base = serve(vec![
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
        ]);
        let r = release(&format!("{base}/x.exe"), BODY.len() as i64, Some(&sha_hex(BODY)));
        assert!(matches!(
            fetch(&r, &dir.join("a"), &AtomicBool::new(false)).0,
            Err(UpdateError::Failed(_))
        ));
        assert!(leftovers(&dir).is_empty());
        // GitHub は release-assets.githubusercontent.com へ転送する
        let redirect = b"HTTP/1.1 302 Found\r\nLocation: /real.exe\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let base = serve(vec![redirect.to_vec(), ok_response(BODY)]);
        let r = release(&format!("{base}/x.exe"), BODY.len() as i64, Some(&sha_hex(BODY)));
        assert!(fetch(&r, &dir.join("a"), &AtomicBool::new(false)).0.is_ok());
    }

    #[test]
    fn the_download_goes_to_its_own_folder_named_after_the_version() {
        let dir = temp_dir("place");
        let dest = installer_path(&dir.join("SnipSync-update"), &release("x", 1, None));
        assert_eq!(dest, dir.join("SnipSync-update").join("SnipSync_0.4.0_x64-setup.exe"));
        let base = serve(vec![ok_response(BODY)]);
        let r = release(&format!("{base}/x.exe"), BODY.len() as i64, Some(&sha_hex(BODY)));
        assert_eq!(fetch(&r, &dest, &AtomicBool::new(false)).0.unwrap(), dest);
        assert_eq!(leftovers(&dir.join("SnipSync-update")), ["SnipSync_0.4.0_x64-setup.exe"]);
        assert!(update_dir().ends_with("SnipSync-update"));
        assert!(update_dir().starts_with(std::env::temp_dir()));
        cleanup(&dir.join("SnipSync-update"));
        assert!(leftovers(&dir).is_empty());
        cleanup(&dir.join("no-such-dir")); // 無くても失敗しない
    }

    #[test]
    fn the_installer_is_started_quietly_as_an_update_that_restarts_the_app() {
        assert_eq!(INSTALLER_ARGS, ["/P", "/UPDATE", "/R"]);
        let installer = Path::new("C:/tmp/SnipSync_0.4.0_x64-setup.exe");
        let mut started = None;
        run_with(installer, |p, args| {
            started = Some((p.to_path_buf(), args.join(" ")));
            Ok(())
        })
        .unwrap();
        assert_eq!(started, Some((installer.to_path_buf(), "/P /UPDATE /R".to_string())));
        let err = run_with(installer, |_, _| Err(io::Error::other("no"))).unwrap_err();
        assert_eq!(err, UpdateError::Failed("could not start the installer: no".into()));
    }

    #[test]
    fn install_needs_an_address_a_digest_and_an_installed_copy() {
        let dir = temp_dir("can");
        let exe = dir.join("SnipSync.exe");
        let r = release("https://github.com/x", 1, Some("ab"));
        // 持ち運び版（uninstall.exe が無い）は、ページを案内する
        assert!(!is_installed(&exe));
        assert!(!can_install(&r, &exe));
        fs::write(dir.join("uninstall.exe"), b"").unwrap();
        assert!(is_installed(&exe));
        assert!(can_install(&r, &exe));
        assert!(!can_install(&Release { sha256: None, ..r.clone() }, &exe));
        assert!(!can_install(&Release { asset_url: Some(String::new()), ..r.clone() }, &exe));
        assert!(!can_install(&Release { asset_url: None, ..r.clone() }, &exe));
        assert!(!can_install(&r, &dir.join("no-such-dir").join("SnipSync.exe")));
    }
}
