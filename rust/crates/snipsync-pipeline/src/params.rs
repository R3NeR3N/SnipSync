//! 処理の設定と結果（Python 版 `PipelineParams`・`PipelineResult`）。

use std::path::PathBuf;

use snipsync_core::manualcuts::ManualEdit;
use snipsync_core::nle::Mark;
use snipsync_core::{Chunk, Cue};

/// 書き出す形式（Python 版の `export_key`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Export {
    /// DaVinci Resolve（.fcpxml。マーカーは別の EDL）。
    Resolve,
    /// Premiere Pro（.xml）。
    Premiere,
    /// Final Cut Pro（.fcpxml）。
    FinalCutPro,
    /// カット済みの動画・音声そのもの。
    Media,
}

impl Export {
    /// auto-editor の `--export` に渡す名前（Python 版の export_key）。
    pub fn key(self) -> &'static str {
        match self {
            Self::Resolve => "resolve",
            Self::Premiere => "premiere",
            Self::FinalCutPro => "final-cut-pro",
            Self::Media => snipsync_autoeditor::commands::EXPORT_MEDIA,
        }
    }

    /// 設定に保存された名前から。知らない名前は None。
    pub fn from_key(key: &str) -> Option<Self> {
        [Self::Resolve, Self::Premiere, Self::FinalCutPro, Self::Media]
            .into_iter()
            .find(|e| e.key() == key)
    }
}

/// カットの決め方（Python 版の `cut_mode`）。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CutMode {
    /// 音量（auto-editor の判定。"threshold"）。
    Threshold,
    /// 声の区間（Silero VAD。"vad"）。
    Vad,
}

/// 処理の設定（Python 版 `PipelineParams`）。既定値は [`PipelineParams::new`]。
#[derive(Clone, Debug, PartialEq)]
pub struct PipelineParams {
    pub margin: f64,
    pub threshold: f64,
    pub export: Export,
    pub do_srt: bool,
    /// モデルのキー（tiny/base/small/medium/turbo/large-v3/kotoba-ja/distil-en）。
    pub model_size: String,
    pub use_gpu: bool,
    /// 字幕をカット点で区切る。
    pub snap_srt: bool,
    pub cut_mode: CutMode,
    /// 無音を切らずにこの倍速にする（None か 0 はカット）。
    pub silent_speed: Option<f64>,
    /// 用語辞書（カンマ・読点・改行区切り）。
    pub hotwords: String,
    /// 話者分離。
    pub diarize: bool,
    /// 話者の人数（-1 は自動）。
    pub num_speakers: i32,
    /// 字幕に「話者1：」を付ける。
    pub speaker_labels: bool,
    /// タイムラインにカット点・話者交代のマーカーを足す。
    pub markers: bool,
    /// 字幕 1 行の全角文字数（0 は整形しない）。
    pub line_chars: i64,
    /// 文字起こしを .txt でも書き出す。
    pub txt: bool,
    /// 文字起こしを .md でも書き出す。
    pub md: bool,
    /// 字幕の時刻を、声のある区間（VAD）に合わせる。
    pub refine_timing: bool,
    /// 人数が自動のとき、発話の少ないラベルを、声が近い大きなラベルへ寄せる。
    pub tidy_speakers: bool,
    /// 結果に、タイムラインの元になった区間（chunks）を入れる（字幕を作るときは、いつも入る）。
    pub keep_chunks: bool,
    /// 手動のカット・倍速（自動の判定に重ねる）。
    pub manual_edits: Vec<ManualEdit>,
    /// 文字起こし（.txt・.md）を読みやすく整える。
    pub reading: bool,
    /// 録音の言語。"auto" は冒頭 30 秒から決める。
    pub language: String,
    /// 言語が混ざっている録音（発言のまとまりごとに判定する）。
    pub multilingual: bool,
    /// 句読点を補う（日本語。字幕 .srt には付けない）。
    pub punctuate: bool,
    /// 字幕（.srt・.txt・.md）をここでは書かず、確認・編集してから呼び出し側が保存する。
    pub hold_subtitles: bool,
    /// 出力ファイル名の幹（バッチで同名を避ける用）。None は入力の幹。
    pub out_stem: Option<String>,
    /// 画面の言語（"ja" / "en"）。字幕・文字起こしの話者名に使う。
    pub ui_lang: String,
}

impl PipelineParams {
    /// Python 版の必須の引数だけを渡し、ほかは Python 版の既定値にする。
    pub fn new(
        margin: f64,
        threshold: f64,
        export: Export,
        do_srt: bool,
        model_size: impl Into<String>,
    ) -> Self {
        Self {
            margin,
            threshold,
            export,
            do_srt,
            model_size: model_size.into(),
            use_gpu: false,
            snap_srt: true,
            cut_mode: CutMode::Threshold,
            silent_speed: None,
            hotwords: String::new(),
            diarize: false,
            num_speakers: -1,
            speaker_labels: true,
            markers: false,
            line_chars: 0,
            txt: false,
            md: false,
            refine_timing: true,
            tidy_speakers: true,
            keep_chunks: false,
            manual_edits: Vec::new(),
            reading: true,
            language: "auto".into(),
            multilingual: false,
            punctuate: true,
            hold_subtitles: false,
            out_stem: None,
            ui_lang: "ja".into(),
        }
    }
}

/// hold_subtitles のとき、まだ書いていない字幕・文字起こしの宛先（Python 版の `pending_paths`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PendingPaths {
    pub srt: PathBuf,
    pub txt: Option<PathBuf>,
    pub md: Option<PathBuf>,
}

/// 処理の結果（Python 版 `PipelineResult`）。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PipelineResult {
    /// カットが成功した（完了の知らせを出してよい）。
    pub ok: bool,
    /// 停止で途中でやめた。
    pub stopped: bool,
    /// タイムライン（またはカット済みのメディア）。
    pub timeline_path: Option<PathBuf>,
    pub srt_path: Option<PathBuf>,
    /// 最終的な字幕（プレビュー・書き出し用）。
    pub cues: Vec<Cue>,
    /// 追加で書いた .txt・.md。
    pub extra_paths: Vec<PathBuf>,
    /// hold_subtitles のとき: まだ書いていない宛先。
    pub pending_paths: Option<PendingPaths>,
    pub markers_added: usize,
    /// DaVinci Resolve 用: マーカーを書いた EDL（.fcpxml のマーカーは Resolve が読まない）。
    pub marker_edl_path: Option<PathBuf>,
    /// 同: カット点のマーカー（話者交代を足して、EDL を書き直すため）。
    pub marker_cuts: Vec<Mark>,
    /// タイムラインの元になった区間（手動のカット・倍速を重ねたあと）。
    pub chunks: Vec<Chunk>,
    /// chunks のフレームレート。
    pub chunks_tb: f64,
    /// 手動のカット・倍速を重ねる前の区間での字幕（重ねなかったときは空）。
    pub base_cues: Vec<Cue>,
    /// 手動のカット・倍速を重ねる前の区間（自動の判定だけ）。
    pub base_chunks: Vec<Chunk>,
    /// hold_subtitles のとき: 話者交代のマーカーは、確認・編集後の字幕で入れる。
    pub speaker_markers_pending: bool,
}
