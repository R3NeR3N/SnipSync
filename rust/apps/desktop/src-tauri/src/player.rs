//! 編集後の音を聞く（Python 版 `gui/playback.py` の、音を鳴らす側）。音の中身は snipsync-media の [`Player`]。
//!
//! 画面の側（`src/state/playback.ts`）が、キー（Space・J・K・L・↑↓）の意味と、速さの切り替えをまとめる所を持ち、
//! ここは、読み込み・再生・位置の問い合わせだけを受ける。重い処理（音の読み込み・倍速の変換・装置を開く）は、
//! 画面のスレッドを止めないよう、別のスレッドで行う。

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use serde::{Deserialize, Serialize};
use snipsync_core::Chunk;
use snipsync_media::decode::{self, SAMPLE_RATE};
use snipsync_media::player::{EditedAudio, PLAY_SR, Player, cpal_stream_factory, output_available};
use tauri::{AppHandle, Manager, State};

use crate::commands::Samples;
use crate::review::ChunkRow;

/// 再生する音（1 つ）。音声の出力先が無ければ player は None（画面は「再生できません」を出す）。
pub struct Playback {
    player: Option<Player>,
    /// 読み込みの番号。読み込みの間に、別の読み込み・外す操作が来たら、古い方は捨てる。
    seq: AtomicU64,
}

impl Default for Playback {
    fn default() -> Self {
        Self::new(output_available().then(|| Player::new(cpal_stream_factory())))
    }
}

/// 画面へ返す、いまの再生の状態。
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlayerStatus {
    /// 音声の出力先がある。
    pub available: bool,
    pub loaded: bool,
    pub playing: bool,
    pub rate: f64,
    /// 編集後の時刻（秒）。
    pub position: f64,
    /// 元の動画の時刻（秒）。
    pub source_position: f64,
    /// 編集後の長さ（秒）。
    pub duration: f64,
}

/// 再生の操作（Python 版 `PlaybackController` の、音を鳴らす側の関数）。
#[derive(Clone, Copy, Debug, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum PlayerAction {
    Toggle,
    Play,
    Pause,
    NextCut,
    PrevCut,
    /// 編集後の時刻へ（再生は始めない）。
    Seek {
        sec: f64,
    },
    /// 元の時刻へ（再生は始めない。波形を押したとき）。
    SeekSource {
        sec: f64,
    },
    /// 元の時刻から再生（字幕の時刻を押したとき）。
    PlaySource {
        sec: f64,
    },
    /// 編集後の時刻から再生（字幕の時刻と元の動画の対応が無いとき）。
    PlayEdited {
        sec: f64,
    },
}

impl Playback {
    pub fn new(player: Option<Player>) -> Self {
        Self { player, seq: AtomicU64::new(0) }
    }

    pub fn status(&self) -> PlayerStatus {
        let Some(p) = &self.player else { return PlayerStatus::default() };
        let audio = p.audio();
        PlayerStatus {
            available: true,
            loaded: audio.is_some(),
            playing: p.playing(),
            rate: p.rate(),
            position: p.position(),
            source_position: p.source_position(),
            duration: audio.map_or(0.0, |a| a.duration()),
        }
    }

    /// 読み込みを始める番号（前の読み込みを無効にする）。
    pub fn begin(&self) -> u64 {
        self.seq.fetch_add(1, Ordering::SeqCst) + 1
    }

    /// 元の音（16 kHz・mono）と区間から、編集後の音を組み立てて読み込む。途中で別の読み込みが始まっていたら false。
    pub fn load(
        &self,
        seq: u64,
        samples: &[f32],
        chunks: &[Chunk],
        tb: f64,
        rate: f64,
    ) -> Result<bool, String> {
        let player = self.player.as_ref().ok_or("no audio output")?;
        if chunks.is_empty() || tb <= 0.0 {
            return Err("no timeline".into());
        }
        let audio = Arc::new(EditedAudio::build(samples, chunks, tb, PLAY_SR));
        if self.seq.load(Ordering::SeqCst) != seq {
            return Ok(false);
        }
        player.load(audio, rate);
        if self.seq.load(Ordering::SeqCst) != seq {
            player.unload(); // 読み込みの間に、外された・別のものを頼まれた
            return Ok(false);
        }
        Ok(true)
    }

