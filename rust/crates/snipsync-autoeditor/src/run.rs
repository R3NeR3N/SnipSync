//! auto-editor の起動・出力の読み取り・中断（Python 版 `core/pipeline.py` の `_run_streaming`・`_follow`・
//! `kill_running_children`）。
//!
//! Python 版との違い（どちらも、意図して変えた）:
//! - 子プロセスを Windows の Job Object に入れ、ジョブを閉じたら中のプロセスを全部止める設定
//!   （JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE）にした。アプリが落ちても、OS がジョブを閉じるので、auto-editor が残らない。
//!   止めるときは、`taskkill /T` の代わりに、ジョブごと止める（孫のプロセスも止まる）。
//! - 停止の確認を、出力の行が来たときだけでなく、一定の間隔でも行う。Python 版は行が来るまで確かめないので、
//!   `--progress none` で何も出さずに長く書き出している間は、停止を押しても終わるまで止まらない。
//! - 標準入力は空にする（Python 版は親の標準入力を引き継ぐ。auto-editor は標準入力を読まない）。
//!
//! 出力の読み方は Python 版の `Popen(text=True, encoding="utf-8", errors="replace")` と同じ:
//! 標準出力と標準エラーを 1 本にまとめ、改行は \r\n・\r・\n のどれでも 1 行とし、UTF-8 として読めない
//! バイトは U+FFFD に置き換える（PITFALLS の P-6。文字化けや例外で落ちない）。

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::{self, Read};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use std::any::Any;

use process_wrap::std::{
    ChildWrapper, CommandWrap, CreationFlags, JobObject, JobObjectChild, JobObjectHandle,
    KillOnDrop,
};
use snipsync_core::pystr;

use crate::LogLevel;
use crate::commands::CREATE_NO_WINDOW;

/// 新しいプロセスグループで起動する指定（Python 版と同じ）。
pub const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

/// 停止の確認の間隔。
const POLL: Duration = Duration::from_millis(50);

/// 子プロセスの終わり方。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finished {
    /// 自分で終わった。値は終了コード（Windows の DWORD。Python 版の returncode と同じく符号なし）。
    Exited(u32),
    /// 停止を求められたので止めた（Python 版の `(-1, True)`）。
    Stopped,
}

/// バイト列を行に分ける（Python の改行の読み方: \r\n・\r・\n のどれも 1 行の終わり）。
/// 改行のバイトは UTF-8 の複数バイトの文字の途中に現れないので、先に行に分けてから文字にする。
#[derive(Debug, Default)]
pub struct LineSplitter {
    buf: Vec<u8>,
    after_cr: bool,
}

impl LineSplitter {
    /// 読んだバイトを足し、終わった行を返す。
    pub fn push(&mut self, data: &[u8]) -> Vec<String> {
        let mut lines = Vec::new();
        for &b in data {
            if std::mem::take(&mut self.after_cr) && b == b'\n' {
                continue; // \r\n の \n（\r で行は終わっている）
            }
            match b {
                b'\r' => {
                    lines.push(self.take());
                    self.after_cr = true;
                }
                b'\n' => lines.push(self.take()),
                _ => self.buf.push(b),
            }
        }
        lines
    }

    /// 出力の終わり。改行で終わっていない最後の行があれば返す。
    pub fn finish(&mut self) -> Option<String> {
        (!self.buf.is_empty()).then(|| self.take())
    }

    fn take(&mut self) -> String {
        String::from_utf8_lossy(&std::mem::take(&mut self.buf)).into_owned()
    }
}

/// 1 行をログに出す形にする（Python 版 `_follow` の分類）。右端の空白を落とし、空なら出さない。
/// 小文字にして error・failed・exception を含めば失敗、warning・warn を含めば注意。
pub fn classify(line: &str) -> Option<(&str, LogLevel)> {
    let line = pystr::rstrip(line);
    if line.is_empty() {
        return None;
    }
    let lower = line.to_lowercase();
    let level = if ["error", "failed", "exception"].iter().any(|k| lower.contains(k)) {
        LogLevel::Error
    } else if ["warning", "warn"].iter().any(|k| lower.contains(k)) {
        LogLevel::Warn
    } else {
        LogLevel::Info
    };
    Some((line, level))
}

/// 動いている子プロセスのジョブ。窓を閉じるとき、まとめて止める（[`kill_running_children`]）。
static LIVE: LazyLock<Mutex<HashMap<u64, JobObjectHandle>>> = LazyLock::new(Default::default);
static NEXT_ID: AtomicU64 = AtomicU64::new(0);

