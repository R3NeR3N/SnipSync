//! FFmpeg の DLL を、作ったプログラム（とテスト）の横に置く。Windows は DLL を exe と同じフォルダーから探す。

use std::path::{Path, PathBuf};
use std::{env, fs};

fn main() {
    println!("cargo:rerun-if-env-changed=FFMPEG_DIR");
    let Ok(dir) = env::var("FFMPEG_DIR") else { return };
    let bin = PathBuf::from(dir).join("bin");
    // OUT_DIR は target/<profile>/build/<名前>-<hash>/out（以前の cargo）か、target/<profile>/build/<名前>/<hash>/out
    // （cargo 1.100 で確認した置き方。段数が 1 つ深い）。どちらも「build」の 1 つ上が target/<profile>。
    // 段数で数えると、新しい置き方では target/<profile>/build に写してしまい、exe の横に DLL が無かった。
    let out = PathBuf::from(env::var("OUT_DIR").expect("cargo が OUT_DIR を渡す"));
    let profile = out
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
        .expect("OUT_DIR の上に target/<profile>/build がある")
        .to_path_buf();
    let Ok(entries) = fs::read_dir(&bin) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("dll")) {
            println!("cargo:rerun-if-changed={}", path.display());
            for dest in [profile.clone(), profile.join("deps")] {
                fs::create_dir_all(&dest).expect("target のフォルダーを作れる");
                fs::copy(&path, dest.join(entry.file_name())).expect("DLL を写せる");
            }
        }
    }
}
