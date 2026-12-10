//! auto-editor のコマンドの組み立て（Python 版 `core/autoeditor.py`）。プロセスを起動しない純粋な関数。
//!
//! 本編のカットと字幕用の音声は、同じ margin・threshold を使わないと、字幕の時刻がタイムラインとずれる。
//! フラグ名は auto-editor 31.x（`--when-inactive`）。固定している版は [`crate::aebin::AE_VERSION`]。
//! 版を上げるときは、その版の `--help` で全部のフラグを確かめ直す（PITFALLS 2026-10-03）。
//!
//! パスは、受け取った形のまま引数にする（Python 版は `str(Path(p))` で区切りを `\` にそろえるが、
//! Rust の呼び出し側は、はじめから `\` の絶対パスを渡す）。v1 JSON の出力先だけは、Python 版の
//! `resolve()` に合わせて絶対パスにする（[`std::path::absolute`]。ジャンクションは辿らない）。

use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

pub use snipsync_core::CUT_SPEED;

/// 音声だけの入力として扱う拡張子（タイムライン・書き出しとも、auto-editor が扱える）。
pub const AUDIO_EXTS: [&str; 8] =
    [".aac", ".flac", ".m4a", ".mp3", ".ogg", ".opus", ".wav", ".wma"];
/// 動画の拡張子。
pub const VIDEO_EXTS: [&str; 8] = [".avi", ".flv", ".m4v", ".mkv", ".mov", ".mp4", ".webm", ".wmv"];
/// 同梱の auto-editor が書き出せる音声の形式（実測 31.7.2）。mp3・m4a・aac はエンコーダーが無く失敗する。
pub const AUDIO_RENDER_EXTS: [&str; 4] = [".flac", ".ogg", ".opus", ".wav"];
/// ライセンスキー無しで、書き出しが縮小されずに済む上限（31.4.0 以降の公式仕様）。
pub const UNLICENSED_RENDER_MAX: (u32, u32) = (3200, 1800);
/// export_key がこの値のとき、タイムラインではなく、カット済みのメディアを書き出す。
pub const EXPORT_MEDIA: &str = "media";
/// 音声だけの入力に使う仮のタイムベース（映像が無く、fps が決まらない）。
pub const AUDIO_ONLY_TIMEBASE: u32 = 30;
/// 窓のないアプリが、コンソールのプログラムを起動したとき、黒い窓を出さない指定。
pub const CREATE_NO_WINDOW: u32 = 0x0800_0000;
/// H.264 で書き出す入れ物。ここでは `-vprofile high` を付ける（webm の VP9 などには付けない）。
pub const VIDEO_PROFILE_EXTS: [&str; 4] = [".mp4", ".mov", ".mkv", ".m4v"];

/// Python の `Path(p).suffix.lower()`（拡張子が無ければ空）。
fn suffix_lower(path: &Path) -> String {
    match path.extension() {
        Some(ext) if !ext.is_empty() => format!(".{}", ext.to_string_lossy().to_lowercase()),
        _ => String::new(),
    }
}

/// 音声だけのファイルか（拡張子で決める）。
pub fn is_audio_only(path: &Path) -> bool {
    AUDIO_EXTS.contains(&suffix_lower(path).as_str())
}

/// `-tb` に渡す文字列。29.97 を 30 に丸めず、30000/1001 のまま渡す（Python の
/// `Fraction(tb).limit_denominator(1001)`）。NTSC 系を整数へ丸めると、auto-editor のフレームの格子が
/// NLE のタイムラインとずれ、字幕のカット境界が累積でずれる（PITFALLS 2026-10-03）。
///
/// tb は fps（0 以上の有限の値）。Python 版は非数・無限大で例外になる。
pub fn format_timebase(tb: f64) -> String {
    assert!(tb.is_finite() && tb >= 0.0, "タイムベースは 0 以上の有限の値: {tb}");
    if tb == tb.trunc() {
        return format!("{:.0}", tb.abs()); // 整数。{:.0} は 2 進の値をちょうど 10 進で書く（1e300 も全桁）
    }
    // tb = m / 2^k（m は奇数）。Python の float.as_integer_ratio() と同じ既約分数。
    let bits = tb.to_bits();
    let biased = ((bits >> 52) & 0x7ff) as i64;
    let frac = bits & ((1u64 << 52) - 1);
    let (mut m, mut e) = if biased == 0 { (frac, -1074) } else { (frac | 1 << 52, biased - 1075) };
    let tz = m.trailing_zeros();
    m >>= tz;
    e += i64::from(tz);
    let k = -e; // 整数でないので k > 0
    if k > 100 {
        return "0".into(); // tb < 2^-47。1/2002 より小さいので、分母 1001 以下で最も近いのは 0
    }
    let (p, q) = limit_denominator(u128::from(m), 1u128 << k, 1001);
    if q == 1 { p.to_string() } else { format!("{p}/{q}") }
}

