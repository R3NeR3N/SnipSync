//! 再生のふるまい（Python 版 tests/test_player.py の移植と、Rust 版で足した競合のテスト）。
//! 音の出力は偽のストリーム（tests/common）に差し替え、音声装置なしで走る。

mod common;

use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;

use snipsync_core::Chunk;
use snipsync_media::player::{
    EditedAudio, PREV_CUT_GRACE, Player, PlayerError, RATES, cpal_stream_factory, output_available,
};
use snipsync_media::stretch::{MAX_TEMPO, stretch, tempo_stages};

const SR: u32 = 1000;
const TB: f64 = 10.0;

/// 10 秒の元音声。0–2s 残す / 2–5s 削除 / 5–8s 残す / 8–10s は 2 倍速。
fn chunks() -> Vec<Chunk> {
    vec![
        Chunk::new(0, 20, 1.0),
        Chunk::new(20, 50, 99999.0),
        Chunk::new(50, 80, 1.0),
        Chunk::new(80, 100, 2.0),
    ]
}

/// カット後の音（6 秒）。値は、元の音での位置が分かる傾斜（render_cut_audio と同じ組み立て方を、手で書いた）。
fn make_audio_with(value: impl Fn(usize) -> f32) -> Arc<EditedAudio> {
    let n = 10 * SR as usize;
    let src: Vec<f32> = (0..n).map(&value).collect();
    let mut cut: Vec<f32> = src[0..2000].to_vec();
    cut.extend_from_slice(&src[5000..8000]);
    cut.extend(src[8000..10000].iter().step_by(2)); // 2 倍速（中身は、このテストでは問わない）
    Arc::new(EditedAudio::from_rendered(cut, &chunks(), TB, SR))
}

fn make_audio() -> Arc<EditedAudio> {
    make_audio_with(|i| i as f32 / 10_000.0)
}

fn new_player(clock: Option<f64>) -> (Player, common::Streams) {
    let streams: common::Streams = Arc::new(Mutex::new(Vec::new()));
    let p = Player::new(common::factory(&streams, clock, false));
    p.load(make_audio(), 1.0);
    (p, streams)
}

fn approx(a: f64, b: f64, tol: f64) -> bool {
    (a - b).abs() <= tol
}

// ── 編集後の音 ──
#[test]
fn edited_audio_length_and_segments() {
    let a = make_audio();
    assert!(approx(a.duration(), 6.0, 1e-9)); // 2 + 3 + 1（8–10s は 2 倍速で 1 秒）
    let s: Vec<_> = a.segments().iter().map(|s| (s.edited_start, s.edited_end, s.speed)).collect();
    assert_eq!(s, [(0.0, 2.0, 1.0), (2.0, 5.0, 1.0), (5.0, 6.0, 2.0)]);
}

/// build は、元の音に chunks を当てる（render_cut_audio）。等速の区間は、元の音がそのまま並ぶ。
#[test]
fn build_renders_the_cut_audio_from_the_source() {
    let src: Vec<f32> = (0..10 * SR as usize).map(|i| i as f32 / 10_000.0).collect();
    let built = EditedAudio::build(&src, &chunks(), TB, SR);
    let hand = make_audio();
    assert_eq!(built.segments(), hand.segments());
    assert_eq!(built.samples().len(), hand.samples().len());
    assert_eq!(built.samples()[..5000], hand.samples()[..5000]);
}

#[test]
fn cut_points_are_real_cuts_and_speed_changes_only() {
    assert_eq!(make_audio().cut_points(), [2.0, 5.0]);
    let joined = [Chunk::new(0, 20, 1.0), Chunk::new(20, 50, 1.0)]; // 切れ目なしで続く 2 区間は、カット点ではない
    assert!(EditedAudio::from_rendered(vec![0.0; 5000], &joined, TB, SR).cut_points().is_empty());
}

