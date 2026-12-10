//! 字幕（Cue の列）を編集するための状態と操作（Python 版 `core/subtitle_edit.py`）。画面は知らない。
//!
//! 編集の単位は「字幕 1 件」。変えられるのは本文と話者で、件の分割・結合・削除もできる。どの操作も「元に戻す／
//! やり直す」ができる（状態ごと取っておく）。各件は、元の字幕のどれに由来するか（ids）を持ち、結合や分割のあとでも
//! 「この字幕を元に戻す」で元の字幕へ戻せる。
//!
//! 元に戻すの記録（[`Snapshot`]、Python 版 `_snapshot`）と、未保存の判定（[`State`]、Python 版 `_state`）は別物。
//! 記録には、字幕ごとの元の動画の秒（src・len0）も入るが、判定には入らない（付け直しだけで未保存にしないため）。
//!
//! 移していないもの: ファイルに書く `save`（呼ぶ側が [`format_for_path`] と [`render`] の文字列を書く）。

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::pyround::round_to;
use crate::session::pyjson::{Dict, PyInt, Value};
use crate::speaker_cleanup::py_max0;
use crate::subtitles::{SrtOptions, format_srt};
use crate::timemap::{TimeMap, survives_retime};
use crate::transcript::{TranscriptOptions, cues_to_md, cues_to_txt, join_text};
use crate::{Cue, pystr};

/// 保存できる形式（Python 版 `FORMATS`）。
pub const FORMATS: [&str; 3] = ["txt", "md", "srt"];
/// 元に戻すの記録を、いくつまで取っておくか（Python 版 `MAX_HISTORY`）。
pub const MAX_HISTORY: usize = 200;

static TICKS: AtomicU64 = AtomicU64::new(1);

/// 操作の順番を表す番号（1 から増えていく。Python 版 `next_tick`）。字幕の編集と、手動のカット・倍速の、
/// どちらが新しいかを比べるのに使う。プロセス全体で 1 つの数え方。
pub fn next_tick() -> u64 {
    TICKS.fetch_add(1, Ordering::Relaxed)
}

/// 話者ごとの集計（Python 版 `SpeakerStat`）。
#[derive(Clone, Debug, PartialEq)]
pub struct SpeakerStat {
    pub speaker: i64,
    /// 発話時間の合計（秒）。
    pub seconds: f64,
    /// 字幕の件数。
    pub cues: usize,
    /// いちばん長い字幕の番号（聞いて、誰かを確かめる用）。
    pub longest: usize,
}

/// 話者番号 → 表示名。Python の dict と同じく、足した順を保つ（同じ番号を入れ直すと、位置はそのまま）。
/// セッションに書き出す順が、Python 版と同じになるように。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SpeakerNames(Vec<(i64, String)>);

impl SpeakerNames {
    pub fn get(&self, speaker: i64) -> Option<&str> {
        self.0.iter().find(|(k, _)| *k == speaker).map(|(_, v)| v.as_str())
    }

    pub fn set(&mut self, speaker: i64, name: String) {
        match self.0.iter_mut().find(|(k, _)| *k == speaker) {
            Some(slot) => slot.1 = name,
            None => self.0.push((speaker, name)),
        }
    }

    pub fn remove(&mut self, speaker: i64) {
        self.0.retain(|(k, _)| *k != speaker);
    }

