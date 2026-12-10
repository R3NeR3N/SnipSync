//! 編集後の音を、書き出す前に聞くための再生（Python 版 `core/player.py`）。画面には依存しない。
//!
//! 流れ: カット後の音 + 区間 → [`EditedAudio`]（編集後の時刻 ⇔ 元の時刻の対応・カット点）
//!       → [`Player`]（再生・一時停止・速度・カット点へ移る）。
//!
//! 用語: 編集後の時刻 = カットと倍速を反映した、書き出し後のタイムラインの秒数（速度 1 倍で数える）。
//!       元の時刻 = 取り込んだ動画の秒数。
//!
//! 競合: 画面のスレッド・倍速の変換のスレッド・音声デバイスのスレッドが、同じ状態を触る。状態は 1 つのロックにまとめ、
//! 2 つの番号で、古いものを捨てる。
//! - `generation`: 読み込み・外す・速度の切り替えの依頼のたびに増える。変換し終わったとき番号が変わっていたら、
//!   その間に別のファイルへ替わったか、別の速度を頼まれたので、変換した音は使わない（古い音を混ぜない）。
//! - `stream_id`: ストリームを作る・閉じるたびに増える。閉じたストリームのコールバックが遅れて呼ばれても、無音を返し、
//!   位置も再生中の印も動かさない。

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Instant;

use snipsync_core::Chunk;
use snipsync_core::pyround::round_int;
pub use snipsync_core::timemap::Segment;
use snipsync_core::timemap::segments_from_chunks;

use crate::stretch::stretch;

/// 再生の音質。解析（VAD）に読んだ 16 kHz の音声を、そのまま使い回す（話し声には足りる）。
pub const PLAY_SR: u32 = 16000;
/// 選べる速さ。
pub const RATES: [f64; 12] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 12.0, 16.0];
/// カット点の直後（この秒数以内）で「前へ」を押したら、その 1 つ前へ戻る。
pub const PREV_CUT_GRACE: f64 = 0.6;

/// 再生を始められなかった。利用者に見せてよい原因が入っている。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayerError(pub String);

impl fmt::Display for PlayerError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for PlayerError {}

// ── 編集後の音 ──────────────────────────────────────────────────────────────────────────

/// カット後の音声（モノラル）と、編集後の時刻 ⇔ 元の時刻の対応、カット点。
#[derive(Debug)]
pub struct EditedAudio {
    samples: Arc<[f32]>,
    sr: u32,
    segments: Vec<Segment>,
    edited_starts: Vec<f64>,
    cut_points: Vec<f64>,
}

impl EditedAudio {
    pub fn new(samples: Vec<f32>, sr: u32, segments: Vec<Segment>) -> Self {
        let edited_starts = segments.iter().map(|s| s.edited_start).collect();
        // 実際に切った所・速度が変わる所だけ（切れ目なしで同じ速度が続く所は、カット点ではない）。
        let cut_points = segments
            .windows(2)
            .filter(|w| !(w[0].source_end == w[1].source_start && w[0].speed == w[1].speed))
            .map(|w| w[1].edited_start)
            .collect();
        Self { samples: samples.into(), sr, segments, edited_starts, cut_points }
    }

    /// カット後の音（`render_cut_audio` で chunks を元の音に当てた結果）と、その chunks から作る。
    /// Python 版の `EditedAudio.build` の、音を組み立てたあとの半分。
    pub fn from_rendered(samples: Vec<f32>, chunks: &[Chunk], tb: f64, sr: u32) -> Self {
        Self::new(samples, sr, segments_from_chunks(chunks, tb))
    }

