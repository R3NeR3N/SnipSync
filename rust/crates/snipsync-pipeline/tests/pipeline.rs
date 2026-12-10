//! 処理の流れ（run_pipeline）を、auto-editor・FFmpeg・VAD・話者分離・文字起こしを偽物に差し替えて確かめる。
//! Python 版の tests/test_pipeline.py・tests/test_pipeline_v2.py のうち、Rust に意味のあるものを移した
//! （名前の対応はテストの説明に書く）。

mod common;

use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};

use common::*;
use snipsync_core::manualcuts::{Action, ManualEdit};
use snipsync_pipeline::params::{CutMode, Export, PendingPaths};
use snipsync_pipeline::text::Device;
use snipsync_pipeline::{Level, Progress};

fn ja_two_speakers() -> Script {
    Script {
        segments: vec![
            seg_words(0.0, 2.0, "こんにちは", &[(0.0, 1.0, "こんにちは")]),
            seg_words(3.0, 5.0, "お願いします", &[(3.0, 4.0, "お願いします")]),
        ],
        language: Some("ja".into()),
        ..Script::default()
    }
}

fn two_speaker_tools() -> FakeTools {
    FakeTools {
        fps: Some(10.0),
        input_audio: zeros(20),
        diar: Some(Ok(vec![(0.0, 2.5, 5), (2.5, 6.0, 9)])),
        ..FakeTools::default()
    }
}

// ── test_pipeline.py ─────────────────────────────────────────────────────────────

/// test_pipeline_no_srt
#[test]
fn no_srt() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools::default();
    let mut p = base_params();
    p.export = Export::Resolve;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok && !o.res.stopped);
    assert_eq!(o.res.timeline_path, Some(out.join("input_snipsynced.fcpxml")));
    assert_eq!(o.res.srt_path, None);
    assert!(o.logs.contains(&("x".to_string(), Level::Plain)));
    assert!(!out.join("input_temp_audio.wav").exists());
}

/// test_pipeline_with_srt_success（ダミーの動画は読めないので、auto-editor の WAV から文字にする）
#[test]
fn with_srt_success() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools::default();
    let mut p = base_params();
    p.do_srt = true;
    let script = Script {
        segments: vec![seg(0.5, 2.3, "Hello world"), seg(3.1, 5.0, "This is SnipSync")],
        language: Some("en".into()),
        ..Script::default()
    };
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(script));
    assert!(o.res.ok && !o.res.stopped);
    assert_eq!(o.res.timeline_path, Some(out.join("input_snipsynced.xml")));
    assert_eq!(o.res.srt_path, Some(out.join("input.srt")));
    // Python 版は Windows でテキストとして書く（改行は CRLF）。中身は同じ
    let bytes = std::fs::read(out.join("input.srt")).unwrap();
    assert_eq!(
        String::from_utf8(bytes).unwrap(),
        "1\r\n00:00:00,500 --> 00:00:02,300\r\nHello world\r\n\r\n2\r\n00:00:03,100 --> 00:00:05,000\r\nThis is SnipSync\r\n\r\n"
    );
    assert!(!out.join("input_temp_audio.wav").exists());
    assert!(tools.cmds().iter().any(|c| c.contains(&"-vn".to_string())));
}

/// test_pipeline_should_stop 3a: 最初から止まっている
#[test]
fn stopped_at_the_very_beginning() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools::default();
    let (flag, stop) = stop_flag();
    flag.store(true, Ordering::SeqCst);
    let mut p = base_params();
    p.export = Export::Resolve;
    p.do_srt = true;
    let o = run_with(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()), stop);
    assert!(!o.res.ok && o.res.stopped);
    assert!(o.res.timeline_path.is_none() && o.res.srt_path.is_none());
    assert!(tools.cmds().is_empty());
}

/// test_pipeline_should_stop 3b: auto-editor の実行中に停止が押された
#[test]
fn stopped_while_auto_editor_runs() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let (flag, stop) = stop_flag();
    let f = flag.clone();
    let tools = FakeTools {
        on_run: Some(Box::new(move |_| f.store(true, Ordering::SeqCst))),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.export = Export::Resolve;
    p.do_srt = true;
    let o = run_with(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()), stop);
    assert!(!o.res.ok && o.res.stopped);
    assert!(o.res.timeline_path.is_none() && o.res.srt_path.is_none());
    assert!(!out.join("input_temp_audio.wav").exists());
    assert!(o.has_log("log_stopped"));
}

/// test_pipeline_should_stop 3c ・ test_stop_during_transcription_...: 文字起こしの途中で止めたら、字幕を作らない
#[test]
fn stopped_during_transcription_leaves_no_srt() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let (flag, stop) = stop_flag();
    let tools = FakeTools { fps: Some(10.0), v1: v1(&[(0, 60, 1.0)]), ..FakeTools::default() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    let script = Script {
        segments: vec![seg(0.0, 0.9, "文0"), seg(1.0, 1.9, "文1")],
        stop_on_transcribe: Some(flag),
        ..Script::default()
    };
    let o = run_with(&inp, &out, &p, &tools, &mut FakeEngines::new(script), stop);
    assert!(o.res.ok && o.res.stopped && o.res.srt_path.is_none());
    assert!(!out.join("input.srt").exists());
    assert!(o.has_log("log_stopped") && !o.has_log_prefix("log_unexpected"));
}

/// test_pipeline_ae_failed
#[test]
fn auto_editor_failure_is_logged_with_the_exit_code() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { rc: 127, ..FakeTools::default() };
    let mut p = base_params();
    p.do_srt = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(!o.res.ok && !o.res.stopped);
    assert!(o.logs.contains(&("log_error:127".to_string(), Level::Error)));
    assert_eq!(tools.cmds().len(), 1, "字幕の段階に進まない");
}

/// test_pipeline_temp_wav_missing: auto-editor が WAV を書かなかった
#[test]
fn missing_temp_wav_is_reported() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { write_wav: false, ..FakeTools::default() };
    let mut p = base_params();
    p.do_srt = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok && o.res.srt_path.is_none());
    assert!(o.logs.contains(&("log_wav_missing".to_string(), Level::Error)));
}

/// test_pipeline_temp_wav_cleanup
#[test]
fn temp_wav_is_removed_after_transcription() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools::default();
    let mut p = base_params();
    p.do_srt = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok && o.res.srt_path.is_some());
    assert!(tools.cmds().iter().any(|c| c.iter().any(|a| a.ends_with("input_temp_audio.wav"))));
    assert!(!out.join("input_temp_audio.wav").exists());
}

/// test_pipeline_tracks_relocated_fcpxml
#[test]
fn tracks_are_moved_next_to_the_fcpxml_and_references_rewritten() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tracks_dir = tmp.path().join("input_tracks");
    let tools = FakeTools {
        tracks: Some(Tracks { dir: tracks_dir.clone(), wav: "input_1.wav".into(), reference: fwd }),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.export = Export::Resolve;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    let dest = out.join("input_tracks");
    assert!(o.res.ok);
    assert!(!tracks_dir.exists() && dest.join("input_1.wav").exists());
    assert!(o.has_log_prefix("log_tracks_relocated"));
    let text = read(o.res.timeline_path.as_ref().unwrap());
    assert!(text.contains(&fwd(&dest)) && !text.contains(&fwd(&tracks_dir)), "{text}");
}

