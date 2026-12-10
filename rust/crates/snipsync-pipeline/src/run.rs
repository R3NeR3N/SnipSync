//! 入力 1 本の処理（Python 版 `core/pipeline.py` の `run_pipeline`）。
//!
//! 順番（Python 版と同じ）:
//! 0. 声の方式なら、声の区間から v1 JSON を作る。手動のカット・倍速があれば重ねて、v1 JSON に書く。
//! 1. auto-editor でカットし、タイムライン（またはメディア）を書く。多トラックの `_tracks` を出力先へ移し、
//!    .fcpxml の参照を書き換え、トラックの順を並べ替える。
//! 2. 字幕: カット後の音声を区間（chunks）から組み立て（できなければ auto-editor で WAV を書き出し）、
//!    話者分離を別のスレッドで始めてから、文字起こし。字幕を区間の境目・声の区間に合わせ、SRT を書く。
//! 3. 文字起こし（.txt・.md）。4. マーカー。5. 区間を結果に残す。最後に一時ファイルと `_tracks` を片づける。
//!
//! タイムライン・字幕用の音声・マーカーは、すべて同じ区間（chunks）から作る（handoff §6 の 1）。
//!
//! Python 版との違い（意図して変えた）:
//! - 文字起こしは、組み立てた音声をそのまま渡す（Python 版は 16bit の一時 WAV に書いて、faster-whisper に
//!   パスを渡す）。auto-editor で WAV を書き出したときだけ、一時 WAV を作って読む。
//! - 抜けの埋め直し（gapfill）と混在言語に使う声の区間は、文字起こしの前に 1 回だけ求め、時刻の補正でも使い回す
//!   （Python 版は同じ音声に 2〜3 回求める。結果は同じ）。
//! - 文字起こしの進み具合は、エンジンが知らせる割合から秒にする（Python 版は行ごと）。

use std::collections::BTreeSet;
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use snipsync_autoeditor::LogLevel;
use snipsync_autoeditor::commands::{
    AUDIO_ONLY_TIMEBASE, build_cut_cmd, build_cut_cmd_from_chunks, build_extract_wav_cmd,
    build_extract_wav_cmd_from_chunks, build_v1_export_cmd, exceeds_unlicensed_render_limit,
    is_audio_only,
};
use snipsync_autoeditor::run::Finished;
use snipsync_core::boundaries::chunks_to_boundaries;
use snipsync_core::manualcuts::apply_manual_edits;
use snipsync_core::nle::{
    Mark, add_markers, cut_point_markers, marker_edl, merge_head_marker, reorder_fcpxml_tracks,
    resolve_marks, rewrite_fcpxml_track_paths, speaker_turn_markers, subtitle_head_marker,
};
use snipsync_core::punctuation::{punctuate_words, strip_subtitle_punctuation};
use snipsync_core::pystr::strip;
use snipsync_core::subtitles::{
    RefineOptions, SplitOptions, SrtOptions, TextSegment, Turn, Word, build_cut_aligned_cues,
    cues_from_segments, format_srt, format_timestamp, normalize_turns, refine_cue_times, tag_words,
};
use snipsync_core::timemap::{TimeMap, retime_cues};
use snipsync_core::transcript::{TranscriptOptions, cues_to_md, cues_to_txt};
use snipsync_core::{Chunk, Cue};
use snipsync_diarize::diarize::{
    EMBED_MIN_SECONDS, EMBED_MIN_SIMILARITY, merge_similar_small_labels,
};
use snipsync_diarize::vad::{read_v1_chunks, speech_to_chunks, write_v1};
use snipsync_media::audiocut::render_cut_audio;
use snipsync_whisper::TranscribeError;
use snipsync_whisper::decode::{DecodeSettings, Decoded, decode};
use snipsync_whisper::models::{get_spec, lang_hint};
use snipsync_whisper::options::{LanguageSettings, is_mixed};

use crate::backend::{EngineError, EngineProgress, Engines, Tools};
use crate::params::{CutMode, Export, PendingPaths, PipelineParams, PipelineResult};
use crate::pyio::{
    move_path, read_text, remove_quiet, rmtree_quiet, same_path, win_str, write_text,
};
use crate::text::{Device, output_ext, settings_lines, suffix_lower};
use crate::{Callbacks, Level, Progress, TrArg};

/// 声の検出・字幕用の音声のサンプルレート。
pub const SAMPLE_RATE: u32 = 16_000;
/// 声の方式で、これより短い無音は切らない（Python 版 `speech_to_chunks` の既定の min_cut）。
const VAD_MIN_CUT: f64 = 0.2;

/// 入力 1 本を処理する（Python 版 `run_pipeline`）。失敗はログに出し、結果に残す（例外にしない）。
///
/// - ae_path: auto-editor の実行ファイル。inp・out_dir: 絶対パス（out_dir は作ってあること）。
/// - tools・engines: 外の世界（本物は [`crate::backend::RealTools`]・[`crate::backend::WhisperEngines`]）。
///   engines はバッチの間、同じものを渡すと、モデルを使い回す。
/// - audio_samples: 読み込み済みの入力の音声（16kHz・mono）。あれば、また読み込まずに済む。
#[allow(clippy::too_many_arguments)] // Python 版と同じ引数
pub fn run_pipeline(
    ae_path: &Path,
    inp: &Path,
    out_dir: &Path,
    params: &PipelineParams,
    cb: &Callbacks,
    tools: &dyn Tools,
    engines: &mut dyn Engines,
    audio_samples: Option<Arc<Vec<f32>>>,
) -> PipelineResult {
    let name = params.out_stem.clone().unwrap_or_else(|| file_stem(inp));
    let ext = output_ext(params.export, inp);
    let output_ae = out_dir.join(format!("{name}_snipsynced{ext}"));
    let mut run = Run {
        ae: ae_path,
        inp,
        out_dir,
        p: params,
        cb,
        tools,
        audio_only: is_audio_only(inp),
        v1_json: out_dir.join(format!("{name}_cuts_v1.json")),
        output_srt: out_dir.join(format!("{name}.srt")),
        output_ae,
        name,
        is_fcpxml: ext == ".fcpxml",
        mixed: audio_samples,
        vad_json: None,
        cut_tb: None,
        chunks_cache: None,
        chunks_tb: None,
        base_chunks: Vec::new(),
        tracks_dir: inp
            .parent()
            .unwrap_or(Path::new(""))
            .join(format!("{}_tracks", file_stem(inp))),
        tracks_pre_existed: false,
        tracks_keep_in_place: false,
        result: PipelineResult::default(),
    };
    // auto-editor は多トラックの音声の入力を分け、入力の隣に {stem}_tracks を残す（抑える指定は無い）。
    // この処理で現れたものだけを片づけるよう、前からあったかを覚えておく。
    run.tracks_pre_existed = run.tracks_dir.exists();
    run.main(engines);
    run.cleanup();
    run.result
}