/// LIVE から外す（ジョブの複製を持ったままだと、ジョブが閉じず、KILL_ON_JOB_CLOSE が効かない）。
struct Registered(u64);

impl Drop for Registered {
    fn drop(&mut self) {
        if let Ok(mut live) = LIVE.lock() {
            live.remove(&self.0);
        }
    }
}

/// 動いている auto-editor を、すべて止める（窓を閉じるとき）。止めるのを待たない。
pub fn kill_running_children() {
    let jobs: Vec<JobObjectHandle> = match LIVE.lock() {
        Ok(live) => live.values().cloned().collect(),
        Err(_) => return,
    };
    for job in jobs {
        let _ = job.terminate(1);
    }
}

/// コマンド（先頭がプログラム）を起動し、出力を 1 行ずつ on_log に渡す。should_stop() が真になったら、
/// ジョブごと止めて [`Finished::Stopped`] を返す。プログラムが無ければ `ErrorKind::NotFound` のエラー。
pub fn run_streaming(
    cmd: &[OsString],
    on_log: &mut dyn FnMut(&str, LogLevel),
    should_stop: &dyn Fn() -> bool,
) -> io::Result<Finished> {
    let (program, args) = cmd.split_first().expect("コマンドは空でない");
    let (mut reader, writer) = io::pipe()?;
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null()).stdout(writer.try_clone()?).stderr(writer);
    let mut wrap = CommandWrap::from(command);
    wrap.wrap(CreationFlags(CREATE_NEW_PROCESS_GROUP | CREATE_NO_WINDOW))
        .wrap(KillOnDrop) // ジョブの作成時に KILL_ON_JOB_CLOSE を付けさせる（JobObject より先に登録）
        .wrap(JobObject);
    let mut child = wrap.spawn()?;
    drop(wrap); // 書き口の複製を閉じる。子と孫が全部終われば、読み口が終わりになる

    let job = (&*child as &dyn Any)
        .downcast_ref::<JobObjectChild>()
        .expect("最後に登録した JobObject が一番外側")
        .job_handle()
        .clone();
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    LIVE.lock().expect("動いている子の一覧").insert(id, job);
    let registered = Registered(id);

    let (tx, rx) = mpsc::channel::<String>();
    let reading = thread::spawn(move || {
        let mut splitter = LineSplitter::default();
        let mut buf = [0u8; 8192];
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) | Err(_) => break,
                Ok(n) => n,
            };
            for line in splitter.push(&buf[..n]) {
                if tx.send(line).is_err() {
                    return;
                }
            }
        }
        if let Some(line) = splitter.finish() {
            let _ = tx.send(line);
        }
    });

    let result = follow(&mut *child, &rx, on_log, should_stop);
    drop(registered); // 先に一覧から外す（この後 child を落とすと、ジョブが閉じる）
    drop(rx);
    if result.as_ref().map_or(true, |f| *f == Finished::Stopped) {
        let _ = child.kill(); // ジョブごと止めて、終わるのを待つ
    }
    drop(child);
    let _ = reading.join();
    result
}

fn follow(
    child: &mut dyn ChildWrapper,
    rx: &mpsc::Receiver<String>,
    on_log: &mut dyn FnMut(&str, LogLevel),
    should_stop: &dyn Fn() -> bool,
) -> io::Result<Finished> {
    loop {
        match rx.recv_timeout(POLL) {
            Ok(line) => {
                if should_stop() {
                    return Ok(Finished::Stopped);
                }
                if let Some((text, level)) = classify(&line) {
                    on_log(text, level);
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if should_stop() {
                    return Ok(Finished::Stopped);
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
    // 出力が終わった。ジョブの中が全部終わるまで待つ（待つ間も停止を確かめる）
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if should_stop() {
            return Ok(Finished::Stopped);
        }
        thread::sleep(POLL);
    };
    if should_stop() {
        return Ok(Finished::Stopped); // Python 版と同じく、終わった直後に停止が押されていたら、止めた扱い
    }
    Ok(Finished::Exited(status.code().map_or(u32::MAX, |c| c as u32)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crlf_split_across_reads_is_one_line_break() {
        let mut s = LineSplitter::default();
        assert_eq!(s.push(b"a\r"), ["a"]);
        assert!(s.push(b"\nb").is_empty());
        assert_eq!(s.finish().as_deref(), Some("b"));
        assert_eq!(s.finish(), None);
    }
}
