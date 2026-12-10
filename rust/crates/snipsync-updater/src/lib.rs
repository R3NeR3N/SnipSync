//! SnipSync 本体の自動更新（Python 版 `core/updater.py` と `gui/update_logic.py`）。画面に依存しない。
//!
//! - 確認: GitHub Releases の「最新の正式版」（プレリリースは含まれない）を 1 回だけ読む（[`release::fetch_latest`]）。
//! - 取得: リリースの SnipSync.exe を、GitHub が付けた SHA-256（API の `digest`）と照合してから使う
//!   （[`install::download`]）。`digest` が無いリリースは、勝手に入れ替えない（案内だけ）。
//! - 差し替え: いまの exe を `.old` に改名し、新しい exe を同じ名前で置いて起動する（[`install::swap_and_relaunch`]）。
//! - 設定（自動確認の有無・最後に確認した日時・通知しない版）は `%APPDATA%/SnipSync/update.json`（[`state`]。Python 版と共有）。
//!
//! 署名つきの更新（tauri-plugin-updater）は使わない（署名の秘密鍵を扱うことになるため）。照合は GitHub の digest。
//! 純粋な関数は、Python 版の正解データ（`rust/golden/updater.json`）と全件ちょうど一致を `tests/golden.rs` が確かめる。

pub mod findings;
pub mod install;
pub mod release;
pub mod state;
pub mod version;

use std::fmt;

/// 本体のリポジトリ。
pub const REPO: &str = "R3NeR3N/SnipSync";
/// 最新の正式版を返す API。
pub const API_URL: &str = "https://api.github.com/repos/R3NeR3N/SnipSync/releases/latest";
/// リリースの添付ファイルのうち、入れ替えに使うもの（Python 版の配布物。Rust 版の配布の形が決まったら合わせる）。
pub const ASSET_NAME: &str = "SnipSync.exe";
/// 自動確認は 1 日に 1 回まで（秒）。
pub const CHECK_INTERVAL: f64 = 24.0 * 3600.0;
/// 画面に出すリリースの説明文の長さの上限（文字）。
pub const NOTES_LIMIT: usize = 1800;
/// API の待ち時間（秒）。
pub(crate) const API_TIMEOUT: u64 = 10;
/// ダウンロードの待ち時間（接続と、1 回ごとの読み取り。秒）。
pub(crate) const READ_TIMEOUT: u64 = 60;
/// ダウンロードで 1 回に読む大きさ。
pub(crate) const CHUNK: usize = 1 << 20;

/// 送る User-Agent（Python 版と同じ `SnipSync/<版>`）。
pub fn user_agent(version: &str) -> String {
    format!("SnipSync/{version}")
}

/// 確認・取得・差し替えの失敗。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UpdateError {
    /// 利用者の「停止」で取得をやめた（Python 版 `UpdateCancelled`）。
    Cancelled,
    /// 確認・取得・差し替えのどれかに失敗した（Python 版 `UpdateError`）。利用者に見せてよい原因が入っている。
    Failed(String),
}

impl fmt::Display for UpdateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Cancelled => f.write_str("cancelled"),
            Self::Failed(m) => f.write_str(m),
        }
    }
}

impl std::error::Error for UpdateError {}