/// Python の `Path(p).stem`（3.13）。
fn file_stem(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let suffix = suffix_lower(path);
    name[..name.len() - suffix.len()].to_string()
}

struct Run<'a> {
    ae: &'a Path,
    inp: &'a Path,
    out_dir: &'a Path,
    p: &'a PipelineParams,
    cb: &'a Callbacks,
    tools: &'a dyn Tools,
    name: String,
    audio_only: bool,
    output_ae: PathBuf,
    output_srt: PathBuf,
    v1_json: PathBuf,
    is_fcpxml: bool,
    /// 入力の全音声（16kHz mono）。1 回だけ読み込んで使い回す。
    mixed: Option<Arc<Vec<f32>>>,
    /// 声の方式・手動の区間のとき、全部の auto-editor の呼び出しで共有する区間の v1 JSON。
    vad_json: Option<PathBuf>,
    cut_tb: Option<f64>,
    chunks_cache: Option<Vec<Chunk>>,
    chunks_tb: Option<f64>,
    /// 手動の区間を重ねる前の chunks（重ねなかったときは空）。
    base_chunks: Vec<Chunk>,
    tracks_dir: PathBuf,
    tracks_pre_existed: bool,
    /// .fcpxml が参照する `_tracks` を入力の隣に残すとき（片づけない）。
    tracks_keep_in_place: bool,
    result: PipelineResult,
}

/// 文字起こしの失敗（Python 版の except の分け方）。
enum TxError {
    Stopped,
    DownloadFailed(String),
    Unexpected(String),
    /// エンジンの失敗（GPU からやり直すときは、中の文言をそのまま出す。Python 版の `str(exc)`）。
    Engine(TranscribeError),
}

impl TxError {
    /// 失敗の文言（エンジンの失敗は、前置きを付けない）。
    fn raw(&self) -> String {
        match self {
            Self::Engine(TranscribeError::Engine(m) | TranscribeError::Model(m)) => m.clone(),
            Self::Engine(e) => e.to_string(),
            Self::DownloadFailed(m) | Self::Unexpected(m) => m.clone(),
            Self::Stopped => String::new(),
        }
    }
}

impl From<TranscribeError> for TxError {
    fn from(e: TranscribeError) -> Self {
        match e {
            TranscribeError::Stopped => Self::Stopped,
            other => Self::Engine(other),
        }
    }
}

fn level_of(level: LogLevel) -> Level {
    match level {
        LogLevel::Info => Level::Plain,
        LogLevel::Muted => Level::Muted,
        LogLevel::Warn => Level::Warn,
        LogLevel::Error => Level::Error,
    }
}

fn speakers_of(turns: &[Turn]) -> usize {
    turns.iter().map(|t| t.speaker).collect::<BTreeSet<_>>().len()
}