    /// 元の音（sr・mono）に chunks を当てて作る。Python 版の `EditedAudio.build`。
    pub fn build(source: &[f32], chunks: &[Chunk], tb: f64, sr: u32) -> Self {
        Self::from_rendered(
            crate::audiocut::render_cut_audio(source, chunks, tb, sr),
            chunks,
            tb,
            sr,
        )
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    pub fn sr(&self) -> u32 {
        self.sr
    }

    pub fn segments(&self) -> &[Segment] {
        &self.segments
    }

    pub fn cut_points(&self) -> &[f64] {
        &self.cut_points
    }

    /// 編集後の長さ（秒）。音の長さから数える。
    pub fn duration(&self) -> f64 {
        self.samples.len() as f64 / f64::from(self.sr)
    }

    /// 編集後の時刻 → 元の時刻。
    pub fn edited_to_source(&self, t: f64) -> f64 {
        if self.segments.is_empty() {
            return 0.0;
        }
        let i = self.edited_starts.partition_point(|&s| s <= t).saturating_sub(1);
        let s = &self.segments[i];
        s.source_end.min(s.source_start + (t - s.edited_start).max(0.0) * s.speed)
    }

    /// 元の時刻 → 編集後の時刻。切られた所を指していたら、次に残る所の頭へ送る。
    pub fn source_to_edited(&self, t: f64) -> f64 {
        for s in &self.segments {
            if t < s.source_start {
                return s.edited_start;
            }
            if t < s.source_end {
                return s.edited_start + (t - s.source_start) / s.speed;
            }
        }
        self.duration()
    }
}

// ── 音声の出力（差し替えられる） ────────────────────────────────────────────────────────

/// 音声デバイスへ渡す音を書くコールバック。out（モノラル）を埋める。dac は、その先頭が鳴り始める時刻
/// （[`OutputStream::time`] と同じ時計の秒。分からなければ None）。false を返したら、末尾まで来た（もう呼ばなくてよい）。
pub type Callback = Box<dyn FnMut(&mut [f32], Option<f64>) -> bool + Send>;
/// ストリームが止まった（末尾まで鳴らした・装置が外れた）ときに、音声デバイスの側から呼ぶ。
pub type Finished = Box<dyn FnMut() + Send>;
/// ストリームを作る。引数は (サンプルレート, コールバック, 止まったときの知らせ)。
pub type StreamFactory = Box<
    dyn Fn(u32, Callback, Finished) -> Result<Box<dyn OutputStream>, PlayerError> + Send + Sync,
>;
/// 音程を変えずに速さを変える関数（音, サンプルレート, 倍率）。既定は [`stretch`]。
pub type Stretcher = Box<dyn Fn(&[f32], u32, f64) -> Vec<f32> + Send + Sync>;

/// 音声デバイスへのストリーム。止めて閉じるのは drop。
pub trait OutputStream: Send {
    fn start(&mut self) -> Result<(), PlayerError>;
    /// ストリームの時計（秒）。分からなければ None。
    fn time(&self) -> Option<f64>;
}

// ── 再生 ────────────────────────────────────────────────────────────────────────────────

struct State {
    audio: Option<Arc<EditedAudio>>,
    rate: f64,
    buf: Option<Arc<[f32]>>,       // 現在の速度に変換した音
    pos: usize,                    // buf 上の位置（サンプル）。デバイスへ渡した所まで
    cache: Vec<(f64, Arc<[f32]>)>, // 速度 → 変換済みの音（入れた順。同じ速度へ戻すとき再計算しない）
    playing: bool,
    block: Option<(usize, Option<f64>)>, // 最後に渡したブロックの (先頭のサンプル位置, デバイスで鳴り始める時刻)
    origin: usize,                       // 再生・移動を始めた位置（これより前は、見せない）
    reported: usize,                     // 見せた位置（戻らないようにする）
    generation: u64,
    stream_id: u64,
}

/// [`EditedAudio`] を鳴らす。どのスレッドからも呼べる。
///
/// 位置は、デバイスへ渡したサンプル数を土台にする。ただし、デバイスへは、数十〜百数十ミリ秒ぶんを、まとめて先に渡すので、
/// そのまま見せると、(1) その単位で階段状に進み、(2) 実際に聞こえている音より先へ進んで見える。
/// そこで、デバイスの時計（コールバックで渡される、各ブロックの鳴り始める時刻と、いまのストリームの時刻）から、
/// いま聞こえている位置を、サンプル単位でなめらかに推定する（時計が使えないときは、渡した数のまま）。
pub struct Player {
    factory: StreamFactory,
    stretcher: Stretcher,
    shared: Arc<Mutex<State>>,
    stream: Mutex<Option<Box<dyn OutputStream>>>,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    // 音声デバイスのスレッドで落ちても、状態はいつも整った形で書いているので、そのまま使い続ける
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Python の `min(n, max(0, int(round(x))))`。
fn clamp_round(x: f64, n: usize) -> usize {
    (round_int(x).max(0) as usize).min(n)
}

fn remember(cache: &mut Vec<(f64, Arc<[f32]>)>, rate: f64, buf: Arc<[f32]>) {
    // 1.0 以外は直近だけ残す
    if !cache.iter().any(|(r, _)| *r == rate)
        && cache.len() > 3
        && let Some(i) = cache.iter().position(|(r, _)| *r != 1.0)
    {
        cache.remove(i);
    }
    match cache.iter_mut().find(|(r, _)| *r == rate) {
        Some(entry) => entry.1 = buf,
        None => cache.push((rate, buf)),
    }
}

impl Player {
    /// stream_factory でストリームを作る。音声デバイスで鳴らすなら [`cpal_stream_factory`]。
    pub fn new(stream_factory: StreamFactory) -> Self {
        Self::with_stretcher(stream_factory, Box::new(stretch))
    }

