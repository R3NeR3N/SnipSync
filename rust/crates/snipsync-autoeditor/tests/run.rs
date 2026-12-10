//! 子プロセスの起動・出力の読み取り・中断を、本物のプロセス（cmd・PowerShell）で確かめる。
//! 孫のプロセスまで止まること、アプリが落ちても残らないこと（Job Object）を含む。

use std::ffi::OsString;
use std::io::{BufRead, BufReader};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use snipsync_autoeditor::LogLevel;
use snipsync_autoeditor::run::{Finished, kill_running_children, run_streaming};

fn cmd(args: &[&str]) -> Vec<OsString> {
    args.iter().map(OsString::from).collect()
}

/// 孫として ping を起動し、その PID を "PID=..." と 1 行出してから、長く待つ PowerShell。
fn spawns_grandchild() -> Vec<OsString> {
    cmd(&[
        "powershell.exe",
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "$p = Start-Process ping.exe -ArgumentList '-n','120','127.0.0.1' -PassThru -WindowStyle Hidden; \
         Write-Output \"PID=$($p.Id)\"; Start-Sleep -Seconds 120",
    ])
}

/// 行の中の "PID=数字"（アプリ役の出力は、テストの名前の表示と同じ行に続く）。
fn pid_in(line: &str) -> Option<u32> {
    line.split_once("PID=")?.1.trim().parse().ok()
}

fn alive(pid: u32) -> bool {
    let out = Command::new("tasklist")
        .args(["/FI", &format!("PID eq {pid}"), "/NH", "/FO", "CSV"])
        .output()
        .unwrap();
    String::from_utf8_lossy(&out.stdout).contains(&format!("\"{pid}\""))
}

/// pid のプロセスが、limit 以内に消えるか。
fn disappears(pid: u32, limit: Duration) -> bool {
    let start = Instant::now();
    while start.elapsed() < limit {
        if !alive(pid) {
            return true;
        }
        thread::sleep(Duration::from_millis(200));
    }
    false
}

#[test]
fn logs_lines_with_levels_and_returns_the_exit_code() {
    let mut logs = Vec::new();
    let got = run_streaming(
        &cmd(&[
            "cmd.exe",
            "/d",
            "/c",
            "echo hello& echo ERROR: bad 1>&2& echo.& echo Warning x& exit /b 3",
        ]),
        &mut |line, level| logs.push((line.to_string(), level)),
        &|| false,
    )
    .unwrap();
    assert_eq!(got, Finished::Exited(3));
    assert_eq!(
        logs,
        [
            ("hello".to_string(), LogLevel::Info),
            ("ERROR: bad".to_string(), LogLevel::Error), // 標準エラーも同じ流れで読む
            ("Warning x".to_string(), LogLevel::Warn),
        ]
    );
}

/// 子が出したバイトを、UTF-8 として読む（壊れたバイトは U+FFFD、改行は \r\n・\r・\n）。
/// cmd の echo はコードページで書くので、UTF-8 のファイルを type で、そのまま流す。
#[test]
fn output_bytes_are_read_as_utf8_with_replacement() {
    let file = std::env::temp_dir().join(format!("snipsync-run-utf8-{}.txt", std::process::id()));
    std::fs::write(&file, b"\xe6\x97\xa5\xe6\x9c\xac\xe8\xaa\x9e\r\nbad \xff byte\rlast exception")
        .unwrap();
    let mut logs = Vec::new();
    let got = run_streaming(
        &[OsString::from("cmd.exe"), "/d".into(), "/c".into(), "type".into(), file.clone().into()],
        &mut |line, level| logs.push((line.to_string(), level)),
        &|| false,
    )
    .unwrap();
    let _ = std::fs::remove_file(&file);
    assert_eq!(got, Finished::Exited(0));
    assert_eq!(
        logs,
        [
            ("日本語".to_string(), LogLevel::Info),
            ("bad \u{fffd} byte".to_string(), LogLevel::Info),
            ("last exception".to_string(), LogLevel::Error),
        ]
    );
}

