//! Whisper のモデルの一覧・置き場・取得・更新の確認（Python 版 `core/models.py` を、whisper.cpp の GGML のモデルに合わせた）。
//!
//! Python 版は faster-whisper（CTranslate2）の形式を Hugging Face の仕組み（huggingface_hub）で取る。Rust 版は whisper.cpp の
//! GGML の形式で、1 モデル = 1 ファイル。取得先は公式の置き場（Hugging Face の ggerganov/whisper.cpp。kotoba と distil は
//! 作者の置き場）で、コミットと SHA-256 を固定する。
//!
//! - 置き場: `%APPDATA%/SnipSync/models/ggml/<ファイル名>`（APPDATA が無ければ `~/.snipsync/models/ggml`）。
//! - 取得: `<ファイル名>.part` に書きながら SHA-256 を数え、合ったときだけ本来の名前に置き換える。途中で止めても・失敗しても、
//!   書きかけのファイルは残さない。合った SHA-256 は `<ファイル名>.sha256` に書いておく（毎回 GB 単位を読み直さないため）。
//! - 更新の確認: Hugging Face の API で、置き場の main にあるファイルの SHA-256 を聞き、手元と違えば知らせる。
//!   取り直すときは、API が答えた SHA-256 と照合する（Python 版の本体の更新が GitHub の digest と照合するのと同じ考え）。
//!   kotoba は Python 版と同じく、コミットを固定しているので対象外。

use std::ffi::OsStr;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest, Sha256};

use crate::options::FixedOptions;
use crate::transcriber::Stop;

/// 単語の時刻を出すときの、注意を向ける頭（whisper.cpp の DTW の alignment heads）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignmentHeads {
    /// whisper.cpp が持っている、そのモデルの値。
    Tiny,
    Base,
    Small,
    Medium,
    LargeV3,
    LargeV3Turbo,
    /// 2 層に蒸留したデコーダ（distil-large-v3・kotoba-whisper v2.0）: 層 1 の頭 0〜19。
    /// Python 版 `DISTIL_ALIGNMENT_HEADS` と同じ（kotoba の配布の設定は large-v3 の番号のままで、無い層を指していた）。
    Distil,
}

/// Python 版 `DISTIL_ALIGNMENT_HEADS`（[層, 頭]）。
pub const DISTIL_ALIGNMENT_HEADS: [(i32, i32); 20] = {
    let mut out = [(1, 0); 20];
    let mut i = 0;
    while i < 20 {
        out[i].1 = i as i32;
        i += 1;
    }
    out
};

/// モデル 1 つ。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ModelSpec {
    /// 設定に保存する名前（Python 版と同じ）。
    pub key: &'static str,
    /// "multi" | "ja" | "en"
    pub langs: &'static str,
    /// Hugging Face の置き場。
    pub repo: &'static str,
    /// 固定したコミット。
    pub revision: &'static str,
    /// ファイル名（置き場の中と、手元で同じ）。
    pub file: &'static str,
    /// 固定したコミットのファイルの SHA-256。
    pub sha256: &'static str,
    /// ファイルの大きさ（バイト）。
    pub size: u64,
    pub alignment: AlignmentHeads,
    /// モデルが決めている引数（Python 版の `transcribe_kwargs`）。
    pub fixed: FixedOptions,
    /// 更新の確認の対象か（コミットを固定する kotoba は対象外。Python 版と同じ）。
    pub updatable: bool,
}

const WHISPER_CPP: &str = "ggerganov/whisper.cpp";
/// ggerganov/whisper.cpp の、確かめたコミット（2024-10-29）。大きさと SHA-256 は、このコミットの Hugging Face の API の値。
const WHISPER_CPP_REV: &str = "5359861c739e955e79d9a303bcbc70fb988958b1";

const fn official(
    key: &'static str,
    file: &'static str,
    sha256: &'static str,
    size: u64,
    alignment: AlignmentHeads,
) -> ModelSpec {
    ModelSpec {
        key,
        langs: "multi",
        repo: WHISPER_CPP,
        revision: WHISPER_CPP_REV,
        file,
        sha256,
        size,
        alignment,
        fixed: FixedOptions {
            language: None,
            chunk_length: None,
            condition_on_previous_text: None,
        },
        updatable: true,
    }
}

