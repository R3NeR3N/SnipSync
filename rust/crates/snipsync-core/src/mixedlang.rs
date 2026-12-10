//! 言語が混ざった録音を文字にする（Python 版 `core/mixedlang.py`）。
//!
//! Whisper は、30 秒の窓ごとに言語を 1 つ決める。発言ごとに言語が変わると、別の言語の発言が、落ちたり、その言語に
//! 訳されたりする。そこで、声の区間（VAD）を、間の長さで、発言のまとまりに分け、まとまりごとに、言語を判定して、
//! その言語で文字にする。文字起こしそのもの（言語の判定を兼ねる）は、呼ぶ側が関数で渡す。

use crate::gapfill::{Seg, Word, py_max, py_min, py_sum, sort_pairs};

pub const SAMPLE_RATE: usize = 16000;
/// この秒数以上の無音で、発言のまとまりを区切る。カットしたあとの音声では、切った無音が、余白 2 つぶん（既定 0.4 秒）の間になる。
pub const GAP: f64 = 0.35;
/// 1 つのまとまりの長さの上限。長いと、別の言語の発言が入り込む（Whisper の窓は 30 秒）。
pub const MAX_CHUNK: f64 = 15.0;
/// まとまりの前後に足す余白（語頭・語尾を切らないため）。
pub const PAD: f64 = 0.2;
/// 録音全体の、これ以上の長さ（割合）を占める言語を、「この録音の言語」とみなす。
pub const MAIN_SHARE: f64 = 0.1;
/// 「この録音の言語」を決めるのに要る、話された長さ（秒）。これまでは、判定のままにする。
pub const SETTLE: f64 = 20.0;

/// 言語の名前（"ja" など）。エンジンが言語を返さなかったときは None。
pub type Lang = Option<String>;

/// 声の区間 [(開始秒, 終了秒)] を、発言のまとまりにする。近い区間はつなげ、longest を超えるときは、そこで区切る。
/// Python 版の既定値は、GAP・MAX_CHUNK。
pub fn chunk_ranges(speech: &[(f64, f64)], total: f64, gap: f64, longest: f64) -> Vec<(f64, f64)> {
    let mut sorted = speech.to_vec();
    sort_pairs(&mut sorted);
    let mut out: Vec<(f64, f64)> = Vec::new();
    for (s, e) in sorted {
        match out.last_mut() {
            Some(last) if s - last.1 < gap && e - last.0 <= longest => last.1 = py_max(last.1, e),
            _ => out.push((s, e)),
        }
    }
    out.into_iter().map(|(s, e)| (py_max(0.0, s - PAD), py_min(total, e + PAD))).collect()
}

/// Python 版 `_not_before`。最初の語が、まとまりの頭（時刻 0）に置かれることがある。声は、lead 秒のあとから始まるので、
/// そこへ寄せる。寄せないと、カットの継ぎ目の手前に、1 語だけの字幕ができる。
pub fn not_before(seg: &Seg, lead: f64) -> Seg {
    let Some(w0) = seg.words.first().filter(|w| w.start < lead) else { return seg.clone() };
    let mut out = seg.clone();
    out.words[0] = Word { start: lead, end: py_max(w0.end, lead), word: w0.word.clone() };
    out.start = py_max(seg.start, lead);
    out
}

/// Python 版 `_shift`。行の時刻を、offset 秒ずらす（まとまりの中の時刻 → 録音全体の時刻）。
pub fn shift(seg: &Seg, offset: f64) -> Seg {
    let mut out = seg.clone();
    for w in &mut out.words {
        w.start += offset;
        w.end += offset;
    }
    out.start += offset;
    out.end += offset;
    out
}

/// ここまでの録音で、ある程度の長さ話された言語（全体の MAIN_SHARE 以上）。話された長さが足りないうちは、空（制限しない）。
/// spoken は、言語ごとの話された秒数（初めて出た順）。Python 版は集合を返す（ここでは spoken の順）。
pub fn main_languages(spoken: &[(Lang, f64)]) -> Vec<Lang> {
    let total = py_sum(spoken.iter().map(|(_, sec)| *sec));
    if total < SETTLE {
        return Vec::new();
    }
    spoken.iter().filter(|(_, sec)| *sec >= total * MAIN_SHARE).map(|(l, _)| l.clone()).collect()
}

/// エンジンが返す、まとまり 1 つの判定。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChunkInfo {
    pub language: Lang,
    /// 言語ごとの確からしさ（faster-whisper の `all_language_probs`。無ければ空）。
    pub all_language_probs: Vec<(String, f64)>,
}

/// 録音全体の情報（Python 版の `info`）。language は、いちばん長く話された言語（最後まで回したときだけ）。
#[derive(Clone, Debug, PartialEq)]
pub struct MixedInfo {
    pub duration: f64,
    pub language: Lang,
    pub language_probability: f64,
}

/// Python のスライス `samples[start:stop]` が取る範囲（負の位置は後ろから数え、0〜n に収める）。
fn py_slice(start: i64, stop: i64, n: usize) -> (usize, usize) {
    let n = i64::try_from(n).unwrap_or(i64::MAX);
    let norm = |x: i64| if x < 0 { (x + n).max(0) } else { x.min(n) };
    let (s, e) = (norm(start), norm(stop));
    (s as usize, e.max(s) as usize)
}

