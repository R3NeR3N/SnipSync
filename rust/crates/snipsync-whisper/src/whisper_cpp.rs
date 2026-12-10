//! whisper.cpp のエンジン（whisper-rs 0.16.0、whisper.cpp 1.8.3）。
//!
//! faster-whisper の引数（[`DecodeOptions`]）を、whisper.cpp の設定へ次のように写す。
//!
//! | faster-whisper | whisper.cpp |
//! |---|---|
//! | beam_size=5（patience=1） | ビーム探索 5（patience は whisper.cpp に無く、-1） |
//! | best_of=5（温度を上げたやり直し） | greedy.best_of=5（whisper.cpp の既定） |
//! | temperature=[0.0, 0.2, …, 1.0] | temperature=0.0、temperature_inc=0.2 |
//! | compression_ratio_threshold=2.4 | entropy_thold=2.4（gzip の圧縮率でなく、トークンの多様さで測る。近い働き） |
//! | log_prob_threshold=-1.0 | logprob_thold=-1.0 |
//! | no_speech_threshold=0.6 | no_speech_thold=0.6 |
//! | condition_on_previous_text（既定 true） | no_context の逆（whisper.cpp の既定は no_context=true なので、明示する） |
//! | suppress_tokens=[-1]（声でない記号を抑える） | suppress_nst=true |
//! | suppress_blank=true | suppress_blank=true |
//! | language=None（冒頭 30 秒から判定） | 冒頭 30 秒の mel で lang_detect してから、その言語で文字にする |
//! | initial_prompt | initial_prompt |
//! | hotwords | initial_prompt の前に足す（下の注意） |
//! | word_timestamps | DTW（[`WordTiming::Dtw`]）か、トークンの時刻（[`WordTiming::TokenTimes`]） |
//! | chunk_length（kotoba の 15） | 写せない（whisper.cpp は 30 秒の窓で固定） |
//! | cpu_threads | n_threads |
//!
//! 注意: faster-whisper の hotwords は、すべての窓の見本の頭に付く。whisper.cpp でそれに当たる carry_initial_prompt は、
//! whisper-rs 0.16.0 に設定の関数が無い（unsafe なしでは触れない）。そこで見本文の前に足す。最初の窓には同じように効くが、
//! 前の窓の文を見本にする（condition_on_previous_text）ときは、窓が進むと押し出される。

use std::sync::Arc;

use snipsync_core::gapfill::Seg;
use snipsync_core::pystr::strip;
use whisper_rs::{
    DtwAhead, DtwMode, DtwModelPreset, DtwParameters, FullParams, SamplingStrategy, WhisperContext,
    WhisperContextParameters, WhisperState,
};

use crate::models::{AlignmentHeads, DISTIL_ALIGNMENT_HEADS, ModelSpec};
use crate::options::DecodeOptions;
use crate::transcriber::{
    SAMPLE_RATE, Stop, TranscribeError, Transcriber, Transcript, TranscriptInfo,
};
use crate::words::{Aligned, Line, place_words, split_to_word_tokens};

/// 語の時刻の出し方。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordTiming {
    /// 注意の重み（cross-attention）を DTW で音声に合わせる。faster-whisper の word_timestamps と同じ考え方
    /// （[`token_spans`]）。
    Dtw,
    /// whisper.cpp のトークンの時刻（タイムスタンプのトークンの確率から推す）。語の始まり = 最初のトークンの t0、終わり = 最後の t1。
    /// DTW よりずっと粗い（base の実測で、faster-whisper との差の中央値が 日本語 0.65・英語 0.28 秒）。比べる用。
    TokenTimes,
}

