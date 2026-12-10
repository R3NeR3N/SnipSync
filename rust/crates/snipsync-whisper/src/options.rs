//! 文字起こしに渡す引数（Python 版 `core/pipeline.py` の `transcribe_kwargs`・`_hotwords`・`_cpu_kwargs` と、
//! `_decode`・`_fill_transcript_gaps`・`mixedlang.transcribe_mixed` での引数の整え方）。
//!
//! 引数は、faster-whisper の `transcribe()` の名前のまま持つ。どのエンジンへどう写すかは、エンジンの側で決める
//! （whisper.cpp への写し方は [`crate::whisper_cpp`]）。

use snipsync_core::punctuation::prompt_for;
use snipsync_core::pystr::strip;

use crate::models::ModelSpec;

/// faster-whisper の `transcribe()` に渡す引数（SnipSync が使うものだけ）。
/// `Option` の欄は、Python 版で辞書にキーが無いとき None（faster-whisper の既定が効く）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeOptions {
    /// ビーム探索の幅（いつも 5）。
    pub beam_size: u32,
    /// 言語。None は自動判定（冒頭 30 秒から）。
    pub language: Option<String>,
    /// 語ごとの時刻を出すか。
    pub word_timestamps: bool,
    /// 見本文（句読点を増やすための日本語の文）。
    pub initial_prompt: Option<String>,
    /// 用語辞書（「, 」でつないだもの）。
    pub hotwords: Option<String>,
    /// 1 回に見る音声の長さ（秒）。faster-whisper の既定は 30。
    pub chunk_length: Option<u32>,
    /// 前の窓の文を、次の窓の見本にするか。faster-whisper の既定は true。
    pub condition_on_previous_text: Option<bool>,
}

/// モデルが決めている引数（Python 版の `ModelSpec.transcribe_kwargs`）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FixedOptions {
    pub language: Option<&'static str>,
    pub chunk_length: Option<u32>,
    pub condition_on_previous_text: Option<bool>,
}

/// 利用者の設定のうち、引数を決めるもの（Python 版の `PipelineParams` の一部）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LanguageSettings {
    /// 録音の言語。"auto"（または空）は自動。
    pub language: String,
    /// 言語が混ざっている録音（発言のまとまりごとに判定する）。
    pub multilingual: bool,
    /// 句読点を補う（日本語なら見本文を付ける）。
    pub punctuate: bool,
}

/// Python 版 `transcribe_kwargs`。言語まわりの引数を決める。
///
/// - 言語が決まっているモデル（kotoba・英語専用）: モデルの決めたとおり（利用者の指定は使わない）。
/// - 言語が混ざっている録音: 言語は決めない（発言のまとまりごとに、判定して文字にする）。見本文も付けない。
/// - 言語を指定: その言語で。日本語なら、句読点を増やす見本文も付ける（句読点を補う設定のとき）。
/// - 自動: 冒頭 30 秒から決める。句読点を補うときは、先に判定して、日本語なら見本文を付ける。
///
/// detect_language は、判定が必要なときだけ呼ぶ。
pub fn transcribe_kwargs(
    settings: &LanguageSettings,
    spec: &ModelSpec,
    want_words: bool,
    detect_language: impl FnOnce() -> Option<String>,
) -> DecodeOptions {
    let fixed = spec.fixed;
    let mut kwargs = DecodeOptions {
        beam_size: 5,
        language: fixed.language.map(str::to_string),
        word_timestamps: want_words,
        initial_prompt: None,
        hotwords: None,
        chunk_length: fixed.chunk_length,
        condition_on_previous_text: fixed.condition_on_previous_text,
    };
    if fixed.language.is_some() || spec.langs != "multi" || settings.multilingual {
        return kwargs;
    }
    let lang = settings.language.as_str();
    if !lang.is_empty() && lang != "auto" {
        kwargs.language = Some(lang.to_string());
        if settings.punctuate {
            kwargs.initial_prompt = prompt_for(Some(lang)).map(str::to_string);
        }
    } else if settings.punctuate {
        let detected = detect_language();
        // 句読点入りの見本文で、句読点を増やす（日本語のみ）
        if let Some(prompt) = prompt_for(detected.as_deref()) {
            kwargs.initial_prompt = Some(prompt.to_string());
            kwargs.language = detected;
        }
    }
    kwargs
}