/// モデルの一覧（Python 版 `MODELS` と同じキー・同じ順）。
pub static MODELS: [ModelSpec; 8] = [
    official(
        "tiny",
        "ggml-tiny.bin",
        "be07e048e1e599ad46341c8d2a135645097a538221678b7acdd1b1919c6e1b21",
        77_691_713,
        AlignmentHeads::Tiny,
    ),
    official(
        "base",
        "ggml-base.bin",
        "60ed5bc3dd14eea856493d334349b405782ddcaf0028d4b5df4088345fba2efe",
        147_951_465,
        AlignmentHeads::Base,
    ),
    official(
        "small",
        "ggml-small.bin",
        "1be3a9b2063867b937e64e2ec7483364a79917e157fa98c5d94b5c1fffea987b",
        487_601_967,
        AlignmentHeads::Small,
    ),
    official(
        "medium",
        "ggml-medium.bin",
        "6c14d5adee5f86394037b4e4e8b59f1673b6cee10e3cf0b11bbdbee79c156208",
        1_533_763_059,
        AlignmentHeads::Medium,
    ),
    official(
        "turbo",
        "ggml-large-v3-turbo.bin",
        "1fc70f774d38eb169993ac391eea357ef47c88757ef72ee5943879b7e8e2bc69",
        1_624_555_275,
        AlignmentHeads::LargeV3Turbo,
    ),
    official(
        "large-v3",
        "ggml-large-v3.bin",
        "64d182b440b98d5203c4f9bd541544d84c605196c4f7b845dfa11fb23594d1e2",
        3_095_033_483,
        AlignmentHeads::LargeV3,
    ),
    // kotoba-whisper v2.0 の GGML 版（Apache-2.0、2024-09-29 のコミット）。Python 版は同じモデルの faster-whisper 版（MIT）。
    ModelSpec {
        key: "kotoba-ja",
        langs: "ja",
        repo: "kotoba-tech/kotoba-whisper-v2.0-ggml",
        revision: "e3a0cf6a62b95911703cfb97d819292e058f12c3",
        file: "ggml-kotoba-whisper-v2.0.bin",
        sha256: "eff70a8a236e731abba774ba71e1f6d0fce53302137208c32207e694e0bf4546",
        size: 1_519_521_155,
        alignment: AlignmentHeads::Distil,
        // モデルカード推奨の推論設定（Python 版と同じ）
        fixed: FixedOptions {
            language: Some("ja"),
            chunk_length: Some(15),
            condition_on_previous_text: Some(false),
        },
        updatable: false,
    },
    // distil-large-v3 の GGML 版（MIT、作者の distil-whisper の置き場）。英語専用。
    ModelSpec {
        key: "distil-en",
        langs: "en",
        repo: "distil-whisper/distil-large-v3-ggml",
        revision: "0d78dd96ed9fc152325f63b53788fec3b43de031",
        file: "ggml-distil-large-v3.bin",
        sha256: "2883a11b90fb10ed592d826edeaee7d2929bf1ab985109fe9e1e7b4d2b69a298",
        size: 1_519_521_155,
        alignment: AlignmentHeads::Distil,
        fixed: FixedOptions {
            language: None,
            chunk_length: None,
            condition_on_previous_text: None,
        },
        updatable: true,
    },
];

/// 既定のモデル（Python 版 `DEFAULT_MODEL`）。
pub const DEFAULT_MODEL: &str = "small";

/// 通信が、この時間 1 バイトも進まなければ「止まった」とみなす（Python 版 `STALL_SECONDS`）。
pub const STALL_SECONDS: u64 = 120;
/// 更新の確認の待ち時間（Python 版 `INFO_TIMEOUT`）。
pub const INFO_TIMEOUT: u64 = 10;

/// Python 版 `get_spec`。未知のキー（古いプリセット等）は既定モデルへ落とす。
pub fn get_spec(key: &str) -> &'static ModelSpec {
    MODELS.iter().find(|m| m.key == key).unwrap_or_else(|| {
        MODELS.iter().find(|m| m.key == DEFAULT_MODEL).expect("既定のモデルは一覧にある")
    })
}

/// Python 版 `lang_hint`。このモデルが言語を固定するなら言語コード、そうでなければ None（自動判定）。
pub fn lang_hint(key: &str) -> Option<&'static str> {
    get_spec(key).fixed.language
}

/// Python 版 `models_dir`。APPDATA が空でなければ `%APPDATA%/SnipSync/models`、なければ `~/.snipsync/models`。
pub fn models_dir_from(appdata: Option<&OsStr>, home: &Path) -> PathBuf {
    let root = match appdata {
        Some(base) if !base.is_empty() => Path::new(base).join("SnipSync"),
        _ => home.join(".snipsync"),
    };
    root.join("models")
}

/// この PC の [`models_dir_from`]。
pub fn models_dir() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    models_dir_from(std::env::var_os("APPDATA").as_deref(), &home)
}

/// GGML のモデルの置き場（models の下の `ggml`。Python 版の faster-whisper の形式と混ざらないように分ける）。
pub fn ggml_dir_in(models_dir: &Path) -> PathBuf {
    models_dir.join("ggml")
}

/// モデルのファイルのパス。
pub fn model_path_in(models_dir: &Path, spec: &ModelSpec) -> PathBuf {
    ggml_dir_in(models_dir).join(spec.file)
}

/// この PC のモデルのファイルのパス。
pub fn model_path(key: &str) -> PathBuf {
    model_path_in(&models_dir(), get_spec(key))
}

/// 照合済みの記録（`<ファイル名>.sha256`）のパス。
fn record_path(path: &Path) -> PathBuf {
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".sha256");
    path.with_file_name(name)
}

/// 照合済みの記録: (SHA-256, 大きさ)。
fn read_record(path: &Path) -> Option<(String, u64)> {
    let text = fs::read_to_string(record_path(path)).ok()?;
    let mut it = text.split_whitespace();
    let sha = it.next()?.to_string();
    let size = it.next()?.parse().ok()?;
    Some((sha, size))
}

fn write_record(path: &Path, sha: &str, size: u64) -> io::Result<()> {
    fs::write(record_path(path), format!("{sha} {size}\n"))
}

