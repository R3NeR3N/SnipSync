//! 固定版の auto-editor の実物で、同梱の FFmpeg で作った合成動画（声の代わりの音と無音、音声 2 本）を
//! 実際にカットする（ふだんは走らせない。auto-editor の取得と、VAD のモデルの取得に通信が要る）。
//!
//! ```text
//! set SNIPSYNC_AE=<auto-editor.exe のパス>          （固定版。SHA-256 を確かめる）
//! set SNIPSYNC_WORK=<作業用のフォルダー>
//! cargo test -p snipsync-pipeline --test real_binary -- --ignored --nocapture --test-threads=1
//! uv run --python 3.13 python scripts/compare_pipeline_real.py <作業用のフォルダー> <auto-editor.exe のパス>
//! ```
//!
//! 出力は `<作業用のフォルダー>/rust/<形式>/`。比べ合わせのスクリプトが、同じ入力を Python 版で処理して
//! `<作業用のフォルダー>/python/<形式>/` に書き、中身を突き合わせる。

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use common::{FakeEngines, Script, seg_words, stop_flag, stub_tr};
use snipsync_autoeditor::aebin::{AE_VERSION, asset, sha256_of};
use snipsync_pipeline::backend::{RealTools, WhisperEngines};
use snipsync_pipeline::params::{Export, PipelineParams, PipelineResult};
use snipsync_pipeline::run::run_pipeline;
use snipsync_pipeline::{Callbacks, Level, Stop};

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

fn work() -> PathBuf {
    let w = PathBuf::from(
        std::env::var_os("SNIPSYNC_WORK").expect("SNIPSYNC_WORK に作業用のフォルダー"),
    );
    std::fs::create_dir_all(&w).unwrap();
    w
}

fn ffmpeg() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../.tools/ffmpeg/bin/ffmpeg.exe")
}

/// 音（声の代わり）と無音を交互に持つ、音声 2 本の動画（29.97fps）。映像は H.264（OpenH264）・MPEG-4 Part 2・
/// HEVC（libkvazaar。LGPL 版の FFmpeg に x265 は無い）。
fn make_video(path: &Path, seconds: u32, size: &str, codec: &str) {
    if path.exists() {
        return;
    }
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    // 9 秒の動画は 3 か所に音。長い動画（停止の確かめ）は、4 秒ごとに 2.5 秒の音を最後まで繰り返す
    let gate = if seconds <= 10 {
        "(between(t,0.5,2.0)+between(t,3.2,5.0)+between(t,6.5,7.3))"
    } else {
        "gt(mod(t,4),1.5)"
    };
    let a1 = format!("aevalsrc=exprs='0.5*sin(2*PI*220*t)*{gate}':s=48000:d={seconds}");
    let a2 = format!("aevalsrc=exprs='0.4*sin(2*PI*330*t)*{gate}':s=48000:d={seconds}");
    let v = format!("testsrc2=size={size}:rate=30000/1001:duration={seconds}");
    // この版の kvazaar は AVX2 の処理で落ちる（0xC0000005）ので、SIMD を使わない
    let extra: &[&str] = if codec == "libkvazaar" { &["-kvazaar-params", "cpuid=0"] } else { &[] };
    let status = Command::new(ffmpeg())
        .args(["-y", "-loglevel", "error", "-f", "lavfi", "-i", &v, "-f", "lavfi", "-i", &a1])
        .args(["-f", "lavfi", "-i", &a2, "-map", "0:v", "-map", "1:a", "-map", "2:a"])
        .args(["-c:v", codec, "-pix_fmt", "yuv420p", "-c:a", "aac", "-b:a", "96k"])
        .args(extra)
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "ffmpeg で合成動画を作れない");
}

fn input() -> PathBuf {
    let p = work().join("input").join("clip.mp4");
    make_video(&p, 9, "320x180", "libopenh264");
    p
}

fn fresh_dir(p: &Path) -> PathBuf {
    if p.exists() {
        std::fs::remove_dir_all(p).unwrap();
    }
    std::fs::create_dir_all(p).unwrap();
    p.to_path_buf()
}

type Logs = Arc<Mutex<Vec<(String, Level)>>>;

fn callbacks(stop: Stop) -> (Callbacks, Logs) {
    let logs: Logs = Arc::default();
    let l = logs.clone();
    let cb = Callbacks::new(
        move |m, lvl| {
            println!("[{}] {m}", lvl.as_str());
            l.lock().unwrap().push((m.to_string(), lvl));
        },
        stop,
        stub_tr,
    );
    (cb, logs)
}

