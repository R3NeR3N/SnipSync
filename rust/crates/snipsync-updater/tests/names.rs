//! 更新が選ぶ asset の名前（[`installer_name`]）が、配布物を作る設定と同じ名前になっているか。
//! Tauri の NSIS は `<productName>_<版>_x64-setup.exe` を作る（tauri.conf.json の productName と、package.json の版）。
//! build-release.ps1 と Actions の案（.github/workflows/rust-release-build.yml）は、その名前のまま置く。

use std::path::PathBuf;

use snipsync_updater::installer_name;

fn read(rel: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(rel);
    std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()))
}

#[test]
fn installer_name_matches_the_release_build() {
    let conf: serde_json::Value =
        serde_json::from_str(&read("../../apps/desktop/src-tauri/tauri.conf.json")).unwrap();
    assert_eq!(conf["productName"], "SnipSync");
    let script = read("../../tools/build-release.ps1");
    assert!(script.contains(r#"$setupName = "SnipSync_${version}_x64-setup.exe""#));
    let workflow = read("../../../.github/workflows/rust-release-build.yml");
    assert!(workflow.contains("build/rust-release/*.exe"));
    assert_eq!(installer_name("0.3.1"), "SnipSync_0.3.1_x64-setup.exe");
}