/// 混在言語で文字にするか（Python 版 `_decode` の `mixed`）。言語が決まっているモデルでは、しない。
pub fn is_mixed(settings: &LanguageSettings, spec: &ModelSpec) -> bool {
    settings.multilingual && spec.fixed.language.is_none() && spec.langs == "multi"
}

/// Python 版 `_hotwords`。用語辞書（カンマ・読点・改行区切り）を「, 」でつなぐ。語が無ければ None。
pub fn hotwords(text: &str) -> Option<String> {
    let text = text.replace(['\n', '、', '，'], ",");
    let words: Vec<&str> = text.split(',').map(strip).filter(|w| !w.is_empty()).collect();
    (!words.is_empty()).then(|| words.join(", "))
}

/// Python 版 `_cpu_kwargs`。CPU で文字起こしするときのスレッド数（コアの半分。4〜8）。GPU のときは None。
/// cpu_count は `os.cpu_count()`（分からなければ None）。
pub fn cpu_threads(device_is_cpu: bool, cpu_count: Option<usize>) -> Option<usize> {
    let count = cpu_count.filter(|&n| n > 0).unwrap_or(8);
    device_is_cpu.then(|| (count / 2).clamp(4, 8))
}

/// この PC の [`cpu_threads`]（CPU のとき）。
pub fn host_cpu_threads() -> usize {
    let count = std::thread::available_parallelism().ok().map(usize::from);
    cpu_threads(true, count).unwrap_or(4)
}

impl DecodeOptions {
    /// 用語辞書を足す（Python 版 `_decode`: `_hotwords` の結果があれば `kwargs["hotwords"]`）。
    pub fn with_hotwords(mut self, text: &str) -> Self {
        if let Some(hot) = hotwords(text) {
            self.hotwords = Some(hot);
        }
        self
    }

    /// 抜けの埋め直しに使う引数（Python 版 `_decode` の `decode_ctx["kwargs"]` と `_fill_transcript_gaps`）。
    /// 見本文は付けない（見本文が、区間をまとめて飛ばす原因になる）。言語が決まっていなければ、判定した言語で。
    pub fn for_gapfill(&self, detected: Option<&str>) -> Self {
        let mut out = self.clone();
        out.initial_prompt = None;
        if let Some(lang) = detected.filter(|l| !l.is_empty())
            && out.language.is_none()
        {
            out.language = Some(lang.to_string());
        }
        out
    }

    /// 混在言語の、まとまりごとの文字起こしに使う引数（Python 版 `transcribe_mixed` の `base`）。
    /// 言語は、まとまりごとに決める（ここでは None）。見本文は付けず、前のまとまり（別の言語かもしれない）の文を引き継がない。
    pub fn for_mixed(&self) -> Self {
        let mut out = self.clone();
        out.language = None;
        out.initial_prompt = None;
        out.condition_on_previous_text = Some(false);
        out
    }

    /// 言語を替えた写し。
    pub fn with_language(&self, language: Option<&str>) -> Self {
        let mut out = self.clone();
        out.language = language.map(str::to_string);
        out
    }

    /// 前の窓の文を見本にするか（faster-whisper の既定は true）。
    pub fn conditions_on_previous_text(&self) -> bool {
        self.condition_on_previous_text.unwrap_or(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotwords_split_on_commas_ideographic_commas_and_newlines() {
        assert_eq!(
            hotwords(" SnipSync、Resolve\n\n話者 ,").as_deref(),
            Some("SnipSync, Resolve, 話者")
        );
        assert_eq!(hotwords(" , \n"), None);
    }

    #[test]
    fn cpu_threads_are_half_the_cores_between_4_and_8() {
        assert_eq!(cpu_threads(true, Some(12)), Some(6));
        assert_eq!(cpu_threads(true, None), Some(4));
        assert_eq!(cpu_threads(true, Some(64)), Some(8));
        assert_eq!(cpu_threads(false, Some(12)), None);
    }
}