/// 手元のファイルの SHA-256（照合済みの記録があり、大きさが合うときだけ）。無い・壊れていれば None。
pub fn local_sha256(path: &Path) -> Option<String> {
    let (sha, size) = read_record(path)?;
    (fs::metadata(path).ok()?.len() == size).then_some(sha)
}

/// Python 版 `needs_download`。モデルが未取得（または照合できていない）なら true。
pub fn needs_download_in(models_dir: &Path, key: &str) -> bool {
    local_sha256(&model_path_in(models_dir, get_spec(key))).is_none()
}

/// この PC の [`needs_download_in`]。
pub fn needs_download(key: &str) -> bool {
    needs_download_in(&models_dir(), key)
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

/// 取得の URL（Hugging Face の resolve。コミットかブランチの名前を指定する）。
pub fn download_url(spec: &ModelSpec, revision: &str) -> String {
    format!("https://huggingface.co/{}/resolve/{revision}/{}", spec.repo, spec.file)
}

/// 取得・更新の確認の失敗。
#[derive(Debug)]
pub enum DownloadError {
    /// 利用者の「停止」でやめた（Python 版 `DownloadCancelled`）。
    Cancelled,
    /// 通信が [`STALL_SECONDS`] 秒進まなかった（Python 版 `DownloadFailed("stalled")`）。
    Stalled,
    /// https 以外の URL（取得しない）。
    NotHttps(String),
    /// 取得したファイルの SHA-256 が合わない（取得したものは捨てた）。
    HashMismatch { file: String },
    /// 通信の失敗（つながらない・404・途中で切れた、など）。
    Http(ureq::Error),
    /// 返事の形が思っていたものと違う（更新の確認）。
    BadResponse(String),
    /// ファイルの読み書きの失敗。
    Io(io::Error),
}

impl fmt::Display for DownloadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("ダウンロードを停止しました"),
            Self::Stalled => f.write_str("stalled"),
            Self::NotHttps(url) => write!(f, "https 以外の URL は取得しません: {url}"),
            Self::HashMismatch { file } => {
                write!(f, "モデルのハッシュが一致しません（{file}）。ダウンロードを破棄しました。")
            }
            Self::Http(e) => write!(f, "{e}"),
            Self::BadResponse(m) => write!(f, "{m}"),
            Self::Io(e) => write!(f, "{e}"),
        }
    }
}

impl std::error::Error for DownloadError {}

impl From<io::Error> for DownloadError {
    fn from(e: io::Error) -> Self {
        // 本文の読み取りの待ち時間切れは、ureq の Timeout を包んだ io::Error で来る
        let ureq_timeout = e
            .get_ref()
            .and_then(|inner| inner.downcast_ref::<ureq::Error>())
            .is_some_and(|u| matches!(u, ureq::Error::Timeout(_)));
        if ureq_timeout || e.kind() == io::ErrorKind::TimedOut {
            Self::Stalled
        } else {
            Self::Io(e)
        }
    }
}

impl From<ureq::Error> for DownloadError {
    fn from(e: ureq::Error) -> Self {
        match e {
            ureq::Error::Timeout(_) => Self::Stalled,
            ureq::Error::Io(e) => e.into(),
            e => Self::Http(e),
        }
    }
}

/// 通信の設定。本番は https だけ。試験用の手元のサーバーだけ http を許し、待ち時間を縮める。
#[derive(Clone, Copy, Debug)]
struct Net {
    https_only: bool,
    stall: Duration,
    poll: Duration,
}

const NET: Net = Net {
    https_only: true,
    stall: Duration::from_secs(STALL_SECONDS),
    poll: Duration::from_millis(200),
};

// rustls 0.23.48 は ring を「耐量子の鍵交換が無い」として非推奨にした。耐量子の鍵交換が使える aws-lc-rs は、
// ビルドに cmake・NASM が要る。取得した中身は固定した SHA-256 で確かめるので、通信路の将来の解読は
// 改ざんにつながらない。ring のまま使う（snipsync-autoeditor と同じ）。
#[allow(deprecated)]
fn agent(net: Net, timeout: Duration) -> ureq::Agent {
    let crypto = Arc::new(rustls::crypto::ring::default_provider());
    let tls = ureq::tls::TlsConfig::builder()
        .provider(ureq::tls::TlsProvider::Rustls)
        .unversioned_rustls_crypto_provider(crypto)
        .build();
    ureq::Agent::config_builder()
        .https_only(net.https_only)
        .timeout_connect(Some(timeout))
        .timeout_recv_response(Some(timeout))
        .timeout_per_read(Some(timeout))
        .tls_config(tls)
        .build()
        .new_agent()
}

/// Python 版 `download_model`。固定したコミットのモデルを取得し、SHA-256 が合えば置いて、パスを返す。
///
/// on_progress(取得済みバイト, 全体バイト) を転送中に呼ぶ。stop が真になると、すぐ [`DownloadError::Cancelled`] を返す。
/// 転送は別のスレッドで行い、通信が固まっていても「停止」が効くようにしている（固まった転送は、動き出し次第、
/// 次の読み取りで打ち切り、書きかけのファイルを消す）。
pub fn download_model(
    key: &str,
    on_progress: &mut dyn FnMut(u64, u64),
    stop: &Stop,
) -> Result<PathBuf, DownloadError> {
    let spec = get_spec(key);
    let dest = model_path(key);
    fetch_verified(
        &download_url(spec, spec.revision),
        spec.sha256,
        spec.size,
        &dest,
        on_progress,
        stop,
        NET,
    )
}