/// whisper.cpp のエンジン。モデル 1 つを読み込み、使い回す。
///
/// 計算の作業場（state）は、文字起こし・言語の判定の 1 回ごとに作り直す。whisper.cpp は state に前の窓の文
/// （見本にする文脈）を残すので、使い回すと、次の文字起こしの頭に前の文字起こしの文が付く。faster-whisper は呼ぶたびに
/// 空から始める（Python 版はファイルごとに独立）。
pub struct WhisperCpp {
    ctx: WhisperContext,
    threads: usize,
    timing: WordTiming,
    progress: Option<Arc<dyn Fn(i32) + Send + Sync>>,
    /// GPU で計算するよう頼んだか（設定の「GPU を使う」。CPU 版のビルドでは効かない）。
    use_gpu: bool,
    /// 直前に作った作業場で、whisper.cpp が装置を選んだときの記録（`whisper_backend_init_gpu: ` の後ろ。
    /// 例 `using Vulkan0 backend`・`no GPU found`・`failed to initialize Vulkan0 backend`）。
    backend: Option<String>,
}

fn engine(e: impl std::fmt::Display) -> TranscribeError {
    TranscribeError::Engine(e.to_string())
}

/// whisper.cpp が実際に選んだ装置を、whisper.cpp の記録から読む。
///
/// whisper.cpp 1.8.3 は、作業場（state）を作るたびに装置を選び、`whisper_backend_init_gpu: using Vulkan0 backend`
/// （GPU）か `whisper_backend_init_gpu: no GPU found`（CPU。Vulkan のドライバーが無い PC・CPU 版のビルドも）と書く。
/// whisper-rs（feature log_backend）がこれを log クレートへ流すので、ここで受け取る。装置を問い合わせる関数は
/// whisper-rs に無く（`vulkan::list_devices` は、Vulkan が無い PC では C++ の例外が Rust へ抜けて落ちる）、unsafe も使えない。
/// 記録は呼んだスレッドで書かれるので、スレッドごとに持つ（テストが並行に走っても混ざらない）。
/// アプリが別の logger を入れたら、受け取れず CPU と答える（いまは、ほかに logger を入れるものは無い）。
mod backend_log {
    use std::cell::RefCell;
    use std::sync::Once;

    thread_local! {
        static SEEN: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    const PREFIX: &str = "whisper_backend_init_gpu: ";

    struct Capture;

    impl log::Log for Capture {
        fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
            metadata.target().starts_with("whisper_rs")
        }

        fn log(&self, record: &log::Record<'_>) {
            if !self.enabled(record.metadata()) {
                return;
            }
            let text = record.args().to_string();
            if let Some(rest) = text.strip_prefix(PREFIX) {
                SEEN.with(|s| *s.borrow_mut() = Some(rest.to_string()));
            }
        }

        fn flush(&self) {}
    }

    static CAPTURE: Capture = Capture;

    pub fn install() {
        static ONCE: Once = Once::new();
        ONCE.call_once(|| {
            if log::set_logger(&CAPTURE).is_ok() {
                log::set_max_level(log::LevelFilter::Info);
            }
        });
    }

    /// 記録の 1 行（`whisper_backend_init_gpu: ` の後ろ）から、選んだ GPU の名前。CPU なら None。
    /// GPU を選んだあとに初期化に失敗したら、最後の行が「failed to initialize …」になり、None（CPU）になる。
    pub fn gpu_name(rest: &str) -> Option<&str> {
        rest.strip_prefix("using ")?.strip_suffix(" backend")
    }

    /// f の間に whisper.cpp が書いた、装置を選んだ記録の最後の行（記録が無ければ None）。
    pub fn during<T>(f: impl FnOnce() -> T) -> (T, Option<String>) {
        SEEN.with(|s| s.borrow_mut().take());
        let out = f();
        let seen = SEEN.with(|s| s.borrow_mut().take());
        (out, seen)
    }
}

fn preset(heads: AlignmentHeads) -> Option<DtwModelPreset> {
    Some(match heads {
        AlignmentHeads::Tiny => DtwModelPreset::Tiny,
        AlignmentHeads::Base => DtwModelPreset::Base,
        AlignmentHeads::Small => DtwModelPreset::Small,
        AlignmentHeads::Medium => DtwModelPreset::Medium,
        AlignmentHeads::LargeV3 => DtwModelPreset::LargeV3,
        AlignmentHeads::LargeV3Turbo => DtwModelPreset::LargeV3Turbo,
        AlignmentHeads::Distil => return None,
    })
}