    pub fn iter(&self) -> impl Iterator<Item = (i64, &str)> {
        self.0.iter().map(|(k, v)| (*k, v.as_str()))
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// [`render`] などに渡す形。
    pub fn to_map(&self) -> HashMap<i64, String> {
        self.0.iter().cloned().collect()
    }

    /// 番号の順に並べたもの（Python 版 `sorted(names.items())`）。
    fn sorted(&self) -> Vec<(i64, String)> {
        let mut v = self.0.clone();
        v.sort_by_key(|(k, _)| *k);
        v
    }
}

/// 字幕 1 件と、その出どころ（Python 版 `_Item`）。
#[derive(Clone, Debug, PartialEq)]
struct Item {
    cue: Cue,
    /// 元の字幕の番号。結合した件は複数、分割した件は同じ番号を共有する。
    ids: Vec<usize>,
    /// 元の動画の秒（開始, 終了）。手動のカット・倍速を変えるとき、ここから時刻を計算し直す。
    src: Option<(f64, f64)>,
    /// src を決めたときの、字幕の長さ（短くなりすぎたかの判定に使う）。
    len0: f64,
}

impl Item {
    fn new(cue: Cue, ids: Vec<usize>) -> Self {
        Self { cue, ids, src: None, len0: 0.0 }
    }
}

/// 判定に使う字幕 1 件: (開始, 終了, 本文, 話者, ids)。
type StateRow = (f64, f64, String, Option<i64>, Vec<usize>);

/// 未保存かの判定に使う内容（Python 版 `_state`）。src・len0 は入れない。
#[derive(Clone, Debug, PartialEq)]
struct State {
    items: Vec<StateRow>,
    names: Vec<(i64, String)>,
    cuts: Vec<(f64, f64)>,
}

/// 元に戻す・やり直す用の記録（Python 版 `_snapshot`）。[`State`] に src・len0 を足したもの。話者名は番号の順。
#[derive(Clone, Debug)]
struct Snapshot {
    items: Vec<Item>,
    names: Vec<(i64, String)>,
    cuts: Vec<(f64, f64)>,
}

/// 文字入力をひとまとめにする印（Python 版の `("text", ids, index)`）。
type TypingKey = (Vec<usize>, usize);

/// 字幕の編集セッション（Python 版 `CueEditor`）。
#[derive(Clone, Debug)]
pub struct CueEditor {
    orig: Vec<Cue>,
    items: Vec<Item>,
    names: SpeakerNames,
    /// 字幕を消すと同時に、映像・音声もカットする区間（元の動画の秒）。保存で反映する。
    cuts: Vec<(f64, f64)>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    undo_ticks: Vec<u64>,
    redo_ticks: Vec<u64>,
    /// 手動のカットに飲まれて消えた字幕。カットを外すと、戻ってくる。
    dropped: Vec<Item>,
    /// orig の、元の動画の秒（開始, 終了）。orig と同じ並び（まだ決めていなければ空）。
    orig_src: Vec<(f64, f64)>,
    last_key: Option<TypingKey>,
    saved: State,
    force_dirty: bool,
}

impl Default for CueEditor {
    fn default() -> Self {
        Self::new(&[])
    }
}

impl CueEditor {
    pub fn new(cues: &[Cue]) -> Self {
        let mut ed = Self {
            orig: cues.to_vec(),
            items: cues.iter().enumerate().map(|(i, c)| Item::new(c.clone(), vec![i])).collect(),
            names: SpeakerNames::default(),
            cuts: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            undo_ticks: Vec::new(),
            redo_ticks: Vec::new(),
            dropped: Vec::new(),
            orig_src: Vec::new(),
            last_key: None,
            saved: State { items: Vec::new(), names: Vec::new(), cuts: Vec::new() },
            force_dirty: false,
        };
        ed.saved = ed.state();
        ed
    }

    // ── 状態の保存・復元 ──

    fn state(&self) -> State {
        State {
            items: self
                .items
                .iter()
                .map(|i| (i.cue.start, i.cue.end, i.cue.text.clone(), i.cue.speaker, i.ids.clone()))
                .collect(),
            names: self.names.sorted(),
            cuts: self.cuts.clone(),
        }
    }

    fn snapshot(&self) -> Snapshot {
        Snapshot { items: self.items.clone(), names: self.names.sorted(), cuts: self.cuts.clone() }
    }

    fn restore(&mut self, snapshot: Snapshot) {
        self.items = snapshot.items;
        self.names = SpeakerNames(snapshot.names);
        self.cuts = snapshot.cuts;
    }

    /// 変更の直前に呼ぶ。key が前回と同じ（同じ件の文字入力が続いている）ときは、まとめて 1 回分にする。
    fn push(&mut self, key: Option<TypingKey>) {
        if key.is_some() && key == self.last_key {
            return;
        }
        self.undo.push(self.snapshot());
        self.undo_ticks.push(next_tick());
        let extra = self.undo.len().saturating_sub(MAX_HISTORY);
        self.undo.drain(..extra);
        self.undo_ticks.drain(..extra);
        self.redo.clear();
        self.redo_ticks.clear();
        self.last_key = key;
    }

    /// 文字入力のまとまりをここで区切る（次の入力は、元に戻すで別の 1 回分になる。Python 版 `end_typing`）。
    pub fn end_typing(&mut self) {
        self.last_key = None;
    }

    fn clear_history(&mut self) {
        self.undo.clear();
        self.redo.clear();
        self.undo_ticks.clear();
        self.redo_ticks.clear();
        self.last_key = None;
    }

    // ── 保存と復元（セッション） ──

    /// いまの内容を、JSON にできる形で返す（Python 版 `export_state`。キーの順も同じ）。
    pub fn export_state(&self) -> Dict {
        let mut d = Dict::new();
        d.insert("original", list(self.orig.iter().map(|c| cue_row(c, None))));
        d.insert("items", list(self.items.iter().map(item_row)));
        d.insert("item_src", list(self.items.iter().map(item_src)));
        d.insert("dropped", list(self.dropped.iter().map(item_row)));
        d.insert("dropped_src", list(self.dropped.iter().map(item_src)));
        d.insert("original_src", list(self.orig_src.iter().map(|&(a, b)| floats(&[a, b]))));
        let mut names = Dict::new();
        for (k, v) in self.names.iter() {
            names.insert(k.to_string(), Value::Str(v.to_string()));
        }
        d.insert("names", Value::Dict(names));
        d.insert("cuts", list(self.cuts.iter().map(|&(a, b)| floats(&[a, b]))));
        d
    }

