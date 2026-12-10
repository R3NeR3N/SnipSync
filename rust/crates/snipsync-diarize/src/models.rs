//! モデルの取得と SHA-256 の検証（Python 版 `core/diarize.py` の `ensure_models` ほか）。
//!
//! - 話者分離: Python 版と同じモデル・同じ置き場（`%APPDATA%/SnipSync/models/diarization`）・同じ名前。
//!   Python 版で取得済みなら、そのまま使う。
//! - 声の検出（Silero VAD v6.0）: Python 版は faster-whisper に同梱のものを使うので、取得は Rust 版だけ。
//!   公式リポジトリ（snakers4/silero-vad、MIT）のタグ v6.0 のファイルで、faster-whisper 1.2.1 の同梱版と
//!   確率がちょうど同じ（2026-12-10 実測）。置き場は `%APPDATA%/SnipSync/models/vad`。
//!
//! どれも https だけで取り、`.part` に書いてから SHA-256 を確かめて置き換える。

use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

/// segmentation: pyannote segmentation-3.0 の ONNX 版（MIT）。tar.bz2 から model.onnx だけ取り出す。
pub const SEG_URL: &str = "https://github.com/k2-fsa/sherpa-onnx/releases/download/speaker-segmentation-models/sherpa-onnx-pyannote-segmentation-3-0.tar.bz2";
pub const SEG_MEMBER: &str = "sherpa-onnx-pyannote-segmentation-3-0/model.onnx";
pub const SEG_SHA256: &str = "220ad67ca923bef2fa91f2390c786097bf305bceb5e261d4af67b38e938e1079";
/// 取り出すモデルは約 7MB。改ざんされた巨大な部品を、ハッシュを見る前にメモリへ読まない。
pub const MAX_SEG_BYTES: u64 = 64 * 1024 * 1024;
pub const SEG_FILE: &str = "pyannote-segmentation-3-0.onnx";

/// embedding: 3D-Speaker CAM++ 中英対応版（Apache-2.0, 28MB）。Python 版と同じファイル（同じ SHA-256）。
///
/// Python 版の取得先（GitHub Releases の同じ名前）は、2026-11-19 に別の書き出し（PyTorch 2.14.1、1 バイト長い）へ
/// 差し替えられ、固定した SHA-256 と合わなくなった。差し替え前のファイルは、sherpa-onnx の作者の Hugging Face の
/// 写しに、コミットを固定した URL で残っている（コミットの中身は変わらない）。
pub const EMB_URL: &str = "https://huggingface.co/csukuangfj/speaker-embedding-models/resolve/0743f301363dec56491a490f6d6cbc9d67f9a3bf/3dspeaker_speech_campplus_sv_zh_en_16k-common_advanced.onnx";
pub const EMB_SHA256: &str = "aa3cfc16963a10586a9393f5035d6d6b57e98d358b347f80c2a30bf4f00ceba2";
pub const EMB_FILE: &str = "3dspeaker_campplus_zh_en.onnx";

/// 声の検出: Silero VAD v6.0（MIT, 2.3MB）。
pub const VAD_URL: &str =
    "https://github.com/snakers4/silero-vad/raw/v6.0/src/silero_vad/data/silero_vad.onnx";
pub const VAD_SHA256: &str = "597d30b3ec076608d059477bb14cfeffdf951bf5cae370d38f65d33bbfe82004";
pub const VAD_FILE: &str = "silero_vad_v6.onnx";

/// 通信の待ち時間。Python 版の `urlopen(timeout=60)` に合わせる。
const TIMEOUT: Duration = Duration::from_secs(60);

/// モデルの置き場の根。APPDATA が空でなければ `%APPDATA%/SnipSync/models`、なければ `~/.snipsync/models`。
pub fn models_root_from(appdata: Option<&OsStr>, home: &Path) -> PathBuf {
    let root = match appdata {
        Some(base) if !base.is_empty() => Path::new(base).join("SnipSync"),
        _ => home.join(".snipsync"),
    };
    root.join("models")
}

fn models_root() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    models_root_from(std::env::var_os("APPDATA").as_deref(), &home)
}

/// 話者分離のモデルの置き場（Python 版 `diarization_dir`）。
pub fn diarization_dir() -> PathBuf {
    models_root().join("diarization")
}