#[test]
fn time_mapping_both_ways() {
    let a = make_audio();
    assert!(approx(a.edited_to_source(1.0), 1.0, 1e-9));
    assert!(approx(a.edited_to_source(3.0), 6.0, 1e-9)); // 削除（2–5s）を飛ばした分だけ、元の時刻が進む
    assert!(approx(a.edited_to_source(5.5), 9.0, 1e-9)); // 倍速区間は、編集後 0.5 秒で元の 1 秒
    assert!(approx(a.edited_to_source(99.0), 10.0, 1e-9));
    assert!(approx(a.source_to_edited(6.0), 3.0, 1e-9));
    assert!(approx(a.source_to_edited(3.0), 2.0, 1e-9)); // 削除された所を指したら、次に残る所の頭
    assert!(approx(a.source_to_edited(9.0), 5.5, 1e-9));
    assert!(approx(a.source_to_edited(11.0), 6.0, 1e-9));
}

#[test]
fn stretch_changes_length_by_the_rate() {
    let sr = SR * 24;
    let x: Vec<f32> = (0..sr * 4)
        .map(|i| {
            (0.3 * (2.0 * std::f64::consts::PI * 440.0 * f64::from(i) / f64::from(sr)).sin()) as f32
        })
        .collect();
    for rate in [0.5, 1.5, 2.0, 3.0, 4.0] {
        let y = stretch(&x, sr, rate);
        let want = x.len() as f64 / rate;
        assert!(approx(y.len() as f64, want, want * 0.03), "rate={rate}: {}", y.len());
    }
    // 速いと、atempo の出力の長さは、音の長さによらず、編集後の時刻で最大 0.3 秒ほど、1/rate からずれる
    // （Python 版も同じ。2026-12-10 に 1・10・60 秒の音で実測）。割合では見ず、秒で見る。
    for rate in [8.0, 12.0, 16.0] {
        let y = stretch(&x, sr, rate);
        let off = (y.len() as f64 - x.len() as f64 / rate).abs() / f64::from(sr) * rate;
        assert!(off <= 0.35, "rate={rate}: {} サンプル（{off} 秒ずれた）", y.len());
    }
    assert_eq!(stretch(&x, sr, 1.0), x);
}

#[test]
fn tempo_is_split_into_stages_of_at_most_4x() {
    // atempo は、4 倍を超えると、ライブラリが異常終了する（捕まえられない）。16 倍は、4 倍を 2 段にして作る。
    for r in RATES {
        let stages = tempo_stages(r);
        assert!(stages.iter().all(|&s| s <= MAX_TEMPO + 1e-9));
        assert!(approx(stages.iter().product(), r, 1e-9));
    }
    assert_eq!(tempo_stages(16.0), [4.0, 4.0]);
    assert_eq!(tempo_stages(1.5), [1.5]);
}

// ── 再生 ──
#[test]
fn play_streams_samples_in_order_and_stops_at_the_end() {
    let (p, streams) = new_player(None);
    p.play().unwrap();
    let s = common::last(&streams);
    assert!(s.is_started() && p.playing());
    let (block, more) = s.pull(1000, None);
    assert!(more && block[0] == 0.0 && approx(p.position(), 1.0, 1e-9));
    let mut rest = Vec::new();
    loop {
        let (block, more) = s.pull(1100, None);
        rest.extend(block);
        if !more {
            break;
        }
    }
    assert!(!p.playing() && p.at_end());
    assert!(approx(p.position(), 6.0, 1e-9));
    assert_eq!(*rest.last().unwrap(), 0.0); // 足りない分は無音で埋める
}

#[test]
fn pause_closes_the_stream_and_keeps_the_position() {
    let (p, streams) = new_player(None);
    p.play().unwrap();
    common::last(&streams).pull(1500, None);
    p.pause();
    let s = common::last(&streams);
    assert!(s.is_closed() && !p.playing());
    assert!(approx(p.position(), 1.5, 1e-9));
    p.play().unwrap(); // 続きから
    assert_eq!(common::count(&streams), 2);
    assert!(approx(p.position(), 1.5, 1e-9));
}