/// test_pipeline_tracks_follow_the_output_name_and_leave_another_files_tracks_alone
#[test]
fn tracks_follow_the_output_name_and_leave_another_files_tracks_alone() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let other = out.join("input_tracks");
    std::fs::create_dir_all(&other).unwrap();
    std::fs::write(other.join("input_1.wav"), b"other file").unwrap();
    let tools = FakeTools {
        tracks: Some(Tracks {
            dir: tmp.path().join("input_tracks"),
            wav: "input_1.wav".into(),
            reference: fwd,
        }),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.export = Export::Resolve;
    p.out_stem = Some("input_2".into());
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok);
    assert_eq!(std::fs::read(other.join("input_1.wav")).unwrap(), b"other file");
    let dest = out.join("input_2_tracks");
    assert_eq!(std::fs::read(dest.join("input_1.wav")).unwrap(), b"audio");
    assert!(read(o.res.timeline_path.as_ref().unwrap()).contains(&fwd(&dest)));
}

/// test_pipeline_tracks_cleanup_premiere
#[test]
fn premiere_tracks_are_cleaned_up() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tracks_dir = tmp.path().join("input_tracks");
    let tools = FakeTools {
        tracks: Some(Tracks { dir: tracks_dir.clone(), wav: "input_1.wav".into(), reference: fwd }),
        ..FakeTools::default()
    };
    let o = run(&inp, &out, &base_params(), &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok);
    assert!(!tracks_dir.exists() && !out.join("input_tracks").exists());
    assert!(o.has_log_prefix("log_tracks_cleaned"));
}

/// test_pipeline_tracks_preexisting_preserved（handoff §6 の 4: 前からある _tracks は消さない）
#[test]
fn preexisting_tracks_are_never_deleted() {
    for export in [Export::Resolve, Export::Premiere, Export::FinalCutPro] {
        let tmp = TempDir::new();
        let (inp, out) = dirs(&tmp);
        let tracks_dir = tmp.path().join("input_tracks");
        std::fs::create_dir_all(&tracks_dir).unwrap();
        std::fs::write(tracks_dir.join("preexisting.wav"), b"keep me").unwrap();
        let mut p = base_params();
        p.export = export;
        let o =
            run(&inp, &out, &p, &FakeTools::default(), &mut FakeEngines::new(Script::default()));
        assert!(o.res.ok);
        assert_eq!(std::fs::read(tracks_dir.join("preexisting.wav")).unwrap(), b"keep me");
        assert!(!o.has_log_prefix("log_tracks_cleaned"));
    }
}

/// test_pipeline_ae_not_found
#[test]
fn missing_auto_editor_is_reported() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { not_found: true, ..FakeTools::default() };
    let o = run(&inp, &out, &base_params(), &tools, &mut FakeEngines::new(Script::default()));
    assert!(!o.res.ok);
    assert!(o.logs.iter().any(|(m, l)| m.starts_with("log_ae_missing:") && *l == Level::Error));
}

/// test_pipeline_gpu_fallback・test_gpu_failure_falls_back_to_cpu_and_the_log_says_why
#[test]
fn gpu_failure_falls_back_to_cpu_and_says_why() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { fps: Some(10.0), v1: v1(&[(0, 60, 1.0)]), ..FakeTools::default() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.use_gpu = true;
    let script = Script {
        segments: vec![seg(0.0, 1.0, "ok")],
        language: Some("ja".into()),
        gpu_error: Some(
            "Library cublas64_12.dll is not found or cannot be loaded\nsecond line".into(),
        ),
        ..Script::default()
    };
    let mut engines = FakeEngines::new(script);
    engines.gpu = true;
    let o = run(&inp, &out, &p, &tools, &mut engines);
    assert!(o.res.ok && o.res.srt_path.is_some());
    assert_eq!(engines.script.calls.load(Ordering::SeqCst), 2);
    assert!(o.logs.iter().any(|(m, l)| {
        m == "log_gpu_fallback:Library cublas64_12.dll is not found or cannot be loaded"
            && *l == Level::Warn
    }));
    assert!(o.has_log("log_device:cpu"));
}

/// test_rewrite_... ・ test_tracks_relocation_works_for_names_with_spaces_and_japanese_folders
#[test]
fn tracks_relocation_works_for_names_with_spaces_and_japanese_folders() {
    let tmp = TempDir::new();
    let (inp, out, tracks_dir) = spaced_dirs(&tmp);
    let tools = FakeTools {
        tracks: Some(Tracks {
            dir: tracks_dir.clone(),
            wav: "2026-06-20 11-04-28_1.wav".into(),
            reference: encoded,
        }),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.export = Export::Resolve;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    let dest = out.join("2026-06-20 11-04-28_tracks");
    assert!(o.res.ok && !tracks_dir.exists() && dest.join("2026-06-20 11-04-28_1.wav").exists());
    let text = read(o.res.timeline_path.as_ref().unwrap());
    assert!(text.contains(&encoded(&dest)) && !text.contains(&encoded(&tracks_dir)), "{text}");
    assert!(o.has_log_prefix("log_tracks_relocated"));
}

fn spaced_dirs(tmp: &TempDir) -> (std::path::PathBuf, std::path::PathBuf, std::path::PathBuf) {
    let inp_dir = tmp.path().join("録画 フォルダ");
    std::fs::create_dir_all(&inp_dir).unwrap();
    let inp = inp_dir.join("2026-06-20 11-04-28.mp4");
    std::fs::write(&inp, b"dummy").unwrap();
    let out = tmp.path().join("出力 先");
    std::fs::create_dir_all(&out).unwrap();
    (inp, out, inp_dir.join("2026-06-20 11-04-28_tracks"))
}

/// test_tracks_stay_in_place_when_the_references_cannot_be_rewritten
#[test]
fn tracks_stay_in_place_when_the_references_cannot_be_rewritten() {
    fn elsewhere(_: &std::path::Path) -> String {
        "Z:/not/the/real/path".into()
    }
    let tmp = TempDir::new();
    let (inp, out, tracks_dir) = spaced_dirs(&tmp);
    let tools = FakeTools {
        tracks: Some(Tracks {
            dir: tracks_dir.clone(),
            wav: "2026-06-20 11-04-28_1.wav".into(),
            reference: elsewhere,
        }),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.export = Export::Resolve;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok && tracks_dir.exists() && !out.join("2026-06-20 11-04-28_tracks").exists());
    assert!(o.logs.contains(&("log_tracks_rewrite_failed".to_string(), Level::Warn)));
    assert!(!o.has_log_prefix("log_tracks_relocated"));
}

/// test_pipeline_cut_align_on: 字幕をカット点で区切る（chunks の境目で分かれる）
#[test]
fn subtitles_are_split_at_cut_points() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        input_audio: zeros(20),
        v1: v1(&[(0, 30, 1.0), (30, 50, 99999.0), (50, 80, 1.0)]),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.refine_timing = false;
    p.punctuate = false;
    let words = [(0.2, 0.8, " one"), (1.0, 2.6, " two"), (3.2, 4.0, " three"), (4.2, 5.0, " four")];
    let script = Script {
        segments: vec![seg_words(0.2, 5.0, "one two three four", &words)],
        language: Some("en".into()),
        ..Script::default()
    };
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(script));
    assert!(o.res.ok && o.has_log("log_srt_cut_aligned"));
    let cues = &o.res.cues;
    assert_eq!(cues.len(), 2, "{cues:?}");
    assert!(cues[0].end <= 3.0 + 1e-9 && cues[1].start >= 3.0 - 1e-9, "{cues:?}");
}

