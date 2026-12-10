//! Python 版が書き出した再生の正解データ（`rust/golden/player.json`・`stretch.f32`、`scripts/golden_player.py`）と比べる。

mod common;

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::Value;
use snipsync_core::Chunk;
use snipsync_core::timemap::segments_from_chunks;
use snipsync_media::player::{EditedAudio, Player};
use snipsync_media::stretch::{stretch, stretch_linear, tempo_stages};

fn golden_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../golden")
}

fn load() -> Value {
    let path = golden_dir().join("player.json");
    let text = std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_str(&text).unwrap()
}

fn f(v: &Value) -> f64 {
    v.as_f64().unwrap()
}

fn floats(v: &Value) -> Vec<f64> {
    v.as_array().unwrap().iter().map(f).collect()
}

fn chunks(v: &Value) -> Vec<Chunk> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|c| Chunk::new(c[0].as_i64().unwrap(), c[1].as_i64().unwrap(), f(&c[2])))
        .collect()
}

fn list<'a>(v: &'a Value, key: &str) -> &'a Vec<Value> {
    let list = v[key].as_array().unwrap();
    assert!(!list.is_empty(), "{key} が空");
    list
}

#[test]
fn edited_audio_matches_python() {
    let data = load();
    for (i, case) in list(&data, "edited_audio").iter().enumerate() {
        let n = case["n"].as_u64().unwrap() as usize;
        let sr = case["sr"].as_u64().unwrap() as u32;
        let a =
            EditedAudio::from_rendered(vec![0.0; n], &chunks(&case["chunks"]), f(&case["tb"]), sr);
        let segments: Vec<Vec<f64>> = a
            .segments()
            .iter()
            .map(|s| vec![s.edited_start, s.edited_end, s.source_start, s.source_end, s.speed])
            .collect();
        let want: Vec<Vec<f64>> = case["segments"].as_array().unwrap().iter().map(floats).collect();
        assert_eq!(segments, want, "segments #{i}");
        assert_eq!(a.cut_points(), floats(&case["cut_points"]), "cut_points #{i}");
        assert_eq!(a.duration(), f(&case["duration"]), "duration #{i}");
        for p in case["edited_to_source"].as_array().unwrap() {
            assert_eq!(a.edited_to_source(f(&p[0])), f(&p[1]), "edited_to_source #{i} {p}");
        }
        for p in case["source_to_edited"].as_array().unwrap() {
            assert_eq!(a.source_to_edited(f(&p[0])), f(&p[1]), "source_to_edited #{i} {p}");
        }
    }
}

#[test]
fn tempo_stages_match_python() {
    let data = load();
    for case in list(&data, "tempo_stages") {
        assert_eq!(tempo_stages(f(&case["rate"])), floats(&case["out"]), "{case}");
    }
}

#[test]
fn the_plain_stretch_matches_numpy() {
    let data = load();
    for (i, case) in list(&data, "stretch_fallback").iter().enumerate() {
        let x: Vec<f32> = floats(&case["in"]).iter().map(|&v| v as f32).collect();
        let got: Vec<f64> = common::plain_stretch(&x, 1000, f(&case["rate"]))
            .iter()
            .map(|&v| f64::from(v))
            .collect();
        assert_eq!(got, floats(&case["out"]), "stretch_fallback #{i} rate={}", case["rate"]);
    }
    assert!(stretch_linear(&[], 2.0).is_empty());
}

fn make_audio(spec: &Value) -> Arc<EditedAudio> {
    let n = spec["n"].as_u64().unwrap() as usize;
    let samples = (0..n).map(|i| i as f32).collect();
    let segments = segments_from_chunks(&chunks(&spec["chunks"]), f(&spec["tb"]));
    Arc::new(EditedAudio::new(samples, spec["sr"].as_u64().unwrap() as u32, segments))
}

fn opt(v: Option<f64>) -> Value {
    v.map_or(Value::Null, Value::from)
}

