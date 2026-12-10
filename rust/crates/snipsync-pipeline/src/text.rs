//! 計算だけの部分（Python 版 `core/pipeline.py` の `_output_ext`・`settings_lines`・`run_folder_name`）。
//! 突き合わせは `tests/golden.rs`（`rust/golden/pipeline.json`）。

use std::path::Path;

use snipsync_autoeditor::commands::{AUDIO_EXTS, AUDIO_RENDER_EXTS};
use snipsync_core::pystr::is_space;
use snipsync_whisper::options::hotwords;

use crate::TrArg;
use crate::params::{Export, PipelineParams};

/// 文字起こしを走らせる装置。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Device {
    Cpu,
    Gpu,
}

impl Device {
    /// ログに出す名前。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Gpu => "gpu",
        }
    }
}

/// Python の `Path(p).suffix.lower()`（3.13）。最後の `.` から後ろ。名前の先頭の `.` と、末尾の `.` は拡張子ではない。
pub(crate) fn suffix_lower(path: &Path) -> String {
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => name[i..].to_lowercase(),
        _ => String::new(),
    }
}

/// 書き出すファイルの拡張子（Python 版 `_output_ext`）。
///
/// メディアの書き出しは、入力の形式を保つ。ただし、同梱の auto-editor が書き出せない音声（mp3・m4a・aac・wma）は
/// WAV、動画の avi・wmv・flv は互換性の高い mp4 にする。
pub fn output_ext(export: Export, inp: &Path) -> String {
    match export {
        Export::Media => {
            let suffix = suffix_lower(inp);
            if AUDIO_EXTS.contains(&suffix.as_str()) {
                if AUDIO_RENDER_EXTS.contains(&suffix.as_str()) { suffix } else { ".wav".into() }
            } else if [".mp4", ".mov", ".mkv", ".webm", ".m4v"].contains(&suffix.as_str()) {
                suffix
            } else {
                ".mp4".into()
            }
        }
        Export::Resolve | Export::FinalCutPro => ".fcpxml".into(),
        Export::Premiere => ".xml".into(),
    }
}

/// 処理が終わったファイルのログに出す、適用した字幕の設定（Python 版 `settings_lines`）。設定の値ではなく、
/// 実際に効いたものを書く。language は字幕の言語（判定したもの）、speakers は話者分離で分かれた人数（0 は無し）。
#[allow(clippy::too_many_arguments)] // Python 版と同じ引数
pub fn settings_lines(
    tr: &dyn Fn(&str, &[TrArg]) -> String,
    params: &PipelineParams,
    device: Device,
    language: Option<&str>,
    aligned: bool,
    refined: bool,
    speakers: usize,
    manual: bool,
) -> Vec<String> {
    let (on, off) = (tr("set_on", &[]), tr("set_off", &[]));
    let onoff = |b: bool| if b { on.clone() } else { off.clone() };
    let known = language.filter(|l| !l.is_empty());
    let lang = if params.multilingual {
        tr("set_lang_mixed", &[known.unwrap_or("?").into()])
    } else if !params.language.is_empty() && params.language != "auto" {
        tr("set_lang_fixed", &[known.unwrap_or(&params.language).into()])
    } else {
        tr("set_lang_auto", &[known.unwrap_or("?").into()])
    };
    let hot =
        hotwords(&params.hotwords).map_or(0, |h| h.split(", ").filter(|w| !w.is_empty()).count());
    vec![
        tr(
            "set_model",
            &[
                params.model_size.as_str().into(),
                (if device == Device::Gpu { "GPU" } else { "CPU" }).into(),
            ],
        ),
        tr("set_lang", &[lang.into()]),
        tr(
            "set_layout",
            &[
                (if params.line_chars > 0 {
                    tr("set_chars", &[params.line_chars.into()])
                } else {
                    off.clone()
                })
                .into(),
                onoff(params.punctuate).into(),
            ],
        ),
        tr("set_timing", &[onoff(aligned).into(), onoff(refined).into()]),
        tr(
            "set_speakers",
            &[(if speakers > 0 {
                tr("set_speakers_n", &[speakers.into(), onoff(params.speaker_labels).into()])
            } else {
                off.clone()
            })
            .into()],
        ),
        tr(
            "set_extra",
            &[
                (if hot > 0 { tr("set_hot_n", &[hot.into()]) } else { off.clone() }).into(),
                onoff(manual).into(),
            ],
        ),
    ]
}

/// 地方時の日時（[`run_folder_name`] に渡す。画面の側が、PC の時計から作る）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LocalTime {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// 処理 1 回ぶんの出力フォルダーの名前（Python 版 `run_folder_name`）。「日時_モデル名」（例: 2026-10-04_190357_large-v3）。
///
/// 日時を先頭に置くので、フォルダーの一覧が処理した順に並ぶ。字幕を作らない（モデルを使わない）ときは、日時だけ。
/// モデル名のうち Windows の名前に使えない文字と空白は `-` にし、両端の `-` と `.` を除く。
pub fn run_folder_name(model_key: &str, when: &LocalTime, with_model: bool) -> String {
    let stamp = format!(
        "{:04}-{:02}-{:02}_{:02}{:02}{:02}",
        when.year, when.month, when.day, when.hour, when.minute, when.second
    );
    let mut safe = String::with_capacity(model_key.len());
    let mut in_run = false;
    for c in model_key.chars() {
        if matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|') || is_space(c) {
            if !in_run {
                safe.push('-');
            }
            in_run = true;
        } else {
            safe.push(c);
            in_run = false;
        }
    }
    let safe = safe.trim_matches(['-', '.']);
    if with_model && !safe.is_empty() { format!("{stamp}_{safe}") } else { stamp }
}

/// Python の `Path(base).with_suffix(ext)`（3.13）の名前の部分。拡張子（[`suffix_lower`] と同じ決め方）があれば
/// 置き換え、無ければ足す。
pub(crate) fn with_suffix_name(name: &str, ext: &str) -> String {
    let stem = match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[..i],
        _ => name,
    };
    format!("{stem}{ext}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suffixes_follow_python_313() {
        assert_eq!(suffix_lower(Path::new(r"C:\a\b.MP4")), ".mp4");
        assert_eq!(suffix_lower(Path::new(r"C:\a\.mp4")), "");
        assert_eq!(suffix_lower(Path::new(r"C:\a\b.")), "");
        assert_eq!(suffix_lower(Path::new(r"C:\a\b.tar.gz")), ".gz");
        assert_eq!(with_suffix_name("my.video", ".txt"), "my.txt");
        assert_eq!(with_suffix_name("input", ".txt"), "input.txt");
        assert_eq!(with_suffix_name(".hidden", ".txt"), ".hidden.txt");
    }
}