/// 区間（chunks）を、比べ合わせ用に JSON で残す。
fn dump_result(out: &Path, res: &PipelineResult) {
    let chunks: Vec<String> =
        res.chunks.iter().map(|c| format!("[{}, {}, {:?}]", c.start, c.end, c.speed)).collect();
    let cues: Vec<String> =
        res.cues.iter().map(|c| format!("[{:?}, {:?}, {:?}]", c.start, c.end, c.text)).collect();
    let text = format!(
        "{{\"ok\": {}, \"chunks_tb\": {:?}, \"chunks\": [{}], \"cues\": [{}], \"markers_added\": {}}}\n",
        res.ok,
        res.chunks_tb,
        chunks.join(", "),
        cues.join(", "),
        res.markers_added
    );
    std::fs::write(
        out.parent()
            .unwrap()
            .join(format!("{}.result.json", out.file_name().unwrap().to_string_lossy())),
        text,
    )
    .unwrap();
}

#[test]
#[ignore = "本物の auto-editor と FFmpeg が要る"]
fn cuts_a_synthetic_video_into_every_format() {
    let ae = ae();
    let inp = input();
    for export in [Export::Premiere, Export::Resolve, Export::FinalCutPro, Export::Media] {
        let out = fresh_dir(&work().join("rust").join(export.key()));
        let mut p = PipelineParams::new(0.2, 4.0, export, false, "small");
        p.markers = true;
        p.keep_chunks = true;
        let (cb, logs) = callbacks(Stop::never());
        let started = Instant::now();
        let res = run_pipeline(
            &ae,
            &inp,
            &out,
            &p,
            &cb,
            &RealTools::new(),
            &mut WhisperEngines::new(),
            None,
        );
        println!(
            "{} → {:?}（{:.1} 秒）",
            export.key(),
            res.timeline_path,
            started.elapsed().as_secs_f64()
        );
        dump_result(&out, &res);
        assert!(res.ok, "{:?}", logs.lock().unwrap());
        let timeline = res.timeline_path.as_ref().unwrap();
        assert!(timeline.exists());
        let logs = logs.lock().unwrap();
        assert!(!logs.iter().any(|(_, l)| *l == Level::Error), "{logs:?}");
        // 入力の隣に、この処理の _tracks は残らない
        assert!(!inp.parent().unwrap().join("clip_tracks").exists());
        match export {
            Export::Resolve | Export::FinalCutPro => {
                let xml = std::fs::read_to_string(timeline).unwrap();
                // auto-editor は resolve のときだけ、2 本目からの音声を _tracks の WAV に分ける（final-cut-pro は元の動画だけ）
                if export == Export::Resolve {
                    assert!(
                        out.join("clip_tracks").is_dir(),
                        "多トラックの _tracks が出力先へ移っている"
                    );
                    assert!(xml.contains(&common::fwd(&out.join("clip_tracks"))));
                    assert!(logs.iter().any(|(m, _)| m.starts_with("log_tracks_relocated")));
                }
                assert!(!xml.contains(&common::fwd(&inp.parent().unwrap().join("clip_tracks"))));
                // handoff §6 の 2: 29.97fps は分数のまま
                assert!(xml.contains("1001/30000s"), "frameDuration が NTSC の分数でない");
            }
            Export::Premiere => {
                assert!(!out.join("clip_tracks").exists());
                let xml = std::fs::read_to_string(timeline).unwrap();
                assert!(xml.contains("<marker>"), "カット点のマーカー");
            }
            Export::Media => {
                assert!(std::fs::metadata(timeline).unwrap().len() > 1000);
            }
        }
        if export == Export::Resolve {
            assert!(out.join("clip_markers.edl").exists(), "Resolve のマーカーは EDL");
        }
    }
}

/// 映像が MPEG-4 Part 2・HEVC の .mp4 も、メディアを書き出せる。auto-editor は入力と同じコーデックで書くので、
/// H.264 にしか無い `-vprofile high` を付けない（付けると必ず失敗した。PITFALLS 2026-12-11）。
/// 比べ合わせのスクリプトが、同じ入力を Python 版で処理して突き合わせる。
#[test]
#[ignore = "本物の auto-editor と FFmpeg が要る"]
fn non_h264_media_export_succeeds() {
    let ae = ae();
    // kvazaar は縦横が 8 の倍数でないと作れない
    for (dir, name, codec, size, expect) in [
        ("input_mpeg4", "part2.mp4", "mpeg4", "320x180", "mpeg4"),
        ("input_hevc", "hevc.mp4", "libkvazaar", "320x184", "hevc"),
    ] {
        let inp = work().join(dir).join(name);
        make_video(&inp, 9, size, codec);
        assert_eq!(
            snipsync_media::probe::probe_video_codec(&inp).as_deref(),
            Some(expect),
            "{name}"
        );
        let out = fresh_dir(&work().join("rust").join(format!("media_{expect}")));
        let mut p = PipelineParams::new(0.2, 4.0, Export::Media, false, "small");
        p.keep_chunks = true;
        let (cb, logs) = callbacks(Stop::never());
        let res = run_pipeline(
            &ae,
            &inp,
            &out,
            &p,
            &cb,
            &RealTools::new(),
            &mut WhisperEngines::new(),
            None,
        );
        dump_result(&out, &res);
        let logs = logs.lock().unwrap();
        assert!(res.ok, "{name}: {logs:?}");
        let made = res.timeline_path.as_ref().unwrap();
        assert!(std::fs::metadata(made).unwrap().len() > 1000, "{name}");
        // auto-editor は入力と同じコーデックで書き出す
        assert_eq!(
            snipsync_media::probe::probe_video_codec(made).as_deref(),
            Some(expect),
            "{name}"
        );
    }
}

