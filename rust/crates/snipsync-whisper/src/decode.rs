//! 録音 1 本の文字起こし（Python 版 `core/pipeline.py` の `_decode` と `_fill_transcript_gaps`）。
//!
//! 1. 引数を決める（[`transcribe_kwargs`]。自動で句読点を補うときは、先に冒頭 30 秒から言語を判定する）。
//! 2. 言語が混ざっている録音なら、声の区間を発言のまとまりに分け、まとまりごとに判定して文字にする（`mixedlang`）。
//! 3. そうでなければ、全体を文字にしてから、声があるのに字幕が無い区間だけ、見本文なしでやり直して足す（`gapfill`）。
//!    やり直しが失敗しても、元の字幕で続ける（Python 版と同じ。停止だけは止める）。
//!
//! 声の区間（VAD）は、呼ぶ側が渡す（Python 版の `detect_speech`。Rust 版は snipsync-diarize が受け持つ）。
//! GPU の失敗で CPU にやり直す処理は、GPU を入れるときに足す（いまは CPU だけ）。

use snipsync_core::gapfill::fill_gaps;
use snipsync_core::mixedlang::{ChunkInfo, transcribe_mixed};

use crate::models::ModelSpec;
use crate::options::{LanguageSettings, is_mixed, transcribe_kwargs};
use crate::transcriber::{SAMPLE_RATE, Seg, Stop, TranscribeError, Transcriber, TranscriptInfo};

/// 文字起こしの設定（Python 版 `PipelineParams` のうち、文字起こしに効くもの）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeSettings {
    pub language: LanguageSettings,
    /// 用語辞書（カンマ・読点・改行区切り）。
    pub hotwords: String,
    /// 語の時刻が要るか（Python 版の `want_words`: カット整合・話者・改行・句読点のどれかがオン）。
    pub want_words: bool,
}

/// 文字起こしの結果。
#[derive(Clone, Debug, PartialEq)]
pub struct Decoded {
    pub segments: Vec<Seg>,
    pub info: TranscriptInfo,
    /// 字幕の言語（判定した言語。無ければモデルの固定の言語）。Python 版の `detected_lang`。
    pub detected_lang: Option<String>,
    /// 抜けの埋め直しで足した行の数と、その秒数。
    pub filled: (usize, f64),
    /// 抜けの埋め直しの失敗（元の字幕で続けた）。ログに出す。
    pub gapfill_error: Option<String>,
}

/// Python のスライス `samples[int(a * SR):int(b * SR)]` が取る範囲。
pub fn slice_range(a: f64, b: f64, n: usize) -> (usize, usize) {
    let rate = SAMPLE_RATE as f64;
    let n = i64::try_from(n).unwrap_or(i64::MAX);
    let norm = |x: i64| if x < 0 { (x + n).max(0) } else { x.min(n) };
    let (s, e) = (norm((a * rate).trunc() as i64), norm((b * rate).trunc() as i64));
    (s as usize, e.max(s) as usize)
}

