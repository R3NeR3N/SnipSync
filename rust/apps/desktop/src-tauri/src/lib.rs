//! SnipSync の画面（Tauri v2）。窓は 1 つ。画面の中身は ../src（TypeScript）にあり、ここはコマンドの受け口。

pub mod commands;
pub mod detail;

/// 窓を開いて、閉じるまで動かす。
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::Samples::default())
        .invoke_handler(tauri::generate_handler![
            commands::probe_media,
            commands::waveform_peaks,
            commands::waveform_detail,
            commands::pick_media,
        ])
        .run(tauri::generate_context!())
        .expect("Tauri の窓を開けなかった");
}