// ── test_pipeline_v2.py ──────────────────────────────────────────────────────────

/// test_silent_speed_reaches_cut_command
#[test]
fn silent_speed_reaches_the_cut_command() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools::default();
    let mut p = base_params();
    p.silent_speed = Some(8.0);
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok);
    let cmd = &tools.cmds()[0];
    assert_eq!(cmd[cmd.iter().position(|a| a == "--when-inactive").unwrap() + 1], "speed:8");
}

/// test_media_export_has_no_export_flag_and_keeps_extension
#[test]
fn media_export_has_no_export_flag_and_keeps_the_extension() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools::default();
    let mut p = base_params();
    p.export = Export::Media;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert_eq!(o.res.timeline_path, Some(out.join("input_snipsynced.mp4")));
    let cmd = &tools.cmds()[0];
    assert!(!cmd.contains(&"--export".to_string()) && !cmd.contains(&"-an".to_string()));
    // handoff §6 の 6: H.264 のメディアには -vprofile high（コーデックを読めないときは、拡張子で決める）
    assert_eq!(cmd[cmd.iter().position(|a| a == "-vprofile").unwrap() + 1], "high");
}

/// test_media_export_pins_the_profile_only_for_h264_sources
/// auto-editor は入力と同じコーデックで書き出す。HEVC・MPEG-4 に high を渡すと必ず失敗する（実測）。
#[test]
fn media_export_pins_the_profile_only_for_h264_sources() {
    for (codec, pinned) in [("h264", true), ("hevc", false), ("mpeg4", false)] {
        let tmp = TempDir::new();
        let (inp, out) = dirs(&tmp);
        let tools = FakeTools { video_codec: Some(codec.into()), ..FakeTools::default() };
        let mut p = base_params();
        p.export = Export::Media;
        let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
        assert!(o.res.ok, "{codec}");
        assert_eq!(tools.cmds()[0].contains(&"-vprofile".to_string()), pinned, "{codec}");
    }
}

/// test_out_stem_renames_outputs
#[test]
fn out_stem_renames_outputs() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let mut p = base_params();
    p.out_stem = Some("input_2".into());
    let o = run(&inp, &out, &p, &FakeTools::default(), &mut FakeEngines::new(Script::default()));
    assert_eq!(o.res.timeline_path, Some(out.join("input_2_snipsynced.xml")));
}

/// test_vad_mode_feeds_chunks_json_and_cleans_up
#[test]
fn vad_mode_feeds_a_chunks_json_and_cleans_up() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(30.0),
        duration: Some(10.0),
        input_audio: zeros(10),
        speech: Ok(vec![(1.0, 2.0), (4.0, 6.0)]),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.cut_mode = CutMode::Vad;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok);
    let cmd = &tools.cmds()[0];
    assert!(cmd[1].ends_with("input_cuts_vad.json"));
    assert!(!cmd.contains(&"--margin".to_string()) && !cmd.contains(&"--edit".to_string()));
    assert_eq!(cmd[cmd.iter().position(|a| a == "-tb").unwrap() + 1], "30");
    let seen = tools.seen_inputs.lock().unwrap()["input_cuts_vad.json"].clone();
    let v: serde_json::Value = serde_json::from_str(&seen).unwrap();
    let speeds: Vec<f64> =
        v["chunks"].as_array().unwrap().iter().map(|c| c[2].as_f64().unwrap()).collect();
    assert_eq!(speeds, [99999.0, 1.0, 99999.0, 1.0, 99999.0]);
    assert!(!out.join("input_cuts_vad.json").exists());
}

/// test_vad_mode_falls_back_to_threshold_when_decoding_fails
#[test]
fn vad_mode_falls_back_to_threshold_when_decoding_fails() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { fps: Some(30.0), ..FakeTools::default() };
    let mut p = base_params();
    p.cut_mode = CutMode::Vad;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok);
    let cmd = &tools.cmds()[0];
    assert!(cmd.contains(&"--edit".to_string()) && cmd[1].ends_with("input.mp4"));
    assert!(o.logs.iter().any(|(_, l)| *l == Level::Error));
}

/// test_vad_mode_falls_back_when_no_speech_found
#[test]
fn vad_mode_falls_back_when_no_speech_is_found() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(30.0),
        duration: Some(10.0),
        input_audio: zeros(10),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.cut_mode = CutMode::Vad;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok && tools.cmds()[0].contains(&"--edit".to_string()));
    assert!(o.has_log("log_vad_none"));
}

/// test_subtitle_audio_is_built_from_chunks_without_extra_ae_render（handoff §6 の 1: 同じ chunks から作る）
#[test]
fn subtitle_audio_is_built_from_the_chunks() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        input_audio: zeros(20),
        v1: v1(&[(0, 30, 1.0), (30, 60, 99999.0), (60, 90, 1.0)]),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    let script = Script {
        segments: vec![seg(0.0, 1.0, "Hi")],
        language: Some("en".into()),
        ..Script::default()
    };
    let mut engines = FakeEngines::new(script);
    let o = run(&inp, &out, &p, &tools, &mut engines);
    assert!(o.res.ok && o.res.srt_path.as_ref().unwrap().exists());
    assert_eq!(engines.script.seen_len.lock().unwrap()[0], 6 * 16000, "3 秒 + 3 秒");
    assert!(!tools.cmds().iter().any(|c| c.contains(&"-vn".to_string())));
}

/// test_subtitle_audio_falls_back_to_auto_editor_wav_when_unbuildable
#[test]
fn subtitle_audio_falls_back_to_the_auto_editor_wav() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools::default();
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    let script = Script {
        segments: vec![seg(0.0, 1.0, "Hi")],
        language: Some("en".into()),
        ..Script::default()
    };
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(script));
    assert!(o.res.ok && o.res.srt_path.is_some());
    assert!(tools.cmds().iter().any(|c| c.contains(&"-vn".to_string())));
    assert!(tools.decoded.lock().unwrap().iter().any(|p| p.ends_with("input_temp_audio.wav")));
}