/// Python 版 `prepare_model`。エンジンに渡すモデルのパス。未取得なら取得する。
///
/// 手元にファイルがあるのに照合の記録が無いとき（手で置いた、など）は、一度だけ SHA-256 を数えて、固定の値と合えば使う。
pub fn prepare_model(
    key: &str,
    on_progress: &mut dyn FnMut(u64, u64),
    stop: &Stop,
) -> Result<PathBuf, DownloadError> {
    let spec = get_spec(key);
    let path = model_path(key);
    if local_sha256(&path).is_some() {
        return Ok(path);
    }
    if path.exists() && sha256_of(&path)? == spec.sha256 {
        write_record(&path, spec.sha256, fs::metadata(&path)?.len())?;
        return Ok(path);
    }
    download_model(key, on_progress, stop)
}

/// 取得して照合し、dest に置く。`<dest>.part` に書き、合ったときだけ置き換える。
/// size は期待する大きさ。これより大きい返事は、書く前（Content-Length）か書く途中で打ち切る（ディスクを埋めさせない）。
fn fetch_verified(
    url: &str,
    expected: &str,
    size: u64,
    dest: &Path,
    on_progress: &mut dyn FnMut(u64, u64),
    stop: &Stop,
    net: Net,
) -> Result<PathBuf, DownloadError> {
    if net.https_only && !url.starts_with("https://") {
        return Err(DownloadError::NotHttps(url.into()));
    }
    if let Some(parent) = dest.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_name = dest.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".part");
    let tmp = dest.with_file_name(tmp_name);

    let cancelled = Arc::new(AtomicBool::new(false));
    let done = Arc::new(AtomicU64::new(0));
    let total = Arc::new(AtomicU64::new(0));
    let (tx, rx) = mpsc::channel();
    {
        let (url, tmp, cancelled, done, total) =
            (url.to_string(), tmp.clone(), cancelled.clone(), done.clone(), total.clone());
        thread::spawn(move || {
            let result = transfer(&url, &tmp, size, &cancelled, &done, &total, net);
            if result.is_err() {
                let _ = fs::remove_file(&tmp);
            }
            let _ = tx.send(result);
        });
    }
    let mut moved = (0u64, Instant::now());
    let result = loop {
        match rx.recv_timeout(net.poll) {
            Ok(result) => break result,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                break Err(DownloadError::BadResponse("転送のスレッドが終わりました".into()));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
        if stop.requested() {
            cancelled.store(true, Ordering::SeqCst);
            return Err(DownloadError::Cancelled); // 書きかけは、転送のスレッドが消す
        }
        let now = done.load(Ordering::SeqCst);
        on_progress(now, total.load(Ordering::SeqCst));
        if now != moved.0 {
            moved = (now, Instant::now());
        } else if moved.1.elapsed() > net.stall {
            cancelled.store(true, Ordering::SeqCst);
            return Err(DownloadError::Stalled);
        }
    };
    let sha = result?;
    if sha != expected {
        let _ = fs::remove_file(&tmp);
        let file = dest.file_name().unwrap_or_default().to_string_lossy().into_owned();
        return Err(DownloadError::HashMismatch { file });
    }
    let size = fs::metadata(&tmp)?.len();
    let _ = fs::remove_file(record_path(dest)); // 置き換えの途中で落ちても、古い記録で新しいファイルを信じない
    if let Err(e) = fs::rename(&tmp, dest) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    write_record(dest, &sha, size)?;
    Ok(dest.to_path_buf())
}

/// 転送 1 回。SHA-256 を数えながら tmp に書き、SHA-256 を返す。max より大きい返事は打ち切る。
fn transfer(
    url: &str,
    tmp: &Path,
    max: u64,
    cancelled: &AtomicBool,
    done: &AtomicU64,
    total: &AtomicU64,
    net: Net,
) -> Result<String, DownloadError> {
    let too_large = || {
        DownloadError::BadResponse(format!("返事が {max} バイトより大きいので、取得をやめました"))
    };
    let resp = agent(net, net.stall).get(url).call()?;
    if let Some(len) = resp.body().content_length() {
        if len > max {
            return Err(too_large());
        }
        total.store(len, Ordering::SeqCst);
    }
    let mut body = resp.into_body().into_reader(); // 大きさの上限は、下で max と比べる
    let mut out = File::create(tmp)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    let mut written = 0u64;
    loop {
        if cancelled.load(Ordering::SeqCst) {
            return Err(DownloadError::Cancelled);
        }
        let n = body.read(&mut buf)?; // Content-Length より早く切れたら、ここで失敗する
        if n == 0 {
            break;
        }
        written += n as u64;
        if written > max {
            return Err(too_large()); // 書きかけは呼び出し側（転送のスレッド）が消す
        }
        hasher.update(&buf[..n]);
        out.write_all(&buf[..n])?;
        done.fetch_add(n as u64, Ordering::SeqCst);
    }
    out.sync_all()?;
    Ok(hex(&hasher.finalize()))
}