static DISTIL_AHEADS: [DtwAhead; 20] = {
    let mut out = [DtwAhead { n_text_layer: 0, n_head: 0 }; 20];
    let mut i = 0;
    while i < 20 {
        out[i] = DtwAhead {
            n_text_layer: DISTIL_ALIGNMENT_HEADS[i].0,
            n_head: DISTIL_ALIGNMENT_HEADS[i].1,
        };
        i += 1;
    }
    out
};

impl WhisperCpp {
    /// モデルを読み込む。threads は計算のスレッド数（[`crate::options::host_cpu_threads`]）。
    /// use_gpu は設定の「GPU を使う」（Python 版の device="cuda"）。Vulkan 版のビルドで true なら、whisper.cpp が
    /// Vulkan で使える GPU を探して使い、無ければ自分で CPU に落ちる（[`Transcriber::gpu_unavailable_reason`]）。
    /// false なら、GPU があっても CPU だけで計算する。
    pub fn load(
        model_path: &std::path::Path,
        spec: &ModelSpec,
        threads: usize,
        timing: WordTiming,
        use_gpu: bool,
    ) -> Result<Self, TranscribeError> {
        whisper_rs::install_logging_hooks(); // whisper.cpp の記録を標準エラーへ流さず、log クレートへ
        backend_log::install();
        let mut params = WhisperContextParameters::default();
        params.use_gpu(crate::GPU_BUILD && use_gpu);
        if timing == WordTiming::Dtw {
            let mode = match preset(spec.alignment) {
                Some(model_preset) => DtwMode::ModelPreset { model_preset },
                None => DtwMode::Custom { aheads: &DISTIL_AHEADS },
            };
            params.dtw_parameters(DtwParameters { mode, ..DtwParameters::default() });
        }
        let ctx = WhisperContext::new_with_params(model_path, params)
            .map_err(|e| TranscribeError::Model(format!("{}: {e}", model_path.display())))?;
        Ok(Self { ctx, threads: threads.max(1), timing, progress: None, use_gpu, backend: None })
    }

    /// 空の作業場（前の文字起こしの文脈を持たない）。whisper.cpp が、ここで計算する装置を選ぶ。
    fn new_state(&mut self) -> Result<WhisperState, TranscribeError> {
        let (state, backend) = backend_log::during(|| self.ctx.create_state());
        self.backend = backend;
        state.map_err(engine)
    }

    /// 直前の文字起こし・言語の判定で、whisper.cpp が選んだ GPU の名前（例 Vulkan0）。CPU なら None。
    pub fn gpu_device(&self) -> Option<&str> {
        self.backend.as_deref().and_then(backend_log::gpu_name)
    }

    /// 進み具合（0〜100）を知らせる関数。
    pub fn set_progress(&mut self, f: impl Fn(i32) + Send + Sync + 'static) {
        self.progress = Some(Arc::new(f));
    }

    fn detect(
        &self,
        state: &mut WhisperState,
        samples: &[f32],
    ) -> Result<TranscriptInfo, TranscribeError> {
        let head = &samples[..samples.len().min(30 * SAMPLE_RATE)];
        if head.is_empty() {
            return Err(TranscribeError::Engine("音声が空です".into()));
        }
        state.pcm_to_mel(head, self.threads).map_err(engine)?;
        let (id, probs) = state.lang_detect(0, self.threads).map_err(engine)?;
        let mut all: Vec<(String, f64)> = probs
            .iter()
            .enumerate()
            .filter_map(|(i, &p)| {
                let code = whisper_rs::get_lang_str(i32::try_from(i).ok()?)?;
                Some((code.to_string(), f64::from(p)))
            })
            .collect();
        all.sort_by(|a, b| b.1.total_cmp(&a.1));
        let language = whisper_rs::get_lang_str(id).map(str::to_string);
        let probability =
            usize::try_from(id).ok().and_then(|i| probs.get(i)).map_or(0.0, |&p| f64::from(p));
        Ok(TranscriptInfo {
            duration: samples.len() as f64 / SAMPLE_RATE as f64,
            language,
            language_probability: probability,
            all_language_probs: all,
        })
    }