    pub fn unload(&self) {
        self.begin();
        if let Some(p) = &self.player {
            p.unload();
        }
    }

    pub fn act(&self, action: PlayerAction) -> Result<(), String> {
        let Some(p) = &self.player else { return Err("no audio output".into()) };
        let err = |e: snipsync_media::player::PlayerError| e.to_string();
        match action {
            PlayerAction::Toggle => p.toggle().map_err(err)?,
            PlayerAction::Play => p.play().map_err(err)?,
            PlayerAction::Pause => p.pause(),
            PlayerAction::NextCut => {
                p.next_cut();
            }
            PlayerAction::PrevCut => {
                p.prev_cut();
            }
            PlayerAction::Seek { sec } => p.seek(sec),
            PlayerAction::SeekSource { sec } => p.seek_source(sec),
            PlayerAction::PlaySource { sec } => {
                p.seek_source(sec);
                p.play().map_err(err)?;
            }
            PlayerAction::PlayEdited { sec } => {
                p.seek(sec);
                p.play().map_err(err)?;
            }
        }
        Ok(())
    }

    /// 速さを変える（重い）。変換の間に別の速さ・読み込みを頼まれたら false。
    pub fn set_rate(&self, rate: f64) -> bool {
        self.player.as_ref().is_some_and(|p| p.set_rate(rate))
    }
}

// ── コマンド ─────────────────────────────────────────────────────────────────────────────

/// 再生の状態（画面は、再生中、約 60 回/秒 これを聞いて、再生位置を動かす）。
#[tauri::command]
pub fn player_status(playback: State<'_, Playback>) -> PlayerStatus {
    playback.status()
}