/// Python 3.13 の `Fraction.limit_denominator` と同じ手順（連分数）。分子 n・分母 d は既約で正。
fn limit_denominator(n0: u128, d0: u128, max_den: u128) -> (u128, u128) {
    if d0 <= max_den {
        return (n0, d0);
    }
    let (mut p0, mut q0, mut p1, mut q1) = (0u128, 1u128, 1u128, 0u128);
    let (mut n, mut d) = (n0, d0);
    loop {
        let a = n / d;
        let q2 = q0 + a * q1;
        if q2 > max_den {
            break;
        }
        (p0, q0, p1, q1) = (p1, q1, p0 + a * p1, q2);
        (n, d) = (d, n - a * d);
    }
    let k = (max_den - q0) / q1;
    if 2 * d * (q0 + k * q1) <= d0 { (p1, q1) } else { (p0 + k * p1, q0 + k * q1) }
}

/// Python の `f"{x:.{prec}f}"`。
fn fixed(x: f64, prec: usize) -> String {
    if x.is_nan() { "nan".into() } else { format!("{x:.prec$}") }
}

/// Python の `f"{x:g}"`（有効数字 6 桁、末尾の 0 を落とす。指数が -4 未満か 6 以上なら指数表記）。
fn general(x: f64) -> String {
    if x.is_nan() {
        return "nan".into();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf" } else { "-inf" }.into();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.into();
    }
    let sci = format!("{x:.5e}"); // 例: "1.23457e8"。有効数字 6 桁に丸めたあとの指数を知るため
    let (mant, exp) = sci.split_once('e').expect("{:e} は e を含む");
    let exp: i32 = exp.parse().expect("指数は整数");
    if (-4..6).contains(&exp) {
        strip_zeros(&format!("{x:.prec$}", prec = (5 - exp) as usize))
    } else {
        let sign = if exp < 0 { '-' } else { '+' };
        format!("{}e{sign}{:02}", strip_zeros(mant), exp.abs())
    }
}

fn strip_zeros(s: &str) -> String {
    if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').into() } else { s.into() }
}

/// カットの判定の引数（`--margin`・`--edit`・無音を倍速にするなら `--when-inactive`）。
/// silent_speed が None か 0 なら、無音はカットする（Python 版の `if silent_speed:`）。
pub fn edit_args(margin: f64, threshold: f64, silent_speed: Option<f64>) -> Vec<String> {
    let mut args = vec![
        "--margin".into(),
        format!("{}s", fixed(margin, 3)),
        "--edit".into(),
        format!("audio:threshold={}%", fixed(threshold, 1)),
    ];
    if let Some(speed) = silent_speed.filter(|s| *s != 0.0) {
        args.extend(["--when-inactive".into(), format!("speed:{}", general(speed))]);
    }
    args
}

/// 全部のコマンドの末尾。`--progress none` は、進捗バー（ANSI の制御文字）がログ欄を汚すのを防ぐ。
pub fn tail(output: &Path) -> Vec<OsString> {
    vec!["--progress".into(), "none".into(), "--output".into(), output.into(), "--no-open".into()]
}

/// カット済みの動画を書き出すとき、映像のプロファイルを明示する。指定しないと、B フレームのある H.264
/// （OBS などの録画に多い）で pts/dts のエラーで失敗することがある（PITFALLS 2026-10-04）。
///
/// video_codec は入力の映像のコーデック名（`snipsync_media::probe_video_codec`）。auto-editor は入力と
/// 同じコーデックで書き出し、high は H.264 にしか無いので、H.264 以外には付けない（HEVC・MPEG-4 は失敗する。
/// PITFALLS 2026-12-11）。読めなかったとき（None）は、拡張子だけで決める。
pub fn media_video_args(output: &Path, video_codec: Option<&str>) -> Vec<String> {
    if video_codec.is_some_and(|c| c != "h264") {
        return Vec::new();
    }
    if VIDEO_PROFILE_EXTS.contains(&suffix_lower(output).as_str()) {
        vec!["-vprofile".into(), "high".into()]
    } else {
        Vec::new()
    }
}

fn os(args: impl IntoIterator<Item = String>) -> impl Iterator<Item = OsString> {
    args.into_iter().map(OsString::from)
}

fn head(ae_path: &Path, inp: &Path) -> Vec<OsString> {
    vec![ae_path.into(), inp.into()]
}

/// 無音のカット → NLE のタイムライン（.fcpxml・.xml）か、カット済みのメディア。
/// export_key が [`EXPORT_MEDIA`] なら `--export` を付けず、メディアを書き出す。
/// video_codec は入力の映像のコーデック名（[`media_video_args`]）。
#[allow(clippy::too_many_arguments)] // Python 版の引数をそのまま並べる
pub fn build_cut_cmd(
    ae_path: &Path,
    inp: &Path,
    margin: f64,
    threshold: f64,
    export_key: &str,
    output: &Path,
    silent_speed: Option<f64>,
    video_codec: Option<&str>,
) -> Vec<OsString> {
    let mut cmd = head(ae_path, inp);
    cmd.extend(os(edit_args(margin, threshold, silent_speed)));
    push_export(&mut cmd, export_key, output, video_codec);
    cmd.extend(tail(output));
    cmd
}