    /// [`Self::export_state`] の結果から、編集セッションを作る（Python 版 `from_state`）。復元した直後は
    /// 「未保存の変更なし」。Python 版が例外になる中身（話者名のキーが整数として読めない、行の形が違うなど）は None。
    /// 数は、整数で書かれていても小数として読む（Python 版は、読んだ整数をそのまま書き戻す。値は同じ）。
    /// セッションの検査（Python 版 `read_session`）を通った中身を渡す前提で、それが拒む形は、細かく合わせていない
    /// （例: 位置の記録に、数でなく数字の文字列があると、Python 版は読めるが、ここでは None）。
    pub fn from_state(state: &Dict) -> Option<Self> {
        let orig = as_list(state.get("original")?)?.iter().map(parse_cue).collect::<Option<_>>()?;
        let items = zip_items(as_list(state.get("items")?)?, state.get("item_src"))?;
        let dropped = match state.get("dropped") {
            None => Vec::new(),
            Some(rows) => zip_items(as_list(rows)?, state.get("dropped_src"))?,
        };
        let orig_src = match state.get("original_src") {
            None => Vec::new(),
            Some(rows) => as_list(rows)?.iter().map(parse_pair).collect::<Option<_>>()?,
        };
        let mut names = SpeakerNames::default();
        if let Some(value) = state.get("names") {
            let Value::Dict(dict) = value else { return None };
            for (k, v) in dict.iter() {
                let Value::Str(v) = v else { return None };
                names.set(i64::try_from(pystr::parse_int(k)?).ok()?, v.clone());
            }
        }
        let cuts = match state.get("cuts") {
            None => Vec::new(),
            Some(rows) => as_list(rows)?.iter().map(parse_pair).collect::<Option<_>>()?,
        };
        let mut ed = Self { orig, items, names, cuts, dropped, orig_src, ..Self::default() };
        ed.saved = ed.state();
        Some(ed)
    }

    // ── 参照 ──

    pub fn len(&self) -> usize {
        self.items.len()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// 現在の字幕（Python 版 `cues`）。
    pub fn cues(&self) -> Vec<Cue> {
        self.items.iter().map(|i| i.cue.clone()).collect()
    }

    pub fn cue(&self, index: usize) -> &Cue {
        &self.items[index].cue
    }

    /// 話者の表示名（Python 版 `names`）。
    pub fn names(&self) -> &SpeakerNames {
        &self.names
    }

    /// 元の字幕と違うか（文・話者・時刻、結合や分割も含む。Python 版 `is_changed`）。
    pub fn is_changed(&self, index: usize) -> bool {
        let item = &self.items[index];
        if item.ids.len() != 1 {
            return true;
        }
        let (o, c) = (&self.orig[item.ids[0]], &item.cue);
        (&c.text, c.speaker, c.start, c.end) != (&o.text, o.speaker, o.start, o.end)
    }

    /// 字幕に出てくる話者（番号の順。Python 版 `speakers`）。
    pub fn speakers(&self) -> Vec<i64> {
        let set: BTreeSet<i64> = self.items.iter().filter_map(|i| i.cue.speaker).collect();
        set.into_iter().collect()
    }

    /// 話者の表示名。名前が無ければ default、話者が無ければ空（Python 版 `speaker_name`）。
    pub fn speaker_name(&self, speaker: Option<i64>, default: &str) -> String {
        match speaker {
            Some(s) => self.names.get(s).unwrap_or(default).to_string(),
            None => String::new(),
        }
    }

    /// 話者ごとの発話時間・件数。発話時間の長い順（同じなら番号の順。Python 版 `speaker_stats`）。
    pub fn speaker_stats(&self) -> Vec<SpeakerStat> {
        // 話者 → (秒, 件数, 最長の長さ, 最長の番号)。足した順に並べる（Python の dict と同じ）。
        let mut acc: Vec<(i64, f64, usize, f64, usize)> = Vec::new();
        for (idx, item) in self.items.iter().enumerate() {
            let Some(sp) = item.cue.speaker else { continue };
            let span = py_max0(item.cue.end - item.cue.start);
            let pos = match acc.iter().position(|r| r.0 == sp) {
                Some(p) => p,
                None => {
                    acc.push((sp, 0.0, 0, -1.0, idx));
                    acc.len() - 1
                }
            };
            let row = &mut acc[pos];
            row.1 += span;
            row.2 += 1;
            if span > row.3 {
                row.3 = span;
                row.4 = idx;
            }
        }
        let mut out: Vec<SpeakerStat> = acc
            .into_iter()
            .map(|(speaker, seconds, cues, _, longest)| SpeakerStat {
                speaker,
                seconds,
                cues,
                longest,
            })
            .collect();
        out.sort_by(|a, b| {
            (-a.seconds)
                .partial_cmp(&-b.seconds)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.speaker.cmp(&b.speaker))
        });
        out
    }

