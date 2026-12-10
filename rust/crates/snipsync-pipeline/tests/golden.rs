//! Python 版が書き出した正解データ（`rust/golden/pipeline.json`、`scripts/golden_pipeline.py`）と、
//! ちょうど同じ値になるかを確かめる。

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use serde_json::Value;
use snipsync_autoeditor::LogLevel;
use snipsync_autoeditor::run::Finished;
use snipsync_core::Chunk;
use snipsync_core::manualcuts::{Action, ManualEdit};
use snipsync_diarize::diarize::Turn;
use snipsync_pipeline::backend::Tools;
use snipsync_pipeline::params::{CutMode, Export, PipelineParams};
use snipsync_pipeline::preview::{CutSettings, PreviewCache, PreviewError, compute_preview};
use snipsync_pipeline::text::{Device, LocalTime, output_ext, run_folder_name, settings_lines};
use snipsync_pipeline::{Stop, TrArg};

fn load() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden/pipeline.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

/// Python 版のテストの stub_tr（"キー:引数,引数"）。
fn stub_tr(key: &str, args: &[TrArg]) -> String {
    let joined: Vec<String> = args.iter().map(ToString::to_string).collect();
    format!("{key}:{}", joined.join(","))
}

fn opt_str(v: &Value) -> Option<&str> {
    v.as_str()
}

#[test]
fn output_ext_matches_python() {
    let data = load();
    let cases = data["output_ext"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let export = Export::from_key(c["export"].as_str().unwrap()).unwrap();
        let got = output_ext(export, Path::new(c["input"].as_str().unwrap()));
        assert_eq!(got, c["ext"].as_str().unwrap(), "{c}");
    }
}

#[test]
fn settings_lines_match_python() {
    let data = load();
    let cases = data["settings_lines"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let p = &c["params"];
        let mut params = PipelineParams::new(
            0.2,
            4.0,
            Export::Premiere,
            true,
            p["model_size"].as_str().unwrap(),
        );
        params.language = p["language"].as_str().unwrap().into();
        params.multilingual = p["multilingual"].as_bool().unwrap();
        params.line_chars = p["line_chars"].as_i64().unwrap();
        params.punctuate = p["punctuate"].as_bool().unwrap();
        params.speaker_labels = p["speaker_labels"].as_bool().unwrap();
        params.hotwords = p["hotwords"].as_str().unwrap().into();
        let device = if c["device"] == "cuda" { Device::Gpu } else { Device::Cpu };
        let got = settings_lines(
            &stub_tr,
            &params,
            device,
            opt_str(&c["language"]),
            c["aligned"].as_bool().unwrap(),
            c["refined"].as_bool().unwrap(),
            usize::try_from(c["speakers"].as_u64().unwrap()).unwrap(),
            c["manual"].as_bool().unwrap(),
        );
        let want: Vec<&str> =
            c["lines"].as_array().unwrap().iter().map(|l| l.as_str().unwrap()).collect();
        assert_eq!(got, want, "{c}");
    }
}

#[test]
fn run_folder_name_matches_python() {
    let data = load();
    let cases = data["run_folder_name"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let w: Vec<u32> =
            c["when"].as_array().unwrap().iter().map(|x| x.as_u64().unwrap() as u32).collect();
        let when = LocalTime {
            year: w[0] as i32,
            month: w[1],
            day: w[2],
            hour: w[3],
            minute: w[4],
            second: w[5],
        };
        let got = run_folder_name(
            c["model"].as_str().unwrap_or(""),
            &when,
            c["with_model"].as_bool().unwrap(),
        );
        assert_eq!(got, c["name"].as_str().unwrap(), "{c}");
    }
}

/// preview の偽物: fps・音声・声の区間を返し、auto-editor の代わりに v1 JSON を書く。
struct PreviewTools {
    fps: Option<f64>,
    samples: Vec<f32>,
    ranges: Vec<(f64, f64)>,
    v1: Vec<Chunk>,
    cmds: Mutex<Vec<Vec<String>>>,
}

impl Tools for PreviewTools {
    fn run(
        &self,
        cmd: &[OsString],
        _on_line: &mut dyn FnMut(&str, LogLevel),
        _should_stop: &dyn Fn() -> bool,
    ) -> io::Result<Finished> {
        let args: Vec<String> = cmd.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        let out = PathBuf::from(&args[args.iter().position(|a| a == "--output").unwrap() + 1]);
        if !self.v1.is_empty() {
            snipsync_diarize::vad::write_v1(&out, Path::new(r"C:\v\in.mp4"), &self.v1)?;
        }
        self.cmds.lock().unwrap().push(args);
        Ok(Finished::Exited(0))
    }
    fn probe_fps(&self, _: &Path) -> Option<f64> {
        self.fps
    }
    fn probe_duration(&self, _: &Path) -> Option<f64> {
        None
    }
    fn probe_resolution(&self, _: &Path) -> Option<(u32, u32)> {
        None
    }
    fn probe_video_codec(&self, _: &Path) -> Option<String> {
        None
    }
    fn decode_mix(&self, _: &Path, _: u32) -> Result<Vec<f32>, String> {
        Ok(self.samples.clone())
    }
    fn detect_speech(&self, _: &[f32], _: &mut dyn FnMut(&str)) -> Result<Vec<(f64, f64)>, String> {
        Ok(self.ranges.clone())
    }
    fn diarizer_available(&self) -> bool {
        false
    }
    fn diarize(
        &self,
        _: &[f32],
        _: i32,
        _: &mut dyn FnMut(&str),
        _: &mut dyn FnMut(f64) -> bool,
    ) -> Result<Vec<Turn>, String> {
        Err("unused".into())
    }
    fn label_embeddings(
        &self,
        _: &[f32],
        _: &[Turn],
        _: &mut dyn FnMut(&str),
    ) -> Result<Vec<(i64, Vec<f32>)>, String> {
        Err("unused".into())
    }
}