/// Python の Counter に秒を足す（初めての言語は、後ろに足す）。
fn add_seconds(seen: &mut Vec<(Lang, f64)>, lang: &Lang, sec: f64) {
    match seen.iter_mut().find(|(l, _)| l == lang) {
        Some(slot) => slot.1 += sec,
        None => seen.push((lang.clone(), 0.0 + sec)),
    }
}

/// Python 版 `transcribe_mixed`。声の区間を、発言のまとまりごとに文字にし、行を録音全体の時刻で emit に渡す。
///
/// - transcribe(開始の位置, 終了の位置, 言語): 音声の [開始, 終了) の標本を文字にする。言語が None なら、エンジンが
///   判定する。返す行の時刻は、まとまりの頭を 0 秒とする。
/// - should_stop: まとまりごとに確かめる。真なら、そこでやめる（言語は決めない）。
/// - transcribe・emit が Err を返すと、そこでやめて、その Err を返す。
///
/// まとまりごとの判定は、短い発言や雑音で、思いがけない言語になる。そこで、この録音で、ある程度話された言語の中から、
/// 判定の確からしさが、いちばん高いものを選ぶ。判定が、その外の言語になったときだけ、選び直して、やり直す。
/// 確からしさが同じ言語が複数あるときは、先に話された言語を選ぶ（Python 版は、集合の並びで決まり、実行ごとに変わりうる）。
/// エンジンへ渡す、言語以外の引数（Python 版の kwargs の整理）は、呼ぶ側が受け持つ。
pub fn transcribe_mixed<E>(
    sample_count: usize,
    speech: &[(f64, f64)],
    mut transcribe: impl FnMut(usize, usize, Option<&str>) -> Result<(Vec<Seg>, ChunkInfo), E>,
    mut should_stop: impl FnMut() -> bool,
    mut emit: impl FnMut(Seg) -> Result<(), E>,
) -> Result<MixedInfo, E> {
    let total = sample_count as f64 / SAMPLE_RATE as f64;
    let mut info = MixedInfo { duration: total, language: None, language_probability: 0.0 };
    let rate = SAMPLE_RATE as f64;
    let mut seen: Vec<(Lang, f64)> = Vec::new();
    for (a, b) in chunk_ranges(speech, total, GAP, MAX_CHUNK) {
        if should_stop() {
            return Ok(info);
        }
        let (i, j) = py_slice((a * rate).trunc() as i64, (b * rate).trunc() as i64, sample_count);
        if ((j - i) as f64) < rate * 0.3 {
            continue;
        }
        let (mut segs, cinfo) = transcribe(i, j, None)?;
        let mut lang = cinfo.language.clone();
        let allowed = main_languages(&seen);
        if !allowed.is_empty() && !allowed.contains(&lang) {
            let prob = |l: &Lang| {
                let l = l.as_deref();
                // dict(...) と同じく、同じ言語が 2 度あれば後の値
                cinfo
                    .all_language_probs
                    .iter()
                    .rev()
                    .find(|(k, _)| Some(k.as_str()) == l)
                    .map_or(0.0, |p| p.1)
            };
            let mut best = &allowed[0];
            for l in &allowed[1..] {
                if prob(l) > prob(best) {
                    best = l;
                }
            }
            // この録音の言語の外: 中から選び直す
            segs = transcribe(i, j, best.as_deref())?.0;
            lang = best.clone();
        }
        // まとまりの頭から、声が始まるまでの秒数
        let lead = if a > 0.0 { PAD } else { py_min(PAD, speech[0].0) };
        for (n, seg) in segs.iter().enumerate() {
            add_seconds(&mut seen, &lang, py_max(0.0, seg.end - seg.start));
            let seg = if n == 0 { not_before(seg, lead) } else { seg.clone() };
            emit(shift(&seg, a))?;
        }
    }
    if let Some(first) = seen.first() {
        // Counter.most_common(1): いちばん長いもの。同じ長さなら、先に出たもの
        let best = seen[1..].iter().fold(first, |m, x| if x.1 > m.1 { x } else { m });
        info.language = best.0.clone();
        info.language_probability = 1.0;
    }
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn speech_is_grouped_into_utterances_at_pauses() {
        let got =
            chunk_ranges(&[(1.0, 2.0), (2.2, 3.0), (5.0, 6.0), (6.1, 40.0)], 41.0, GAP, MAX_CHUNK);
        assert_eq!(got[0], (0.8, 3.2));
        assert_eq!(got[1].0, 4.8);
        assert!(chunk_ranges(&[], 10.0, GAP, MAX_CHUNK).is_empty());
    }

    #[test]
    fn main_languages_need_enough_speech() {
        assert!(main_languages(&[(Some("ja".into()), 10.0)]).is_empty());
        let got = main_languages(&[
            (Some("ja".into()), 50.0),
            (Some("en".into()), 20.0),
            (Some("id".into()), 1.0),
        ]);
        assert_eq!(got, [Some("ja".to_string()), Some("en".to_string())]);
    }

    #[test]
    fn python_slices_clamp_and_count_from_the_end() {
        assert_eq!(py_slice(8, 3, 10), (8, 8));
        assert_eq!(py_slice(0, -3, 10), (0, 7));
        assert_eq!(py_slice(5, 99, 10), (5, 10));
    }
}