#[test]
fn toggle_and_replay_from_the_start_after_the_end() {
    let (p, _streams) = new_player(None);
    p.toggle().unwrap();
    assert!(p.playing());
    p.toggle().unwrap();
    assert!(!p.playing());
    p.seek(6.0);
    p.play().unwrap();
    assert_eq!(p.position(), 0.0);
}

#[test]
fn seek_clamps_to_the_audio() {
    let (p, _streams) = new_player(None);
    p.seek(-3.0);
    assert_eq!(p.position(), 0.0);
    p.seek(99.0);
    assert!(approx(p.position(), 6.0, 1e-9));
}

#[test]
fn next_and_prev_cut_jump_between_cut_points() {
    let (p, _streams) = new_player(None);
    assert_eq!(p.next_cut(), Some(2.0));
    assert!(approx(p.position(), 2.0, 1e-9));
    assert_eq!(p.next_cut(), Some(5.0));
    assert!(approx(p.next_cut().unwrap(), 6.0, 1e-9)); // もう無い: 末尾
    assert_eq!(p.prev_cut(), Some(5.0));
    p.seek(5.2);
    assert_eq!(p.prev_cut(), Some(2.0)); // 直後（0.6 秒以内）なら、その 1 つ前へ
    p.seek(2.0 + PREV_CUT_GRACE + 0.3);
    assert_eq!(p.prev_cut(), Some(2.0));
    p.seek(1.0);
    assert_eq!(p.prev_cut(), Some(0.0)); // カット点より前: 先頭
}

#[test]
fn rate_change_keeps_the_same_moment() {
    let (p, _streams) = new_player(None);
    p.seek(3.0);
    assert!(p.set_rate(2.0));
    assert!(approx(p.position(), 3.0, 0.01));
    assert!(p.set_rate(1.0));
    assert!(approx(p.position(), 3.0, 0.02));
    assert_eq!(p.cached_rates(), [1.0, 2.0]);
}

#[test]
fn rate_change_while_playing_is_picked_up_by_the_running_stream() {
    let (p, streams) = new_player(None);
    p.play().unwrap();
    let s = common::last(&streams);
    s.pull(1000, None);
    p.set_rate(2.0);
    assert!(p.playing() && common::count(&streams) == 1); // ストリームは作り直さない
    s.pull(500, None);
    assert!(approx(p.position(), 1.0 + 0.5 * 2.0, 0.02)); // 速度 2 倍で 0.5 秒ぶん進んだ
}

#[test]
fn next_cut_while_playing_continues_from_the_new_place() {
    let (p, streams) = new_player(None);
    p.play().unwrap();
    common::last(&streams).pull(500, None);
    p.next_cut();
    let (_, more) = common::last(&streams).pull(10, None);
    assert!(more && approx(p.position(), 2.01, 0.005));
}

#[test]
fn start_failure_is_reported_and_leaves_the_player_idle() {
    let streams: common::Streams = Arc::new(Mutex::new(Vec::new()));
    let p = Player::new(common::factory(&streams, None, true));
    p.load(make_audio(), 1.0);
    assert_eq!(p.play(), Err(PlayerError("device busy".into())));
    assert!(!p.playing() && common::last(&streams).is_closed());
}

#[test]
fn controls_are_noops_without_audio() {
    let streams: common::Streams = Arc::new(Mutex::new(Vec::new()));
    let p = Player::new(common::factory(&streams, None, false));
    p.play().unwrap();
    p.seek(1.0);
    assert!(p.next_cut().is_none() && p.prev_cut().is_none() && !p.playing());
    assert_eq!(p.position(), 0.0);
    assert_eq!(common::count(&streams), 0);
}

#[test]
fn unload_stops_and_forgets() {
    let (p, streams) = new_player(None);
    p.play().unwrap();
    p.unload();
    assert!(!p.loaded() && !p.playing() && common::last(&streams).is_closed());
}