/// 操作の列を、Python 版と同じ順に当て、操作ごとの戻り値・状態・デバイスへ渡した音を比べる。
#[test]
fn player_operations_match_python() {
    let data = load();
    let player = &data["player"];
    let audios = list(player, "audios");
    let mut steps = 0;
    for (i, case) in list(player, "cases").iter().enumerate() {
        let streams: common::Streams = Arc::new(Mutex::new(Vec::new()));
        let p = Player::with_stretcher(
            common::factory(&streams, Some(0.0), false),
            Box::new(common::plain_stretch),
        );
        for (k, step) in case["steps"].as_array().unwrap().iter().enumerate() {
            let op = step["op"].as_array().unwrap();
            let at = format!("player #{i} step {k} {}", step["op"]);
            let mut ret = Value::Null;
            let (mut block, mut more) = (Value::Null, Value::Null);
            match op[0].as_str().unwrap() {
                "load" => p.load(make_audio(&audios[op[1].as_u64().unwrap() as usize]), f(&op[2])),
                "unload" => p.unload(),
                "play" => p.play().unwrap(),
                "pause" => p.pause(),
                "toggle" => p.toggle().unwrap(),
                "close" => p.close(),
                "seek" => p.seek(f(&op[1])),
                "seek_source" => p.seek_source(f(&op[1])),
                "next_cut" => ret = opt(p.next_cut()),
                "prev_cut" => ret = opt(p.prev_cut()),
                "set_rate" => {
                    assert!(p.set_rate(f(&op[1])), "{at}");
                }
                "pull" => {
                    let (out, m) = common::last(&streams)
                        .pull(op[1].as_u64().unwrap() as usize, op[2].as_f64());
                    block = out.iter().map(|&v| f64::from(v)).collect();
                    more = Value::Bool(m);
                }
                "clock" => common::last(&streams).set_clock(f(&op[1])),
                other => panic!("知らない操作 {other}"),
            }
            assert_eq!(ret, step["ret"], "{at}: 戻り値");
            assert_eq!(block, step["block"], "{at}: 渡した音");
            assert_eq!(more, step["more"], "{at}: 続けるか");
            let s = &step["state"];
            assert_eq!(p.position(), f(&s[0]), "{at}: position");
            assert_eq!(p.source_position(), f(&s[1]), "{at}: source_position");
            assert_eq!(p.playing(), s[2].as_bool().unwrap(), "{at}: playing");
            assert_eq!(p.at_end(), s[3].as_bool().unwrap(), "{at}: at_end");
            assert_eq!(p.loaded(), s[4].as_bool().unwrap(), "{at}: loaded");
            assert_eq!(p.rate(), f(&s[5]), "{at}: rate");
            assert_eq!(p.cached_rates(), floats(&s[6]), "{at}: 変換済みの速度");
            assert_eq!(
                common::count(&streams),
                s[7].as_u64().unwrap() as usize,
                "{at}: ストリームの数"
            );
            steps += 1;
        }
    }
    assert!(steps > 1000, "操作が少ない: {steps}");
}

/// FFmpeg の atempo で伸縮した音を、PyAV に同梱の FFmpeg の結果と比べる。
///
/// 許容幅と理由: Python 版の正解は PyAV 17.1 に同梱の FFmpeg（libavfilter 11.14）、Rust は組み込んだ FFmpeg 8.1 で、
/// 版が違うので、ビット単位の一致は求めない。長さ（サンプル数）は、どの速度でも一致すること。中身は、差の大きさ
/// （差の二乗平均 ÷ 正解の二乗平均）が 1e-4 以下、差の最大値が 1e-3 以下（音の大きさ 0.25 前後の音で、
/// 聞いて分からない差）。FFmpeg を上げて atempo の中身が少し変わっても、聞こえ方が変わらなければ通す幅にした。
/// 実測（2026-12-10）は、全 11 速度で差 0（ビット単位で一致）。`cargo test -- --nocapture` で表示される。
#[test]
fn ffmpeg_stretch_is_close_to_python() {
    let data = load();
    let meta = &data["stretch"];
    let bytes = std::fs::read(golden_dir().join("stretch.f32")).unwrap();
    let all: Vec<f32> = bytes.as_chunks::<4>().0.iter().map(|b| f32::from_le_bytes(*b)).collect();
    let slice = |v: &Value| {
        let (o, n) = (v["offset"].as_u64().unwrap() as usize, v["len"].as_u64().unwrap() as usize);
        &all[o..o + n]
    };
    let sr = meta["sr"].as_u64().unwrap() as u32;
    let input = slice(&meta["input"]);
    for out in list(meta, "outputs") {
        let rate = f(&out["rate"]);
        let want = slice(out);
        let got = stretch(input, sr, rate);
        assert_eq!(got.len(), want.len(), "rate={rate}: 長さ");
        let power: f64 =
            want.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / want.len() as f64;
        let diff: f64 = got.iter().zip(want).map(|(&a, &b)| f64::from(a - b).powi(2)).sum::<f64>()
            / want.len() as f64;
        let max = got.iter().zip(want).map(|(&a, &b)| (a - b).abs()).fold(0.0f32, f32::max);
        let ratio = diff / power;
        println!("rate={rate}: 長さ {} 差の比 {ratio:e} 最大の差 {max:e}", got.len());
        assert!(ratio <= 1e-4 && max <= 1e-3, "rate={rate}: 差の比 {ratio:e} 最大の差 {max:e}");
    }
}
