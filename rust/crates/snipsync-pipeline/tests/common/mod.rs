//! 処理の流れのテストに使う偽物（Python 版のテストの MockPopen・Recorder・transcribe の差し替えと同じ役）。
#![allow(dead_code)] // テストのファイルごとに使う部品が違う

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use snipsync_autoeditor::LogLevel;
use snipsync_autoeditor::run::Finished;
use snipsync_core::Chunk;
use snipsync_core::gapfill::{Seg, Word};
use snipsync_diarize::diarize::Turn;
use snipsync_pipeline::backend::{EngineError, EngineProgress, Engines, Tools};
use snipsync_pipeline::params::{Export, PipelineParams, PipelineResult};
use snipsync_pipeline::run::run_pipeline;
use snipsync_pipeline::text::Device;
use snipsync_pipeline::{Callbacks, Level, Progress, Stop, TrArg};
use snipsync_whisper::options::DecodeOptions;
use snipsync_whisper::{TranscribeError, Transcriber, Transcript, TranscriptInfo};

pub const XMEML: &str = "<?xml version=\"1.0\"?><xmeml version=\"5\"><sequence><name>s</name><duration>100</duration><rate><timebase>30</timebase><ntsc>FALSE</ntsc></rate><media><video/></media></sequence></xmeml>";
pub const FCPXML: &str = "<?xml version=\"1.0\"?><fcpxml version=\"1.11\"><resources><format id=\"r1\" frameDuration=\"1/10s\"/></resources><library><event name=\"e\"><project name=\"p\"><sequence tcStart=\"0s\" format=\"r1\"><spine/></sequence></project></event></library></fcpxml>";