    /// 倍速の変換も差し替える（テスト用）。
    pub fn with_stretcher(stream_factory: StreamFactory, stretcher: Stretcher) -> Self {
        let state = State {
            audio: None,
            rate: 1.0,
            buf: None,
            pos: 0,
            cache: Vec::new(),
            playing: false,
            block: None,
            origin: 0,
            reported: 0,
            generation: 0,
            stream_id: 0,
        };
        Self {
            factory: stream_factory,
            stretcher,
            shared: Arc::new(Mutex::new(state)),
            stream: Mutex::new(None),
        }
    }

    fn state(&self) -> MutexGuard<'_, State> {
        lock(&self.shared)
    }

    // ── 読み込み ──
    pub fn loaded(&self) -> bool {
        self.state().audio.is_some()
    }

    pub fn audio(&self) -> Option<Arc<EditedAudio>> {
        self.state().audio.clone()
    }

    pub fn rate(&self) -> f64 {
        self.state().rate
    }

    pub fn playing(&self) -> bool {
        self.state().playing
    }

    /// 変換済みの音を持っている速度（入れた順）。
    pub fn cached_rates(&self) -> Vec<f64> {
        self.state().cache.iter().map(|(r, _)| *r).collect()
    }

    pub fn load(&self, audio: Arc<EditedAudio>, rate: f64) {
        self.close();
        let base = Arc::clone(&audio.samples);
        let buf: Arc<[f32]> = if rate == 1.0 {
            Arc::clone(&base)
        } else {
            (self.stretcher)(audio.samples(), audio.sr, rate).into() // 重い処理は、ロックの外で
        };
        let mut st = self.state();
        st.generation += 1;
        st.audio = Some(audio);
        st.rate = rate;
        st.cache = vec![(1.0, base)];
        remember(&mut st.cache, rate, Arc::clone(&buf));
        st.buf = Some(buf);
        st.pos = 0;
        st.origin = 0;
        st.reported = 0;
        st.block = None;
    }

    pub fn unload(&self) {
        self.close();
        let mut st = self.state();
        st.generation += 1;
        st.audio = None;
        st.buf = None;
        st.cache.clear();
        st.pos = 0;
        st.origin = 0;
        st.reported = 0;
        st.block = None;
    }

    // ── 位置 ──
    fn stream_time(&self) -> Option<f64> {
        lock(&self.stream).as_ref().and_then(|s| s.time())
    }

    /// 編集後の時刻（速度 1 倍で数えた秒）。
    pub fn position(&self) -> f64 {
        let now = self.stream_time();
        let mut st = self.state();
        let Some(audio) = st.audio.clone() else { return 0.0 };
        let audible = audible(&mut st, now, audio.sr);
        (audible as f64 / f64::from(audio.sr) * st.rate).min(audio.duration())
    }

    /// 元の時刻。
    pub fn source_position(&self) -> f64 {
        match self.audio() {
            Some(audio) => audio.edited_to_source(self.position()),
            None => 0.0,
        }
    }

    pub fn at_end(&self) -> bool {
        let st = self.state();
        st.audio.is_some() && st.buf.as_ref().is_some_and(|b| st.pos >= b.len())
    }

    pub fn seek(&self, edited_sec: f64) {
        let mut st = self.state();
        let Some(sr) = st.audio.as_ref().map(|a| f64::from(a.sr)) else { return };
        let n = st.buf.as_ref().map_or(0, |b| b.len());
        st.pos = clamp_round(edited_sec / st.rate * sr, n);
        st.origin = st.pos; // 先に渡してある音は、聞こえ終わるが、位置は、すぐ、ここへ
        st.reported = st.pos;
    }