// ── モデルの更新確認 ─────────────────────────────────────────────────────────────────────

/// 置き場の main にある、モデルのファイル。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemoteFile {
    pub sha256: String,
    pub size: u64,
}

/// Python 版 `ModelUpdate`。手元と、置き場の最新が違うモデル。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ModelUpdate {
    pub key: &'static str,
    pub repo: &'static str,
    /// 手元の SHA-256。
    pub local: String,
    /// 置き場の最新の SHA-256。取り直すときは、これと照合する。
    pub remote: String,
    /// 置き場の最新の大きさ。取り直しの目安。
    pub size: u64,
}

/// Python 版 `ModelCheck`。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ModelCheck {
    pub updates: Vec<ModelUpdate>,
    /// 確認できたモデルの数。
    pub checked: usize,
    /// 通信などで確認できなかったモデルの数。
    pub failed: usize,
}

/// Hugging Face の API（`/api/models/<repo>/tree/main`）の返事から、そのファイルの SHA-256 と大きさを取り出す。
pub fn parse_tree(json: &str, file: &str) -> Result<RemoteFile, DownloadError> {
    let bad = |m: &str| DownloadError::BadResponse(format!("Hugging Face の返事が読めません: {m}"));
    let value: serde_json::Value = serde_json::from_str(json).map_err(|e| bad(&e.to_string()))?;
    let entry = value
        .as_array()
        .ok_or_else(|| bad("一覧でない"))?
        .iter()
        .find(|e| e["path"].as_str() == Some(file))
        .ok_or_else(|| bad(&format!("{file} が無い")))?;
    let sha256 = entry["lfs"]["oid"].as_str().ok_or_else(|| bad("SHA-256 が無い"))?;
    if sha256.len() != 64 || !sha256.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad("SHA-256 の形でない"));
    }
    let size = entry["size"].as_u64().ok_or_else(|| bad("大きさが無い"))?;
    Ok(RemoteFile { sha256: sha256.to_ascii_lowercase(), size })
}

fn tree_url(repo: &str) -> String {
    format!("https://huggingface.co/api/models/{repo}/tree/main")
}

/// 置き場の main にある、このモデルのファイル（Python 版 `_remote_info`）。通信できなければ Err。
pub fn remote_info(spec: &ModelSpec) -> Result<RemoteFile, DownloadError> {
    remote_info_from(&tree_url(spec.repo), spec.file, NET)
}

fn remote_info_from(url: &str, file: &str, net: Net) -> Result<RemoteFile, DownloadError> {
    if net.https_only && !url.starts_with("https://") {
        return Err(DownloadError::NotHttps(url.into()));
    }
    let resp = agent(net, Duration::from_secs(INFO_TIMEOUT)).get(url).call()?;
    let text = resp.into_body().with_config().limit(16 << 20).read_to_string()?;
    parse_tree(&text, file)
}

/// Python 版 `find_model_updates`。取得済みのモデルのうち、置き場に新しいファイルがあるものを返す。ダウンロードはしない。
/// keys が None なら、一覧の全部。remote は [`remote_info`]（試験では差し替える）。
pub fn find_model_updates_in(
    models_dir: &Path,
    keys: Option<&[&str]>,
    remote: &mut dyn FnMut(&ModelSpec) -> Result<RemoteFile, DownloadError>,
) -> ModelCheck {
    let all: Vec<&str> = MODELS.iter().map(|m| m.key).collect();
    let mut check = ModelCheck::default();
    for key in keys.unwrap_or(&all) {
        let spec = get_spec(key);
        let Some(local) = local_sha256(&model_path_in(models_dir, spec)) else { continue };
        if !spec.updatable {
            continue;
        }
        match remote(spec) {
            Ok(r) => {
                check.checked += 1;
                if r.sha256 != local {
                    check.updates.push(ModelUpdate {
                        key: spec.key,
                        repo: spec.repo,
                        local,
                        remote: r.sha256,
                        size: r.size,
                    });
                }
            }
            Err(_) => check.failed += 1,
        }
    }
    check
}

/// この PC の [`find_model_updates_in`]（本物の Hugging Face に問い合わせる）。
pub fn find_model_updates(keys: Option<&[&str]>) -> ModelCheck {
    find_model_updates_in(&models_dir(), keys, &mut |spec| remote_info(spec))
}

/// 利用者が許可した更新を取り直す。置き場の main から取り、確認のときに聞いた SHA-256・大きさと照合する
/// （Python 版と同じ。照合の相手は置き場が答えた値なので、置き場そのものを信じる前提）。
/// 一覧にない・更新の対象外（kotoba など）のモデルは取り直さない。
pub fn apply_update(
    update: &ModelUpdate,
    on_progress: &mut dyn FnMut(u64, u64),
    stop: &Stop,
) -> Result<PathBuf, DownloadError> {
    let spec = get_spec(update.key);
    if spec.key != update.key || !spec.updatable {
        return Err(DownloadError::BadResponse(format!("{} は更新の対象外です", update.key)));
    }
    // 取得の上限は置き場が名乗った大きさなので、それだけでは歯止めにならない。
    // 同じモデルの新版が固定の版の 2 倍を超えることはまず無いので、超えたら取らない。
    let limit = spec.size.saturating_mul(2);
    if update.size > limit {
        return Err(DownloadError::BadResponse(format!(
            "{} の新版は {} バイトと大きすぎるので、取り直しません（上限 {limit} バイト）",
            update.key, update.size
        )));
    }
    fetch_verified(
        &download_url(spec, "main"),
        &update.remote,
        update.size,
        &model_path(update.key),
        on_progress,
        stop,
        NET,
    )
}