impl Run<'_> {
    fn t(&self, key: &str, args: &[TrArg]) -> String {
        self.cb.t(key, args)
    }

    fn log(&self, msg: &str, level: Level) {
        self.cb.log(msg, level);
    }

    fn log_key(&self, key: &str, args: &[TrArg], level: Level) {
        self.log(&self.t(key, args), level);
    }

    fn unexpected(&self, e: impl ToString, level: Level) {
        self.log_key("log_unexpected", &[e.to_string().into()], level);
    }

    fn stopped(&self) -> bool {
        self.cb.stopped()
    }

    fn log_stopped(&self) {
        self.log_key("log_stopped", &[], Level::Warn);
    }

    /// auto-editor を起動し、出力をログに流す（Python 版 `_run_streaming`）。
    fn run_ae(&self, cmd: &[OsString]) -> io::Result<Finished> {
        let cb = self.cb;
        self.tools.run(cmd, &mut |line, level| cb.log(line, level_of(level)), &|| cb.stopped())
    }

    /// 入力の全音声（16kHz・mono）。この処理の中で 1 回だけ読み込む（失敗は覚えず、次にまた試す）。
    fn mix_samples(&mut self) -> Result<Arc<Vec<f32>>, String> {
        if let Some(s) = &self.mixed {
            return Ok(s.clone());
        }
        let s = Arc::new(self.tools.decode_mix(self.inp, SAMPLE_RATE)?);
        self.mixed = Some(s.clone());
        Ok(s)
    }

    fn fps_of_input(&self) -> Option<f64> {
        if self.audio_only {
            Some(f64::from(AUDIO_ONLY_TIMEBASE))
        } else {
            self.tools.probe_fps(self.inp).filter(|f| *f != 0.0)
        }
    }

    /// (chunks, tb)。声の方式（と手動の区間）は自前の区間、音量の方式は auto-editor の v1 の書き出し。
    /// 取れなければ (空, None)。chunks はタイムラインの元になる区間そのもの（Python 版の `get_chunks`）。
    fn get_chunks(&mut self) -> (Vec<Chunk>, Option<f64>) {
        if let Some(c) = &self.chunks_cache {
            return (c.clone(), self.chunks_tb);
        }
        self.chunks_cache = Some(Vec::new());
        if let Some(json) = &self.vad_json {
            self.chunks_cache = Some(read_v1_chunks(json));
            self.chunks_tb = self.cut_tb;
        } else if let Some(fps) = self.fps_of_input() {
            let cmd = build_v1_export_cmd(
                self.ae,
                self.inp,
                self.p.margin,
                self.p.threshold,
                &self.v1_json,
                fps,
                self.p.silent_speed,
            );
            match self.run_ae(&cmd) {
                Ok(Finished::Exited(0)) if self.v1_json.exists() => {
                    self.chunks_cache = Some(read_v1_chunks(&self.v1_json));
                    self.chunks_tb = Some(fps);
                }
                Ok(_) => {}
                Err(e) => self.unexpected(e, Level::Error),
            }
        }
        remove_quiet(&self.v1_json);
        (self.chunks_cache.clone().unwrap_or_default(), self.chunks_tb)
    }

    /// 字幕を作る音声の区間: (chunks, tb, 手動の区間を重ねる前か)。手動のカット・倍速を重ねる前の区間で字幕を作り、
    /// できた字幕を重ねたあとの区間へ付け直す（手動の区間を、あとから外せるように）。
    fn get_text_chunks(&mut self) -> (Vec<Chunk>, Option<f64>, bool) {
        let (chunks, tb) = self.get_chunks();
        if !self.base_chunks.is_empty() && !chunks.is_empty() && chunks != self.base_chunks {
            return (self.base_chunks.clone(), tb, true);
        }
        (chunks, tb, false)
    }

    fn text_boundaries(&mut self) -> Vec<f64> {
        let (chunks, tb, _) = self.get_text_chunks();
        tb.map(|tb| chunks_to_boundaries(&chunks, tb)).unwrap_or_default()
    }

    /// 字幕用の、カット後の音声を組み立てる。作れなければ None。
    fn render_audio(&mut self) -> Result<Option<Vec<f32>>, String> {
        let (chunks, tb, _) = self.get_text_chunks();
        let Some(tb) = tb.filter(|t| *t != 0.0) else { return Ok(None) };
        if chunks.is_empty() {
            return Ok(None);
        }
        let samples = self.mix_samples()?;
        let audio = render_cut_audio(&samples, &chunks, tb, SAMPLE_RATE);
        Ok((!audio.is_empty()).then_some(audio))
    }

    /// 声の方式: 声の区間からカットの区間を決め、v1 JSON に書く（Python 版 `_prepare_vad_cuts`）。
    fn prepare_vad_cuts(&mut self) -> Result<Option<(PathBuf, f64)>, String> {
        let Some(fps) = self.fps_of_input() else {
            self.log_key("log_vad_no_fps", &[], Level::Warn);
            return Ok(None);
        };
        self.log_key("log_vad_start", &[], Level::Info);
        let samples = self.mix_samples()?;
        let duration = self
            .tools
            .probe_duration(self.inp)
            .filter(|d| *d != 0.0)
            .unwrap_or(samples.len() as f64 / f64::from(SAMPLE_RATE));
        let cb = self.cb;
        let ranges = self.tools.detect_speech(&samples, &mut |m| cb.log(m, Level::Plain))?;
        let chunks = speech_to_chunks(
            &ranges,
            duration,
            fps,
            self.p.margin,
            VAD_MIN_CUT,
            self.p.silent_speed,
        );
        if chunks.is_empty() {
            self.log_key("log_vad_none", &[], Level::Warn);
            return Ok(None);
        }
        let path = self.out_dir.join(format!("{}_cuts_vad.json", self.name));
        write_v1(&path, self.inp, &chunks).map_err(|e| e.to_string())?;
        self.log_key("log_vad_done", &[ranges.len().into()], Level::Muted);
        Ok(Some((path, fps)))
    }

    /// 手動のカット・倍速を自動の判定の区間に重ねて v1 JSON に書き、以降の全部の処理で共有する。
    fn apply_manual(&mut self) -> Result<(), String> {
        let (chunks, tb) = self.get_chunks();
        let Some(tb) = tb.filter(|t| *t != 0.0).filter(|_| !chunks.is_empty()) else {
            self.log_key("log_manual_skipped", &[], Level::Warn);
            return Ok(());
        };
        self.base_chunks = chunks.clone();
        let merged = apply_manual_edits(&chunks, tb, &self.p.manual_edits);
        if merged == chunks {
            self.log_key("log_manual_nochange", &[], Level::Muted);
            return Ok(());
        }
        let previous = self.vad_json.take();
        let path = self.out_dir.join(format!("{}_cuts_manual.json", self.name));
        write_v1(&path, self.inp, &merged).map_err(|e| e.to_string())?;
        if let Some(prev) = previous.filter(|prev| !same_path(prev, &path)) {
            remove_quiet(&prev); // 声の方式の区間の中間ファイルは、もう使わない
        }
        self.vad_json = Some(path);
        self.cut_tb = Some(tb);
        self.chunks_cache = None; // 次は、書いた JSON（重ねたあと）から読む
        self.log_key("log_manual_applied", &[self.p.manual_edits.len().into()], Level::Muted);
        Ok(())
    }

    fn main(&mut self, engines: &mut dyn Engines) {
        if self.stopped() {
            self.result.stopped = true;
            self.log_stopped();
            return;
        }

        // 0. 声の方式: 声の区間からカットの区間を作る（失敗したら音量の方式へ戻す）
        if self.p.cut_mode == CutMode::Vad {
            match self.prepare_vad_cuts() {
                Ok(Some((path, fps))) => {
                    self.vad_json = Some(path);
                    self.cut_tb = Some(fps);
                }
                Ok(None) => {}
                Err(e) => {
                    self.vad_json = None;
                    self.cut_tb = None;
                    self.unexpected(e, Level::Error);
                }
            }
        }
        if !self.p.manual_edits.is_empty()
            && let Err(e) = self.apply_manual()
        {
            self.unexpected(e, Level::Error);
        }

        let is_media = self.p.export == Export::Media;
        // メディアの書き出しだけ: ライセンスキー無しの auto-editor は、大きい解像度を縮小する
        if is_media && !self.audio_only {
            let res = self.tools.probe_resolution(self.inp);
            if exceeds_unlicensed_render_limit(res) {
                let (w, h) = res.expect("上限を超えたなら、解像度は分かっている");
                self.log_key("log_media_downscale", &[w.into(), h.into()], Level::Warn);
            }
        }

        // 1. auto-editor でカットする
        // -vprofile high は H.264 の入力にだけ付ける（commands::media_video_args。PITFALLS 2026-12-11）
        let video_codec = if is_media && !self.audio_only {
            self.tools.probe_video_codec(self.inp)
        } else {
            None
        };
        let cmd = match &self.vad_json {
            Some(json) => build_cut_cmd_from_chunks(
                self.ae,
                json,
                self.p.export.key(),
                &self.output_ae,
                self.cut_tb,
                video_codec.as_deref(),
            ),
            None => build_cut_cmd(
                self.ae,
                self.inp,
                self.p.margin,
                self.p.threshold,
                self.p.export.key(),
                &self.output_ae,
                self.p.silent_speed,
                video_codec.as_deref(),
            ),
        };
        let finished = self.run_ae(&cmd);
        match &finished {
            Ok(Finished::Stopped) => {
                self.result.stopped = true;
                self.log_stopped();
            }
            Ok(Finished::Exited(0)) => {
                self.log_key("log_done_ae", &[], Level::Success);
                self.log(&format!("   {}", file_name(&self.output_ae)), Level::Success);
                self.result.ok = true;
                self.result.timeline_path = Some(self.output_ae.clone());
            }
            Ok(Finished::Exited(rc)) => self.log_key("log_error", &[(*rc).into()], Level::Error),
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.log_key("log_ae_missing", &[e.to_string().into()], Level::Error);
            }
            Err(e) => self.unexpected(e, Level::Error),
        }
        if finished.is_ok() && is_media && !self.result.ok {
            remove_quiet(&self.output_ae); // 書きかけの動画・音声（再生できない）を残さない
        }

        // 1b. 多トラックの音声の _tracks。.fcpxml（resolve・final-cut-pro）は _tracks の WAV を参照するので、
        // 消すと Resolve で「メディアが見つからない」になる。出力先へ移し、参照を書き換える。
        // premiere（.xml）は元の動画を直接参照するので要らない（最後に片づける）。
        // 字幕用の WAV の書き出し（2a）が _tracks を作り直すことがあるので、その前に移す。
        if self.result.ok
            && self.is_fcpxml
            && self.result.timeline_path.is_some()
            && self.tracks_dir.is_dir()
            && !self.tracks_pre_existed
        {
            self.relocate_tracks();
        }

        // 1c. .fcpxml のトラックの順を、元のストリームの順へ（多トラックのときだけ）
        if self.result.ok
            && self.is_fcpxml
            && let Some(timeline) = self.result.timeline_path.clone()
            && timeline.exists()
        {
            let reordered = std::fs::read_to_string(&timeline)
                .map(|xml| reorder_fcpxml_tracks(&xml, &file_stem(self.inp)));
            // 対象外・読めないときは何もしない（Python 版も False を返すだけ）
            if let Ok(Some(xml)) = reordered {
                match write_text(&timeline, &xml) {
                    Ok(()) => self.log_key("log_tracks_reordered", &[], Level::Muted),
                    Err(e) => self.unexpected(e, Level::Error),
                }
            }
        }

        // 2. 字幕
        let mut turns: Option<Vec<Turn>> = None;
        if self.result.ok && self.p.do_srt && !self.result.stopped {
            turns = self.subtitles(engines);
        }

        // 3. 文字起こしの書き出し（.txt・.md）
        if !self.result.cues.is_empty() && self.p.hold_subtitles && !self.result.stopped {
            // 保留: 書かない。確認のあとに保存する宛先だけ返す（呼び出し側が編集結果を書く）
            self.result.pending_paths = Some(PendingPaths {
                srt: self.output_srt.clone(),
                txt: self.p.txt.then(|| self.out_dir.join(format!("{}.txt", self.name))),
                md: self.p.md.then(|| self.out_dir.join(format!("{}.md", self.name))),
            });
        } else if !self.result.cues.is_empty() && (self.p.txt || self.p.md) && !self.result.stopped
        {
            let speakers = turns.as_ref().is_some_and(|t| !t.is_empty()) && self.p.speaker_labels;
            match self.write_transcripts(speakers) {
                Ok(paths) => {
                    for p in &paths {
                        self.log_key(
                            "log_transcript_written",
                            &[file_name(p).into()],
                            Level::Success,
                        );
                    }
                    self.result.extra_paths = paths;
                }
                Err(e) => self.unexpected(e, Level::Error),
            }
        }

        // 4. タイムラインのマーカー（カット点・話者交代）。タイムラインの形式のときだけ
        if self.p.markers
            && self.result.ok
            && !self.result.stopped
            && let Some(timeline) = self.result.timeline_path.clone()
            && matches!(timeline_suffix(&timeline).as_str(), ".fcpxml" | ".xml")
            && timeline.exists()
            && let Err(e) = self.add_markers(&timeline, turns.as_deref())
        {
            self.unexpected(e, Level::Error);
        }

        // 5. タイムラインの元になった区間を結果に残す（あとで、字幕を消すと同時にカットするときの、時刻の換算に使う）
        if self.result.ok && !self.result.stopped && (self.p.do_srt || self.p.keep_chunks) {
            let (kept, kept_tb) = self.get_chunks();
            if let Some(tb) = kept_tb.filter(|t| *t != 0.0)
                && !kept.is_empty()
            {
                self.result.base_chunks = if self.base_chunks.is_empty() {
                    kept.clone()
                } else {
                    self.base_chunks.clone()
                };
                self.result.chunks = kept;
                self.result.chunks_tb = tb;
            }
        }
    }

    /// `_tracks` を出力先へ移し、.fcpxml の参照を書き換える。書き換えられなければ元へ戻す。
    fn relocate_tracks(&mut self) {
        if same_path(self.tracks_dir.parent().unwrap_or(Path::new("")), self.out_dir) {
            self.tracks_keep_in_place = true; // もう .fcpxml と同じ場所にある。参照される音声として、そのまま残す
            return;
        }
        let timeline = self.result.timeline_path.clone().expect("呼ぶ前に確かめた");
        // 出力名に合わせる（幹が同じ別のファイルの _tracks を上書きしない）
        let dest = self.out_dir.join(format!("{}_tracks", self.name));
        if dest.exists() {
            rmtree_quiet(&dest);
        }
        let moved = move_path(&self.tracks_dir, &dest).and_then(|()| {
            let text = read_text(&timeline).ok();
            let rewritten = text.and_then(|t| {
                rewrite_fcpxml_track_paths(&t, &win_str(&self.tracks_dir), &win_str(&dest))
            });
            match rewritten {
                Some(new) => write_text(&timeline, &new).map(|()| true),
                None => Ok(false),
            }
        });
        match moved {
            Ok(true) => {
                self.log_key("log_tracks_relocated", &[file_name(&dest).into()], Level::Muted)
            }
            Ok(false) => {
                // 参照を書き換えられなかった。移すとタイムラインが音声を見失うので、元へ戻す
                let back = move_path(&dest, &self.tracks_dir);
                self.tracks_keep_in_place = true;
                match back {
                    Ok(()) => self.log_key("log_tracks_rewrite_failed", &[], Level::Warn),
                    Err(e) => self.unexpected(e, Level::Error),
                }
            }
            Err(e) => {
                // 移せなかったときは、参照を壊さないよう元の場所に残す（タイムラインを優先）
                self.tracks_keep_in_place = true;
                self.unexpected(e, Level::Error);
            }
        }
    }

    /// 2. 字幕。話者分離の結果（タイムライン基準）を返す。
    fn subtitles(&mut self, engines: &mut dyn Engines) -> Option<Vec<Turn>> {
        let temp_wav = self.out_dir.join(format!("{}_temp_audio.wav", self.name));
        let mut detected_lang: Option<String> = lang_hint(&self.p.model_size).map(str::to_string);

        // 2a. 字幕用のカット済み音声（16kHz mono）。まず区間から自前で組み立てる（auto-editor の追加の実行が要らない）。
        // 組み立てられないときだけ、auto-editor で WAV を書き出す。
        self.log_key("log_srt_temp_start", &[], Level::Info);
        let mut cut_samples: Option<Arc<Vec<f32>>> = match self.render_audio() {
            Ok(Some(built)) => Some(Arc::new(built)),
            _ => None,
        };
        if cut_samples.is_none() && !self.stopped() {
            cut_samples = self.extract_wav(&temp_wav);
        }
        let temp_success = cut_samples.is_some();
        if self.stopped() && !self.result.stopped {
            self.result.stopped = true;
            self.log_stopped();
        }

        // 話者分離は、文字起こしと同じ音声を使い、たがいに待たなくてよい（文字起こしは GPU、話者分離は CPU）。
        // 文字起こしの前に、別のスレッドで始めておく（長い録音では、全体の時間が、長いほうだけになる）。
        let want_diar = self.p.diarize && temp_success && !self.result.stopped;
        let mut speech_cache: Option<Result<Vec<(f64, f64)>, String>> = None;
        let mut device = Device::Cpu;
        let mut turns: Option<Vec<Turn>> = None;
        let mut srt_words: Vec<Word> = Vec::new();
        let mut srt_natural: Vec<(f64, f64)> = Vec::new();
        let mut seg_tuples: Vec<TextSegment> = Vec::new();

        let tools = self.tools;
        let cb = self.cb;
        let p = self.p;
        std::thread::scope(|scope| {
            let diar_job = if want_diar && tools.diarizer_available() {
                let samples = cut_samples.clone().expect("temp_success");
                Some(scope.spawn(move || run_diarization(tools, cb, p, &samples)))
            } else {
                None
            };

            // 2b. 文字起こし
            if let Some(samples) = cut_samples.clone().filter(|_| !self.result.stopped) {
                self.log_key("log_srt_analyze", &[p.model_size.as_str().into()], Level::Info);
                let got = self.transcribe(engines, &samples, &mut speech_cache, &mut device);
                match got {
                    Ok(decoded) => {
                        detected_lang = decoded.info.language.clone().or(detected_lang.take());
                        for s in &decoded.segments {
                            srt_natural.push((s.start, s.end));
                            let words: Vec<Word> = s
                                .words
                                .iter()
                                .map(|w| Word::new(w.start, w.end, &w.word, None))
                                .collect();
                            srt_words.extend(words.iter().cloned());
                            seg_tuples.push(TextSegment {
                                start: s.start,
                                end: s.end,
                                text: s.text.clone(),
                                words,
                            });
                        }
                        if let Err(e) = self.write_first_srt(&decoded) {
                            self.unexpected(e, Level::Error);
                        }
                    }
                    Err(TxError::Stopped) => {
                        self.result.stopped = true;
                        self.log_stopped();
                    }
                    Err(TxError::DownloadFailed(m)) => {
                        self.log_key("log_model_failed", &[m.into()], Level::Error);
                    }
                    Err(TxError::Unexpected(m)) => self.unexpected(m, Level::Error),
                    Err(TxError::Engine(e)) => self.unexpected(e, Level::Error),
                }
            }

            // 2b'. 話者分離（カット済みの音声＝タイムライン基準）。上で、文字起こしと同時に始めてある
            if let Some(job) = diar_job {
                match job.join() {
                    Ok(Ok(found)) => turns = found,
                    Ok(Err(e)) => self.log_key("log_speaker_fail", &[e.into()], Level::Warn),
                    Err(_) => self.log_key("log_speaker_fail", &["panic".into()], Level::Warn),
                }
            } else if self.p.diarize
                && temp_success
                && self.result.srt_path.is_some()
                && !self.result.stopped
                && !tools.diarizer_available()
            {
                self.log_key("log_diar_unavailable", &[], Level::Warn);
            }
        });

        // 2c'. 字幕の時刻の補正に使う、声のある区間。失敗しても、補正を省くだけ
        let mut speech_ranges: Option<Vec<(f64, f64)>> = None;
        let mut cut_total: Option<f64> = None;
        if self.p.refine_timing
            && self.result.srt_path.is_some()
            && !self.result.stopped
            && let Some(samples) = &cut_samples
        {
            if let Ok(s) = self.speech_of(samples, &mut speech_cache) {
                speech_ranges = Some(s);
            }
            cut_total = Some(samples.len() as f64 / f64::from(SAMPLE_RATE));
        }

        // 2c. 一時 WAV を消す
        if temp_wav.exists()
            && let Err(e) = std::fs::remove_file(&temp_wav)
        {
            self.log_key("log_cleanup_failed", &[e.to_string().into()], Level::Warn);
        }

        // 2d. 字幕の仕上げ（カット点で区切る・話者・文節の改行）。どれも要らなければ、上で書いた SRT のまま
        if self.result.srt_path.is_some() && !self.result.stopped {
            let ctx = CueContext {
                words: &srt_words,
                natural: &srt_natural,
                segments: &seg_tuples,
                turns: turns.as_deref().unwrap_or(&[]),
                lang: detected_lang.as_deref(),
                speech: speech_ranges.as_deref(),
                cut_total,
                device,
            };
            if let Err(e) = self.finish_cues(&ctx) {
                self.unexpected(e, Level::Error);
            }
        }
        turns
    }

    /// auto-editor で、字幕用の WAV を書き出して読む（区間から組み立てられないとき）。
    fn extract_wav(&mut self, temp_wav: &Path) -> Option<Arc<Vec<f32>>> {
        let cmd = match &self.vad_json {
            Some(json) => build_extract_wav_cmd_from_chunks(self.ae, json, temp_wav, self.cut_tb),
            None => build_extract_wav_cmd(
                self.ae,
                self.inp,
                self.p.margin,
                self.p.threshold,
                temp_wav,
                self.p.silent_speed,
            ),
        };
        match self.run_ae(&cmd) {
            Ok(Finished::Stopped) => {
                self.result.stopped = true;
                self.log_stopped();
                None
            }
            Ok(Finished::Exited(0)) if temp_wav.exists() => {
                match self.tools.decode_mix(temp_wav, SAMPLE_RATE) {
                    Ok(s) => Some(Arc::new(s)),
                    Err(e) => {
                        self.unexpected(e, Level::Error);
                        None
                    }
                }
            }
            Ok(Finished::Exited(0)) => {
                self.log_key("log_wav_missing", &[], Level::Error);
                None
            }
            Ok(Finished::Exited(rc)) => {
                self.log_key("log_error", &[rc.into()], Level::Error);
                None
            }
            Err(e) => {
                self.unexpected(e, Level::Error);
                None
            }
        }
    }

    /// 声のある区間（字幕用の音声で 1 回だけ求める）。
    fn speech_of(
        &self,
        samples: &[f32],
        cache: &mut Option<Result<Vec<(f64, f64)>, String>>,
    ) -> Result<Vec<(f64, f64)>, String> {
        if cache.is_none() {
            let cb = self.cb;
            *cache = Some(self.tools.detect_speech(samples, &mut |m| cb.log(m, Level::Plain)));
        }
        cache.clone().expect("いま入れた")
    }

    /// 2b. モデルを用意して文字にする。GPU で失敗したら、CPU でやり直す。
    fn transcribe(
        &mut self,
        engines: &mut dyn Engines,
        samples: &[f32],
        speech_cache: &mut Option<Result<Vec<(f64, f64)>, String>>,
        device: &mut Device,
    ) -> Result<Decoded, TxError> {
        let p = self.p;
        let cb = self.cb;
        *device = if p.use_gpu && engines.gpu_available() { Device::Gpu } else { Device::Cpu };
        let spec = get_spec(&p.model_size);

        // モデルの取得は、GPU の失敗で CPU にやり直すより前に 1 回だけ行う（取得の停止・失敗を、GPU の失敗と
        // 取り違えて、同じ取得をやり直さないように）
        if engines.needs_download(&p.model_size) {
            self.log_key("log_model_download", &[spec.repo.into()], Level::Info);
        }
        engines
            .prepare(
                &p.model_size,
                &mut |done, total| cb.progress(Progress::Model { done, total }),
                &cb.stop,
            )
            .map_err(|e| match e {
                EngineError::Cancelled => TxError::Stopped,
                EngineError::Stalled => TxError::DownloadFailed(cb.t("log_model_stalled", &[])),
                other => TxError::DownloadFailed(other.to_string()),
            })?;

        // 言語が混ざっている録音と、抜けの埋め直しに使う、声のある区間
        let settings = DecodeSettings {
            language: LanguageSettings {
                language: p.language.clone(),
                multilingual: p.multilingual,
                punctuate: p.punctuate,
            },
            hotwords: p.hotwords.clone(),
            want_words: p.snap_srt || p.diarize || p.line_chars > 0 || p.punctuate,
        };
        let mixed = is_mixed(&settings.language, spec);
        let (speech, speech_err) = match self.speech_of(samples, speech_cache) {
            Ok(s) => (s, None),
            Err(e) if mixed => return Err(TxError::Unexpected(e)),
            Err(e) => (Vec::new(), Some(e)), // 抜けの埋め直しを省くだけ
        };

        let total = samples.len() as f64 / f64::from(SAMPLE_RATE);
        let attempt = |engines: &mut dyn Engines, dev: Device| -> Result<Ran, TxError> {
            let res = decode_on(engines, dev, cb, &p.model_size, total, |engine| {
                decode(engine, samples, &speech, spec, &settings, &cb.stop)
            });
            cb.progress(Progress::TranscribeDone);
            res
        };
        let ran = match attempt(engines, *device) {
            Ok(r) => r,
            Err(TxError::Stopped) => return Err(TxError::Stopped),
            Err(e) if *device == Device::Gpu => {
                self.log_key("log_gpu_fallback", &[first_line(&e.raw()).into()], Level::Warn);
                *device = Device::Cpu;
                attempt(engines, Device::Cpu)?
            }
            Err(e) => return Err(e),
        };
        // GPU を頼んだのに、Vulkan で使える GPU が無く、whisper.cpp が自分で CPU に落ちて文字にした。
        // 結果はそのまま使い（やり直さない）、GPU の失敗と同じ文言で、使えなかったことと理由を知らせる。
        if let Some(why) = &ran.gpu_unavailable {
            self.log_key("log_gpu_fallback", &[first_line(why).into()], Level::Warn);
        }
        let decoded = ran.decoded;
        // ログと「適用した設定」には、頼んだ装置ではなく、実際に計算した装置を出す
        *device = if ran.on_gpu { Device::Gpu } else { Device::Cpu };
        self.log_key("log_device", &[device.as_str().into()], Level::Muted);
        self.log_key(
            "log_lang_detected",
            &[
                decoded.info.language.clone().unwrap_or_else(|| "None".into()).into(),
                decoded.info.language_probability.into(),
            ],
            Level::Muted,
        );
        if let Some(e) = speech_err.filter(|_| !self.stopped()) {
            self.unexpected(e, Level::Warn);
        }
        let (count, seconds) = decoded.filled;
        if count > 0 {
            self.log_key(
                "log_srt_gaps_filled",
                &[count.into(), format!("{seconds:.0}").into()],
                Level::Muted,
            );
        }
        if let Some(e) = &decoded.gapfill_error {
            self.unexpected(e, Level::Warn);
        }
        Ok(decoded)
    }

    /// 文字にした行を、そのまま SRT にする（保留中は書かず、ログだけ）。停止が来たら、そこで止める。
    fn write_first_srt(&mut self, decoded: &Decoded) -> io::Result<()> {
        let hold = self.p.hold_subtitles;
        let mut srt = String::new();
        for (i, seg) in decoded.segments.iter().enumerate() {
            if self.stopped() {
                self.result.stopped = true;
                break;
            }
            let (start, end) = (format_timestamp(seg.start), format_timestamp(seg.end));
            let text = strip_subtitle_punctuation(strip(&seg.text));
            srt.push_str(&format!("{}\n{start} --> {end}\n{text}\n\n", i + 1));
            self.log(&format!("  [{start} -> {end}] {text}"), Level::Muted);
        }
        if !hold {
            write_text(&self.output_srt, &srt)?;
        }
        if self.stopped() || self.result.stopped {
            self.result.stopped = true;
            if !hold {
                remove_quiet(&self.output_srt); // 書きかけを残さない（結果は「字幕なし」）
            }
            self.log_stopped();
        } else {
            if hold {
                self.log_key("log_srt_held", &[], Level::Success);
            } else {
                self.log_key("log_srt_done", &[], Level::Success);
                self.log(&format!("   {}", file_name(&self.output_srt)), Level::Success);
            }
            self.result.srt_path = Some(self.output_srt.clone());
        }
        Ok(())
    }

    /// 2d. 字幕の仕上げ。
    fn finish_cues(&mut self, ctx: &CueContext) -> io::Result<()> {
        let p = self.p;
        let split =
            SplitOptions { max_chars: p.line_chars, lang: ctx.lang, ..SplitOptions::default() };
        let mut cues: Option<Vec<Cue>> = None;
        let mut aligned = false;
        if p.snap_srt && !ctx.words.is_empty() {
            let boundaries = self.text_boundaries();
            if !boundaries.is_empty() {
                let mut words = if ctx.turns.is_empty() {
                    ctx.words.to_vec()
                } else {
                    tag_words(ctx.words, ctx.turns, ctx.lang)
                };
                if p.punctuate {
                    words = punctuate_words(&words, ctx.lang);
                }
                let made = build_cut_aligned_cues(&words, ctx.natural, &boundaries, split);
                if !made.is_empty() {
                    aligned = true;
                    cues = Some(made);
                    self.log_key("log_srt_cut_aligned", &[], Level::Muted);
                }
            }
        }
        let mut cues =
            cues.unwrap_or_else(|| cues_from_segments(ctx.segments, ctx.turns, split, p.punctuate));
        let mut refined = false;
        if !cues.is_empty()
            && let Some(speech) = ctx.speech.filter(|s| !s.is_empty())
        {
            let cut_points = self.text_boundaries();
            let better = refine_cue_times(
                &cues,
                speech,
                &cut_points,
                ctx.cut_total,
                &RefineOptions::default(),
            );
            refined = better != cues;
            cues = better;
            if refined {
                self.log_key("log_srt_refined", &[], Level::Muted);
            }
        }
        let mut converted = false;
        let (text_chunks, text_tb, differs) = self.get_text_chunks();
        if !cues.is_empty() && differs {
            // 手動のカット・倍速を重ねたあとの区間へ付け直す（カットに飲まれた字幕は、ここでは除く。
            // 画面は、除かずに取っておくため、重ねる前の字幕も結果に付ける）
            let (final_chunks, final_tb) = self.get_chunks();
            self.result.base_cues = cues.clone();
            cues = retime_cues(
                &cues,
                &TimeMap::new(&text_chunks, text_tb.unwrap_or_default()),
                &TimeMap::new(&final_chunks, final_tb.unwrap_or_default()),
            );
            converted = true;
        }
        self.result.cues = cues.clone();
        let has_turns = !ctx.turns.is_empty();
        if !cues.is_empty()
            && !p.hold_subtitles
            && (aligned || has_turns || refined || converted || p.line_chars > 0)
        {
            let srt = format_srt(
                &cues,
                &SrtOptions {
                    max_chars: p.line_chars,
                    lang: ctx.lang,
                    speaker_labels: has_turns && p.speaker_labels,
                    ui_lang: &p.ui_lang,
                    names: None,
                    strip_punct: true,
                },
            );
            if !strip(&srt).is_empty() {
                write_text(self.result.srt_path.as_ref().expect("呼ぶ前に確かめた"), &srt)?;
            }
        }
        if !cues.is_empty() {
            self.log_key("log_settings", &[], Level::Info);
            let tr = |k: &str, a: &[TrArg]| self.t(k, a);
            let lines = settings_lines(
                &tr,
                p,
                ctx.device,
                ctx.lang,
                aligned,
                refined,
                speakers_of(ctx.turns),
                !p.manual_edits.is_empty(),
            );
            for line in lines {
                self.log(&format!("   {line}"), Level::Muted);
            }
        }
        Ok(())
    }

    /// 3. 文字起こしを .txt・.md に書く（Python 版 `transcript.write_transcripts`）。
    fn write_transcripts(&self, speakers: bool) -> io::Result<Vec<PathBuf>> {
        let opts = TranscriptOptions {
            speakers,
            ui_lang: &self.p.ui_lang,
            reading: self.p.reading,
            ..TranscriptOptions::default()
        };
        let cues = &self.result.cues;
        let mut written = Vec::new();
        // 名前の後ろに足す（with_suffix は「録画 2026.10.04」を「録画 2026.10.txt」にする）
        if self.p.txt {
            let path = self.out_dir.join(format!("{}.txt", self.name));
            write_text(&path, &cues_to_txt(cues, &opts))?;
            written.push(path);
        }
        if self.p.md {
            let path = self.out_dir.join(format!("{}.md", self.name));
            write_text(&path, &cues_to_md(cues, &self.name, &opts))?;
            written.push(path);
        }
        Ok(written)
    }

    /// 4. マーカー。
    fn add_markers(&mut self, timeline: &Path, turns: Option<&[Turn]>) -> Result<(), String> {
        let (chunks, tb) = self.get_chunks();
        let boundaries = tb.map(|tb| chunks_to_boundaries(&chunks, tb)).unwrap_or_default();
        let marks = cut_point_markers(&boundaries, &self.t("marker_cut", &[]));
        let mut speaker_marks: Vec<Mark> = Vec::new();
        let mut head_marks: Vec<Mark> = Vec::new();
        let cues = &self.result.cues;
        if self.result.pending_paths.is_some() {
            // 字幕は確認・編集のあとに保存される。話者交代のマーカーは、編集後の字幕から入れる
            self.result.speaker_markers_pending = true;
        } else if turns.is_some_and(|t| !t.is_empty()) && !cues.is_empty() {
            speaker_marks = speaker_turn_markers(cues, &self.p.ui_lang, None);
        }
        if !cues.is_empty() && self.result.pending_paths.is_none() {
            head_marks = subtitle_head_marker(cues, &self.t("marker_srt_head", &[]));
        }
        if self.p.export == Export::Resolve {
            // Resolve は .fcpxml のマーカーを読まない。EDL に書き、読み込み方をログに出す
            self.result.marker_cuts = marks.clone();
            let edl = self.out_dir.join(format!("{}_markers.edl", self.name));
            // 件数が 0 でも、置き場は決めておく（話者交代を字幕の保存後に足すとき、.fcpxml へ流れて失われないように）
            self.result.marker_edl_path = Some(edl.clone());
            let all = resolve_marks(&marks, &speaker_marks, &head_marks);
            self.result.markers_added = if all.is_empty() {
                0
            } else {
                let xml = std::fs::read_to_string(timeline).map_err(|e| e.to_string())?;
                match marker_edl(&xml, &all, &self.name).map_err(|e| e.to_string())? {
                    Some(text) => {
                        std::fs::write(&edl, text).map_err(|e| e.to_string())?;
                        all.len()
                    }
                    None => 0,
                }
            };
            if self.result.markers_added > 0 {
                self.log_key(
                    "log_markers_edl",
                    &[self.result.markers_added.into(), file_name(&edl).into()],
                    Level::Success,
                );
            }
        } else {
            let mut all: Vec<Mark> = marks.into_iter().chain(speaker_marks).collect();
            all.sort_by(|a, b| a.time.partial_cmp(&b.time).unwrap_or(std::cmp::Ordering::Equal));
            let all = merge_head_marker(&all, &head_marks, None);
            let pairs: Vec<(f64, String)> = all.into_iter().map(|m| (m.time, m.name)).collect();
            self.result.markers_added = if pairs.is_empty() {
                0
            } else {
                match std::fs::read_to_string(timeline) {
                    Ok(xml) => {
                        let added = add_markers(&xml, &pairs);
                        if let Some(new) = &added.xml {
                            write_text(timeline, new).map_err(|e| e.to_string())?;
                        }
                        added.count
                    }
                    Err(_) => 0, // 読めない（Python 版の add_markers も 0 を返す）
                }
            };
            self.log_key("log_markers_added", &[self.result.markers_added.into()], Level::Muted);
        }
        Ok(())
    }

    /// 最後の片づけ（停止・失敗でも必ず）。
    fn cleanup(&mut self) {
        if let Some(json) = &self.vad_json {
            remove_quiet(json); // 声の方式・手動の区間の一時 JSON
        }
        // 入力の隣に残る {stem}_tracks（この処理で現れたものだけ）。.fcpxml が参照するので残すと決めたとき以外は消す。
        // .fcpxml で出力先へ移したあとに残るのは、字幕用の WAV の書き出しが作り直したもの。premiere は、いつも消す。
        if self.tracks_dir.is_dir() && !self.tracks_pre_existed && !self.tracks_keep_in_place {
            rmtree_quiet(&self.tracks_dir);
            self.log_key("log_tracks_cleaned", &[file_name(&self.tracks_dir).into()], Level::Muted);
        }
    }
}