// ── 聞こえている位置を、デバイスの時計から、なめらかに推定する ──
#[test]
fn the_position_follows_the_device_clock_instead_of_jumping_by_whole_blocks() {
    let (p, streams) = new_player(Some(0.0));
    p.play().unwrap();
    let s = common::last(&streams);
    s.set_clock(100.0);
    s.pull(100, Some(100.05)); // 0.1 秒ぶんを渡した。鳴り始めるのは、0.05 秒あと
    assert_eq!(p.position(), 0.0); // まだ、何も聞こえていない
    s.set_clock(100.10);
    assert!(approx(p.position(), 0.05, 1e-3)); // ブロックの途中: 渡した数（0.1）ではなく、聞こえている所
    s.set_clock(100.13);
    assert!(approx(p.position(), 0.08, 1e-3));
    s.set_clock(100.50);
    assert!(approx(p.position(), 0.1, 1e-3)); // 渡した分より先へは、進まない
}

#[test]
fn the_shown_position_never_goes_backwards_and_a_seek_moves_it_at_once() {
    let (p, streams) = new_player(Some(0.0));
    p.play().unwrap();
    let s = common::last(&streams);
    s.set_clock(10.0);
    s.pull(200, Some(10.0));
    s.set_clock(10.15);
    let first = p.position();
    s.set_clock(10.10); // 時計が、わずかに戻って見えても、位置は、戻さない
    assert!(p.position() >= first);
    p.seek(3.0); // 先に渡した音は、まだ鳴っていても、位置は、すぐ、ここへ
    assert!(approx(p.position(), 3.0, 1e-9));
}

#[test]
fn without_a_device_clock_the_position_is_the_number_of_samples_handed_over() {
    let (p, streams) = new_player(Some(0.0));
    p.play().unwrap();
    common::last(&streams).pull(100, None); // 時刻が分からないデバイス
    assert!(approx(p.position(), 0.1, 1e-9));
}

// ── 競合（Rust 版で足した。世代の番号で、古いものを捨てる） ──

/// 倍速の変換（背景のスレッド）の途中で、別のファイルに替えたら、変換した古い音を、新しいファイルに混ぜない
/// （Python 版の test_a_file_switch_during_a_rate_change_does_not_mix_in_the_old_sound を、本物のスレッドで）。
#[test]
fn a_file_switch_during_a_rate_change_does_not_mix_in_the_old_sound() {
    let (started_tx, started_rx) = mpsc::channel::<()>();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let (started_tx, go_rx) = (Mutex::new(started_tx), Mutex::new(go_rx));
    let streams: common::Streams = Arc::new(Mutex::new(Vec::new()));
    let p = Arc::new(Player::with_stretcher(
        common::factory(&streams, None, false),
        Box::new(move |s, sr, rate| {
            started_tx.lock().unwrap().send(()).unwrap(); // 変換を始めた
            go_rx.lock().unwrap().recv().unwrap(); // 画面のスレッドが、ファイルを替えるのを待つ
            common::plain_stretch(s, sr, rate)
        }),
    ));
    p.load(make_audio(), 1.0);
    let worker = {
        let p = Arc::clone(&p);
        thread::spawn(move || p.set_rate(2.0))
    };
    started_rx.recv().unwrap();
    p.load(make_audio_with(|_| 0.5), 1.0); // 区別できる音
    go_tx.send(()).unwrap();
    assert!(!worker.join().unwrap(), "古い変換は捨てたと知らせる");
    assert_eq!(p.rate(), 1.0);
    assert_eq!(p.cached_rates(), [1.0]);
    p.play().unwrap();
    let (block, _) = common::last(&streams).pull(4000, None);
    assert!(block.iter().all(|&v| v == 0.5), "新しいファイルの音だけ");
}

