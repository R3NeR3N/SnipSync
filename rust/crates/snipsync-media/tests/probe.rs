//! 組み込んだ FFmpeg が、ビルド・リンク・実行まで通ることを確かめる。

use std::fs;
use std::path::PathBuf;

/// 16kHz・モノラル・16bit の無音の WAV を書く。
fn write_wav(seconds: u32) -> PathBuf {
    let rate: u32 = 16_000;
    let data_len = rate * seconds * 2;
    let mut b = Vec::new();
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + data_len).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes()); // PCM
    b.extend_from_slice(&1u16.to_le_bytes()); // モノラル
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&data_len.to_le_bytes());
    b.resize(b.len() + data_len as usize, 0);
    let path = std::env::temp_dir().join(format!("snipsync-probe-{}.wav", std::process::id()));
    fs::write(&path, b).unwrap();
    path
}

#[test]
fn the_length_of_a_two_second_wav_is_two_seconds() {
    let path = write_wav(2);
    let d = snipsync_media::duration(&path);
    fs::remove_file(&path).unwrap();
    assert_eq!(d.unwrap(), Some(2.0));
}

/// URL を渡されても、FFmpeg がネットに接続しにいかない。
/// （.m3u8 の再生リストが指す URL は、制限しなくても FFmpeg 自身が開かなかった。2026-12-10 に実測）
#[test]
fn a_url_cannot_make_ffmpeg_reach_the_network() {
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let reached = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&reached);
    std::thread::spawn(move || {
        // 接続されたら印を付けて、すぐ切る（FFmpeg を待たせない）。
        if listener.accept().is_ok() {
            flag.store(true, Ordering::SeqCst);
        }
    });
    let url = PathBuf::from(format!("http://127.0.0.1:{port}/a.wav"));
    assert!(snipsync_media::duration(&url).is_err());
    std::thread::sleep(std::time::Duration::from_millis(200));
    assert!(!reached.load(Ordering::SeqCst));
}

#[test]
fn a_missing_file_is_an_error() {
    assert!(snipsync_media::duration(&PathBuf::from("no-such-file.wav")).is_err());
}