/// test_audio_only_media_export_uses_auto_editor_render・test_unsupported_audio_format_is_rendered_as_wav
#[test]
fn audio_only_media_export() {
    for (name, want) in [("talk.wav", "talk_snipsynced.wav"), ("talk.m4a", "talk_snipsynced.wav")] {
        let tmp = TempDir::new();
        let inp = tmp.path().join(name);
        std::fs::write(&inp, b"dummy").unwrap();
        let out = tmp.path().join("out");
        std::fs::create_dir_all(&out).unwrap();
        let tools = FakeTools::default();
        let mut p = base_params();
        p.export = Export::Media;
        let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
        assert_eq!(o.res.timeline_path, Some(out.join(want)));
        let cmd = &tools.cmds()[0];
        assert!(!cmd.contains(&"--export".to_string()) && cmd[1].ends_with(name));
    }
}

/// test_media_export_warns_when_resolution_exceeds_unlicensed_limit・test_timeline_export_does_not_warn_...
#[test]
fn only_media_export_warns_about_large_resolutions() {
    for (export, warns) in [(Export::Media, true), (Export::Premiere, false)] {
        let tmp = TempDir::new();
        let (inp, out) = dirs(&tmp);
        let tools = FakeTools { resolution: Some((3840, 2160)), ..FakeTools::default() };
        let mut p = base_params();
        p.export = export;
        let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
        assert!(o.res.ok);
        assert_eq!(
            o.logs.contains(&("log_media_downscale:3840,2160".to_string(), Level::Warn)),
            warns
        );
    }
}

/// test_diarize_labels_srt_and_transcripts_and_markers
#[test]
fn diarize_labels_the_srt_transcripts_and_markers() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools =
        FakeTools { v1: v1(&[(0, 60, 1.0)]), timeline: Timeline::Xml, ..two_speaker_tools() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.diarize = true;
    p.txt = true;
    p.md = true;
    p.markers = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(ja_two_speakers()));
    assert!(o.res.ok);
    let srt = read(o.res.srt_path.as_ref().unwrap());
    assert!(srt.contains("話者1：こんにちは") && srt.contains("話者2：お願いします"), "{srt}");
    assert_eq!(o.res.extra_paths, [out.join("input.txt"), out.join("input.md")]);
    assert!(read(&out.join("input.txt")).contains("[00:00:03] 話者2：お願いします"));
    let xml = read(&out.join("input_snipsynced.xml"));
    assert_eq!(xml.matches("<marker>").count(), 2);
    assert_eq!(o.res.markers_added, 2);
    assert!(xml.contains("話者2"));
}

/// test_diarize_failure_continues_without_labels
#[test]
fn diarize_failure_continues_without_labels() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        v1: v1(&[(0, 60, 1.0)]),
        diar: Some(Err("model download failed".into())),
        ..two_speaker_tools()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.diarize = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(ja_two_speakers()));
    assert!(o.res.ok);
    assert!(!read(o.res.srt_path.as_ref().unwrap()).contains("話者"));
    assert!(o.has_log_prefix("log_speaker_fail"));
}

/// test_diarize_skipped_when_sherpa_missing
#[test]
fn diarize_is_skipped_when_unavailable() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.diarize = true;
    let o = run(&inp, &out, &p, &FakeTools::default(), &mut FakeEngines::new(ja_two_speakers()));
    assert!(o.res.ok && o.has_log("log_diar_unavailable"));
}

/// test_cut_point_markers_without_subtitles
#[test]
fn cut_point_markers_without_subtitles() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        v1: v1(&[(0, 30, 1.0), (30, 60, 99999.0), (60, 90, 1.0)]),
        timeline: Timeline::Xml,
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.markers = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok && o.res.markers_added == 1);
    assert_eq!(read(&out.join("input_snipsynced.xml")).matches("<marker>").count(), 1);
}

/// test_markers_are_not_added_for_media_export
#[test]
fn markers_are_not_added_for_media_export() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let mut p = base_params();
    p.export = Export::Media;
    p.markers = true;
    let o = run(&inp, &out, &p, &FakeTools::default(), &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok && o.res.markers_added == 0);
}

/// test_line_chars_wraps_subtitles_even_without_cut_alignment
#[test]
fn line_chars_wraps_subtitles_even_without_cut_alignment() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        input_audio: zeros(20),
        v1: v1(&[(0, 60, 1.0)]),
        ..FakeTools::default()
    };
    let text = "今日はスニプシンクの新機能について説明します";
    let words: Vec<(f64, f64, String)> = text
        .chars()
        .enumerate()
        .map(|(i, c)| (i as f64 * 0.2, i as f64 * 0.2 + 0.15, c.to_string()))
        .collect();
    let w: Vec<(f64, f64, &str)> = words.iter().map(|(a, b, c)| (*a, *b, c.as_str())).collect();
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.line_chars = 10;
    let script = Script {
        segments: vec![seg_words(0.0, 5.0, text, &w)],
        language: Some("ja".into()),
        ..Script::default()
    };
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(script));
    let body = read(o.res.srt_path.as_ref().unwrap()).replace("\r\n", "\n");
    let after = body.split("-->").nth(1).unwrap().trim();
    let (_, text_part) = after.split_once('\n').unwrap();
    assert!(text_part.trim().contains('\n'), "{body}");
}

/// test_hold_subtitles_writes_no_subtitle_files_and_returns_destinations
#[test]
fn hold_subtitles_writes_no_subtitle_files_and_returns_destinations() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { fps: Some(10.0), v1: v1(&[(0, 60, 1.0)]), ..FakeTools::default() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.txt = true;
    p.md = true;
    p.hold_subtitles = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(ja_two_speakers()));
    assert!(o.res.ok && !o.res.cues.is_empty());
    for ext in ["srt", "txt", "md"] {
        assert!(!out.join(format!("input.{ext}")).exists());
    }
    assert!(out.join("input_snipsynced.xml").exists());
    assert_eq!(
        o.res.pending_paths,
        Some(PendingPaths {
            srt: out.join("input.srt"),
            txt: Some(out.join("input.txt")),
            md: Some(out.join("input.md")),
        })
    );
    assert!(o.has_log("log_srt_held") && !o.has_log_prefix("log_srt_done"));
    assert!(o.res.extra_paths.is_empty());
}

/// test_without_hold_subtitles_files_are_written_as_before
#[test]
fn without_hold_subtitles_files_are_written() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { fps: Some(10.0), v1: v1(&[(0, 60, 1.0)]), ..FakeTools::default() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.txt = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(ja_two_speakers()));
    assert!(out.join("input.srt").exists() && out.join("input.txt").exists());
    assert_eq!(o.res.pending_paths, None);
}

/// test_transcription_progress_is_reported_in_seconds_and_closed
#[test]
fn transcription_progress_is_reported_in_seconds_and_closed() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        input_audio: zeros(20),
        v1: v1(&[(0, 50, 1.0)]),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    let segments =
        (0..5).map(|i| seg(f64::from(i), f64::from(i) + 0.9, &format!("文{i}"))).collect();
    let script = Script { segments, language: Some("ja".into()), ..Script::default() };
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(script));
    assert!(o.res.ok && o.res.srt_path.is_some());
    let tx: Vec<(f64, f64)> = o
        .progress
        .iter()
        .filter_map(|x| match x {
            Progress::Transcribe { done, total } => Some((*done, *total)),
            _ => None,
        })
        .collect();
    // エンジンは割合で知らせるので、秒は丸めの誤差を含む（Python 版は区切りの終わりの秒そのもの）
    let near = |(d, t): (f64, f64), want: f64| (d - want).abs() < 1e-9 && t == 5.0;
    assert!(near(tx[0], 0.9), "{tx:?}");
    assert!(tx.iter().any(|&x| near(x, 4.9)), "{tx:?}");
    assert_eq!(o.progress.last(), Some(&Progress::TranscribeDone));
    // モデルの読み込み（初回）は、始まりと終わりを知らせる
    assert_eq!(&o.progress[..2], &[Progress::Load, Progress::LoadDone]);
}