    /// 未保存の変更があるか（Python 版 `dirty`）。
    pub fn dirty(&self) -> bool {
        self.force_dirty || self.state() != self.saved
    }

    /// Python 版の `dirty = value`。true は「未保存」の印を付け、false は [`Self::mark_saved`]。
    pub fn set_dirty(&mut self, value: bool) {
        if value {
            self.force_dirty = true;
        } else {
            self.mark_saved();
        }
    }

    pub fn mark_saved(&mut self) {
        self.saved = self.state();
        self.force_dirty = false;
    }

    // ── 元に戻す・やり直す ──

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 次に元に戻す操作の順番（無ければ 0。Python 版 `undo_tick`）。
    pub fn undo_tick(&self) -> u64 {
        self.undo_ticks.last().copied().unwrap_or(0)
    }

    pub fn redo_tick(&self) -> u64 {
        self.redo_ticks.last().copied().unwrap_or(0)
    }

    pub fn undo(&mut self) -> bool {
        let (Some(snap), Some(tick)) = (self.undo.pop(), self.undo_ticks.pop()) else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.redo_ticks.push(tick);
        self.restore(snap);
        self.last_key = None;
        true
    }

    pub fn redo(&mut self) -> bool {
        let (Some(snap), Some(tick)) = (self.redo.pop(), self.redo_ticks.pop()) else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.undo_ticks.push(tick);
        self.restore(snap);
        self.last_key = None;
        true
    }

    // ── 編集 ──

    /// 本文を置き換える。変わったら true。同じ件への続けての入力は、元に戻すとき 1 回分になる（Python 版 `set_text`）。
    pub fn set_text(&mut self, index: usize, text: &str) -> bool {
        if text == self.items[index].cue.text {
            return false;
        }
        self.push(Some((self.items[index].ids.clone(), index)));
        self.items[index].cue.text = text.to_string();
        true
    }

    /// 複数の件の本文をまとめて置き換える（元に戻すは 1 回分）。範囲外の番号と、本文が同じ件は無視する。
    /// 1 件でも変わったら true。Python 版には無い（Rust 版で足した、字幕の検索・置換のため）。
    pub fn set_texts(&mut self, changes: &[(usize, String)]) -> bool {
        let targets: Vec<&(usize, String)> = changes
            .iter()
            .filter(|(i, t)| self.items.get(*i).is_some_and(|item| item.cue.text != *t))
            .collect();
        if targets.is_empty() {
            return false;
        }
        self.push(None);
        for (i, t) in targets {
            self.items[*i].cue.text.clone_from(t);
        }
        self.last_key = None;
        true
    }

    pub fn set_speaker(&mut self, index: usize, speaker: Option<i64>) -> bool {
        self.set_speakers(&[index], speaker)
    }

    /// 複数の件の話者をまとめて変える（元に戻すは 1 回分）。1 件でも変わったら true（Python 版 `set_speakers`）。
    pub fn set_speakers(&mut self, indices: &[usize], speaker: Option<i64>) -> bool {
        let targets: Vec<usize> =
            indices.iter().copied().filter(|&i| self.items[i].cue.speaker != speaker).collect();
        if targets.is_empty() {
            return false;
        }
        self.push(None);
        for i in targets {
            self.items[i].cue.speaker = speaker;
        }
        self.last_key = None;
        true
    }

    /// {字幕の番号: 話者} をまとめて適用する（元に戻すは 1 回分。Python 版 `reassign`）。範囲外の番号は無視する。
    /// 同じ番号が 2 回あれば、あとのほう（Python の dict と同じ）。1 件でも変わったら true。
    pub fn reassign(&mut self, mapping: impl IntoIterator<Item = (i64, Option<i64>)>) -> bool {
        let mapping: BTreeMap<i64, Option<i64>> = mapping.into_iter().collect();
        let n = self.items.len() as i64;
        let targets: Vec<(usize, Option<i64>)> = mapping
            .into_iter()
            .filter(|&(i, s)| (0..n).contains(&i) && self.items[i as usize].cue.speaker != s)
            .map(|(i, s)| (i as usize, s))
            .collect();
        if targets.is_empty() {
            return false;
        }
        self.push(None);
        for (i, s) in targets {
            self.items[i].cue.speaker = s;
        }
        self.last_key = None;
        true
    }

    /// sources の話者の字幕を、すべて target の話者にする。sources の名前は捨て、target の名前を残す
    /// （Python 版 `merge_speakers`）。
    pub fn merge_speakers(&mut self, sources: &[i64], target: i64) -> bool {
        let src: HashSet<i64> = sources.iter().copied().filter(|&s| s != target).collect();
        let hit = |item: &Item| item.cue.speaker.is_some_and(|s| src.contains(&s));
        if src.is_empty() || !self.items.iter().any(hit) {
            return false;
        }
        self.push(None);
        for item in &mut self.items {
            if item.cue.speaker.is_some_and(|s| src.contains(&s)) {
                item.cue.speaker = Some(target);
            }
        }
        for s in src {
            self.names.remove(s);
        }
        self.last_key = None;
        true
    }