/// 声の検出のモデルの置き場。
pub fn vad_dir() -> PathBuf {
    models_root().join("vad")
}

/// 2 つのモデルがあるか（Python 版 `models_ready`。中身は確かめない）。
pub fn models_ready() -> bool {
    let d = diarization_dir();
    d.join(SEG_FILE).exists() && d.join(EMB_FILE).exists()
}

/// 取得の失敗。
#[derive(Debug)]
pub enum ModelError {
    /// https 以外の URL（取得しない）。
    NotHttps(String),
    /// 取得したモデルの SHA-256 が合わない（取得したものは捨てた）。what は "embedding" など。
    HashMismatch { what: &'static str },
    /// segmentation の部品が大きすぎる（改ざんの可能性）。
    TooLarge,
    /// segmentation の部品が、アーカイブの中に無い・ファイルでない。
    MissingMember,
    /// 通信の失敗（つながらない・404・途中で切れた、など）。
    Http(ureq::Error),
    /// ファイルの読み書き・展開の失敗。
    Io(io::Error),
}

impl fmt::Display for ModelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotHttps(url) => write!(f, "https 以外の URL は取得しません: {url}"),
            Self::HashMismatch { what } => write!(f, "{what} モデルのハッシュが一致しません"),
            Self::TooLarge => write!(f, "segmentation モデルが大きすぎます（改ざんの可能性）"),
            Self::MissingMember => {
                write!(f, "segmentation モデルが、ファイルとして読めません（改ざんの可能性）")
            }
            Self::Http(e) => write!(f, "モデルを取得できません: {e}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for ModelError {}

impl From<io::Error> for ModelError {
    fn from(e: io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<ureq::Error> for ModelError {
    fn from(e: ureq::Error) -> Self {
        Self::Http(e)
    }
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
    Ok(hex(&hasher.finalize()))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn matches(path: &Path, expected: &str) -> bool {
    path.exists() && sha256_of(path).is_ok_and(|h| h == expected)
}

/// 取得元。本番は https だけ。試験では手元のサーバー（http）を指す。
#[derive(Clone, Debug)]
pub struct Sources {
    pub seg_url: String,
    pub emb_url: String,
    pub vad_url: String,
    pub https_only: bool,
}

impl Default for Sources {
    fn default() -> Self {
        Self {
            seg_url: SEG_URL.into(),
            emb_url: EMB_URL.into(),
            vad_url: VAD_URL.into(),
            https_only: true,
        }
    }
}

/// 期待する SHA-256。試験だけ差し替える。
#[derive(Clone, Debug)]
pub struct Hashes {
    pub seg: String,
    pub emb: String,
    pub vad: String,
}

impl Default for Hashes {
    fn default() -> Self {
        Self { seg: SEG_SHA256.into(), emb: EMB_SHA256.into(), vad: VAD_SHA256.into() }
    }
}

/// segmentation / embedding モデルを用意して (segmentation, embedding) のパスを返す（Python 版 `ensure_models`）。
/// on_log には、取得するときの知らせ（Python 版の level "muted"）が届く。
pub fn ensure_models(on_log: &mut dyn FnMut(&str)) -> Result<(PathBuf, PathBuf), ModelError> {
    ensure_models_in(&diarization_dir(), &Sources::default(), &Hashes::default(), on_log)
}

/// [`ensure_models`] の置き場・取得元・ハッシュを指定する形。
pub fn ensure_models_in(
    dir: &Path,
    src: &Sources,
    hashes: &Hashes,
    on_log: &mut dyn FnMut(&str),
) -> Result<(PathBuf, PathBuf), ModelError> {
    fs::create_dir_all(dir)?;
    let (seg, emb) = (dir.join(SEG_FILE), dir.join(EMB_FILE));

    if !matches(&emb, &hashes.emb) {
        on_log("  話者分離モデル(embedding, 約28MB)を取得しています...");
        download(&src.emb_url, &emb, src.https_only)?;
        if sha256_of(&emb)? != hashes.emb {
            let _ = fs::remove_file(&emb);
            return Err(ModelError::HashMismatch { what: "embedding" });
        }
    }

    if !matches(&seg, &hashes.seg) {
        on_log("  話者分離モデル(segmentation, 約7MB)を取得しています...");
        let archive = dir.join("segmentation.tar.bz2");
        let extracted = download(&src.seg_url, &archive, src.https_only)
            .and_then(|()| extract_member(&archive, SEG_MEMBER, MAX_SEG_BYTES));
        let _ = fs::remove_file(&archive);
        fs::write(&seg, extracted?)?;
        if sha256_of(&seg)? != hashes.seg {
            let _ = fs::remove_file(&seg);
            return Err(ModelError::HashMismatch { what: "segmentation" });
        }
    }
    Ok((seg, emb))
}

/// 声の検出のモデル（Silero VAD v6.0）を用意してパスを返す。
pub fn ensure_vad_model(on_log: &mut dyn FnMut(&str)) -> Result<PathBuf, ModelError> {
    ensure_vad_model_in(&vad_dir(), &Sources::default(), &Hashes::default(), on_log)
}

/// [`ensure_vad_model`] の置き場・取得元・ハッシュを指定する形。
pub fn ensure_vad_model_in(
    dir: &Path,
    src: &Sources,
    hashes: &Hashes,
    on_log: &mut dyn FnMut(&str),
) -> Result<PathBuf, ModelError> {
    fs::create_dir_all(dir)?;
    let path = dir.join(VAD_FILE);
    if !matches(&path, &hashes.vad) {
        on_log("  声の検出モデル(Silero VAD, 約2MB)を取得しています...");
        download(&src.vad_url, &path, src.https_only)?;
        if sha256_of(&path)? != hashes.vad {
            let _ = fs::remove_file(&path);
            return Err(ModelError::HashMismatch { what: "VAD" });
        }
    }
    Ok(path)
}

/// tar.bz2 の中の member（同じ名前が複数あれば、Python の `getmember` と同じく最後のもの）を読む。
/// 通常のファイルでなければ [`ModelError::MissingMember`]、max_bytes を超えれば [`ModelError::TooLarge`]。
pub fn extract_member(archive: &Path, member: &str, max_bytes: u64) -> Result<Vec<u8>, ModelError> {
    let file = File::open(archive)?;
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(file));
    let mut found: Option<Result<Vec<u8>, ModelError>> = None;
    for entry in tar.entries()? {
        let mut entry = entry?;
        if entry.path_bytes().as_ref() != member.as_bytes() {
            continue;
        }
        found = Some(if !entry.header().entry_type().is_file() {
            Err(ModelError::MissingMember)
        } else if entry.size() > max_bytes {
            Err(ModelError::TooLarge)
        } else {
            let mut data = Vec::new();
            entry.read_to_end(&mut data)?;
            Ok(data)
        });
    }
    found.unwrap_or(Err(ModelError::MissingMember))
}

/// 通信の設定（snipsync-autoeditor と同じ。ring を使う理由はそちらの `agent` に）。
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

/// url を dest に取得する。`<dest>.part` に書いてから置き換える。失敗したら `.part` は消し、前からある dest も残す。
fn download(url: &str, dest: &Path, https_only: bool) -> Result<(), ModelError> {
    if https_only && !url.starts_with("https://") {
        return Err(ModelError::NotHttps(url.into()));
    }
    let mut tmp_name = dest.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".part");
    let tmp = dest.with_file_name(tmp_name);
    let result = (|| {
        let resp = agent(https_only).get(url).call()?;
        let mut body = resp.into_body().into_reader();
        let mut out = File::create(&tmp)?;
        io::copy(&mut body, &mut out)?; // Content-Length より早く切れたら、ここで失敗する
        out.sync_all()?;
        drop(out);
        fs::rename(&tmp, dest)?;
        Ok(())
    })();
    let _ = fs::remove_file(&tmp);
    result
}

#[cfg(test)]
mod tests {
    //! 取得の確かめ。本物の取得先には毎回つながず、手元の試験用サーバー（TcpListener）で、成功・SHA-256 の不一致・
    //! 途中で切れる・404・取得済みの再利用・tar の中身の検査を確かめる。本物からの取得は `real_download`（ignore）。
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread;

    fn sha_hex(data: &[u8]) -> String {
        hex(&Sha256::digest(data))
    }

    /// 受けた接続ごとに、要求のパスに合う応答を返して閉じる。戻り値は "http://127.0.0.1:ポート"。
    fn serve(routes: Vec<(&'static str, Vec<u8>)>, connections: usize) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            for _ in 0..connections {
                let Ok((mut stream, _)) = listener.accept() else { return };
                let mut req = Vec::new();
                let mut buf = [0u8; 1024];
                while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                    let n = stream.read(&mut buf).unwrap();
                    if n == 0 {
                        break;
                    }
                    req.extend_from_slice(&buf[..n]);
                }
                let line = String::from_utf8_lossy(&req).lines().next().unwrap_or("").to_string();
                let resp = routes
                    .iter()
                    .find(|(p, _)| line.contains(&format!(" {p} ")))
                    .map(|(_, r)| r.clone())
                    .unwrap_or_else(|| {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            .to_vec()
                    });
                let _ = stream.write_all(&resp);
                let _ = stream.flush();
            }
        });
        base
    }