#[test]
fn missing_program_is_not_found() {
    let err = run_streaming(&cmd(&["no-such-program-snipsync.exe"]), &mut |_, _| {}, &|| false)
        .unwrap_err();
    assert_eq!(err.kind(), std::io::ErrorKind::NotFound);
}

/// 何も出力しない間でも、停止はすぐ効き、孫のプロセスまで止まる。
#[test]
fn stop_kills_the_whole_tree_even_without_output() {
    let pid = Arc::new(Mutex::new(None));
    let seen = pid.clone();
    let start = Instant::now();
    let got = run_streaming(
        &spawns_grandchild(),
        &mut |line, _| *seen.lock().unwrap() = pid_in(line),
        &|| seen.lock().unwrap().is_some() && start.elapsed() > Duration::from_millis(300),
    )
    .unwrap();
    assert_eq!(got, Finished::Stopped);
    assert!(start.elapsed() < Duration::from_secs(30), "止まるまで {:?}", start.elapsed());
    let pid = pid.lock().unwrap().expect("孫の PID を読んだ");
    assert!(disappears(pid, Duration::from_secs(10)), "孫の ping（{pid}）が残った");
}

/// 窓を閉じるときの「動いている子を全部止める」。
#[test]
fn kill_running_children_stops_a_running_child() {
    let pid = Arc::new(Mutex::new(None));
    let seen = pid.clone();
    let runner = thread::spawn(move || {
        run_streaming(
            &spawns_grandchild(),
            &mut |line, _| *seen.lock().unwrap() = pid_in(line),
            &|| false,
        )
    });
    let start = Instant::now();
    while pid.lock().unwrap().is_none() {
        assert!(start.elapsed() < Duration::from_secs(30), "PowerShell が起動しない");
        thread::sleep(Duration::from_millis(50));
    }
    kill_running_children();
    let got = runner.join().unwrap().unwrap();
    assert!(matches!(got, Finished::Exited(_)), "{got:?}"); // 外から止めたので、自分で終わった扱い（Python 版と同じ）
    let pid = pid.lock().unwrap().unwrap();
    assert!(disappears(pid, Duration::from_secs(10)), "孫の ping（{pid}）が残った");
}

/// 「アプリ」役。環境変数があるときだけ動く（下の app_crash のテストが、このテストの exe を起動する）。
#[test]
fn helper_app() {
    if std::env::var_os("SNIPSYNC_HELPER_APP").is_none() {
        return;
    }
    let stop = AtomicBool::new(false);
    let _ = run_streaming(
        &spawns_grandchild(),
        &mut |line, _| {
            println!("{line}");
            use std::io::Write;
            let _ = std::io::stdout().flush();
        },
        &|| stop.load(Ordering::Relaxed),
    );
}

/// アプリ（親）が強制終了されても、auto-editor 役の子と孫は残らない（Job Object の KILL_ON_JOB_CLOSE）。
#[test]
fn children_do_not_outlive_a_crashed_app() {
    let exe = std::env::current_exe().unwrap();
    let mut app = Command::new(exe)
        .args(["helper_app", "--exact", "--nocapture", "--test-threads=1"])
        .env("SNIPSYNC_HELPER_APP", "1")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut pid = None;
    for line in BufReader::new(app.stdout.take().unwrap()).lines() {
        if let Some(p) = pid_in(&line.unwrap()) {
            pid = Some(p);
            break;
        }
    }
    let pid = pid.expect("アプリ役が孫の PID を出した");
    assert!(alive(pid));
    app.kill().unwrap(); // TerminateProcess。アプリが落ちたのと同じ（後始末のコードは走らない）
    let _ = app.wait();
    assert!(
        disappears(pid, Duration::from_secs(10)),
        "アプリが落ちたあと、孫の ping（{pid}）が残った"
    );
}