    /// 話者の番号を、発話時間の長い順に 0, 1, 2.. へ振り直す（名前も付いて行く。字幕の無い話者の名前は消える。
    /// Python 版 `renumber_speakers`）。
    pub fn renumber_speakers(&mut self) -> bool {
        let mapping: HashMap<i64, i64> = self
            .speaker_stats()
            .iter()
            .enumerate()
            .map(|(new, st)| (st.speaker, new as i64))
            .collect();
        if mapping.iter().all(|(old, new)| old == new) {
            return false;
        }
        self.push(None);
        for item in &mut self.items {
            if let Some(s) = item.cue.speaker {
                item.cue.speaker = Some(mapping[&s]);
            }
        }
        let mut names = SpeakerNames::default();
        for (s, n) in self.names.iter() {
            if let Some(&new) = mapping.get(&s) {
                names.set(new, n.to_string());
            }
        }
        self.names = names;
        self.last_key = None;
        true
    }

    /// 話者の表示名を付ける（その話者のすべての字幕に効く）。空にすると「話者N」に戻る（Python 版 `rename_speaker`）。
    pub fn rename_speaker(&mut self, speaker: i64, name: &str) -> bool {
        let name = pystr::strip(name);
        if name == self.names.get(speaker).unwrap_or("") {
            return false;
        }
        self.push(None);
        if name.is_empty() {
            self.names.remove(speaker);
        } else {
            self.names.set(speaker, name.to_string());
        }
        self.last_key = None;
        true
    }

    /// この字幕を、取り込んだときの状態に戻す。結合・分割したものは、元の字幕へ戻す（Python 版 `revert`）。
    pub fn revert(&mut self, index: usize) -> bool {
        if !self.is_changed(index) {
            return false;
        }
        let first: HashSet<usize> = self.items[index].ids.iter().copied().collect();
        let touches = |k: usize| self.items[k].ids.iter().any(|i| first.contains(i));
        let (mut lo, mut hi) = (index, index);
        while lo > 0 && touches(lo - 1) {
            lo -= 1; // 同じ元の字幕に由来する、つながった範囲
        }
        while hi + 1 < self.items.len() && touches(hi + 1) {
            hi += 1;
        }
        let ids: BTreeSet<usize> =
            (lo..=hi).flat_map(|k| self.items[k].ids.iter().copied()).collect();
        self.push(None);
        // 手動のカットで付け直したあとは、元の字幕の、元の動画の秒が分かる。
        let known = self.orig_src.len() == self.orig.len();
        let restored: Vec<Item> = ids
            .into_iter()
            .map(|n| {
                let o = &self.orig[n];
                Item {
                    cue: o.clone(),
                    ids: vec![n],
                    src: known.then(|| self.orig_src[n]),
                    len0: if known { o.end - o.start } else { 0.0 },
                }
            })
            .collect();
        self.items.splice(lo..=hi, restored);
        self.last_key = None;
        true
    }

    pub fn delete(&mut self, index: usize) {
        self.push(None);
        self.items.remove(index);
        self.last_key = None;
    }

    /// 保存で、映像・音声からカットする区間（元の動画の秒。Python 版 `cuts`）。
    pub fn cuts(&self) -> Vec<(f64, f64)> {
        self.cuts.clone()
    }

    /// 字幕を消し、その区間（元の動画の秒）を、映像・音声からもカットする印を付ける（元に戻せる）。実際のカットは、
    /// 保存のとき（Python 版 `delete_and_cut`）。
    pub fn delete_and_cut(&mut self, index: usize, source_range: (f64, f64)) {
        self.push(None);
        self.items.remove(index);
        self.cuts.push((round_to(source_range.0, 3), round_to(source_range.1, 3)));
        self.last_key = None;
    }

    /// 選んだ字幕をまとめて消す（元に戻すは 1 回分）。source_ranges があれば、その区間（元の動画の秒）に、カットの
    /// 印も付ける。範囲外の番号は無視する（Python 版 `delete_many`）。
    pub fn delete_many(&mut self, indices: &[i64], source_ranges: &[(f64, f64)]) -> bool {
        let n = self.items.len() as i64;
        let picked: BTreeSet<usize> =
            indices.iter().filter(|i| (0..n).contains(*i)).map(|&i| i as usize).collect();
        if picked.is_empty() {
            return false;
        }
        self.push(None);
        for &i in picked.iter().rev() {
            self.items.remove(i);
        }
        for &(a, b) in source_ranges {
            self.cuts.push((round_to(a, 3), round_to(b, 3)));
        }
        self.last_key = None;
        true
    }