    /// whisper.cpp の結果の 1 行（語はまだ付けない）と、テキストのトークンのバイト・時刻。
    fn segment(&self, state: &WhisperState, index: i32) -> Option<(Seg, Vec<Vec<u8>>, RawSegment)> {
        let seg = state.get_segment(index)?;
        let eot = self.ctx.token_eot();
        let (t0, t1) = (seg.start_timestamp(), seg.end_timestamp());
        let mut bytes = Vec::new();
        let mut times = Vec::new();
        let mut logprob = 0.0;
        for t in 0..seg.n_tokens() {
            let tok = seg.get_token(t)?;
            let data = tok.token_data();
            if data.id >= eot {
                continue; // タイムスタンプ・特別なトークン
            }
            bytes.push(tok.to_bytes().map(<[u8]>::to_vec).unwrap_or_default());
            times.push(TokenTime { t0: data.t0, t1: data.t1, t_dtw: data.t_dtw });
            logprob += f64::from(data.plog);
        }
        let text = String::from_utf8_lossy(&bytes.concat()).into_owned();
        let avg_logprob = if bytes.is_empty() { 0.0 } else { logprob / bytes.len() as f64 };
        let out = Seg {
            start: t0 as f64 / 100.0,
            end: t1 as f64 / 100.0,
            text,
            words: Vec::new(),
            no_speech_prob: f64::from(seg.no_speech_probability()),
            avg_logprob,
        };
        Some((out, bytes, RawSegment { t0, t1, tokens: times }))
    }
}

/// トークン 1 つの時刻（whisper.cpp の単位: 1/100 秒）。t_dtw は DTW を使わないとき -1。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TokenTime {
    pub t0: i64,
    pub t1: i64,
    pub t_dtw: i64,
}

/// whisper.cpp の結果の 1 行（時刻は 1/100 秒）と、その中のテキストのトークン。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RawSegment {
    pub t0: i64,
    pub t1: i64,
    pub tokens: Vec<TokenTime>,
}

/// トークンごとの (始まり, 終わり)（秒）。行ごとに、トークンと同じ並び。
///
/// DTW: whisper.cpp 1.8.3 は、注意の重みの経路がトークン k から k+1 へ移った時刻を、トークン k の t_dtw に入れる
/// （`last_v = 0` から数え始めるので、最初のトークンへ入る時刻を飛ばし、1 つずつ後ろへずれる）。つまり t_dtw は
/// トークンの「終わり」（= 次のトークンの始まり）。そこで、トークン k の始まり = トークン k-1 の t_dtw、終わり = 自分の t_dtw。
/// 窓（30 秒）の最初のトークンは、始まりが無いので行の始まりにする（faster-whisper も、窓の最初の語は経路の頭＝窓の頭から）。
/// 窓の最後のトークンは t_dtw が入らない（-1）ので、終わりはトークンの時刻（t1）を行の中に収めて使う。
///
/// トークンの時刻: t0〜t1（whisper.cpp がタイムスタンプのトークンの確率から推したもの）。
pub fn token_spans(segments: &[RawSegment], timing: WordTiming) -> Vec<Vec<(f64, f64)>> {
    let sec = |cs: i64| cs as f64 / 100.0;
    let mut prev_end: Option<i64> = None; // 直前のトークンの t_dtw（窓の終わりでは -1 で切れる）
    segments
        .iter()
        .map(|seg| {
            seg.tokens
                .iter()
                .map(|t| {
                    let span = match timing {
                        WordTiming::Dtw => {
                            let start = prev_end.filter(|&p| p >= 0).unwrap_or(seg.t0);
                            let end = if t.t_dtw >= 0 {
                                t.t_dtw
                            } else {
                                t.t1.clamp(start, seg.t1.max(start))
                            };
                            (sec(start), sec(end.max(start)))
                        }
                        WordTiming::TokenTimes => (sec(t.t0), sec(t.t1.max(t.t0))),
                    };
                    prev_end = Some(t.t_dtw);
                    span
                })
                .collect()
        })
        .collect()
}