/// 字幕つき（文字起こしだけ偽物。音声の読み込み・組み立て・声の検出は本物）。
#[test]
#[ignore = "本物の auto-editor と FFmpeg と、VAD のモデル（初回は取得）が要る"]
fn subtitles_with_real_audio_and_a_fake_transcriber() {
    let ae = ae();
    let inp = input();
    let out = fresh_dir(&work().join("rust").join("srt"));
    let mut p = PipelineParams::new(0.2, 4.0, Export::Premiere, true, "small");
    p.markers = true;
    p.txt = true;
    p.punctuate = false;
    let script = Script {
        segments: vec![
            seg_words(0.1, 1.4, "最初の音", &[(0.1, 0.7, "最初"), (0.7, 1.4, "の音")]),
            seg_words(1.6, 3.2, "次の音", &[(1.6, 2.2, "次"), (2.2, 3.2, "の音")]),
        ],
        language: Some("ja".into()),
        ..Script::default()
    };
    let mut engines = FakeEngines::new(script);
    let (cb, logs) = callbacks(Stop::never());
    let res = run_pipeline(&ae, &inp, &out, &p, &cb, &RealTools::new(), &mut engines, None);
    dump_result(&out, &res);
    assert!(res.ok && res.srt_path.is_some(), "{:?}", logs.lock().unwrap());
    let len = engines.script.seen_len.lock().unwrap()[0];
    let kept: i64 = res.chunks.iter().filter(|c| c.speed < 99999.0).map(|c| c.end - c.start).sum();
    println!("字幕用の音声: {len} サンプル / 残す区間: {kept} フレーム @ {}", res.chunks_tb);
    assert!(len > 0);
    assert!(!out.join("clip_temp_audio.wav").exists());
}

/// 処理の途中で止めたら、auto-editor のプロセスが残らない。書きかけのメディアも残さない（Python 版と同じ）。
#[test]
#[ignore = "本物の auto-editor と FFmpeg が要る"]
fn stopping_leaves_no_auto_editor_process_and_no_half_written_media() {
    let ae = ae();
    let long = work().join("input_long").join("long.mp4");
    make_video(&long, 240, "1280x720", "libopenh264");
    let out = fresh_dir(&work().join("rust").join("stop"));
    let p = PipelineParams::new(0.2, 4.0, Export::Media, false, "small");
    let (flag, stop) = stop_flag();
    let f = flag.clone();
    let timer = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(1000));
        f.store(true, Ordering::SeqCst);
    });
    let (cb, _logs) = callbacks(stop);
    let started = Instant::now();
    let res = run_pipeline(
        &ae,
        &long,
        &out,
        &p,
        &cb,
        &RealTools::new(),
        &mut WhisperEngines::new(),
        None,
    );
    let took = started.elapsed();
    timer.join().unwrap();
    println!("停止まで {:.2} 秒: {res:?}", took.as_secs_f64());
    assert!(res.stopped && !res.ok);
    assert!(took < Duration::from_secs(30), "停止が効いていない");
    let image = ae.file_name().unwrap().to_string_lossy().into_owned();
    // Job Object を閉じたあと、プロセスが消えるまで少し待つ
    let mut alive = true;
    for _ in 0..50 {
        let list = Command::new("tasklist")
            .args(["/FI", &format!("IMAGENAME eq {image}"), "/NH"])
            .output()
            .unwrap();
        alive = String::from_utf8_lossy(&list.stdout).contains(&image);
        if !alive {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(!alive, "{image} が残っている");
    assert!(!out.join("long_snipsynced.mp4").exists(), "書きかけのメディアが残っている");
    assert!(!long.parent().unwrap().join("long_tracks").exists());
}