    /// 手動のカット・倍速で、区間が変わったとき、字幕の時刻を付け直す（Python 版 `retime_lossless`。retimer の
    /// old・new を、そのまま受け取る）。
    ///
    /// 字幕ごとに、元の動画の秒を覚えておき、時刻は、いつも、そこから計算する。だから、カットに飲まれて消えた
    /// 字幕は、手動のカットを外すと戻り、短くなった字幕は、元の長さに戻る。消えた字幕は取っておく。元に戻す・
    /// やり直すの履歴は、時間軸が変わるので、捨てる。
    pub fn retime_lossless(&mut self, old: &TimeMap, new: &TimeMap, keep_cuts: bool) {
        if !keep_cuts {
            self.cuts.clear();
        }
        if self.orig_src.len() != self.orig.len() {
            self.orig_src = self
                .orig
                .iter()
                .map(|c| (old.edited_to_source(c.start, false), old.edited_to_source(c.end, true)))
                .collect();
        }
        let mut visible = Vec::new();
        let mut dropped = Vec::new();
        let all =
            std::mem::take(&mut self.items).into_iter().chain(std::mem::take(&mut self.dropped));
        for mut item in all {
            let c = &mut item.cue;
            let src = match item.src {
                Some(src) => src,
                None => {
                    item.len0 = c.end - c.start;
                    (old.edited_to_source(c.start, false), old.edited_to_source(c.end, true))
                }
            };
            item.src = Some(src);
            let s = round_to(new.source_to_edited(src.0), 3);
            let e = round_to(new.source_to_edited(src.1), 3);
            if survives_retime(item.len0, e - s) {
                c.start = s;
                c.end = e;
                visible.push(item);
            } else {
                dropped.push(item);
            }
        }
        // 戻ってきた字幕は、時刻の順に入れ直す（同じ時刻なら、前からの並びのまま）。
        visible.sort_by(|a, b| {
            a.cue.start.partial_cmp(&b.cue.start).unwrap_or(std::cmp::Ordering::Equal)
        });
        self.items = visible;
        self.dropped = dropped;
        self.orig = self
            .orig_src
            .iter()
            .zip(&self.orig)
            .map(|(&(a, b), o)| Cue {
                start: round_to(new.source_to_edited(a), 3),
                end: round_to(new.source_to_edited(b), 3),
                text: o.text.clone(),
                speaker: o.speaker,
            })
            .collect();
        self.clear_history();
    }

    /// すべての字幕の時刻を、start(秒) -> 秒 で付け直す（Python 版 `retime`。カットを反映して、時間軸が変わったとき）。
    /// 短くなりすぎた字幕は消える（戻らない。手動のカット・倍速には [`Self::retime_lossless`]）。カットの印は、
    /// keep_cuts でなければ空にする。end は、字幕の「終わり」の時刻に使う関数（None なら start と同じ）。
    /// 元に戻す・やり直すの履歴は捨てる。
    pub fn retime(
        &mut self,
        start: impl Fn(f64) -> f64,
        keep_cuts: bool,
        end: Option<&dyn Fn(f64) -> f64>,
    ) {
        let end_fn = |t: f64| end.map_or_else(|| start(t), |f| f(t));
        if !keep_cuts {
            self.cuts.clear();
        }
        self.dropped.clear();
        self.orig_src.clear();
        let mut kept = Vec::new();
        for mut item in std::mem::take(&mut self.items) {
            let old_length = item.cue.end - item.cue.start;
            item.cue.start = round_to(start(item.cue.start), 3);
            item.cue.end = round_to(end_fn(item.cue.end), 3);
            if survives_retime(old_length, item.cue.end - item.cue.start) {
                kept.push(item);
            }
        }
        self.items = kept;
        for c in &mut self.orig {
            c.start = round_to(start(c.start), 3);
            c.end = round_to(end_fn(c.end), 3);
        }
        self.clear_history();
    }

    fn join_next(&mut self, index: usize) {
        let b = self.items.remove(index + 1);
        let a = &mut self.items[index];
        a.cue.text = join_text(&a.cue.text, &b.cue.text);
        a.cue.end = b.cue.end;
        a.src = None; // 時刻が変わったので、元の動画の秒は、次に付け直すとき、決め直す
        let ids: BTreeSet<usize> = a.ids.iter().chain(&b.ids).copied().collect();
        a.ids = ids.into_iter().collect();
    }

    /// index と次の字幕を 1 件にする。最後の字幕・範囲外では何もしない（Python 版 `merge_next`）。
    pub fn merge_next(&mut self, index: i64) -> bool {
        if index < 0 || index >= self.items.len() as i64 - 1 {
            return false;
        }
        self.push(None);
        self.join_next(index as usize);
        self.last_key = None;
        true
    }