/// 行に語を付け、行の始まり・終わりを語に合わせる（faster-whisper の word_timestamps と同じ手直し）。
///
/// faster-whisper は窓（30 秒、1 回に読む単位）ごとに、語の区切り・句読点の併合・語の長さの中央値を出す
/// （[`place_words`]）。whisper.cpp の DTW は窓の最後のテキストのトークンに時刻を入れない（-1）ので、そこを窓の切れ目にする。
/// トークンの時刻（[`WordTiming::TokenTimes`]）では切れ目が分からないので、1 行を 1 つの窓として扱う。
/// segs・tokens（行ごとのトークンのバイト）・raws は、同じ行の並び。
pub fn attach_words(
    language: Option<&str>,
    segs: &mut [Seg],
    tokens: &[Vec<Vec<u8>>],
    raws: &[RawSegment],
    timing: WordTiming,
) {
    let spans = token_spans(raws, timing);
    let mut last_speech = 0.0;
    let mut first = 0;
    for (i, raw) in raws.iter().enumerate() {
        let window_ends = i + 1 == raws.len() || raw.tokens.last().is_some_and(|t| t.t_dtw < 0);
        if !window_ends {
            continue;
        }
        let range = first..i + 1;
        first = i + 1;
        let bytes: Vec<&[u8]> = tokens[range.clone()].iter().flatten().map(Vec::as_slice).collect();
        let sp: Vec<(f64, f64)> = spans[range.clone()].iter().flatten().copied().collect();
        let alignment = split_to_word_tokens(language, &bytes, &vec![false; bytes.len()])
            .into_iter()
            .map(|w| {
                let (start, _) = sp[w.tokens[0]];
                let (_, end) = sp[*w.tokens.last().expect("語は 1 つ以上のトークン")];
                Aligned { word: w.word, tokens: w.tokens.len(), start, end }
            })
            .collect();
        let mut lines: Vec<Line> = range
            .clone()
            .map(|k| Line { start: segs[k].start, end: segs[k].end, n_tokens: tokens[k].len() })
            .collect();
        let words = place_words(alignment, &mut lines, 0.0, &mut last_speech);
        for ((seg, line), words) in segs[range].iter_mut().zip(lines).zip(words) {
            seg.start = line.start;
            seg.end = line.end;
            seg.words = words;
        }
    }
}

/// faster-whisper の hotwords と initial_prompt を、whisper.cpp の見本文 1 つにする（どちらも頭に空白を付けて、この順）。
pub fn prompt_text(opts: &DecodeOptions) -> Option<String> {
    let mut out = String::new();
    for part in [&opts.hotwords, &opts.initial_prompt].into_iter().flatten() {
        let part = strip(part);
        if !part.is_empty() {
            out.push(' ');
            out.push_str(part);
        }
    }
    (!out.is_empty()).then_some(out)
}