    fn ok(body: &[u8], declared_len: usize) -> Vec<u8> {
        let mut r = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
        )
        .into_bytes();
        r.extend_from_slice(body);
        r
    }

    fn tar_bz2(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for (name, data) in entries {
            let mut header = tar::Header::new_gnu();
            header.set_size(data.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            builder.append_data(&mut header, name, *data).unwrap();
        }
        let tar = builder.into_inner().unwrap();
        let mut enc = bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::fast());
        enc.write_all(&tar).unwrap();
        enc.finish().unwrap()
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("snipsync-models-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        v.sort();
        v
    }

    const EMB: &[u8] = b"pretend embedding model";
    const SEG: &[u8] = b"pretend segmentation model";

    fn setup(base: &str) -> (Sources, Hashes) {
        let src = Sources {
            seg_url: format!("{base}/seg.tar.bz2"),
            emb_url: format!("{base}/emb.onnx"),
            vad_url: format!("{base}/vad.onnx"),
            https_only: false,
        };
        let hashes = Hashes { seg: sha_hex(SEG), emb: sha_hex(EMB), vad: sha_hex(b"vad") };
        (src, hashes)
    }

    #[test]
    fn fetches_both_models_then_reuses_them() {
        let archive = tar_bz2(&[("other/readme.txt", b"x"), (SEG_MEMBER, SEG)]);
        let base = serve(
            vec![("/emb.onnx", ok(EMB, EMB.len())), ("/seg.tar.bz2", ok(&archive, archive.len()))],
            2,
        );
        let (src, hashes) = setup(&base);
        let dir = temp_dir("ok");
        let mut logs = Vec::new();
        let (seg, emb) =
            ensure_models_in(&dir, &src, &hashes, &mut |m| logs.push(m.to_string())).unwrap();
        assert_eq!(fs::read(&seg).unwrap(), SEG);
        assert_eq!(fs::read(&emb).unwrap(), EMB);
        assert_eq!(
            logs,
            [
                "  話者分離モデル(embedding, 約28MB)を取得しています...",
                "  話者分離モデル(segmentation, 約7MB)を取得しています..."
            ]
        );
        assert_eq!(names(&dir), [EMB_FILE, SEG_FILE]);
        // 2 回目は取得しない（サーバーはもう応答しない）
        let mut logs2 = Vec::new();
        ensure_models_in(&dir, &src, &hashes, &mut |m| logs2.push(m.to_string())).unwrap();
        assert!(logs2.is_empty());
    }

    #[test]
    fn hash_mismatch_removes_the_file() {
        let base = serve(vec![("/emb.onnx", ok(b"tampered", 8))], 1);
        let (src, hashes) = setup(&base);
        let dir = temp_dir("mismatch");
        let err = ensure_models_in(&dir, &src, &hashes, &mut |_| {}).unwrap_err();
        assert_eq!(err.to_string(), "embedding モデルのハッシュが一致しません");
        assert!(names(&dir).is_empty());
    }

    #[test]
    fn a_wrong_existing_file_is_fetched_again() {
        let base = serve(vec![("/vad.onnx", ok(b"vad", 3))], 1);
        let (src, hashes) = setup(&base);
        let dir = temp_dir("refetch");
        fs::write(dir.join(VAD_FILE), b"old and broken").unwrap();
        let path = ensure_vad_model_in(&dir, &src, &hashes, &mut |_| {}).unwrap();
        assert_eq!(fs::read(path).unwrap(), b"vad");
    }

    #[test]
    fn cut_connection_and_404_leave_nothing() {
        let base = serve(vec![("/emb.onnx", ok(&EMB[..5], EMB.len()))], 2);
        let (src, hashes) = setup(&base);
        let dir = temp_dir("cut");
        let err = ensure_models_in(&dir, &src, &hashes, &mut |_| {}).unwrap_err();
        assert!(matches!(err, ModelError::Io(_) | ModelError::Http(_)), "{err:?}");
        assert!(names(&dir).is_empty());
        let err = ensure_vad_model_in(&dir, &src, &hashes, &mut |_| {}).unwrap_err();
        assert!(matches!(err, ModelError::Http(ureq::Error::StatusCode(404))), "{err:?}");
        assert!(names(&dir).is_empty());
    }

    #[test]
    fn plain_http_is_refused_in_production() {
        let dir = temp_dir("http");
        let src = Sources { vad_url: "http://example.com/v.onnx".into(), ..Sources::default() };
        let err = ensure_vad_model_in(&dir, &src, &Hashes::default(), &mut |_| {}).unwrap_err();
        assert_eq!(err.to_string(), "https 以外の URL は取得しません: http://example.com/v.onnx");
    }

    #[test]
    fn segmentation_archive_is_checked() {
        let dir = temp_dir("tar");
        let path = dir.join("a.tar.bz2");
        fs::write(&path, tar_bz2(&[(SEG_MEMBER, b"first"), (SEG_MEMBER, b"second")])).unwrap();
        assert_eq!(extract_member(&path, SEG_MEMBER, 100).unwrap(), b"second"); // Python の getmember と同じく最後
        assert!(matches!(extract_member(&path, SEG_MEMBER, 3), Err(ModelError::TooLarge)));
        fs::write(&path, tar_bz2(&[("x/model.onnx", b"a")])).unwrap();
        assert!(matches!(extract_member(&path, SEG_MEMBER, 100), Err(ModelError::MissingMember)));
        // 取得後に展開で失敗しても、アーカイブは残らない
        let archive = tar_bz2(&[("x/model.onnx", b"a")]);
        let base = serve(vec![("/seg.tar.bz2", ok(&archive, archive.len()))], 1);
        let (src, hashes) = setup(&base);
        let sub = dir.join("m");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join(EMB_FILE), EMB).unwrap();
        let err = ensure_models_in(&sub, &src, &hashes, &mut |_| {}).unwrap_err();
        assert!(matches!(err, ModelError::MissingMember), "{err:?}");
        assert_eq!(names(&sub), [EMB_FILE]);
    }

    #[test]
    fn models_root_follows_appdata() {
        let home = Path::new("C:/Users/x");
        assert_eq!(
            models_root_from(Some(OsStr::new("C:/AppData")), home),
            Path::new("C:/AppData").join("SnipSync").join("models")
        );
        assert_eq!(
            models_root_from(Some(OsStr::new("")), home),
            home.join(".snipsync").join("models")
        );
        assert_eq!(models_root_from(None, home), home.join(".snipsync").join("models"));
    }

    /// 本物の取得先から 1 回ずつ取得して、SHA-256 が合うことを確かめる（約 37MB）。
    /// `cargo test -p snipsync-diarize real_download -- --ignored --nocapture`
    #[test]
    #[ignore = "本物の GitHub につなぐ"]
    fn real_download() {
        let dir = temp_dir("real");
        let mut log = |m: &str| println!("{m}");
        let (seg, emb) =
            ensure_models_in(&dir, &Sources::default(), &Hashes::default(), &mut log).unwrap();
        let vad =
            ensure_vad_model_in(&dir, &Sources::default(), &Hashes::default(), &mut log).unwrap();
        for (p, h) in [(&seg, SEG_SHA256), (&emb, EMB_SHA256), (&vad, VAD_SHA256)] {
            let got = sha256_of(p).unwrap();
            println!("{} {} バイト SHA-256 {got}", p.display(), fs::metadata(p).unwrap().len());
            assert_eq!(got, h);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