    /// 選んだ字幕のうち、番号が続いているものを、続きごとに 1 件にする（元に戻すは 1 回分）。続いているものが
    /// 無ければ false（Python 版 `merge_runs`）。
    pub fn merge_runs(&mut self, indices: &[i64]) -> bool {
        let n = self.items.len() as i64;
        let picked: BTreeSet<usize> =
            indices.iter().filter(|i| (0..n).contains(*i)).map(|&i| i as usize).collect();
        let mut runs: Vec<Vec<usize>> = Vec::new();
        for i in picked {
            match runs.last_mut() {
                Some(run) if *run.last().unwrap() + 1 == i => run.push(i),
                _ => runs.push(vec![i]),
            }
        }
        runs.retain(|r| r.len() > 1);
        if runs.is_empty() {
            return false;
        }
        self.push(None);
        for run in runs.iter().rev() {
            // うしろから結合すると、前の番号がずれない
            for _ in 1..run.len() {
                self.join_next(run[0]);
            }
        }
        self.last_key = None;
        true
    }

    /// 本文の offset 文字目（コードポイント。負なら末尾から、Python のスライスと同じ）で 2 件に分ける。時刻は
    /// 文字数に比例して配分する（Python 版 `split`）。
    pub fn split(&mut self, index: usize, offset: i64) -> bool {
        let item = &self.items[index];
        let chars: Vec<char> = item.cue.text.chars().collect();
        let len = chars.len() as i64;
        let k = if offset < 0 { (len + offset).max(0) } else { offset.min(len) } as usize;
        let head: String = chars[..k].iter().collect();
        let tail: String = chars[k..].iter().collect();
        let left = pystr::rstrip(&head);
        let right = tail.trim_start_matches(pystr::is_space);
        if left.is_empty() || right.is_empty() {
            return false;
        }
        let c = &item.cue;
        let left_len = left.chars().count();
        let total = left_len + right.chars().count();
        let t = round_to(c.start + (c.end - c.start) * left_len as f64 / total as f64, 3);
        if !(c.start < t && t < c.end) {
            return false;
        }
        let first = Item::new(
            Cue { start: c.start, end: t, text: left.to_string(), speaker: c.speaker },
            item.ids.clone(),
        );
        let second = Item::new(
            Cue { start: t, end: c.end, text: right.to_string(), speaker: c.speaker },
            item.ids.clone(),
        );
        self.push(None);
        self.items.splice(index..=index, [first, second]);
        self.last_key = None;
        true
    }
}

// ── export_state・from_state の行 ─────────────────────────────────────────────────────────

fn list(values: impl Iterator<Item = Value>) -> Value {
    Value::List(values.collect())
}

fn floats(values: &[f64]) -> Value {
    Value::List(values.iter().map(|&x| Value::Float(x)).collect())
}

fn speaker_value(speaker: Option<i64>) -> Value {
    speaker.map_or(Value::Null, |s| Value::Int(PyInt::from(s)))
}

/// [開始, 終了, 本文, 話者] か、ids を付けて [開始, 終了, 本文, 話者, [ids]]。
fn cue_row(c: &Cue, ids: Option<&[usize]>) -> Value {
    let mut row = vec![
        Value::Float(c.start),
        Value::Float(c.end),
        Value::Str(c.text.clone()),
        speaker_value(c.speaker),
    ];
    if let Some(ids) = ids {
        row.push(Value::List(ids.iter().map(|&i| Value::Int(PyInt::from(i))).collect()));
    }
    Value::List(row)
}

fn item_row(i: &Item) -> Value {
    cue_row(&i.cue, Some(&i.ids))
}

fn item_src(i: &Item) -> Value {
    i.src.map_or(Value::Null, |(a, b)| floats(&[a, b, i.len0]))
}

fn as_list(v: &Value) -> Option<&Vec<Value>> {
    match v {
        Value::List(l) => Some(l),
        _ => None,
    }
}

/// Python の `float(x)`（数と真偽だけ）。
fn number(v: &Value) -> Option<f64> {
    match v {
        Value::Float(f) => Some(*f),
        Value::Int(i) => i.to_f64(),
        Value::Bool(b) => Some(f64::from(u8::from(*b))),
        _ => None,
    }
}

fn parse_speaker(v: &Value) -> Option<Option<i64>> {
    match v {
        Value::Null => Some(None),
        Value::Int(i) => i.as_str().parse().ok().map(Some),
        _ => None,
    }
}

fn parse_cue(v: &Value) -> Option<Cue> {
    let [s, e, Value::Str(t), sp] = as_list(v)?.as_slice() else { return None };
    Some(Cue { start: number(s)?, end: number(e)?, text: t.clone(), speaker: parse_speaker(sp)? })
}

fn parse_pair(v: &Value) -> Option<(f64, f64)> {
    let [a, b] = as_list(v)?.as_slice() else { return None };
    Some((number(a)?, number(b)?))
}

/// Python 版 `_zip` と `_item`: srcs が rows と同じ長さのリストのときだけ、行ごとの位置の記録を使う。
/// 記録が空（null・空のリストなど、Python で偽）なら、記録なし。
fn zip_items(rows: &[Value], srcs: Option<&Value>) -> Option<Vec<Item>> {
    let srcs = srcs.and_then(as_list).filter(|s| s.len() == rows.len());
    rows.iter()
        .enumerate()
        .map(|(k, row)| {
            let [cue @ .., ids] = as_list(row)?.as_slice() else { return None };
            let cue = parse_cue(&Value::List(cue.to_vec()))?;
            let ids = as_list(ids)?
                .iter()
                .map(|i| match i {
                    Value::Int(i) => i.as_str().parse::<usize>().ok(),
                    _ => None,
                })
                .collect::<Option<Vec<usize>>>()?;
            let mut item = Item::new(cue, ids);
            if let Some(src) = srcs.map(|s| &s[k]).filter(|s| s.truthy()) {
                let [a, b, len0, ..] = as_list(src)?.as_slice() else { return None };
                item.src = Some((number(a)?, number(b)?));
                item.len0 = number(len0)?;
            }
            Some(item)
        })
        .collect()
}

// ── 書き出し ─────────────────────────────────────────────────────────────────────────────

/// [`render`] の設定（Python 版 `render` のキーワード引数と同じ名前・既定値）。
#[derive(Clone, Copy, Debug)]
pub struct RenderOptions<'a> {
    pub timestamps: bool,
    /// .srt の 1 行の全角文字数（0 なら折り返さない）。
    pub line_chars: i64,
    pub ui_lang: &'a str,
    /// .md の見出し（空なら "subtitles"）。
    pub title: &'a str,
    pub names: Option<&'a HashMap<i64, String>>,
    pub show_speakers: bool,
    pub reading: bool,
}

