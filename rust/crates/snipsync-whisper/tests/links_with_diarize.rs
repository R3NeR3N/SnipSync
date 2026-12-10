//! whisper.cpp（このクレート）と sherpa-onnx（snipsync-diarize）を、1 つの exe につなげることを確かめる。
//!
//! 2 つの C/C++ の部品の C ランタイムの種類（/MT・/MD）が違うと、リンクで失敗する（LNK2038）。
//! rust/.cargo/config.toml で全体を /MT にそろえている。この設定が崩れたら、このテストがビルドで落ちる。
//! モデルは読まず、無いファイルを渡して、両方の部品の呼び出しが exe に入ることだけを確かめる。

use std::path::Path;

use snipsync_diarize::diarize::SherpaEmbedder;
use snipsync_whisper::models::get_spec;
use snipsync_whisper::whisper_cpp::{WhisperCpp, WordTiming};

#[test]
fn whisper_and_sherpa_link_into_one_exe() {
    let missing = Path::new("no-such-model.bin");
    assert!(WhisperCpp::load(missing, get_spec("kotoba-ja"), 1, WordTiming::Dtw, false).is_err());
    assert!(SherpaEmbedder::new(Path::new("no-such-model.onnx")).is_err());
}