/// 変換の途中に、別の速度を頼まれたら、先の変換は捨てる（遅れて終わっても、新しい頼みを上書きしない）。
#[test]
fn an_older_rate_change_that_finishes_late_does_not_override_a_newer_one() {
    let (started_tx, started_rx) = mpsc::channel::<f64>();
    let (go_tx, go_rx) = mpsc::channel::<()>();
    let (started_tx, go_rx) = (Mutex::new(started_tx), Mutex::new(go_rx));
    let streams: common::Streams = Arc::new(Mutex::new(Vec::new()));
    let p = Arc::new(Player::with_stretcher(
        common::factory(&streams, None, false),
        Box::new(move |s, sr, rate| {
            started_tx.lock().unwrap().send(rate).unwrap();
            if rate == 2.0 {
                go_rx.lock().unwrap().recv().unwrap(); // 2 倍の変換だけ、遅れて終わる
            }
            common::plain_stretch(s, sr, rate)
        }),
    ));
    p.load(make_audio(), 1.0);
    let slow = {
        let p = Arc::clone(&p);
        thread::spawn(move || p.set_rate(2.0))
    };
    assert_eq!(started_rx.recv().unwrap(), 2.0);
    assert!(p.set_rate(4.0)); // 後から頼んだ 4 倍は、先に終わる
    go_tx.send(()).unwrap();
    assert!(!slow.join().unwrap());
    assert_eq!(p.rate(), 4.0);
    assert_eq!(p.cached_rates(), [1.0, 4.0]);
}

/// 閉じたストリームのコールバックが遅れて呼ばれても、無音を返し、位置も再生中の印も動かさない。
#[test]
fn a_closed_stream_cannot_move_the_position_or_stop_the_new_one() {
    let (p, streams) = new_player(None);
    p.play().unwrap();
    let old = common::last(&streams);
    old.pull(1000, None);
    p.pause();
    p.play().unwrap();
    let (block, more) = old.pull(500, None);
    assert!(!more && block.iter().all(|&v| v == 0.0));
    old.finish(); // 古いストリームの「止まった」の知らせ
    assert!(p.playing());
    assert!(approx(p.position(), 1.0, 1e-9));
    let (block, _) = common::last(&streams).pull(10, None);
    assert_eq!(block[0], make_audio().samples()[1000]); // 新しいストリームは、続きから
}

/// 新しいストリームの「止まった」の知らせ（装置が外れた等）は、再生中の印を下ろす。
#[test]
fn the_current_stream_finishing_stops_playback() {
    let (p, streams) = new_player(None);
    p.play().unwrap();
    common::last(&streams).finish();
    assert!(!p.playing());
}

/// 実際の音声装置で、短く（0.3 秒）小さな音を鳴らす。ストリームが開けて、コールバックが呼ばれ、末尾まで進むことを確かめる
/// （音が出たかは、人が聞いて確かめる）。音を出すので、ふだんは走らせない:
/// `cargo test -p snipsync-media --test player -- --ignored --nocapture`
#[test]
#[ignore = "音声装置で音を鳴らす"]
fn plays_a_short_tone_on_the_real_device() {
    assert!(output_available(), "既定の出力装置がない");
    let sr = snipsync_media::player::PLAY_SR;
    let tone: Vec<f32> = (0..sr * 3 / 10)
        .map(|i| {
            (0.05 * (2.0 * std::f64::consts::PI * 660.0 * f64::from(i) / f64::from(sr)).sin())
                as f32
        })
        .collect();
    let audio = Arc::new(EditedAudio::from_rendered(tone, &[Chunk::new(0, 9, 1.0)], 30.0, sr));
    let p = Player::new(cpal_stream_factory());
    p.load(audio, 1.0);
    p.play().unwrap();
    let start = std::time::Instant::now();
    let mut positions = Vec::new();
    while p.playing() && start.elapsed().as_secs() < 5 {
        positions.push(p.position());
        thread::sleep(std::time::Duration::from_millis(20));
    }
    println!("位置の推移（秒）: {positions:?}");
    println!("かかった時間: {:?}", start.elapsed());
    assert!(!p.playing(), "5 秒以内に末尾まで進まなかった");
    assert!(p.at_end());
    assert!(positions.windows(2).all(|w| w[0] <= w[1]), "位置が戻った");
    p.close();
}