impl Default for RenderOptions<'_> {
    fn default() -> Self {
        Self {
            timestamps: true,
            line_chars: 0,
            ui_lang: "ja",
            title: "",
            names: None,
            show_speakers: true,
            reading: false,
        }
    }
}

/// 知らない形式（Python 版の `ValueError("unknown format: ...")`）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UnknownFormat(pub String);

impl fmt::Display for UnknownFormat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "unknown format: {}", self.0)
    }
}

impl std::error::Error for UnknownFormat {}

/// 字幕を txt / md / srt の文字列にする（Python 版 `render`。プレビューと保存で同じ関数を使う）。
/// 本文が空白だけの字幕は除く。
pub fn render(cues: &[Cue], fmt: &str, opts: &RenderOptions) -> Result<String, UnknownFormat> {
    let cues: Vec<Cue> =
        cues.iter().filter(|c| !pystr::strip(&c.text).is_empty()).cloned().collect();
    let speakers = opts.show_speakers && cues.iter().any(|c| c.speaker.is_some());
    let transcript = TranscriptOptions {
        timestamps: opts.timestamps,
        speakers,
        ui_lang: opts.ui_lang,
        names: opts.names,
        reading: opts.reading,
        ..TranscriptOptions::default()
    };
    match fmt {
        "srt" => Ok(format_srt(
            &cues,
            &SrtOptions {
                max_chars: opts.line_chars,
                speaker_labels: speakers,
                ui_lang: opts.ui_lang,
                names: opts.names,
                strip_punct: true,
                ..SrtOptions::default()
            },
        )),
        "md" => {
            let title = if opts.title.is_empty() { "subtitles" } else { opts.title };
            Ok(cues_to_md(&cues, title, &transcript))
        }
        "txt" => Ok(cues_to_txt(&cues, &transcript)),
        _ => Err(UnknownFormat(fmt.to_string())),
    }
}

/// Windows の `Path(path).name`（ドライブ・UNC の共有名・末尾の区切り・「.」の部分を除いた、最後の部分）。
fn path_name(path: &str) -> &str {
    let is_sep = |c: char| c == '/' || c == '\\';
    let mut rest = path;
    let b = rest.as_bytes();
    if b.len() >= 2 && b[1] == b':' && b[0].is_ascii_alphabetic() {
        rest = &rest[2..];
    } else if rest.starts_with(is_sep) && rest[1..].starts_with(is_sep) {
        // \\server\share は、ドライブ扱い
        let mut parts = rest.trim_start_matches(is_sep).splitn(3, is_sep);
        let (_server, _share) = (parts.next(), parts.next());
        rest = parts.next().unwrap_or("");
    }
    rest.split(is_sep).rfind(|p| !p.is_empty() && *p != ".").unwrap_or("")
}

/// 保存先の拡張子から形式を決める。知らない拡張子は srt（Python 版 `format_for_path`。パスは Windows の書き方）。
pub fn format_for_path(path: &str) -> &'static str {
    let name = path_name(path);
    let suffix = match name.rfind('.') {
        Some(i) if i > 0 && i < name.len() - 1 => &name[i + 1..],
        _ => "",
    };
    let ext = suffix.to_lowercase();
    FORMATS.into_iter().find(|f| *f == ext).unwrap_or("srt")
}