/// 動画の音を読み込み（波形の読み込みと同じ音を使い回す）、区間 chunks（フレーム, tb = フレームレート）で
/// 編集後の音を組み立てる。速さ rate で鳴らす準備をする。別の読み込みに追い越されたら false。
#[tauri::command]
pub async fn player_load(
    app: AppHandle,
    path: String,
    chunks: Vec<ChunkRow>,
    tb: f64,
    rate: f64,
) -> Result<bool, String> {
    let seq = app.state::<Playback>().begin();
    tauri::async_runtime::spawn_blocking(move || {
        let p = PathBuf::from(&path);
        let samples = app.state::<Samples>();
        let audio = match samples.get(&p) {
            Some(s) => s,
            None => {
                let cancel = samples.start();
                let decoded = Arc::new(
                    decode::decode_mix(&p, SAMPLE_RATE, &cancel).map_err(|e| e.to_string())?,
                );
                samples.put(p, Arc::clone(&decoded));
                decoded
            }
        };
        let chunks: Vec<Chunk> =
            chunks.into_iter().map(|(s, e, sp)| Chunk::new(s, e, sp)).collect();
        app.state::<Playback>().load(seq, &audio, &chunks, tb, rate)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn player_unload(playback: State<'_, Playback>) {
    playback.unload();
}

/// 再生・一時停止・移動。装置を開くのに時間がかかることがあるので、別のスレッドで。
#[tauri::command]
pub async fn player_act(app: AppHandle, action: PlayerAction) -> Result<PlayerStatus, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let pb = app.state::<Playback>();
        pb.act(action)?;
        Ok(pb.status())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 速さを変える（音程を変えずに伸び縮みさせるので、長い音声では数秒かかる）。追い越されたら false。
#[tauri::command]
pub async fn player_set_rate(app: AppHandle, rate: f64) -> Result<bool, String> {
    tauri::async_runtime::spawn_blocking(move || app.state::<Playback>().set_rate(rate))
        .await
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use snipsync_media::player::{Callback, Finished, OutputStream, PlayerError, StreamFactory};

    use super::*;

    /// 装置の代わり。start で、コールバックを 1 回だけ呼ぶ（その分だけ位置が進む）。
    struct Fake(Option<Callback>);

    impl OutputStream for Fake {
        fn start(&mut self) -> Result<(), PlayerError> {
            let mut buf = vec![0.0; 1600]; // 0.1 秒
            if let Some(cb) = self.0.as_mut() {
                cb(&mut buf, None);
            }
            Ok(())
        }
        fn time(&self) -> Option<f64> {
            None
        }
    }

    fn fake_factory(opened: Arc<Mutex<usize>>) -> StreamFactory {
        Box::new(move |_sr, cb: Callback, _fin: Finished| {
            *opened.lock().unwrap() += 1;
            Ok(Box::new(Fake(Some(cb))) as Box<dyn OutputStream>)
        })
    }

    fn playback() -> (Playback, Arc<Mutex<usize>>) {
        let opened = Arc::new(Mutex::new(0));
        let player = Player::with_stretcher(
            fake_factory(Arc::clone(&opened)),
            Box::new(|s, _sr, _r| s.to_vec()),
        );
        (Playback::new(Some(player)), opened)
    }

    /// 10 秒の音。区間: 0〜2 秒を残す・2〜4 秒をカット・4〜10 秒を残す（tb = 10 フレーム/秒）。
    fn chunks() -> Vec<Chunk> {
        vec![Chunk::new(0, 20, 1.0), Chunk::new(20, 40, 99999.0), Chunk::new(40, 100, 1.0)]
    }

    #[test]
    fn load_play_and_seek_follow_the_edited_timeline() {
        let (pb, opened) = playback();
        let samples = vec![0.1_f32; 16000 * 10];
        let seq = pb.begin();
        assert_eq!(pb.load(seq, &samples, &chunks(), 10.0, 1.0), Ok(true));
        let st = pb.status();
        assert!(st.loaded && !st.playing);
        assert!((st.duration - 8.0).abs() < 1e-6, "カットの 2 秒を除いた長さ: {}", st.duration);
        // 元の 5 秒 = 編集後の 3 秒
        pb.act(PlayerAction::SeekSource { sec: 5.0 }).unwrap();
        assert!((pb.status().position - 3.0).abs() < 1e-3);
        pb.act(PlayerAction::Play).unwrap();
        let st = pb.status();
        assert!(st.playing);
        assert_eq!(*opened.lock().unwrap(), 1);
        assert!(st.position > 3.0, "装置へ渡した分だけ進む: {}", st.position);
        assert!((st.source_position - (st.position + 2.0)).abs() < 1e-3);
        pb.act(PlayerAction::Pause).unwrap();
        assert!(!pb.status().playing);
        // 次のカット点（編集後 2 秒）は後ろにあるので、末尾へ
        pb.act(PlayerAction::PrevCut).unwrap();
        assert!((pb.status().position - 2.0).abs() < 1e-3, "{}", pb.status().position);
    }

    #[test]
    fn an_older_load_is_dropped_when_a_newer_one_started() {
        let (pb, _) = playback();
        let samples = vec![0.0_f32; 16000];
        let old = pb.begin();
        let _new = pb.begin();
        assert_eq!(pb.load(old, &samples, &[Chunk::new(0, 10, 1.0)], 10.0, 1.0), Ok(false));
        assert!(!pb.status().loaded);
    }

    #[test]
    fn without_an_output_device_every_action_reports_it() {
        let pb = Playback::new(None);
        assert_eq!(pb.status(), PlayerStatus::default());
        assert!(pb.act(PlayerAction::Toggle).is_err());
        assert!(pb.load(pb.begin(), &[0.0], &[Chunk::new(0, 1, 1.0)], 1.0, 1.0).is_err());
        assert!(!pb.set_rate(2.0));
    }
}