/// 正解データの作り方と同じ式の音声。
fn make_samples(n: usize, silent: &Value) -> Vec<f32> {
    let mut s: Vec<f32> =
        (0..n as i64).map(|i| (((i * 7919) % 2001) - 1000) as f32 / 1024.0).collect();
    for r in silent.as_array().unwrap() {
        let (a, b) = (r[0].as_u64().unwrap() as usize, r[1].as_u64().unwrap() as usize);
        s[a..b].iter_mut().for_each(|x| *x = 0.0);
    }
    s
}

fn chunks(v: &Value) -> Vec<Chunk> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| Chunk::new(c[0].as_i64().unwrap(), c[1].as_i64().unwrap(), c[2].as_f64().unwrap()))
        .collect()
}

#[test]
fn compute_preview_matches_python() {
    let data = load();
    let cases = data["preview"].as_array().unwrap();
    assert!(cases.iter().filter(|c| c.get("result").is_some()).count() >= 10);
    for c in cases {
        let tools = PreviewTools {
            fps: c["fps"].as_f64(),
            samples: make_samples(c["n"].as_u64().unwrap() as usize, &c["silent"]),
            ranges: c["ranges"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| (r[0].as_f64().unwrap(), r[1].as_f64().unwrap()))
                .collect(),
            v1: chunks(&c["v1"]),
            cmds: Mutex::new(Vec::new()),
        };
        let cfg = CutSettings {
            margin: c["margin"].as_f64().unwrap(),
            threshold: c["threshold"].as_f64().unwrap(),
            cut_mode: if c["cut_mode"] == "vad" { CutMode::Vad } else { CutMode::Threshold },
            silent_speed: c["silent_speed"].as_f64(),
            manual: c["manual"]
                .as_array()
                .unwrap()
                .iter()
                .map(|m| {
                    let action = Action::from_name(m[2].as_str().unwrap()).unwrap();
                    ManualEdit::new(
                        m[0].as_f64().unwrap(),
                        m[1].as_f64().unwrap(),
                        action,
                        m[3].as_f64().unwrap(),
                    )
                })
                .collect(),
        };
        let mut cache = PreviewCache::new();
        let got = compute_preview(
            Path::new(c["path"].as_str().unwrap()),
            &cfg,
            Path::new(r"C:\ae\auto-editor.exe"),
            &mut cache,
            &tools,
            &Stop::never(),
        );
        // auto-editor に渡したコマンド（書き出し先は印に置き換える）
        let cmds: Vec<Vec<String>> = tools
            .cmds
            .lock()
            .unwrap()
            .iter()
            .map(|cmd| {
                cmd.iter()
                    .map(|a| if a.ends_with("v1.json") { "<OUT>".to_string() } else { a.clone() })
                    .collect()
            })
            .collect();
        let want_cmds: Vec<Vec<String>> = serde_json::from_value(c["cmds"].clone()).unwrap();
        assert_eq!(cmds, want_cmds, "{c}");
        match (got, c.get("error")) {
            (Err(e), Some(want)) => {
                assert!(matches!(e, PreviewError::Fps | PreviewError::NoCutData), "{e:?}");
                assert_eq!(e.to_string(), want.as_str().unwrap());
            }
            (Ok(r), None) => {
                let want = &c["result"];
                let peaks: Vec<f64> = r.peaks.iter().map(|&x| f64::from(x)).collect();
                let want_peaks: Vec<f64> =
                    want["peaks"].as_array().unwrap().iter().map(|x| x.as_f64().unwrap()).collect();
                assert_eq!(peaks, want_peaks);
                let regions: Vec<(f64, f64, &str)> =
                    r.regions.iter().map(|&(a, b, k)| (a, b, k.as_str())).collect();
                let want_regions: Vec<(f64, f64, &str)> = want["regions"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| {
                        (x[0].as_f64().unwrap(), x[1].as_f64().unwrap(), x[2].as_str().unwrap())
                    })
                    .collect();
                assert_eq!(regions, want_regions);
                let s = &want["stats"];
                assert_eq!(r.stats.original, s["original"].as_f64().unwrap());
                assert_eq!(r.stats.result, s["result"].as_f64().unwrap());
                assert_eq!(r.stats.cuts as u64, s["cuts"].as_u64().unwrap());
                assert_eq!(r.stats.saved_pct, s["saved_pct"].as_f64().unwrap());
                assert_eq!(r.duration, want["duration"].as_f64().unwrap());
                assert_eq!(r.chunks, chunks(&want["chunks"]));
                assert_eq!(r.fps, want["fps"].as_f64().unwrap());
            }
            (got, want) => panic!("{got:?} / {want:?} / {c}"),
        }
    }
}