/// test_failed_media_export_does_not_leave_a_half_written_file
#[test]
fn failed_media_export_does_not_leave_a_half_written_file() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools =
        FakeTools { rc: 1, write_override: Some(b"partial".to_vec()), ..FakeTools::default() };
    let mut p = base_params();
    p.export = Export::Media;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(!o.res.ok && o.has_log_prefix("log_error"));
    assert!(!out.join("input_snipsynced.mp4").exists());
}

/// test_failed_timeline_export_is_left_for_the_user_to_inspect
#[test]
fn failed_timeline_export_is_left_for_the_user_to_inspect() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools =
        FakeTools { rc: 1, write_override: Some(b"partial".to_vec()), ..FakeTools::default() };
    let o = run(&inp, &out, &base_params(), &tools, &mut FakeEngines::new(Script::default()));
    assert!(!o.res.ok && out.join("input_snipsynced.xml").exists());
}

/// test_speaker_markers_are_deferred_to_after_the_review_when_subtitles_are_held
#[test]
fn speaker_markers_are_deferred_when_subtitles_are_held() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        v1: v1(&[(0, 30, 1.0), (30, 40, 99999.0), (40, 90, 1.0)]),
        timeline: Timeline::Xml,
        ..two_speaker_tools()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.diarize = true;
    p.markers = true;
    p.hold_subtitles = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(ja_two_speakers()));
    assert!(o.res.ok && o.res.speaker_markers_pending && o.res.pending_paths.is_some());
    let xml = read(&out.join("input_snipsynced.xml"));
    assert_eq!(xml.matches("<marker>").count(), 1);
    assert_eq!(o.res.markers_added, 1);
    assert!(!xml.contains("話者"));
}

/// test_speaker_markers_are_still_added_at_once_without_a_review
#[test]
fn speaker_markers_are_added_at_once_without_a_review() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools =
        FakeTools { v1: v1(&[(0, 60, 1.0)]), timeline: Timeline::Xml, ..two_speaker_tools() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.diarize = true;
    p.markers = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(ja_two_speakers()));
    assert!(!o.res.speaker_markers_pending && o.res.markers_added == 2);
}

/// test_no_deferred_markers_when_the_option_is_off
#[test]
fn no_deferred_markers_when_the_option_is_off() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        v1: v1(&[(0, 60, 1.0)]),
        timeline: Timeline::Xml,
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.hold_subtitles = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(ja_two_speakers()));
    assert!(!o.res.speaker_markers_pending);
}

fn one_cue() -> Script {
    Script {
        segments: vec![seg_words(0.5, 3.0, "今から", &[(0.5, 0.9, "今"), (0.9, 1.6, "から")])],
        language: Some("ja".into()),
        ..Script::default()
    }
}

/// test_subtitle_times_follow_the_detected_voice
#[test]
fn subtitle_times_follow_the_detected_voice() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        input_audio: zeros(6),
        speech: Ok(vec![(1.0, 1.4), (1.9, 2.6)]),
        v1: v1(&[(0, 60, 1.0)]),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(one_cue()));
    assert!(o.res.ok && !o.res.cues.is_empty());
    assert_eq!((o.res.cues[0].start, o.res.cues[0].end), (1.0, 2.6));
    assert!(read(o.res.srt_path.as_ref().unwrap()).contains("00:00:01,000 --> 00:00:02,600"));
    assert!(o.has_log("log_srt_refined"));
}

/// test_refinement_can_be_turned_off_and_failure_to_detect_is_harmless
#[test]
fn refinement_can_be_turned_off_and_failure_to_detect_is_harmless() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        input_audio: zeros(6),
        speech: Ok(vec![(1.0, 1.4), (1.9, 2.6)]),
        v1: v1(&[(0, 60, 1.0)]),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.refine_timing = false;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(one_cue()));
    assert!(o.res.cues[0].start == 0.5 && !o.has_log("log_srt_refined"));

    let tools2 = FakeTools { speech: Err("vad model missing".into()), ..tools };
    p.refine_timing = true;
    let o2 = run(&inp, &out, &p, &tools2, &mut FakeEngines::new(one_cue()));
    assert!(o2.res.ok && o2.res.cues[0].start == 0.5);
}

fn resolve_params(hold: bool) -> snipsync_pipeline::params::PipelineParams {
    let mut p = base_params();
    p.export = Export::Resolve;
    p.do_srt = true;
    p.snap_srt = false;
    p.diarize = true;
    p.markers = true;
    p.hold_subtitles = hold;
    p
}

/// test_resolve_markers_go_to_an_edl_because_resolve_ignores_fcpxml_markers（handoff §6 の 5）
#[test]
fn resolve_markers_go_to_an_edl() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        v1: v1(&[(0, 30, 1.0), (30, 40, 99999.0), (40, 90, 1.0)]),
        timeline: Timeline::Xml,
        ..two_speaker_tools()
    };
    let o =
        run(&inp, &out, &resolve_params(false), &tools, &mut FakeEngines::new(ja_two_speakers()));
    let edl = out.join("input_markers.edl");
    assert!(o.res.ok && o.res.marker_edl_path.as_ref() == Some(&edl) && edl.exists());
    let text = String::from_utf8(std::fs::read(&edl).unwrap()).unwrap();
    assert_eq!(text.matches("|D:1").count(), 3);
    assert_eq!(o.res.markers_added, 3);
    assert!(text.contains("ResolveColorBlue") && text.contains("ResolveColorYellow"));
    assert!(text.contains("FCM: NON-DROP FRAME") && text.contains("\r\n"));
    assert!(!read(&out.join("input_snipsynced.fcpxml")).contains("<marker"));
    assert!(o.has_log_prefix("log_markers_edl"));
}

/// test_resolve_markers_wait_for_the_edited_subtitles_for_speaker_changes
#[test]
fn resolve_markers_wait_for_the_edited_subtitles() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        v1: v1(&[(0, 30, 1.0), (30, 40, 99999.0), (40, 90, 1.0)]),
        timeline: Timeline::Xml,
        ..two_speaker_tools()
    };
    let o =
        run(&inp, &out, &resolve_params(true), &tools, &mut FakeEngines::new(ja_two_speakers()));
    assert!(o.res.speaker_markers_pending && o.res.marker_edl_path.is_some());
    assert_eq!(o.res.marker_cuts.len(), 1);
    let text = String::from_utf8(std::fs::read(out.join("input_markers.edl")).unwrap()).unwrap();
    assert_eq!(text.matches("|D:1").count(), 1);
}

