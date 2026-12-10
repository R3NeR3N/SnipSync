//! 拡大したときの細かい波形を、Python 版（`gui/preview.py` の `PreviewController.detail`）の正解データと、ちょうど一致で比べる。
//! 正解データは `scripts/golden_gui.py` が `rust/golden/gui.json` に書く。

use std::path::Path;

use serde_json::Value;
use snipsync_desktop_lib::detail::detail_peaks;

fn golden() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../golden/gui.json");
    serde_json::from_str(&std::fs::read_to_string(path).expect("gui.json を読める")).expect("JSON")
}

/// 試験用の音（scripts/golden_gui.py の synth と同じ式）。
fn synth(n: usize) -> Vec<f32> {
    (0..n as i64).map(|i| (((i * 7919) % 2001 - 1000) as f64 / 1000.0) as f32).collect()
}

#[test]
fn detail_matches_python() {
    let g = golden();
    let d = &g["detail"];
    let samples = synth(d["n"].as_u64().unwrap() as usize);
    let sr = d["sample_rate"].as_u64().unwrap() as u32;
    let cases = d["cases"].as_array().unwrap();
    assert!(!cases.is_empty());
    for c in cases {
        let (start, end) = (c["start"].as_f64().unwrap(), c["end"].as_f64().unwrap());
        let bins = c["bins"].as_u64().unwrap() as usize;
        let got = detail_peaks(&samples, sr, start, end, bins);
        let want: Option<Vec<f32>> =
            c["out"].as_array().map(|a| a.iter().map(|v| v.as_f64().unwrap() as f32).collect());
        assert_eq!(got, want, "start={start} end={end} bins={bins}");
    }
}