impl Transcriber for WhisperCpp {
    fn transcribe(
        &mut self,
        samples: &[f32],
        opts: &DecodeOptions,
        stop: &Stop,
    ) -> Result<Transcript, TranscribeError> {
        if stop.requested() {
            return Err(TranscribeError::Stopped);
        }
        let duration = samples.len() as f64 / SAMPLE_RATE as f64;
        if samples.is_empty() {
            return Ok(Transcript {
                segments: Vec::new(),
                info: TranscriptInfo { duration, ..TranscriptInfo::default() },
            });
        }
        let mut state = self.new_state()?;
        let mut info = match &opts.language {
            Some(lang) => TranscriptInfo {
                duration,
                language: Some(lang.clone()),
                language_probability: 1.0,
                all_language_probs: Vec::new(),
            },
            None => self.detect(&mut state, samples)?,
        };
        let language = info.language.clone().unwrap_or_else(|| "en".into());

        let beam = i32::try_from(opts.beam_size).unwrap_or(5);
        let mut params = if beam > 1 {
            FullParams::new(SamplingStrategy::BeamSearch { beam_size: beam, patience: -1.0 })
        } else {
            FullParams::new(SamplingStrategy::Greedy { best_of: 5 })
        };
        params.set_n_threads(i32::try_from(self.threads).unwrap_or(4));
        params.set_language(Some(&language));
        params.set_translate(false);
        params.set_no_context(!opts.conditions_on_previous_text());
        params.set_token_timestamps(opts.word_timestamps);
        params.set_temperature(0.0);
        params.set_temperature_inc(0.2);
        params.set_entropy_thold(2.4);
        params.set_logprob_thold(-1.0);
        params.set_no_speech_thold(0.6);
        params.set_suppress_blank(true);
        params.set_suppress_nst(true);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_special(false);
        params.set_print_timestamps(false);
        let prompt = prompt_text(opts);
        if let Some(p) = &prompt {
            params.set_initial_prompt(p);
        }
        // whisper-rs 0.16.0 の set_abort_callback_safe は、閉包を Box<Box<dyn FnMut>> にしてから、呼ぶときは閉包の
        // 型 F として読む（進み具合の側は Box<dyn FnMut> として読んでいて正しい）。閉包をそのまま渡すと、計算の途中で
        // 呼ばれたときに不正なメモリを読んで落ちた（STATUS_ACCESS_VIOLATION）。F を Box<dyn FnMut> にしておけば、
        // 保存する型と読む型が一致する。
        let abort = stop.clone();
        let abort: Box<dyn FnMut() -> bool> = Box::new(move || abort.requested());
        params.set_abort_callback_safe(abort);
        if let Some(progress) = self.progress.clone() {
            params.set_progress_callback_safe(move |p: i32| progress(p));
        }
        let result = state.full(params, samples);
        if stop.requested() {
            return Err(TranscribeError::Stopped);
        }
        result.map_err(engine)?;

        let mut segments = Vec::new();
        let mut tokens = Vec::new();
        let mut raws = Vec::new();
        for i in 0..state.full_n_segments() {
            if let Some((seg, bytes, raw)) = self.segment(&state, i) {
                segments.push(seg);
                tokens.push(bytes);
                raws.push(raw);
            }
        }
        if opts.word_timestamps {
            attach_words(Some(&language), &mut segments, &tokens, &raws, self.timing);
        }
        info.language = Some(language);
        Ok(Transcript { segments, info })
    }

    fn detect_language(&mut self, samples: &[f32]) -> Result<(String, f64), TranscribeError> {
        let mut state = self.new_state()?;
        let info = self.detect(&mut state, samples)?;
        let lang = info.language.ok_or_else(|| engine("言語を判定できません"))?;
        Ok((lang, info.language_probability))
    }

    fn ran_on_gpu(&self) -> bool {
        self.gpu_device().is_some()
    }

    fn gpu_unavailable_reason(&self) -> Option<String> {
        if !self.use_gpu || self.ran_on_gpu() {
            return None;
        }
        Some(self.backend.clone().unwrap_or_else(|| "whisper.cpp did not report a device".into()))
    }
}

#[cfg(test)]
mod tests {
    use snipsync_core::gapfill::Word;

    use super::*;

    fn tt(t0: i64, t1: i64, t_dtw: i64) -> TokenTime {
        TokenTime { t0, t1, t_dtw }
    }