/// 使い終わったら消える一時フォルダー。
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Self {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let nanos =
            std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "snipsync-pipeline-test-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Python 版 test_pipeline の stub_tr（引数が無ければキーだけ）。
pub fn stub_tr(key: &str, args: &[TrArg]) -> String {
    if args.is_empty() {
        return key.to_string();
    }
    let joined: Vec<String> = args.iter().map(ToString::to_string).collect();
    format!("{key}:{}", joined.join(","))
}

/// タイムラインの偽の中身。
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Timeline {
    /// "dummy" のバイト列。
    Dummy,
    /// .xml なら XMEML、.fcpxml なら FCPXML、それ以外は "dummy"。
    Xml,
}

/// auto-editor が入力の隣に作る `_tracks`（多トラックの音声）。
pub struct Tracks {
    pub dir: PathBuf,
    pub wav: String,
    /// タイムラインに書く参照（dir から作る）。
    pub reference: fn(&Path) -> String,
}

/// auto-editor・FFmpeg・VAD・話者分離の偽物。
pub struct FakeTools {
    pub fps: Option<f64>,
    pub duration: Option<f64>,
    pub resolution: Option<(u32, u32)>,
    /// 入力の映像のコーデック名（probe_video_codec）。
    pub video_codec: Option<String>,
    /// 入力の音声（decode_mix）。
    pub input_audio: Result<Vec<f32>, String>,
    /// auto-editor が書いた WAV を読んだもの。
    pub wav_audio: Vec<f32>,
    pub speech: Result<Vec<(f64, f64)>, String>,
    /// `--export v1` で書く区間（None なら "dummy"）。
    pub v1: Option<Vec<Chunk>>,
    pub timeline: Timeline,
    pub rc: u32,
    pub not_found: bool,
    pub tracks: Option<Tracks>,
    /// None は話者分離を使えない。
    pub diar: Option<Result<Vec<Turn>, String>>,
    /// 話者分離を始めたら送る（同時に走っているかを確かめる）。
    pub diar_started: Option<Mutex<Sender<()>>>,
    /// auto-editor を起動するたびに呼ぶ（停止を押す、など）。
    pub on_run: Option<OnRun>,
    /// `--output` に、指定の中身の代わりに書くもの。
    pub write_override: Option<Vec<u8>>,
    /// 字幕用の WAV（`*_temp_audio.wav`）を書くか。
    pub write_wav: bool,
    pub cmds: Mutex<Vec<Vec<String>>>,
    /// 入力が JSON のときの、その時点の中身（あとで消えるので）。
    pub seen_inputs: Mutex<HashMap<String, String>>,
    pub decoded: Mutex<Vec<PathBuf>>,
}

/// auto-editor を起動するたびに呼ぶ処理。
pub type OnRun = Box<dyn Fn(&[String]) + Send + Sync>;

impl Default for FakeTools {
    fn default() -> Self {
        Self {
            fps: None,
            duration: None,
            resolution: None,
            video_codec: None,
            input_audio: Err("dummy video cannot be decoded".into()),
            wav_audio: vec![0.0; 16000],
            speech: Ok(Vec::new()),
            v1: None,
            timeline: Timeline::Dummy,
            rc: 0,
            not_found: false,
            tracks: None,
            diar: None,
            diar_started: None,
            on_run: None,
            write_override: None,
            write_wav: true,
            cmds: Mutex::new(Vec::new()),
            seen_inputs: Mutex::new(HashMap::new()),
            decoded: Mutex::new(Vec::new()),
        }
    }
}

pub fn v1(chunks: &[(i64, i64, f64)]) -> Option<Vec<Chunk>> {
    Some(chunks.iter().map(|&(a, b, s)| Chunk::new(a, b, s)).collect())
}

impl FakeTools {
    pub fn cmds(&self) -> Vec<Vec<String>> {
        self.cmds.lock().unwrap().clone()
    }
}

impl Tools for FakeTools {
    fn run(
        &self,
        cmd: &[OsString],
        on_line: &mut dyn FnMut(&str, LogLevel),
        should_stop: &dyn Fn() -> bool,
    ) -> io::Result<Finished> {
        let args: Vec<String> = cmd.iter().map(|a| a.to_string_lossy().into_owned()).collect();
        self.cmds.lock().unwrap().push(args.clone());
        if let Some(hook) = &self.on_run {
            hook(&args);
        }
        if self.not_found {
            return Err(io::Error::new(io::ErrorKind::NotFound, "program not found"));
        }
        if let Some(t) = &self.tracks {
            std::fs::create_dir_all(&t.dir)?;
            std::fs::write(t.dir.join(&t.wav), b"audio")?;
        }
        if let Some(i) = args.iter().position(|a| a == "--output") {
            let out = PathBuf::from(&args[i + 1]);
            let ext =
                out.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
            if !self.write_wav && args[i + 1].ends_with("_temp_audio.wav") {
                // 書かない
            } else if let Some(bytes) = &self.write_override {
                std::fs::write(&out, bytes)?;
            } else if let Some(chunks) = self.v1.as_ref().filter(|_| args.iter().any(|a| a == "v1"))
            {
                snipsync_diarize::vad::write_v1(&out, Path::new(&args[1]), chunks)?;
            } else if let Some(t) = self.tracks.as_ref().filter(|_| ext == "fcpxml") {
                let r = (t.reference)(&t.dir);
                std::fs::write(
                    &out,
                    format!("<media-rep src=\"file:///{r}/{}\" />", t.wav.replace(' ', "%20")),
                )?;
            } else if self.timeline == Timeline::Xml && ext == "xml" {
                std::fs::write(&out, XMEML)?;
            } else if self.timeline == Timeline::Xml && ext == "fcpxml" {
                std::fs::write(&out, FCPXML)?;
            } else {
                std::fs::write(&out, b"dummy")?;
            }
            let src = Path::new(&args[1]);
            if src.extension().is_some_and(|e| e == "json") && src.exists() {
                let name = src.file_name().unwrap().to_string_lossy().into_owned();
                self.seen_inputs.lock().unwrap().insert(name, std::fs::read_to_string(src)?);
            }
        }
        on_line("x", LogLevel::Info);
        if should_stop() {
            return Ok(Finished::Stopped);
        }
        Ok(Finished::Exited(self.rc))
    }

    fn probe_fps(&self, _: &Path) -> Option<f64> {
        self.fps
    }
    fn probe_duration(&self, _: &Path) -> Option<f64> {
        self.duration
    }
    fn probe_resolution(&self, _: &Path) -> Option<(u32, u32)> {
        self.resolution
    }
    fn probe_video_codec(&self, _: &Path) -> Option<String> {
        self.video_codec.clone()
    }
    fn decode_mix(&self, path: &Path, _sr: u32) -> Result<Vec<f32>, String> {
        self.decoded.lock().unwrap().push(path.to_path_buf());
        if path.to_string_lossy().ends_with("_temp_audio.wav") {
            return Ok(self.wav_audio.clone());
        }
        self.input_audio.clone()
    }
    fn detect_speech(&self, _: &[f32], _: &mut dyn FnMut(&str)) -> Result<Vec<(f64, f64)>, String> {
        self.speech.clone()
    }
    fn diarizer_available(&self) -> bool {
        self.diar.is_some()
    }
    fn diarize(
        &self,
        _: &[f32],
        _: i32,
        _: &mut dyn FnMut(&str),
        _: &mut dyn FnMut(f64) -> bool,
    ) -> Result<Vec<Turn>, String> {
        if let Some(tx) = &self.diar_started {
            let _ = tx.lock().unwrap().send(());
        }
        self.diar.clone().expect("使えるときだけ呼ぶ")
    }
    fn label_embeddings(
        &self,
        _: &[f32],
        turns: &[Turn],
        _: &mut dyn FnMut(&str),
    ) -> Result<Vec<(i64, Vec<f32>)>, String> {
        // ラベルごとに直交する特徴（寄せない）
        let mut labels: Vec<i64> = turns.iter().map(|t| t.2).collect();
        labels.sort_unstable();
        labels.dedup();
        let n = labels.len();
        Ok(labels
            .iter()
            .enumerate()
            .map(|(i, &l)| {
                let mut v = vec![0.0; n];
                v[i] = 1.0;
                (l, v)
            })
            .collect())
    }
}

pub fn seg(start: f64, end: f64, text: &str) -> Seg {
    Seg { start, end, text: text.into(), words: Vec::new(), no_speech_prob: 0.0, avg_logprob: -0.2 }
}

pub fn seg_words(start: f64, end: f64, text: &str, words: &[(f64, f64, &str)]) -> Seg {
    Seg {
        words: words.iter().map(|&(s, e, w)| Word { start: s, end: e, word: w.into() }).collect(),
        ..seg(start, end, text)
    }
}

/// 文字起こしの偽物の台本。
#[derive(Default)]
pub struct Script {
    pub segments: Vec<Seg>,
    pub language: Option<String>,
    /// GPU で文字にしようとしたら、この文で失敗する。
    pub gpu_error: Option<String>,
    /// 文字にし始めたら、停止を押す。
    pub stop_on_transcribe: Option<Arc<AtomicBool>>,
    /// 話者分離が始まるのを待つ（同時に走っていなければ、時間切れで失敗する）。
    pub wait_diar: Option<Mutex<Receiver<()>>>,
    /// 渡された音声の長さ（サンプル数）。
    pub seen_len: Mutex<Vec<usize>>,
    pub calls: AtomicUsize,
    /// エンジンが「GPU で計算した」と答える（頼んだ装置と違うことがある）。
    pub ran_on_gpu: bool,
    /// GPU を頼んだのに CPU で計算したときに、エンジンが言う理由（whisper.cpp の「no GPU found」など）。
    pub gpu_unavailable_reason: Option<String>,
}

pub struct FakeTranscriber {
    script: Arc<Script>,
    device: Device,
    progress: Option<EngineProgress>,
}

impl Transcriber for FakeTranscriber {
    fn transcribe(
        &mut self,
        samples: &[f32],
        _opts: &DecodeOptions,
        stop: &Stop,
    ) -> Result<Transcript, TranscribeError> {
        let s = &self.script;
        let first = s.calls.fetch_add(1, Ordering::SeqCst) == 0;
        s.seen_len.lock().unwrap().push(samples.len());
        if let Some(flag) = &s.stop_on_transcribe {
            flag.store(true, Ordering::SeqCst);
        }
        if stop.requested() {
            return Err(TranscribeError::Stopped);
        }
        if let Some(rx) = &s.wait_diar
            && rx.lock().unwrap().recv_timeout(Duration::from_secs(5)).is_err()
        {
            return Err(TranscribeError::Engine(
                "話者分離が始まっていない（同時に走っていない）".into(),
            ));
        }
        if self.device == Device::Gpu
            && let Some(e) = &s.gpu_error
        {
            return Err(TranscribeError::Engine(e.clone()));
        }
        let duration = samples.len() as f64 / 16000.0;
        // 抜けの埋め直しの窓（2 回目以降）は、何も返さない
        let segments = if first || s.gpu_error.is_some() { s.segments.clone() } else { Vec::new() };
        if let Some(p) = &self.progress {
            for sg in &segments {
                p(if duration > 0.0 { sg.end / duration } else { 1.0 });
            }
        }
        Ok(Transcript {
            segments,
            info: TranscriptInfo {
                duration,
                language: s.language.clone(),
                language_probability: 1.0,
                all_language_probs: Vec::new(),
            },
        })
    }

    fn detect_language(&mut self, _: &[f32]) -> Result<(String, f64), TranscribeError> {
        Ok((self.script.language.clone().unwrap_or_else(|| "ja".into()), 1.0))
    }

    fn ran_on_gpu(&self) -> bool {
        self.script.ran_on_gpu
    }

    fn gpu_unavailable_reason(&self) -> Option<String> {
        self.script.gpu_unavailable_reason.clone()
    }
}

/// エンジンの偽物（モデルの取得は済んでいることにする）。
pub struct FakeEngines {
    pub gpu: bool,
    pub script: Arc<Script>,
    pub loaded: Vec<Device>,
    tx: Option<FakeTranscriber>,
}

impl FakeEngines {
    pub fn new(script: Script) -> Self {
        Self { gpu: false, script: Arc::new(script), loaded: Vec::new(), tx: None }
    }
}

impl Engines for FakeEngines {
    fn gpu_available(&self) -> bool {
        self.gpu
    }
    fn needs_download(&self, _: &str) -> bool {
        false
    }
    fn prepare(
        &mut self,
        _: &str,
        _: &mut dyn FnMut(u64, u64),
        _: &Stop,
    ) -> Result<(), EngineError> {
        Ok(())
    }
    fn is_loaded(&self, _: &str, device: Device) -> bool {
        self.loaded.contains(&device)
    }
    fn load(
        &mut self,
        _: &str,
        device: Device,
        progress: Option<EngineProgress>,
    ) -> Result<&mut dyn Transcriber, EngineError> {
        if !self.loaded.contains(&device) {
            self.loaded.push(device);
        }
        self.tx = Some(FakeTranscriber { script: self.script.clone(), device, progress });
        Ok(self.tx.as_mut().unwrap())
    }
}

/// 1 回の実行の結果とログ。
pub struct Outcome {
    pub res: PipelineResult,
    pub logs: Vec<(String, Level)>,
    pub progress: Vec<Progress>,
}

impl Outcome {
    pub fn has_log(&self, msg: &str) -> bool {
        self.logs.iter().any(|(m, _)| m == msg)
    }
    pub fn has_log_prefix(&self, prefix: &str) -> bool {
        self.logs.iter().any(|(m, _)| m.starts_with(prefix))
    }
    pub fn texts(&self) -> Vec<String> {
        self.logs.iter().map(|(m, _)| m.clone()).collect()
    }
}

pub fn base_params() -> PipelineParams {
    PipelineParams::new(0.2, 4.0, Export::Premiere, false, "small")
}

/// 入力（input.mp4）と出力先（out）を作る。
pub fn dirs(tmp: &TempDir) -> (PathBuf, PathBuf) {
    let inp = tmp.path().join("input.mp4");
    std::fs::write(&inp, b"dummy").unwrap();
    let out = tmp.path().join("out");
    std::fs::create_dir_all(&out).unwrap();
    (inp, out)
}

pub fn run_with(
    inp: &Path,
    out: &Path,
    params: &PipelineParams,
    tools: &FakeTools,
    engines: &mut FakeEngines,
    stop: Stop,
) -> Outcome {
    let logs: Arc<Mutex<Vec<(String, Level)>>> = Arc::default();
    let progress: Arc<Mutex<Vec<Progress>>> = Arc::default();
    let (l, p) = (logs.clone(), progress.clone());
    let cb =
        Callbacks::new(move |m, lvl| l.lock().unwrap().push((m.to_string(), lvl)), stop, stub_tr)
            .with_progress(move |x| p.lock().unwrap().push(x));
    let res = run_pipeline(Path::new("ae"), inp, out, params, &cb, tools, engines, None);
    let logs = logs.lock().unwrap().clone();
    let progress = progress.lock().unwrap().clone();
    Outcome { res, logs, progress }
}

pub fn run(
    inp: &Path,
    out: &Path,
    params: &PipelineParams,
    tools: &FakeTools,
    engines: &mut FakeEngines,
) -> Outcome {
    run_with(inp, out, params, tools, engines, Stop::never())
}

/// 停止の旗（真にすると止まる）。
pub fn stop_flag() -> (Arc<AtomicBool>, Stop) {
    let flag = Arc::new(AtomicBool::new(false));
    let f = flag.clone();
    (flag, Stop::new(move || f.load(Ordering::SeqCst)))
}

/// Python の `urllib.parse.quote(s, safe="/:")`。
pub fn quote(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"_.-~/:".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Python の `str(path).replace("\\", "/")`。
pub fn fwd(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "/")
}

pub fn encoded(path: &Path) -> String {
    quote(&fwd(path))
}

pub fn zeros(seconds: usize) -> Result<Vec<f32>, String> {
    Ok(vec![0.0; seconds * 16000])
}

pub fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}