/// test_non_resolve_exports_keep_markers_inside_the_timeline_and_write_no_edl
#[test]
fn non_resolve_exports_keep_markers_inside_the_timeline() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        v1: v1(&[(0, 30, 1.0), (30, 40, 99999.0), (40, 90, 1.0)]),
        timeline: Timeline::Xml,
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.markers = true;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.markers_added == 1 && o.res.marker_edl_path.is_none());
    assert!(
        !std::fs::read_dir(&out)
            .unwrap()
            .any(|e| { e.unwrap().path().extension().is_some_and(|x| x == "edl") })
    );
}

/// test_resolve_edl_path_is_known_even_without_cut_points_so_speaker_markers_can_still_be_written
#[test]
fn resolve_edl_path_is_known_even_without_cut_points() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools =
        FakeTools { v1: v1(&[(0, 90, 1.0)]), timeline: Timeline::Xml, ..two_speaker_tools() };
    let o =
        run(&inp, &out, &resolve_params(true), &tools, &mut FakeEngines::new(ja_two_speakers()));
    assert!(o.res.ok && o.res.speaker_markers_pending);
    assert_eq!(o.res.marker_edl_path, Some(out.join("input_markers.edl")));
    assert!(o.res.marker_cuts.is_empty() && o.res.markers_added == 0);
}

/// test_subtitles_are_made_from_the_audio_before_the_manual_edits_and_then_retimed
#[test]
fn subtitles_are_made_before_manual_edits_and_then_retimed() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(30.0),
        input_audio: zeros(20),
        v1: v1(&[(0, 300, 1.0)]),
        timeline: Timeline::Xml,
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.refine_timing = false;
    p.punctuate = false;
    p.manual_edits = vec![
        ManualEdit::new(2.0, 6.0, Action::Speed, 4.0),
        ManualEdit::new(7.0, 8.0, Action::Cut, 1.0),
    ];
    let script = Script {
        segments: vec![
            seg(3.0, 5.0, "倍速の中"),
            seg(7.2, 7.8, "カットの中"),
            seg(8.5, 9.5, "あと"),
        ],
        language: Some("ja".into()),
        ..Script::default()
    };
    let mut engines = FakeEngines::new(script);
    let o = run(&inp, &out, &p, &tools, &mut engines);
    assert!(o.res.ok);
    assert_eq!(engines.script.seen_len.lock().unwrap()[0], 10 * 16000, "重ねる前の音声（10 秒）");
    let texts = |c: &[snipsync_core::Cue]| c.iter().map(|x| x.text.clone()).collect::<Vec<_>>();
    assert_eq!(texts(&o.res.base_cues), ["倍速の中", "カットの中", "あと"]);
    assert_eq!(texts(&o.res.cues), ["倍速の中", "あと"]);
    let speedy = &o.res.cues[0];
    assert!((speedy.end - speedy.start - 0.5).abs() < 0.05);
    assert!(!o.res.base_chunks.is_empty() && o.res.chunks != o.res.base_chunks);
    // 手動の区間の JSON は、カットに使い、最後に消える
    assert!(tools.cmds()[1][1].ends_with("input_cuts_manual.json"));
    assert!(!out.join("input_cuts_manual.json").exists());
}

/// test_without_manual_edits_nothing_changes_and_there_are_no_base_cues
#[test]
fn without_manual_edits_there_are_no_base_cues() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(30.0),
        input_audio: zeros(20),
        v1: v1(&[(0, 300, 1.0)]),
        timeline: Timeline::Xml,
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.refine_timing = false;
    p.punctuate = false;
    let script = Script {
        segments: vec![seg(1.0, 2.0, "Hi")],
        language: Some("en".into()),
        ..Script::default()
    };
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(script));
    assert!(o.res.ok && o.res.base_cues.is_empty());
    assert_eq!(o.res.cues.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(), ["Hi"]);
}

/// test_speaker_separation_runs_at_the_same_time_as_transcription
#[test]
fn speaker_separation_runs_at_the_same_time_as_transcription() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let (tx, rx) = mpsc::channel();
    let tools = FakeTools {
        v1: v1(&[(0, 60, 1.0)]),
        diar_started: Some(Mutex::new(tx)),
        ..two_speaker_tools()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.diarize = true;
    let script = Script { wait_diar: Some(Mutex::new(rx)), ..ja_two_speakers() };
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(script));
    assert!(o.res.ok, "{:?}", o.logs);
    assert!(read(o.res.srt_path.as_ref().unwrap()).contains("話者1：こんにちは"));
}

/// test_the_settings_that_were_applied_are_logged_for_each_finished_file
#[test]
fn the_applied_settings_are_logged_for_each_finished_file() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools =
        FakeTools { v1: v1(&[(0, 60, 1.0)]), timeline: Timeline::Xml, ..two_speaker_tools() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.diarize = true;
    p.line_chars = 20;
    p.hotwords = "Snip, Sync".into();
    p.refine_timing = false;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(ja_two_speakers()));
    let texts = o.texts();
    let at = texts.iter().position(|m| m == "log_settings").unwrap();
    let block: Vec<&str> = texts[at + 1..at + 7].iter().map(|t| t.trim()).collect();
    assert_eq!(block[0], "set_model:small,CPU");
    assert!(block[1].starts_with("set_lang:"));
    assert_eq!(block[2], "set_layout:set_chars:20,set_on");
    assert_eq!(block[3], "set_timing:set_off,set_off");
    assert_eq!(block[4], "set_speakers:set_speakers_n:2,set_on");
    assert_eq!(block[5], "set_extra:set_hot_n:2,set_off");
}

/// ログの装置は、エンジンが実際に使った装置。Python 版の言い方（実行デバイス: cuda、モデル: …（GPU で実行））に
/// 合わせ、Rust 版の GPU の名前は vulkan。
#[test]
fn the_log_names_the_device_the_engine_actually_used() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { fps: Some(10.0), v1: v1(&[(0, 60, 1.0)]), ..FakeTools::default() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.use_gpu = true;
    let script = Script {
        segments: vec![seg(0.0, 1.0, "ok")],
        language: Some("ja".into()),
        ran_on_gpu: true,
        ..Script::default()
    };
    let mut engines = FakeEngines::new(script);
    engines.gpu = true;
    let o = run(&inp, &out, &p, &tools, &mut engines);
    assert!(o.res.ok, "{:?}", o.logs);
    assert!(o.has_log("log_device:vulkan"), "{:?}", o.texts());
    assert!(!o.has_log("log_device:cpu"));
    assert!(!o.logs.iter().any(|(m, _)| m.starts_with("log_gpu_fallback")));
    assert!(o.texts().iter().any(|t| t.trim() == format!("set_model:{},GPU", p.model_size)));
}

