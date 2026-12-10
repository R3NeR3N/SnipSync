//! 話者のラベルの整理（Python 版 `core/speaker_cleanup.py`）。
//!
//! 話者分離は、同じ人の声を、何十ものラベルに分けてしまうことがある。ここは、その手直しの計画を作る。計画は
//! {字幕の番号: 新しい話者} で、適用は [`crate::editor::CueEditor::reassign`]（元に戻すは 1 回分）が行う。

use std::collections::{BTreeMap, BTreeSet, HashSet};

use crate::Cue;

/// 話者ごとの発話時間（秒）の合計（Python 版 `speaker_seconds`）。話者なしは数えない。
pub fn speaker_seconds(cues: &[Cue]) -> BTreeMap<i64, f64> {
    let mut out = BTreeMap::new();
    for c in cues {
        if let Some(s) = c.speaker {
            *out.entry(s).or_insert(0.0) += py_max0(c.end - c.start);
        }
    }
    out
}

/// Python の `max(0.0, x)`（x が 0.0 より大きいときだけ x。NaN は 0.0）。
pub(crate) fn py_max0(x: f64) -> f64 {
    if x > 0.0 { x } else { 0.0 }
}

/// 発話の合計が min_seconds に満たない話者の字幕を、時間のうえで近い、大きな話者へ寄せる計画
/// （Python 版 `plan_small_speakers`）。
///
/// 近い = 前後の「大きな話者の字幕」のうち、間の時間が短い方。同じなら、発話の合計が長い話者（同じなら前）。
/// 大きな話者が 1 人もいなければ、何もしない（全員を 1 人にしてしまわないため）。
pub fn plan_small_speakers(cues: &[Cue], min_seconds: f64) -> BTreeMap<usize, i64> {
    let totals = speaker_seconds(cues);
    let small: HashSet<i64> =
        totals.iter().filter(|(_, t)| **t < min_seconds).map(|(s, _)| *s).collect();
    if small.is_empty() || small.len() == totals.len() {
        return BTreeMap::new();
    }
    // 大きな話者の字幕なら、その話者。
    let big = |i: usize| cues[i].speaker.filter(|s| !small.contains(s));
    let n = cues.len();
    let mut prev_big = vec![None; n];
    let mut last = None;
    for (i, slot) in prev_big.iter_mut().enumerate() {
        *slot = last;
        if big(i).is_some() {
            last = Some(i);
        }
    }
    let mut next_big = vec![None; n];
    let mut nxt = None;
    for i in (0..n).rev() {
        next_big[i] = nxt;
        if big(i).is_some() {
            nxt = Some(i);
        }
    }
    let mut plan = BTreeMap::new();
    for (i, c) in cues.iter().enumerate() {
        if !c.speaker.is_some_and(|s| small.contains(&s)) {
            continue;
        }
        let (a, b) = (prev_big[i], next_big[i]);
        let gap_a = a.map_or(f64::INFINITY, |a| c.start - cues[a].end);
        let gap_b = b.map_or(f64::INFINITY, |b| cues[b].start - c.end);
        let pick = match (a, b) {
            (None, None) => continue,
            _ if gap_a < gap_b => a,
            _ if gap_b < gap_a => b,
            // 間隔が等しい（NaN を含む）。前後の両方があるときは、合計の長いほう。
            (Some(a), Some(b)) => {
                let (sa, sb) = (big(a).unwrap(), big(b).unwrap());
                if totals[&sa] >= totals[&sb] { Some(a) } else { Some(b) }
            }
            // 片方だけで、間隔が比べられない（NaN）。Python 版は、無いほう（None）を選んで落ちる。
            _ => continue,
        };
        if let Some(p) = pick.and_then(big) {
            plan.insert(i, p);
        }
    }
    plan
}

/// 同じ話者の発言に前後を挟まれた、短い別の話者の発言（max_chars 字以下）を、挟んでいる話者へ寄せる計画
/// （Python 版 `plan_sandwiched`）。文字数は、改行を除いたコードポイントの数。
pub fn plan_sandwiched(cues: &[Cue], max_chars: i64) -> BTreeMap<usize, i64> {
    struct Run {
        speaker: Option<i64>,
        first: usize,
        last: usize,
        chars: i64,
    }
    let mut runs: Vec<Run> = Vec::new();
    for (i, c) in cues.iter().enumerate() {
        let chars = c.text.chars().filter(|&ch| ch != '\n').count() as i64;
        match runs.last_mut() {
            Some(r) if r.speaker == c.speaker => {
                r.last = i;
                r.chars += chars;
            }
            _ => runs.push(Run { speaker: c.speaker, first: i, last: i, chars }),
        }
    }
    let mut plan = BTreeMap::new();
    for w in runs.windows(3) {
        let (before, mid, after) = (&w[0], &w[1], &w[2]);
        if let Some(s) = before.speaker
            && before.speaker == after.speaker
            && mid.speaker != before.speaker
            && mid.speaker.is_some()
            && mid.chars <= max_chars
        {
            for i in mid.first..=mid.last {
                plan.insert(i, s);
            }
        }
    }
    plan
}

/// plan を適用したあとの、話者の数（Python 版 `count_after`）。
pub fn count_after(cues: &[Cue], plan: &BTreeMap<usize, i64>) -> usize {
    let after: BTreeSet<i64> =
        cues.iter().enumerate().filter_map(|(i, c)| plan.get(&i).copied().or(c.speaker)).collect();
    after.len()
}
