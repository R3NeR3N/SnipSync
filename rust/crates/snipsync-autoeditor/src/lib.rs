//! SnipSync が使う auto-editor（外部の公式バイナリ）の取得・検証・コマンドの組み立て・起動。
//!
//! Python 版が正解の参照で、次のものを移した（突き合わせは `tests/golden.rs`）。
//! - [`aebin`]: `core/aebin.py`。固定版（[`aebin::AE_VERSION`]）の取得・SHA-256 の照合・置き場。
//! - [`commands`]: `core/autoeditor.py` のコマンドの組み立て（`probe_*` は除く）。
//! - [`run`]: `core/pipeline.py` の `_run_streaming`・`_follow`・`kill_running_children`。
//!   子プロセスは Windows の Job Object に入れ、アプリが落ちても残らないようにした。
//!
//! Windows 専用（Job Object と、窓を出さない起動の指定を使う）。

pub mod aebin;
pub mod commands;
pub mod run;

/// ログ 1 行の種類。Python 版の `on_log(msg, level)` の level（None・"muted"・"warn"・"error"）に当たる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LogLevel {
    /// level を付けない、ふつうの行（Python の None）。
    Info,
    /// 目立たせない行（"muted"）。
    Muted,
    /// 注意（"warn"）。
    Warn,
    /// 失敗（"error"）。
    Error,
}