/// 設定の「GPU を使う」で、エンジンを読み込む装置が決まる（off なら CPU、on で GPU が使えるビルドなら GPU）。
/// Python 版 `resolve_device`。
#[test]
fn the_gpu_setting_picks_the_device_the_engine_is_loaded_on() {
    for (use_gpu, gpu_build, want) in [
        (false, true, Device::Cpu),
        (true, true, Device::Gpu),
        (true, false, Device::Cpu),
        (false, false, Device::Cpu),
    ] {
        let tmp = TempDir::new();
        let (inp, out) = dirs(&tmp);
        let tools = FakeTools { fps: Some(10.0), v1: v1(&[(0, 60, 1.0)]), ..FakeTools::default() };
        let mut p = base_params();
        p.do_srt = true;
        p.snap_srt = false;
        p.use_gpu = use_gpu;
        let script = Script {
            segments: vec![seg(0.0, 1.0, "ok")],
            language: Some("ja".into()),
            ran_on_gpu: want == Device::Gpu,
            ..Script::default()
        };
        let mut engines = FakeEngines::new(script);
        engines.gpu = gpu_build;
        let o = run(&inp, &out, &p, &tools, &mut engines);
        assert!(o.res.ok, "{:?}", o.logs);
        assert_eq!(engines.loaded, [want], "use_gpu={use_gpu} gpu_build={gpu_build}");
        assert!(o.has_log(&format!("log_device:{}", want.as_str())));
    }
}

/// GPU を頼んだのに、Vulkan で使える GPU が無く、エンジンが CPU で計算した（whisper.cpp は GPU が見つからなければ、
/// 自分で CPU に落ちて文字にする）。結果はそのまま使い（やり直さない）、GPU を使えなかったことと理由を、
/// Python 版の GPU の失敗と同じ文言（log_gpu_fallback）で出してから、実行デバイス: cpu。
#[test]
fn a_gpu_that_cannot_be_used_falls_back_to_cpu_and_says_why() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { fps: Some(10.0), v1: v1(&[(0, 60, 1.0)]), ..FakeTools::default() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.use_gpu = true;
    let script = Script {
        segments: vec![seg(0.0, 1.0, "ok")],
        language: Some("ja".into()),
        ran_on_gpu: false,
        gpu_unavailable_reason: Some("no GPU found".into()),
        ..Script::default()
    };
    let mut engines = FakeEngines::new(script);
    engines.gpu = true;
    let o = run(&inp, &out, &p, &tools, &mut engines);
    assert!(o.res.ok && o.res.srt_path.is_some(), "{:?}", o.logs);
    assert_eq!(engines.script.calls.load(Ordering::SeqCst), 1, "CPU でやり直さない");
    let fallback = o
        .logs
        .iter()
        .position(|(m, l)| m == "log_gpu_fallback:no GPU found" && *l == Level::Warn)
        .unwrap_or_else(|| panic!("{:?}", o.logs));
    let device = o.logs.iter().position(|(m, _)| m == "log_device:cpu").expect("実行デバイス: cpu");
    assert!(fallback < device, "Python 版と同じく、切り替えの理由が先");
    assert!(o.texts().iter().any(|t| t.trim() == format!("set_model:{},CPU", p.model_size)));
}

/// test_no_settings_are_logged_when_no_subtitles_are_made
#[test]
fn no_settings_are_logged_without_subtitles() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools =
        FakeTools { v1: v1(&[(0, 60, 1.0)]), timeline: Timeline::Xml, ..FakeTools::default() };
    let o = run(&inp, &out, &base_params(), &tools, &mut FakeEngines::new(Script::default()));
    assert!(!o.has_log("log_settings"));
}

// ── Python 版で直した不具合（9125d82・3d382c4）──────────────────────────────────────

/// 名前に「.」があっても、.txt・.md は名前の後ろに足す（Python 版は with_suffix で「録画 2026.10.txt」にしていた）。
/// 字幕の「録画 2026.10.04.srt」と同じ名前になる。
#[test]
fn transcript_names_keep_the_part_after_a_dot() {
    let tmp = TempDir::new();
    let inp = tmp.path().join("録画 2026.10.04.mp4");
    std::fs::write(&inp, b"dummy").unwrap();
    let out = tmp.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.txt = true;
    p.md = true;
    let o = run(&inp, &out, &p, &FakeTools::default(), &mut FakeEngines::new(ja_two_speakers()));
    assert_eq!(o.res.srt_path, Some(out.join("録画 2026.10.04.srt")));
    assert_eq!(
        o.res.extra_paths,
        [out.join("録画 2026.10.04.txt"), out.join("録画 2026.10.04.md")]
    );
    assert!(o.res.extra_paths.iter().all(|p| p.exists()));
}

/// test_stop_while_writing_the_srt_leaves_no_partial_file
/// 字幕を書く繰り返しの途中で停止したら、結果は「字幕なし」で、書きかけの .srt も残さない。
#[test]
fn stop_while_writing_the_srt_leaves_no_partial_file() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools { fps: Some(10.0), v1: v1(&[(0, 60, 1.0)]), ..FakeTools::default() };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    let (flag, stop) = stop_flag();
    let f = flag.clone();
    // 1 行目を書いたログが出たら、停止を押す
    let cb = snipsync_pipeline::Callbacks::new(
        move |m, _| {
            if m.starts_with("  [00:00:00,000") {
                f.store(true, Ordering::SeqCst);
            }
        },
        stop,
        stub_tr,
    );
    let script = Script {
        segments: vec![seg(0.0, 1.0, "一"), seg(1.0, 2.0, "二"), seg(2.0, 3.0, "三")],
        language: Some("ja".into()),
        ..Script::default()
    };
    let res = snipsync_pipeline::run::run_pipeline(
        std::path::Path::new("ae"),
        &inp,
        &out,
        &p,
        &cb,
        &tools,
        &mut FakeEngines::new(script),
        None,
    );
    assert!(res.stopped && res.srt_path.is_none());
    assert!(!out.join("input.srt").exists(), "書きかけの .srt が残っている");
}

// ── handoff §6 の不変条件 ─────────────────────────────────────────────────────────

/// 1: タイムライン・字幕用の音声・マーカーは同じ chunks から作り、結果の chunks もそれ。
/// v1 の書き出しは 1 回だけ（キャッシュ）。
#[test]
fn invariant_1_everything_comes_from_the_same_chunks() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let chunks = [(0, 30, 1.0), (30, 60, 99999.0), (60, 75, 2.0), (75, 90, 1.0)];
    let tools = FakeTools {
        fps: Some(10.0),
        input_audio: zeros(20),
        v1: v1(&chunks),
        timeline: Timeline::Xml,
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    p.markers = true;
    let script = Script {
        segments: vec![seg(0.0, 1.0, "Hi")],
        language: Some("en".into()),
        ..Script::default()
    };
    let mut engines = FakeEngines::new(script);
    let o = run(&inp, &out, &p, &tools, &mut engines);
    assert!(o.res.ok);
    let v1_runs = tools.cmds().iter().filter(|c| c.contains(&"v1".to_string())).count();
    assert_eq!(v1_runs, 1, "v1 の書き出しは 1 回だけ");
    assert_eq!(o.res.chunks, v1(&chunks).unwrap());
    assert_eq!(o.res.base_chunks, o.res.chunks);
    assert_eq!(o.res.chunks_tb, 10.0);
    // 3 秒 + 1.5 秒の 2 倍速 + 1.5 秒（倍速の区間は 0.75 秒）
    let len = engines.script.seen_len.lock().unwrap()[0];
    assert_eq!(len, 3 * 16000 + 12000 + 24000, "{len}");
    // カット点（3.0 秒）と、倍速の境目のマーカー
    assert!(o.res.markers_added >= 1);
}