fn push_export(
    cmd: &mut Vec<OsString>,
    export_key: &str,
    output: &Path,
    video_codec: Option<&str>,
) {
    if export_key != EXPORT_MEDIA {
        cmd.extend(os(["--export".into(), export_key.into()]));
    } else {
        cmd.extend(os(media_video_args(output, video_codec)));
    }
}

const AUDIO_ONLY_FLAGS: [&str; 4] = ["-vn", "-sn", "-dn", "--mix-audio-streams"];

/// カットした音声だけを、字幕の文字起こし用の一時 WAV に書き出す。
pub fn build_extract_wav_cmd(
    ae_path: &Path,
    inp: &Path,
    margin: f64,
    threshold: f64,
    output: &Path,
    silent_speed: Option<f64>,
) -> Vec<OsString> {
    let mut cmd = head(ae_path, inp);
    cmd.extend(os(edit_args(margin, threshold, silent_speed)));
    cmd.extend(AUDIO_ONLY_FLAGS.map(OsString::from));
    cmd.extend(tail(output));
    cmd
}

/// カットの判定を v1 JSON（chunks）に書き出す。NLE の形式に依らない、カット境界の元。
/// `-tb` でフレームの格子を元の fps に固定する（tb は 30000/1001 などの有理数を保つ）。
pub fn build_v1_export_cmd(
    ae_path: &Path,
    inp: &Path,
    margin: f64,
    threshold: f64,
    out_json: &Path,
    tb: f64,
    silent_speed: Option<f64>,
) -> Vec<OsString> {
    let mut cmd = head(ae_path, inp);
    cmd.extend(os(edit_args(margin, threshold, silent_speed)));
    cmd.extend(os(["--export".into(), "v1".into(), "-tb".into(), format_timebase(tb)]));
    cmd.extend(tail(&absolute(out_json)));
    cmd
}

/// Python の `Path(p).resolve()` に当たる絶対パス（ファイルが無くてもよい）。
fn absolute(path: &Path) -> PathBuf {
    std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf())
}

/// tb が Some で 0 でなければ `-tb`（Python 版の `if tb:`）。
fn push_tb(cmd: &mut Vec<OsString>, tb: Option<f64>) {
    if let Some(tb) = tb.filter(|t| *t != 0.0) {
        cmd.extend(os(["-tb".into(), format_timebase(tb)]));
    }
}

/// 自前のカット区間（声の検出・手動の区間）を v1 JSON で渡して、タイムラインかメディアを書き出す。
/// auto-editor は v1 JSON を入力に取れて、直接実行と同じ出力になる（PITFALLS 2026-10-03。
/// `--cut` は 1 回に 1 区間しか取れないので、多数の区間はこの経路で渡す）。
pub fn build_cut_cmd_from_chunks(
    ae_path: &Path,
    chunks_json: &Path,
    export_key: &str,
    output: &Path,
    tb: Option<f64>,
    video_codec: Option<&str>,
) -> Vec<OsString> {
    let mut cmd = vec![OsString::from(ae_path), chunks_json.into()];
    push_tb(&mut cmd, tb);
    push_export(&mut cmd, export_key, output, video_codec);
    cmd.extend(tail(output));
    cmd
}

/// v1 JSON の区間で、字幕用の音声だけを書き出す。
pub fn build_extract_wav_cmd_from_chunks(
    ae_path: &Path,
    chunks_json: &Path,
    output: &Path,
    tb: Option<f64>,
) -> Vec<OsString> {
    let mut cmd = vec![OsString::from(ae_path), chunks_json.into()];
    push_tb(&mut cmd, tb);
    cmd.extend(AUDIO_ONLY_FLAGS.map(OsString::from));
    cmd.extend(tail(output));
    cmd
}

/// ライセンスキー無しの auto-editor が縮小するほどの解像度か。
pub fn exceeds_unlicensed_render_limit(resolution: Option<(u32, u32)>) -> bool {
    resolution.is_some_and(|(w, h)| w > UNLICENSED_RENDER_MAX.0 || h > UNLICENSED_RENDER_MAX.1)
}

/// 引数の列を、表示・比較用の文字列にする（Windows のパスは UTF-16 なので、読めない部分は置き換える）。
pub fn to_strings(cmd: &[OsString]) -> Vec<String> {
    cmd.iter().map(|a| OsStr::to_string_lossy(a).into_owned()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn v1_export_makes_a_relative_output_absolute() {
        let cmd = build_v1_export_cmd(
            Path::new("ae.exe"),
            Path::new("in.mp4"),
            0.2,
            4.0,
            Path::new("cuts.json"),
            30.0,
            None,
        );
        let out = PathBuf::from(&cmd[cmd.len() - 2]);
        assert!(out.is_absolute());
        assert_eq!(out, std::env::current_dir().unwrap().join("cuts.json"));
    }
}
