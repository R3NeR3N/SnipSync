//! テスト用の偽の音声デバイス（Python 版 tests/test_player.py の FakeStream・ClockStream）。

#![allow(dead_code)] // テストのファイルごとに、使う部分が違う

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use snipsync_media::player::{Callback, Finished, OutputStream, PlayerError, StreamFactory};

/// 偽のストリームの中身。テストから、音声デバイスの代わりにコールバックを呼ぶ（pull）。
pub struct Fake {
    pub sr: u32,
    callback: Mutex<Callback>,
    finished: Mutex<Finished>,
    /// 時計。None なら、時計の分からないデバイス。
    pub clock: Mutex<Option<f64>>,
    pub started: AtomicBool,
    pub closed: AtomicBool,
}

impl Fake {
    /// frames 個ぶんの音を受け取る。dac は、その先頭が鳴り始める時刻。
    pub fn pull(&self, frames: usize, dac: Option<f64>) -> (Vec<f32>, bool) {
        let mut out = vec![0.0f32; frames];
        let more = (self.callback.lock().unwrap())(&mut out, dac);
        (out, more)
    }

    pub fn finish(&self) {
        (self.finished.lock().unwrap())();
    }

    pub fn set_clock(&self, t: f64) {
        *self.clock.lock().unwrap() = Some(t);
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn is_started(&self) -> bool {
        self.started.load(Ordering::SeqCst)
    }
}

struct FakeStream {
    inner: Arc<Fake>,
    fail_start: bool,
}

impl OutputStream for FakeStream {
    fn start(&mut self) -> Result<(), PlayerError> {
        if self.fail_start {
            return Err(PlayerError("device busy".into()));
        }
        self.inner.started.store(true, Ordering::SeqCst);
        Ok(())
    }

    fn time(&self) -> Option<f64> {
        *self.inner.clock.lock().unwrap()
    }
}

impl Drop for FakeStream {
    fn drop(&mut self) {
        self.inner.closed.store(true, Ordering::SeqCst);
    }
}

pub type Streams = Arc<Mutex<Vec<Arc<Fake>>>>;

/// 作ったストリームを streams に並べる factory。clock が Some なら、その時刻の時計つき。
pub fn factory(streams: &Streams, clock: Option<f64>, fail_start: bool) -> StreamFactory {
    let streams = Arc::clone(streams);
    Box::new(move |sr, callback, finished| {
        let inner = Arc::new(Fake {
            sr,
            callback: Mutex::new(callback),
            finished: Mutex::new(finished),
            clock: Mutex::new(clock),
            started: AtomicBool::new(false),
            closed: AtomicBool::new(false),
        });
        streams.lock().unwrap().push(Arc::clone(&inner));
        Ok(Box::new(FakeStream { inner, fail_start }) as Box<dyn OutputStream>)
    })
}

pub fn last(streams: &Streams) -> Arc<Fake> {
    Arc::clone(streams.lock().unwrap().last().expect("ストリームがある"))
}

pub fn count(streams: &Streams) -> usize {
    streams.lock().unwrap().len()
}

/// FFmpeg が使えないときの stretch（Python 版で atempo の作成に失敗させたときと同じ）。
pub fn plain_stretch(samples: &[f32], _sr: u32, rate: f64) -> Vec<f32> {
    if (rate - 1.0).abs() < 1e-6 || samples.is_empty() {
        return samples.to_vec();
    }
    snipsync_media::stretch::stretch_linear(samples, rate)
}