/// 2: NTSC の fps は、-tb に分数のまま渡す。
#[test]
fn invariant_2_ntsc_timebase_is_rational() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(30000.0 / 1001.0),
        duration: Some(10.0),
        input_audio: zeros(10),
        speech: Ok(vec![(1.0, 2.0)]),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.cut_mode = CutMode::Vad;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok);
    let cmd = &tools.cmds()[0];
    assert_eq!(cmd[cmd.iter().position(|a| a == "-tb").unwrap() + 1], "30000/1001");
}

/// 4: .fcpxml のトラックの順を元のストリームの順へ（WAV は降順 → 映像の順）。
#[test]
fn invariant_4_fcpxml_tracks_are_reordered() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    // Python 版 test_reorder_fcpxml_tracks_comprehensive の見本（幹を input にしたもの）
    let xml = r#"<?xml version='1.0' encoding='utf-8'?>
<fcpxml version="1.11">
  <resources>
    <asset id="r2" name="input" hasVideo="1" hasAudio="1">
      <media-rep src="file:///x/input.mp4" kind="original-media" />
    </asset>
    <asset id="r4" name="input_3" hasVideo="0" hasAudio="1">
      <media-rep src="file:///x/input_tracks/input_3.wav" kind="original-media" />
    </asset>
    <asset id="r6" name="input_1" hasVideo="0" hasAudio="1">
      <media-rep src="file:///x/input_tracks/input_1.wav" kind="original-media" />
    </asset>
    <asset id="r8" name="input_2" hasVideo="0" hasAudio="1">
      <media-rep src="file:///x/input_tracks/input_2.wav" kind="original-media" />
    </asset>
  </resources>
  <library>
    <event name="Auto-Editor Media Group">
      <project name="input">
        <sequence tcStart="0s" tcFormat="NDF">
          <spine>
            <asset-clip offset="0s" duration="10s" tcFormat="NDF" start="0s" name="input" ref="r8" />
            <asset-clip offset="0s" duration="10s" tcFormat="NDF" start="1s" name="input" ref="r6" />
            <asset-clip offset="0s" duration="10s" tcFormat="NDF" start="2s" name="input" ref="r4" />
            <asset-clip offset="0s" duration="10s" tcFormat="NDF" start="3s" name="input" ref="r2" />
            <gap offset="10s" name="Gap" duration="5s" start="0s" />
            <asset-clip offset="15s" duration="5s" tcFormat="NDF" start="10s" name="input" ref="r4" />
            <asset-clip offset="15s" duration="5s" tcFormat="NDF" start="11s" name="input" ref="r2" />
            <asset-clip offset="15s" duration="5s" tcFormat="NDF" start="12s" name="input" ref="r8" />
            <asset-clip offset="15s" duration="5s" tcFormat="NDF" start="13s" name="input" ref="r6" />
          </spine>
        </sequence>
      </project>
    </event>
  </library>
</fcpxml>"#;
    let reordered = snipsync_core::nle::reorder_fcpxml_tracks(xml, "input");
    assert!(reordered.is_some(), "前提: この .fcpxml は並べ替えの対象");
    let tools = FakeTools { write_override: Some(xml.as_bytes().to_vec()), ..FakeTools::default() };
    let mut p = base_params();
    p.export = Export::FinalCutPro;
    let o = run(&inp, &out, &p, &tools, &mut FakeEngines::new(Script::default()));
    assert!(o.res.ok && o.has_log("log_tracks_reordered"));
    // 書いたものは、並べ替えたもの（Python 版と同じく、テキストとして CRLF で書く）
    let written = read(&out.join("input_snipsynced.fcpxml"));
    assert_eq!(written, reordered.unwrap().replace('\n', "\r\n"));
}

/// 7・9: 外部のプログラムの起動と取得は snipsync-autoeditor が担う（CREATE_NO_WINDOW・Job Object・
/// HTTPS + SHA-256 + .part）。ここでは、本物の Tools が自前でプロセスを起動せず、そこを通ることを確かめる。
#[test]
fn invariant_7_real_tools_start_programs_only_through_the_autoeditor_runner() {
    let src = include_str!("../src/backend.rs");
    assert!(src.contains("run_streaming(cmd, on_line, should_stop)"));
    for forbidden in ["Command::new", "std::process::Command", "process_wrap"] {
        assert!(!src.contains(forbidden), "{forbidden}");
        assert!(!include_str!("../src/run.rs").contains(forbidden), "{forbidden}");
        assert!(!include_str!("../src/preview.rs").contains(forbidden), "{forbidden}");
    }
}

/// バッチ: 同じ Engines を渡し続けると、モデルを読み込み直さない（読み込みの知らせは最初だけ）。
#[test]
fn engines_are_reused_across_a_batch() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        input_audio: zeros(20),
        v1: v1(&[(0, 60, 1.0)]),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    let mut engines = FakeEngines::new(ja_two_speakers());
    let first = run(&inp, &out, &p, &tools, &mut engines);
    p.out_stem = Some("input_2".into());
    let second = run(&inp, &out, &p, &tools, &mut engines);
    assert!(first.progress.contains(&Progress::Load));
    assert!(!second.progress.contains(&Progress::Load));
    assert!(second.res.srt_path.is_some());
}

/// 読み込み済みの音声を渡せば、入力をまた読み込まない（Python 版の audio_samples）。
#[test]
fn given_audio_samples_are_used_instead_of_decoding_again() {
    let tmp = TempDir::new();
    let (inp, out) = dirs(&tmp);
    let tools = FakeTools {
        fps: Some(10.0),
        input_audio: Err("読み込まないはず".into()),
        v1: v1(&[(0, 60, 1.0)]),
        ..FakeTools::default()
    };
    let mut p = base_params();
    p.do_srt = true;
    p.snap_srt = false;
    let logs: Arc<Mutex<Vec<(String, Level)>>> = Arc::default();
    let l = logs.clone();
    let cb = snipsync_pipeline::Callbacks::new(
        move |m, lvl| l.lock().unwrap().push((m.to_string(), lvl)),
        snipsync_pipeline::Stop::never(),
        stub_tr,
    );
    let mut engines = FakeEngines::new(ja_two_speakers());
    let res = snipsync_pipeline::run::run_pipeline(
        std::path::Path::new("ae"),
        &inp,
        &out,
        &p,
        &cb,
        &tools,
        &mut engines,
        Some(Arc::new(vec![0.0; 20 * 16000])),
    );
    assert!(res.ok && res.srt_path.is_some());
    assert!(tools.decoded.lock().unwrap().is_empty());
    assert_eq!(engines.script.seen_len.lock().unwrap()[0], 6 * 16000);
}