#[cfg(test)]
mod tests {
    //! 取得の確かめ。本物の Hugging Face には毎回つながず、手元の試験用サーバー（TcpListener）で、
    //! 成功・SHA-256 の不一致・途中で切れる・404・リダイレクト・停止・固まった通信・更新の確認を確かめる。
    //! 本物からの取得は `real_download`（ignore）。
    use super::*;
    use std::net::TcpListener;

    const BODY: &[u8] = b"pretend this is ggml-tiny.bin";

    fn sha_hex(data: &[u8]) -> String {
        hex(&Sha256::digest(data))
    }

    /// 受けた接続ごとに、順に responses を 1 つずつ返す。各応答は (送るバイト, 送ったあと閉じるまで待つ時間)。
    fn serve(responses: Vec<(Vec<u8>, Duration)>) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        thread::spawn(move || {
            for (resp, hold) in responses {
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
                thread::sleep(hold);
            }
        });
        base
    }

    fn ok(body: &[u8], declared_len: usize) -> (Vec<u8>, Duration) {
        let mut r = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/octet-stream\r\nContent-Length: {declared_len}\r\nConnection: close\r\n\r\n"
        )
        .into_bytes();
        r.extend_from_slice(body);
        (r, Duration::ZERO)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("snipsync-whisper-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    const TEST_NET: Net =
        Net { https_only: false, stall: Duration::from_secs(2), poll: Duration::from_millis(20) };

    fn fetch(
        url: &str,
        expected: &str,
        dest: &Path,
        stop: &Stop,
    ) -> Result<PathBuf, DownloadError> {
        fetch_verified(url, expected, BODY.len() as u64, dest, &mut |_, _| {}, stop, TEST_NET)
    }

    fn leftovers(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    }

    /// 転送のスレッドが、書きかけを消し終わるのを待つ（停止・固まったときは、呼び出しが先に戻る）。
    fn wait_until_clean(dir: &Path, expect: &[&str]) {
        for _ in 0..300 {
            if leftovers(dir) == expect {
                return;
            }
            thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(leftovers(dir), expect);
    }

    #[test]
    fn success_places_the_verified_file_and_records_its_hash() {
        let dir = temp_dir("ok");
        let dest = dir.join("ggml").join("ggml-tiny.bin");
        let base = serve(vec![ok(BODY, BODY.len())]);
        let mut seen = Vec::new();
        let got = fetch_verified(
            &format!("{base}/m.bin"),
            &sha_hex(BODY),
            BODY.len() as u64,
            &dest,
            &mut |d, t| seen.push((d, t)),
            &Stop::never(),
            TEST_NET,
        )
        .unwrap();
        assert_eq!(got, dest);
        assert_eq!(fs::read(&dest).unwrap(), BODY);
        assert_eq!(leftovers(dest.parent().unwrap()), ["ggml-tiny.bin", "ggml-tiny.bin.sha256"]);
        assert_eq!(local_sha256(&dest), Some(sha_hex(BODY)));
        assert!(seen.iter().all(|&(d, t)| d <= t || t == 0));
    }

    #[test]
    fn a_changed_file_is_no_longer_trusted() {
        let dir = temp_dir("changed");
        let dest = dir.join("m.bin");
        let base = serve(vec![ok(BODY, BODY.len())]);
        fetch(&format!("{base}/m.bin"), &sha_hex(BODY), &dest, &Stop::never()).unwrap();
        fs::write(&dest, b"truncated").unwrap();
        assert_eq!(local_sha256(&dest), None);
    }

    /// 期待より大きい返事は、Content-Length を見た時点で、名乗らない返事は書いている途中で打ち切る。
    #[test]
    fn a_response_larger_than_the_model_is_refused_and_leaves_nothing() {
        let mut huge = BODY.to_vec();
        huge.extend_from_slice(b"and more");
        let mut unannounced = b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n".to_vec();
        unannounced.extend_from_slice(&huge);
        for (name, resp) in
            [("announced", ok(&huge, huge.len())), ("streamed", (unannounced, Duration::ZERO))]
        {
            let dir = temp_dir(&format!("large-{name}"));
            let dest = dir.join("m.bin");
            let base = serve(vec![resp]);
            let err = fetch(&format!("{base}/m.bin"), &sha_hex(&huge), &dest, &Stop::never())
                .unwrap_err();
            assert_eq!(
                err.to_string(),
                format!("返事が {} バイトより大きいので、取得をやめました", BODY.len()),
                "{name}"
            );
            wait_until_clean(&dir, &[]);
        }
    }

    #[test]
    fn updates_are_applied_only_to_updatable_models() {
        let update = |key: &'static str| ModelUpdate {
            key,
            repo: "x",
            local: String::new(),
            remote: "0".repeat(64),
            size: 1,
        };
        for key in ["kotoba-ja", "no-such-model"] {
            let err = apply_update(&update(key), &mut |_, _| {}, &Stop::never()).unwrap_err();
            assert_eq!(err.to_string(), format!("{key} は更新の対象外です"));
        }
        // 置き場が固定の版の 2 倍を超える大きさを名乗ったら、通信する前に断る。
        let spec = get_spec("distil-en");
        let huge = ModelUpdate { size: spec.size * 2 + 1, ..update("distil-en") };
        let err = apply_update(&huge, &mut |_, _| {}, &Stop::never()).unwrap_err();
        assert!(err.to_string().contains("大きすぎるので、取り直しません"), "{err}");
    }

    #[test]
    fn hash_mismatch_discards_the_download_and_keeps_the_old_file() {
        let dir = temp_dir("mismatch");
        let dest = dir.join("m.bin");
        fs::write(&dest, b"old").unwrap();
        let base = serve(vec![ok(BODY, BODY.len())]);
        let err =
            fetch(&format!("{base}/m.bin"), &sha_hex(b"other"), &dest, &Stop::never()).unwrap_err();
        assert_eq!(
            err.to_string(),
            "モデルのハッシュが一致しません（m.bin）。ダウンロードを破棄しました。"
        );
        assert_eq!(fs::read(&dest).unwrap(), b"old");
        assert_eq!(leftovers(&dir), ["m.bin"]);
    }

    #[test]
    fn connection_cut_midway_fails_and_leaves_nothing() {
        let dir = temp_dir("cut");
        let dest = dir.join("m.bin");
        // 1000 バイトのモデルを、1000 バイトと名乗って送り始め、途中で切る
        let base = serve(vec![ok(BODY, 1000)]);
        let err = fetch_verified(
            &format!("{base}/m.bin"),
            &sha_hex(BODY),
            1000,
            &dest,
            &mut |_, _| {},
            &Stop::never(),
            TEST_NET,
        )
        .unwrap_err();
        assert!(matches!(err, DownloadError::Io(_) | DownloadError::Http(_)), "{err:?}");
        wait_until_clean(&dir, &[]);
    }

    #[test]
    fn not_found_fails_and_leaves_nothing() {
        let dir = temp_dir("404");
        let dest = dir.join("m.bin");
        let base = serve(vec![(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
            Duration::ZERO,
        )]);
        let err =
            fetch(&format!("{base}/m.bin"), &sha_hex(BODY), &dest, &Stop::never()).unwrap_err();
        assert!(matches!(err, DownloadError::Http(ureq::Error::StatusCode(404))), "{err:?}");
        wait_until_clean(&dir, &[]);
    }

    #[test]
    fn follows_a_redirect_like_hugging_face() {
        let dir = temp_dir("redirect");
        let dest = dir.join("m.bin");
        // Hugging Face の resolve は、別のホスト（CDN）へ転送する
        let redirect = b"HTTP/1.1 302 Found\r\nLocation: /real.bin\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
        let base = serve(vec![(redirect.to_vec(), Duration::ZERO), ok(BODY, BODY.len())]);
        fetch(&format!("{base}/m.bin"), &sha_hex(BODY), &dest, &Stop::never()).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), BODY);
    }

    #[test]
    fn stop_returns_at_once_even_while_the_connection_hangs_and_cleans_up() {
        let dir = temp_dir("stop");
        let dest = dir.join("m.bin");
        // 本文の一部だけ送って 1.5 秒黙る
        let (part, _) = ok(&BODY[..5], BODY.len());
        let base = serve(vec![(part, Duration::from_millis(1500))]);
        let flag = Arc::new(AtomicBool::new(false));
        let stop = Stop::new({
            let flag = flag.clone();
            move || flag.load(Ordering::SeqCst)
        });
        let started = Instant::now();
        let setter = {
            let flag = flag.clone();
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(300));
                flag.store(true, Ordering::SeqCst);
            })
        };
        let err = fetch(&format!("{base}/m.bin"), &sha_hex(BODY), &dest, &stop).unwrap_err();
        setter.join().unwrap();
        assert!(matches!(err, DownloadError::Cancelled), "{err:?}");
        assert!(started.elapsed() < Duration::from_millis(1200), "{:?}", started.elapsed());
        wait_until_clean(&dir, &[]);
        assert!(!dest.exists());
    }

    #[test]
    fn a_connection_that_stops_moving_is_reported_as_stalled() {
        let dir = temp_dir("stall");
        let dest = dir.join("m.bin");
        let (part, _) = ok(&BODY[..5], BODY.len());
        let base = serve(vec![(part, Duration::from_secs(5))]);
        let err =
            fetch(&format!("{base}/m.bin"), &sha_hex(BODY), &dest, &Stop::never()).unwrap_err();
        assert!(matches!(err, DownloadError::Stalled), "{err:?}");
        assert_eq!(err.to_string(), "stalled");
        wait_until_clean(&dir, &[]);
    }

    #[test]
    fn plain_http_is_refused_in_production() {
        let dir = temp_dir("http");
        let err = fetch_verified(
            "http://example.com/m.bin",
            "00",
            1,
            &dir.join("m.bin"),
            &mut |_, _| {},
            &Stop::never(),
            NET,
        )
        .unwrap_err();
        assert_eq!(err.to_string(), "https 以外の URL は取得しません: http://example.com/m.bin");
        assert!(leftovers(&dir).is_empty());
    }

    const TREE: &str = r#"[
        {"type":"file","oid":"aa","size":1654,"path":".gitattributes"},
        {"type":"file","oid":"bb","size":77691713,"path":"ggml-tiny.bin",
         "lfs":{"oid":"BE07E048E1E599AD46341C8D2A135645097A538221678B7ACDD1B1919C6E1B21","size":77691713,"pointerSize":134}}
    ]"#;

    #[test]
    fn the_tree_api_answer_gives_the_hash_and_size() {
        let got = parse_tree(TREE, "ggml-tiny.bin").unwrap();
        assert_eq!(got.sha256, MODELS[0].sha256);
        assert_eq!(got.size, 77_691_713);
        assert!(matches!(parse_tree(TREE, "ggml-base.bin"), Err(DownloadError::BadResponse(_))));
        assert!(matches!(parse_tree("{}", "x"), Err(DownloadError::BadResponse(_))));
        let not_hex = TREE.replace("BE07", "ZZ07");
        assert!(parse_tree(&not_hex, "ggml-tiny.bin").is_err());
    }

    #[test]
    fn remote_info_reads_the_tree_from_the_server() {
        let body = TREE.as_bytes();
        let base = serve(vec![ok(body, body.len())]);
        let got = remote_info_from(&format!("{base}/api"), "ggml-tiny.bin", TEST_NET).unwrap();
        assert_eq!(got.sha256, MODELS[0].sha256);
    }

    #[test]
    fn updates_are_found_only_for_downloaded_updatable_models() {
        let dir = temp_dir("updates");
        let ggml = ggml_dir_in(&dir);
        fs::create_dir_all(&ggml).unwrap();
        for key in ["tiny", "base", "kotoba-ja", "small"] {
            let path = model_path_in(&dir, get_spec(key));
            fs::write(&path, key).unwrap();
            let sha =
                if key == "base" { "old".to_string() } else { get_spec(key).sha256.to_string() };
            write_record(&path, &sha, key.len() as u64).unwrap();
        }
        // small は照合の記録と大きさが合わない（壊れた）ので、取得済みとみなさない
        fs::write(model_path_in(&dir, get_spec("small")), "changed").unwrap();
        let mut asked = Vec::new();
        let check = find_model_updates_in(&dir, None, &mut |spec| {
            asked.push(spec.key);
            if spec.key == "tiny" {
                return Err(DownloadError::Stalled);
            }
            Ok(RemoteFile { sha256: spec.sha256.into(), size: spec.size })
        });
        assert_eq!(asked, ["tiny", "base"]);
        assert_eq!((check.checked, check.failed), (1, 1));
        assert_eq!(check.updates.len(), 1);
        assert_eq!(check.updates[0].key, "base");
        assert_eq!(check.updates[0].local, "old");
        assert_eq!(check.updates[0].remote, get_spec("base").sha256);
        assert!(needs_download_in(&dir, "small"));
        assert!(!needs_download_in(&dir, "tiny"));
        assert!(needs_download_in(&dir, "medium"));
    }

    /// 本物の取得先（Hugging Face）から 1 回だけ取得して、SHA-256 が合うことを確かめる。
    /// `SNIPSYNC_REAL_MODEL=base cargo test -p snipsync-whisper real_download -- --ignored --nocapture`
    /// SNIPSYNC_MODELS_DIR を渡すと、その下の ggml/ に置いて残す（比較の文字起こしに使う）。
    #[test]
    #[ignore = "本物の Hugging Face につなぐ（tiny は約 78MB、base は約 148MB）"]
    fn real_download() {
        let key = std::env::var("SNIPSYNC_REAL_MODEL").unwrap_or_else(|_| "tiny".into());
        let spec = get_spec(&key);
        let keep = std::env::var_os("SNIPSYNC_MODELS_DIR").map(PathBuf::from);
        let dir = keep.clone().unwrap_or_else(|| temp_dir("real"));
        let dest = model_path_in(&dir, spec);
        let url = download_url(spec, spec.revision);
        let started = Instant::now();
        let mut last = 0;
        let got = fetch_verified(
            &url,
            spec.sha256,
            spec.size,
            &dest,
            &mut |d, t| {
                if d / 50_000_000 != last {
                    last = d / 50_000_000;
                    println!("  {d} / {t}");
                }
            },
            &Stop::never(),
            NET,
        )
        .unwrap();
        let sha = sha256_of(&got).unwrap();
        println!(
            "取得: {} ← {url}\nSHA-256: {sha}\n大きさ: {} バイト（{:.1} 秒）",
            got.display(),
            fs::metadata(&got).unwrap().len(),
            started.elapsed().as_secs_f64()
        );
        assert_eq!(sha, spec.sha256);
        assert_eq!(fs::metadata(&got).unwrap().len(), spec.size);
        let remote = remote_info(spec).unwrap();
        println!("置き場の main: {} ({} バイト)", remote.sha256, remote.size);
        if keep.is_none() {
            let _ = fs::remove_dir_all(&dir);
        }
    }
}