/// 録音 1 本を文字にする。speech は声の区間（秒）。
pub fn decode(
    engine: &mut dyn Transcriber,
    samples: &[f32],
    speech: &[(f64, f64)],
    spec: &ModelSpec,
    settings: &DecodeSettings,
    stop: &Stop,
) -> Result<Decoded, TranscribeError> {
    let total = samples.len() as f64 / SAMPLE_RATE as f64;
    let kwargs = transcribe_kwargs(&settings.language, spec, settings.want_words, || {
        // 冒頭 30 秒から判定する（失敗したら None。見本文を選ぶためだけに使う）
        engine.detect_language(samples).ok().map(|(lang, _)| lang)
    })
    .with_hotwords(&settings.hotwords);

    if is_mixed(&settings.language, spec) {
        // 発言のまとまりごとに、言語を判定して、文字にする（抜けの埋め直しは、要らない）
        let base = kwargs.for_mixed();
        let mut segments = Vec::new();
        let mixed = transcribe_mixed(
            samples.len(),
            speech,
            |i, j, lang| {
                let t = engine.transcribe(&samples[i..j], &base.with_language(lang), stop)?;
                let info = ChunkInfo {
                    language: t.info.language,
                    all_language_probs: t.info.all_language_probs,
                };
                Ok((t.segments, info))
            },
            || stop.requested(),
            |seg| {
                segments.push(seg);
                Ok(())
            },
        )?;
        if stop.requested() {
            return Err(TranscribeError::Stopped);
        }
        let info = TranscriptInfo {
            duration: mixed.duration,
            language: mixed.language.clone(),
            language_probability: mixed.language_probability,
            all_language_probs: Vec::new(),
        };
        let detected_lang = mixed.language.or_else(|| spec.fixed.language.map(str::to_string));
        return Ok(Decoded {
            segments,
            info,
            detected_lang,
            filled: (0, 0.0),
            gapfill_error: None,
        });
    }

    let first = engine.transcribe(samples, &kwargs, stop)?;
    let detected_lang =
        first.info.language.clone().or_else(|| spec.fixed.language.map(str::to_string));
    let mut out = Decoded {
        segments: first.segments,
        info: first.info,
        detected_lang,
        filled: (0, 0.0),
        gapfill_error: None,
    };
    if stop.requested() {
        return Err(TranscribeError::Stopped);
    }
    // Whisper が、ある区間をまとめて飛ばすことがある（見本文を付けたとき、朗読の約 28 秒が字幕にならなかった）。
    // 声があるのに字幕が無い区間だけ、見本文なしで、やり直して足す。失敗しても、元の字幕で続ける。
    let gap_kwargs = kwargs.for_gapfill(out.detected_lang.as_deref());
    let filled = fill_gaps(&out.segments, speech, total, |a, b| {
        if stop.requested() {
            return Err(TranscribeError::Stopped);
        }
        let (i, j) = slice_range(a, b, samples.len());
        Ok(engine.transcribe(&samples[i..j], &gap_kwargs, stop)?.segments)
    });
    match filled {
        Ok((merged, count, seconds)) => {
            out.segments = merged;
            out.filled = (count, seconds);
        }
        Err(TranscribeError::Stopped) => return Err(TranscribeError::Stopped),
        Err(e) => out.gapfill_error = Some(e.to_string()),
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::get_spec;
    use crate::options::DecodeOptions;
    use crate::transcriber::Transcript;

    /// 呼ばれ方を記録する、にせのエンジン。音声の値は、標本の位置（0, 1, 2, ...）にしておく。
    struct Fake {
        calls: Vec<(usize, usize, DecodeOptions)>,
        detects: usize,
        fail_after: Option<usize>,
    }

    fn seg(start: f64, end: f64, text: &str) -> Seg {
        Seg { start, end, text: text.into(), words: vec![], no_speech_prob: 0.0, avg_logprob: -0.2 }
    }

    impl Transcriber for Fake {
        fn transcribe(
            &mut self,
            samples: &[f32],
            opts: &DecodeOptions,
            _stop: &Stop,
        ) -> Result<Transcript, TranscribeError> {
            let first = samples.first().copied().unwrap_or(0.0) as usize;
            self.calls.push((first, samples.len(), opts.clone()));
            if self.fail_after.is_some_and(|n| self.calls.len() > n) {
                return Err(TranscribeError::Engine("boom".into()));
            }
            let len = samples.len() as f64 / SAMPLE_RATE as f64;
            let lang = opts.language.clone().or(Some("ja".into()));
            let segments = if self.calls.len() == 1 {
                vec![seg(0.0, 1.0, "最初"), seg(30.0, 32.0, "最後")]
            } else {
                vec![seg(0.5, (len - 0.5).max(0.6), "足した")]
            };
            Ok(Transcript {
                segments,
                info: TranscriptInfo { duration: len, language: lang, ..TranscriptInfo::default() },
            })
        }
        fn detect_language(&mut self, _samples: &[f32]) -> Result<(String, f64), TranscribeError> {
            self.detects += 1;
            Ok(("ja".into(), 0.9))
        }
    }

    fn samples(seconds: usize) -> Vec<f32> {
        (0..seconds * SAMPLE_RATE).map(|i| i as f32).collect()
    }

    fn settings(language: &str, multilingual: bool) -> DecodeSettings {
        DecodeSettings {
            language: LanguageSettings { language: language.into(), multilingual, punctuate: true },
            hotwords: "SnipSync、話者".into(),
            want_words: true,
        }
    }

    #[test]
    fn auto_language_detects_first_then_fills_gaps_without_the_prompt() {
        let audio = samples(40);
        let mut fake = Fake { calls: vec![], detects: 0, fail_after: None };
        let speech = [(0.0, 1.0), (5.0, 15.0), (30.0, 32.0)];
        let got = decode(
            &mut fake,
            &audio,
            &speech,
            get_spec("small"),
            &settings("auto", false),
            &Stop::never(),
        )
        .unwrap();
        assert_eq!(fake.detects, 1);
        let (first, rest) = fake.calls.split_first().unwrap();
        assert_eq!((first.0, first.1), (0, audio.len()));
        assert!(first.2.initial_prompt.is_some());
        assert_eq!(first.2.hotwords.as_deref(), Some("SnipSync, 話者"));
        assert!(!rest.is_empty());
        for (start, len, opts) in rest {
            assert_eq!(opts.initial_prompt, None);
            assert_eq!(opts.language.as_deref(), Some("ja"));
            assert_eq!(opts.hotwords.as_deref(), Some("SnipSync, 話者"));
            // 抜けた区間（4.7〜15.3 秒あたり）の標本を、Python と同じ切り方で渡す
            assert!(*start >= 4 * SAMPLE_RATE && start + len <= 16 * SAMPLE_RATE, "{start} {len}");
        }
        assert!(got.filled.0 >= 1);
        assert_eq!(got.detected_lang.as_deref(), Some("ja"));
        assert!(got.segments.windows(2).all(|w| w[0].start <= w[1].start));
    }

    #[test]
    fn a_failing_gapfill_keeps_the_first_result() {
        let audio = samples(40);
        let mut fake = Fake { calls: vec![], detects: 0, fail_after: Some(1) };
        let speech = [(0.0, 1.0), (5.0, 15.0), (30.0, 32.0)];
        let got = decode(
            &mut fake,
            &audio,
            &speech,
            get_spec("small"),
            &settings("ja", false),
            &Stop::never(),
        )
        .unwrap();
        assert_eq!(fake.detects, 0);
        assert_eq!(got.segments.len(), 2);
        assert_eq!(got.gapfill_error.as_deref(), Some("文字起こしに失敗しました: boom"));
    }

    #[test]
    fn mixed_languages_transcribe_each_utterance_without_prompt_or_context() {
        let audio = samples(20);
        let mut fake = Fake { calls: vec![], detects: 0, fail_after: None };
        let speech = [(1.0, 3.0), (8.0, 10.0)];
        let got = decode(
            &mut fake,
            &audio,
            &speech,
            get_spec("small"),
            &settings("ja", true),
            &Stop::never(),
        )
        .unwrap();
        assert_eq!(fake.calls.len(), 2);
        for (_, _, opts) in &fake.calls {
            assert_eq!(opts.language, None);
            assert_eq!(opts.initial_prompt, None);
            assert_eq!(opts.condition_on_previous_text, Some(false));
        }
        // まとまりの頭（0.8 秒・7.8 秒）から切る
        assert_eq!(fake.calls[0].0, (0.8 * SAMPLE_RATE as f64) as usize);
        assert_eq!(got.detected_lang.as_deref(), Some("ja"));
    }

    #[test]
    fn kotoba_ignores_the_requested_language_and_mixed_flag() {
        let audio = samples(5);
        let mut fake = Fake { calls: vec![], detects: 0, fail_after: None };
        decode(
            &mut fake,
            &audio,
            &[],
            get_spec("kotoba-ja"),
            &settings("en", true),
            &Stop::never(),
        )
        .unwrap();
        assert_eq!(fake.calls.len(), 1);
        let opts = &fake.calls[0].2;
        assert_eq!(opts.language.as_deref(), Some("ja"));
        assert_eq!(opts.chunk_length, Some(15));
        assert_eq!(opts.condition_on_previous_text, Some(false));
    }

    #[test]
    fn stop_before_the_gapfill_stops() {
        let audio = samples(40);
        let mut fake = Fake { calls: vec![], detects: 0, fail_after: None };
        let stop = Stop::new(|| true);
        let err = decode(
            &mut fake,
            &audio,
            &[(5.0, 15.0)],
            get_spec("small"),
            &settings("ja", false),
            &stop,
        )
        .unwrap_err();
        assert!(matches!(err, TranscribeError::Stopped));
    }

    #[test]
    fn slices_follow_python_int_truncation() {
        assert_eq!(slice_range(0.3, 1.00004, 100_000), (4800, 16000));
        assert_eq!(slice_range(5.0, 99.0, 100), (100, 100));
    }
}