    pub fn seek_source(&self, source_sec: f64) {
        if let Some(audio) = self.audio() {
            self.seek(audio.source_to_edited(source_sec));
        }
    }

    /// 次のカット点へ。無ければ末尾（再生は止まる）。移動先の編集後の時刻を返す。
    pub fn next_cut(&self) -> Option<f64> {
        let audio = self.audio()?;
        let pos = self.position();
        let target =
            audio.cut_points.iter().copied().find(|&t| t > pos + 0.05).unwrap_or(audio.duration());
        self.seek(target);
        Some(target)
    }

    /// 前のカット点へ。カット点の直後なら、その 1 つ前へ。無ければ先頭。
    pub fn prev_cut(&self) -> Option<f64> {
        let audio = self.audio()?;
        let pos = self.position();
        let target = audio
            .cut_points
            .iter()
            .rev()
            .copied()
            .find(|&t| t < pos - PREV_CUT_GRACE)
            .unwrap_or(0.0);
        self.seek(target);
        Some(target)
    }

    // ── 速度 ──
    /// 再生中でも切り替えられる。位置は、切り替えた瞬間の編集後の時刻に合わせ直す。
    /// 変換している間に、別のファイルへ替わった・外された・別の速度を頼まれたら、変換した音は捨てて false を返す。
    pub fn set_rate(&self, rate: f64) -> bool {
        let (audio, generation, cached) = {
            let mut st = self.state();
            st.generation += 1;
            let audio = match st.audio.clone() {
                Some(audio) if rate != st.rate => audio,
                _ => {
                    st.rate = rate;
                    return true;
                }
            };
            let cached = st.cache.iter().find(|(r, _)| *r == rate).map(|(_, b)| Arc::clone(b));
            (audio, st.generation, cached)
        };
        // 重い処理は、ロックの外で（この間も再生は進む）
        let buf =
            cached.unwrap_or_else(|| (self.stretcher)(audio.samples(), audio.sr, rate).into());
        let mut st = self.state();
        if st.generation != generation {
            return false;
        }
        let sr = f64::from(audio.sr);
        remember(&mut st.cache, rate, Arc::clone(&buf));
        let edited = st.pos as f64 / sr * st.rate;
        st.rate = rate;
        st.pos = clamp_round(edited / rate * sr, buf.len());
        st.buf = Some(buf);
        st.origin = st.pos;
        st.reported = st.pos;
        true
    }

    // ── 再生・停止 ──
    pub fn play(&self) -> Result<(), PlayerError> {
        let Some(audio) = self.audio() else { return Ok(()) };
        if self.playing() {
            return Ok(());
        }
        self.drop_stream(); // 末尾で止まったまま残っているストリームがあれば閉じる
        let id = {
            let mut st = self.state();
            if st.buf.as_ref().is_none_or(|b| st.pos >= b.len()) {
                st.pos = 0;
            }
            st.origin = st.pos;
            st.reported = st.pos;
            st.block = None;
            st.stream_id += 1;
            st.stream_id
        };
        let stream = (self.factory)(
            audio.sr,
            make_callback(Arc::clone(&self.shared), id),
            make_finished(Arc::clone(&self.shared), id),
        )?;
        let mut slot = lock(&self.stream);
        let stream = slot.insert(stream);
        self.state().playing = true;
        let started = stream.start();
        drop(slot);
        if let Err(e) = started {
            self.state().playing = false;
            self.drop_stream();
            return Err(e);
        }
        Ok(())
    }

    pub fn pause(&self) {
        self.state().playing = false;
        self.drop_stream();
    }

    pub fn toggle(&self) -> Result<(), PlayerError> {
        if self.playing() {
            self.pause();
            Ok(())
        } else {
            self.play()
        }
    }

    pub fn close(&self) {
        self.pause();
    }