/// 2d に渡すもの。
struct CueContext<'a> {
    words: &'a [Word],
    natural: &'a [(f64, f64)],
    segments: &'a [TextSegment],
    turns: &'a [Turn],
    lang: Option<&'a str>,
    speech: Option<&'a [(f64, f64)]>,
    cut_total: Option<f64>,
    device: Device,
}

/// 文字にした結果と、エンジンが実際に計算した装置（頼んだ装置と違うことがある）。
struct Ran {
    decoded: Decoded,
    on_gpu: bool,
    /// GPU を頼んだのに CPU で計算したときの、エンジンの言う理由。
    gpu_unavailable: Option<String>,
}

/// 失敗の文の 1 行目の、先頭 160 文字（Python 版 `str(exc).splitlines()[0][:160]`）。
fn first_line(s: &str) -> String {
    s.lines().next().unwrap_or("").chars().take(160).collect()
}

/// その装置のエンジンを用意して（初めてなら読み込みの進み具合を出し、読み込み中の停止を確かめて）、f で文字にする。
fn decode_on(
    engines: &mut dyn Engines,
    dev: Device,
    cb: &Callbacks,
    model: &str,
    total: f64,
    f: impl FnOnce(&mut dyn snipsync_whisper::Transcriber) -> Result<Decoded, TranscribeError>,
) -> Result<Ran, TxError> {
    let load_err = |e: EngineError| TxError::Unexpected(e.to_string());
    if !engines.is_loaded(model, dev) {
        // 大きなモデルの読み込みは数十秒かかる。止まって見えないように知らせる
        cb.progress(Progress::Load);
        let loaded = engines.load(model, dev, None).map(|_| ());
        cb.progress(Progress::LoadDone);
        loaded.map_err(load_err)?;
        if cb.stopped() {
            return Err(TxError::Stopped); // 読み込み中に停止が押されていたら、ここで止める
        }
    }
    let sink: Option<EngineProgress> = cb.on_progress.as_ref().map(|_| {
        let cb = cb.clone();
        Arc::new(move |frac: f64| cb.progress(Progress::Transcribe { done: frac * total, total }))
            as EngineProgress
    });
    let engine = engines.load(model, dev, sink).map_err(load_err)?;
    let decoded = f(&mut *engine)?;
    let gpu_unavailable = if dev == Device::Gpu { engine.gpu_unavailable_reason() } else { None };
    Ok(Ran { decoded, on_gpu: engine.ran_on_gpu(), gpu_unavailable })
}

