//! SnipSync の画面（Tauri v2）。窓は 1 つ。画面の中身は ../src（TypeScript）にあり、ここはコマンドの受け口。

pub mod commands;
pub mod detail;
pub mod i18n;
pub mod player;
pub mod prefs;
pub mod preview;
pub mod review;
pub mod review_cmd;
pub mod rewrite;
pub mod run;
pub mod system;
pub mod updater_cmd;

use tauri::Manager;

/// 窓を開いて、閉じるまで動かす。
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::Samples::default())
        .manage(review_cmd::Reviews::default())
        .manage(player::Playback::default())
        .manage(preview::PreviewState::default())
        .manage(run::RunState::default())
        .manage(updater_cmd::Updates::default())
        .setup(|app| {
            updater_cmd::cleanup_on_start(); // 前回の更新で取得したインストーラー（Python 版 app.py の cleanup_old）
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
            review_cmd::review_load,
            review_cmd::review_op,
            review_cmd::review_view,
            review_cmd::review_render,
            review_cmd::review_speaker_plan,
            review_cmd::review_save,
            review_cmd::review_rewrite,
            review_cmd::review_pick_save,
            review_cmd::review_pick_open,
            review_cmd::review_open,
            review_cmd::review_close,
            review_cmd::review_sibling,
            review_cmd::review_rekey,
            player::player_status,
            player::player_load,
            player::player_unload,
            player::player_act,
            player::player_set_rate,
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
            updater_cmd::update_auto_enabled,
            updater_cmd::update_set_auto,
            updater_cmd::update_check,
            updater_cmd::update_skip_version,
            updater_cmd::update_skip_model,
            updater_cmd::update_download,
            updater_cmd::update_discard,
            updater_cmd::update_install,
            updater_cmd::update_stop,
            updater_cmd::update_model,
            updater_cmd::update_open_page,
        ])
        .run(tauri::generate_context!())
        .expect("Tauri の窓を開けなかった");
}