    fn drop_stream(&self) {
        let stream = lock(&self.stream).take();
        self.state().stream_id += 1; // 閉じる前に、そのストリームのコールバックを無効にする
        drop(stream); // 音声デバイスのスレッドの終わりを待つことがあるので、状態のロックの外で
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.close();
    }
}

/// いま聞こえている位置（buf 上のサンプル）。再生中は、デバイスの時計から推定し、渡した位置を超えず、戻らない。
fn audible(st: &mut State, now: Option<f64>, sr: u32) -> usize {
    let pos = st.pos;
    let (true, Some((a, Some(dac))), Some(now)) = (st.playing, st.block, now) else { return pos };
    let est = a as i64 + round_int((now - dac) * f64::from(sr));
    let est = est.max(st.origin as i64).max(st.reported as i64).min(pos as i64) as usize;
    st.reported = est;
    est
}

fn make_callback(shared: Arc<Mutex<State>>, id: u64) -> Callback {
    Box::new(move |out: &mut [f32], dac: Option<f64>| {
        let mut guard = lock(&shared);
        let st = &mut *guard;
        let buf = match st.buf.as_deref() {
            Some(buf) if st.stream_id == id => buf,
            _ => {
                out.fill(0.0); // 閉じたストリーム・外した音: 何も進めない
                return false;
            }
        };
        let a = st.pos.min(buf.len());
        let b = (a + out.len()).min(buf.len());
        let n = b - a;
        out[..n].copy_from_slice(&buf[a..b]);
        out[n..].fill(0.0);
        let end = b >= buf.len();
        st.pos = b;
        st.block = Some((a, dac));
        if end {
            st.playing = false;
            return false; // 末尾まで来た: ストリームを止める
        }
        true
    })
}

fn make_finished(shared: Arc<Mutex<State>>, id: u64) -> Finished {
    // 音声デバイスのスレッドから呼ばれる。ここでストリームは閉じず、画面側の定期確認（playing が false）に任せる。
    Box::new(move || {
        let mut st = lock(&shared);
        if st.stream_id == id {
            st.playing = false;
        }
    })
}

// ── cpal（WASAPI）で鳴らす ──────────────────────────────────────────────────────────────

/// 音声の出力先（既定の装置）があるか。
pub fn output_available() -> bool {
    use cpal::traits::HostTrait;
    cpal::default_host().default_output_device().is_some()
}

/// 既定の出力装置へ、モノラル・float で鳴らすストリームを作る。サンプルレートの変換は WASAPI に任せる。
pub fn cpal_stream_factory() -> StreamFactory {
    Box::new(open_cpal)
}

struct CpalStream {
    stream: cpal::Stream,
    base: Instant,
}

impl OutputStream for CpalStream {
    fn start(&mut self) -> Result<(), PlayerError> {
        use cpal::traits::StreamTrait;
        self.stream.play().map_err(|e| PlayerError(e.to_string()))
    }

    fn time(&self) -> Option<f64> {
        Some(self.base.elapsed().as_secs_f64())
    }
}

fn open_cpal(
    sr: u32,
    mut callback: Callback,
    finished: Finished,
) -> Result<Box<dyn OutputStream>, PlayerError> {
    use cpal::traits::{DeviceTrait, HostTrait};
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| PlayerError("no default output device".into()))?;
    let config =
        cpal::StreamConfig { channels: 1, sample_rate: sr, buffer_size: cpal::BufferSize::Default };
    // cpal の時刻（StreamInstant）は、コールバックの中でしか読めない。そこで、ストリームを作った瞬間からの経過時間を時計にし、
    // 各ブロックの鳴り始める時刻は「コールバックが呼ばれた時刻 + (再生予定 - 呼ばれた時刻)」で、同じ時計に置き直す。
    let base = Instant::now();
    let finished = Arc::new(Mutex::new(finished));
    let finished_on_error = Arc::clone(&finished);
    let mut ended = false;
    let data = move |out: &mut [f32], info: &cpal::OutputCallbackInfo| {
        if ended {
            out.fill(0.0);
            return;
        }
        let ts = info.timestamp();
        let dac = ts
            .playback
            .checked_duration_since(ts.callback)
            .map(|ahead| (base.elapsed() + ahead).as_secs_f64());
        if !callback(out, dac) {
            ended = true;
            (lock(&finished))();
        }
    };
    let error = move |e: cpal::Error| {
        // 装置が外れた等で、もう鳴らない。音切れ（Xrun）や出力先の切り替えは、鳴り続けるので知らせない
        if matches!(
            e.kind(),
            cpal::ErrorKind::DeviceNotAvailable
                | cpal::ErrorKind::StreamInvalidated
                | cpal::ErrorKind::HostUnavailable
        ) {
            (lock(&finished_on_error))();
        }
    };
    let stream = device
        .build_output_stream(config, data, error, None)
        .map_err(|e| PlayerError(e.to_string()))?;
    Ok(Box::new(CpalStream { stream, base }))
}
