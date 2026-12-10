//! SnipSync の画面（Tauri v2）。窓は 1 つ。画面の中身は ../src（TypeScript）にあり、ここはコマンドの受け口。

pub mod commands;
pub mod detail;
pub mod player;
pub mod review;
pub mod review_cmd;

/// 窓を開いて、閉じるまで動かす。
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(commands::Samples::default())
        .manage(review_cmd::Reviews::default())
        .manage(player::Playback::default())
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
        ])
        .run(tauri::generate_context!())
        .expect("Tauri の窓を開けなかった");
}
