//! 取得した本物の auto-editor で、起動と、組み立てたコマンドが通ることを確かめる（ふだんは走らせない）。
//!
//! ```text
//! set SNIPSYNC_AE=<auto-editor.exe のパス>
//! set SNIPSYNC_WORK=<作業用のフォルダー>   （テスト用の音声と v1 JSON を置く。Python 版との比べ合わせに使う）
//! cargo test -p snipsync-autoeditor --test real_binary -- --ignored --nocapture
//! ```

use std::ffi::OsString;
use std::path::PathBuf;
use std::process::Command;

use snipsync_autoeditor::aebin::{AE_VERSION, asset, sha256_of};
use snipsync_autoeditor::commands::{AUDIO_ONLY_TIMEBASE, build_v1_export_cmd, to_strings};
use snipsync_autoeditor::run::{Finished, run_streaming};

fn ae() -> PathBuf {
    let path = PathBuf::from(
        std::env::var_os("SNIPSYNC_AE").expect("SNIPSYNC_AE に auto-editor.exe のパス"),
    );
    assert_eq!(
        sha256_of(&path).unwrap(),
        asset().sha256,
        "固定版（{AE_VERSION}）の SHA-256 と違う"
    );
    path
}

#[test]
#[ignore = "本物の auto-editor が要る"]
fn help_lists_the_flags_we_use() {
    let mut text = String::new();
    let cmd: Vec<OsString> = vec![ae().into(), "--help".into()];
    let got =
        run_streaming(&cmd, &mut |line, _| text.push_str(&format!("{line}\n")), &|| false).unwrap();
    println!("{text}");
    assert_eq!(got, Finished::Exited(0));
    // commands.rs が組み立てる引数のフラグ（全部）
    for flag in [
        "--margin",
        "--edit",
        "--when-inactive",
        "--export",
        "-tb",
        "--progress",
        "--output",
        "--no-open",
        "--mix-audio-streams",
        "-vn",
        "-sn",
        "-dn",
        "-vprofile",
    ] {
        assert!(text.contains(flag), "--help に {flag} が無い");
    }
}

/// 音・無音・音・無音・音のテスト用音声を、同梱の FFmpeg で作り、Rust 版の引数で v1 JSON を書き出す。
#[test]
#[ignore = "本物の auto-editor と FFmpeg が要る"]
fn v1_export_cuts_test_audio() {
    let work = PathBuf::from(
        std::env::var_os("SNIPSYNC_WORK").expect("SNIPSYNC_WORK に作業用のフォルダー"),
    );
    std::fs::create_dir_all(&work).unwrap();
    let wav = work.join("tone_gaps.wav");
    let ffmpeg =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.tools/ffmpeg/bin/ffmpeg.exe");
    let status = Command::new(ffmpeg)
        .args([
            "-y",
            "-loglevel",
            "error",
            "-f",
            "lavfi",
            "-i",
            "sine=frequency=440:duration=1",
            "-f",
            "lavfi",
            "-i",
        ])
        .arg("anullsrc=r=44100:cl=mono")
        .args(["-filter_complex"])
        .arg(
            "[1]atrim=duration=1[s1];[1]atrim=duration=1.5[s2];[0]asplit=3[a][b][c];\
             [c]atrim=duration=0.5[c2];[a][s1][b][s2][c2]concat=n=5:v=0:a=1[out]",
        )
        .args(["-map", "[out]", "-ar", "44100", "-ac", "1"])
        .arg(&wav)
        .status()
        .unwrap();
    assert!(status.success());

    let out_json = work.join("rust_v1.json");
    let cmd =
        build_v1_export_cmd(&ae(), &wav, 0.2, 4.0, &out_json, f64::from(AUDIO_ONLY_TIMEBASE), None);
    println!("{:?}", to_strings(&cmd));
    std::fs::write(work.join("rust_cmd.json"), format!("{:?}", to_strings(&cmd))).unwrap();
    let mut logs = Vec::new();
    let got =
        run_streaming(&cmd, &mut |line, level| logs.push(format!("{level:?} {line}")), &|| false)
            .unwrap();
    println!("{}", logs.join("\n"));
    assert_eq!(got, Finished::Exited(0));
    let text = std::fs::read_to_string(&out_json).unwrap();
    println!("{text}");
    assert!(text.contains("\"chunks\""));
}