/// 話者分離（別のスレッド）。止めたら None。
fn run_diarization(
    tools: &dyn Tools,
    cb: &Callbacks,
    p: &PipelineParams,
    samples: &[f32],
) -> Result<Option<Vec<Turn>>, String> {
    cb.log(&cb.t("log_speaker_start", &[]), Level::Info);
    let mut on_log = |m: &str| cb.log(m, Level::Plain);
    let mut turns_raw =
        tools.diarize(samples, p.num_speakers, &mut on_log, &mut |_| cb.stopped())?;
    if cb.stopped() {
        return Ok(None);
    }
    if p.tidy_speakers && p.num_speakers <= 0 {
        turns_raw = tidy_labels(tools, cb, samples, turns_raw);
    }
    let found =
        normalize_turns(&turns_raw.iter().map(|&(s, e, k)| Turn::new(s, e, k)).collect::<Vec<_>>());
    cb.log(&cb.t("log_speaker_done", &[speakers_of(&found).into()]), Level::Muted);
    Ok(Some(found))
}

/// 発話の少ないラベルを、声の特徴が近い大きなラベルへ寄せる。失敗しても、寄せる前の結果のまま進む
/// （Python 版 `_tidy_labels`）。
fn tidy_labels(
    tools: &dyn Tools,
    cb: &Callbacks,
    samples: &[f32],
    turns: Vec<(f64, f64, i64)>,
) -> Vec<(f64, f64, i64)> {
    let mut on_log = |m: &str| cb.log(m, Level::Plain);
    let merged = match tools.label_embeddings(samples, &turns, &mut on_log) {
        Ok(vectors) => {
            merge_similar_small_labels(&turns, &vectors, EMBED_MIN_SECONDS, EMBED_MIN_SIMILARITY)
        }
        Err(e) => {
            let head: String = e.lines().last().unwrap_or("").chars().take(160).collect();
            cb.log(&cb.t("log_speaker_tidy_fail", &[head.into()]), Level::Warn);
            return turns;
        }
    };
    let labels = |t: &[(f64, f64, i64)]| t.iter().map(|x| x.2).collect::<BTreeSet<_>>().len();
    let (before, after) = (labels(&turns), labels(&merged));
    if after < before {
        cb.log(&cb.t("log_speaker_tidy", &[(before - after).into()]), Level::Muted);
    }
    merged
}

fn file_name(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Python の `Path.suffix`（大文字・小文字はそのまま。マーカーの判定は `.fcpxml`・`.xml` と、ちょうど比べる）。
fn timeline_suffix(path: &Path) -> String {
    let name = file_name(path);
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[i..].to_string(),
        _ => String::new(),
    }
}
