//! SnipSync の画面（Tauri v2）。窓は 1 つ。画面の中身は ../src（TypeScript）にあり、ここはコマンドの受け口。

pub mod commands;
pub mod detail;
pub mod i18n;
pub mod prefs;
pub mod preview;
pub mod run;
pub mod system;

use tauri::Manager;

/// 窓を開いて、閉じるまで動かす。
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::Samples::default())
        .manage(preview::PreviewState::default())
        .manage(run::RunState::default())
        .setup(|app| {
            if let Some(window) = app.get_webview_window("main") {
                prefs::restore_window(&window);
            }
            Ok(())
        })
        .on_window_event(|window, event| match event {
            tauri::WindowEvent::CloseRequested { .. } => prefs::remember_window(window),
            // 処理の途中で閉じたとき: auto-editor（別のプロセス）を残さない（Python 版 closeEvent の kill_running_children）
            tauri::WindowEvent::Destroyed => snipsync_autoeditor::run::kill_running_children(),
            _ => {}
        })
        .invoke_handler(tauri::generate_handler![
            commands::probe_media,
            commands::waveform_peaks,
            commands::waveform_detail,
            commands::pick_media,
            prefs::load_prefs,
            prefs::save_preset,
            prefs::delete_preset_named,
            prefs::save_last_used,
            prefs::save_layout,
            preview::compute_cut_preview,
            run::run_caps,
            run::start_run,
            run::stop_run,
            system::open_model_folder,
            system::open_gpu_folder,
            system::open_folder,
            system::pick_folder,
            system::message_box,
            system::ask,
        ])
        .run(tauri::generate_context!())
        .expect("Tauri の窓を開けなかった");
}