    fn words(language: &str, tokens: &[&[u8]], raw: RawSegment, timing: WordTiming) -> Vec<Word> {
        let mut segs = [Seg {
            start: raw.t0 as f64 / 100.0,
            end: raw.t1 as f64 / 100.0,
            text: String::new(),
            words: Vec::new(),
            no_speech_prob: 0.0,
            avg_logprob: 0.0,
        }];
        let tokens = [tokens.iter().map(|b| b.to_vec()).collect()];
        attach_words(Some(language), &mut segs, &tokens, &[raw], timing);
        std::mem::take(&mut segs[0].words)
    }

    #[test]
    fn token_times_make_word_times_and_punctuation_keeps_the_word_time() {
        let tokens: Vec<&[u8]> = vec![b" Hel", b"lo", b",", b" world", b"."];
        let seg = RawSegment {
            t0: 0,
            t1: 100,
            tokens: vec![
                tt(0, 20, -1),
                tt(20, 40, -1),
                tt(40, 42, -1),
                tt(50, 90, -1),
                tt(90, 95, -1),
            ],
        };
        assert_eq!(
            words("en", &tokens, seg, WordTiming::TokenTimes),
            [
                Word { start: 0.0, end: 0.4, word: " Hello,".into() },
                Word { start: 0.5, end: 0.9, word: " world.".into() },
            ]
        );
    }

    #[test]
    fn dtw_time_of_a_token_is_its_end() {
        // t_dtw はトークンの終わり。最初のトークンの始まりは行の始まり、窓の最後のトークン（-1）の終わりは t1。
        let tokens: Vec<&[u8]> =
            vec!["今".as_bytes(), "日".as_bytes(), "。".as_bytes(), "は".as_bytes()];
        let seg = RawSegment {
            t0: 5,
            t1: 90,
            tokens: vec![tt(0, 0, 30), tt(0, 0, 55), tt(0, 0, 70), tt(70, 85, -1)],
        };
        assert_eq!(
            words("ja", &tokens, seg, WordTiming::Dtw),
            [
                Word { start: 0.05, end: 0.3, word: "今".into() },
                Word { start: 0.3, end: 0.55, word: "日。".into() },
                Word { start: 0.7, end: 0.85, word: "は".into() },
            ]
        );
    }

    #[test]
    fn dtw_times_continue_across_segments_and_restart_after_a_window() {
        let seg = |t0, t1, tokens| RawSegment { t0, t1, tokens };
        let spans = token_spans(
            &[
                seg(0, 100, vec![tt(0, 0, 40), tt(0, 0, 90)]),
                seg(100, 300, vec![tt(0, 0, 150), tt(200, 280, -1)]),
                seg(3000, 3100, vec![tt(0, 0, 3050)]),
            ],
            WordTiming::Dtw,
        );
        assert_eq!(
            spans,
            [vec![(0.0, 0.4), (0.4, 0.9)], vec![(0.9, 1.5), (1.5, 2.8)], vec![(30.0, 30.5)]]
        );
    }

    #[test]
    fn the_chosen_gpu_is_read_from_the_whisper_cpp_log() {
        // whisper.cpp 1.8.3 の whisper_backend_init_gpu の記録（`whisper_backend_init_gpu: ` の後ろ）
        assert_eq!(backend_log::gpu_name("using Vulkan0 backend"), Some("Vulkan0"));
        assert_eq!(backend_log::gpu_name("no GPU found"), None);
        assert_eq!(backend_log::gpu_name("device 0: CPU (type: 0)"), None);
        assert_eq!(backend_log::gpu_name("failed to initialize Vulkan0 backend"), None);
    }

    #[test]
    fn hotwords_come_before_the_prompt() {
        let mut o = DecodeOptions {
            beam_size: 5,
            language: None,
            word_timestamps: true,
            initial_prompt: Some("はい、そうですね。".into()),
            hotwords: Some("SnipSync, 話者".into()),
            chunk_length: None,
            condition_on_previous_text: None,
        };
        assert_eq!(prompt_text(&o).as_deref(), Some(" SnipSync, 話者 はい、そうですね。"));
        o.hotwords = None;
        o.initial_prompt = Some("  ".into());
        assert_eq!(prompt_text(&o), None);
    }
}
