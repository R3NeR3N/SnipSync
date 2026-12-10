//! OS の窓・フォルダーを使うコマンド（フォルダーを開く・選ぶ、知らせ・確認の窓）。
//! 窓は Rust の側から開く（画面の側には、dialog・shell の権限を渡さない）。

use std::path::{Path, PathBuf};

use tauri::AppHandle;
use tauri_plugin_dialog::{DialogExt, MessageDialogButtons, MessageDialogKind};

/// フォルダーをエクスプローラーで開く。まだ無ければ、いちばん近い既存のフォルダー（Python 版 `open_nearest`）。
/// 近いものがドライブの頭しか無ければ、fallback を作って開く。
pub fn open_nearest(target: &Path, fallback: &Path) -> Result<(), String> {
    let dir = match nearest_folder(target) {
        Some(p) => p,
        None => {
            std::fs::create_dir_all(fallback).map_err(|e| e.to_string())?;
            fallback.to_path_buf()
        }
    };
    // explorer は、開けても終了コード 1 を返すことがあるので、起動できたかだけを見る
    std::process::Command::new("explorer").arg(&dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// target があれば target、無ければ、いちばん近い既存の親。それがドライブの頭（親の無いもの）しか無ければ None。
fn nearest_folder(target: &Path) -> Option<PathBuf> {
    target.ancestors().find(|p| p.exists() && p.parent().is_some()).map(Path::to_path_buf)
}

/// 選んでいるモデルの保存先を開く（未取得なら、いちばん近い既存のフォルダー）。
#[tauri::command]
pub fn open_model_folder(model: String) -> Result<(), String> {
    let path = snipsync_whisper::models::model_path(&model);
    let folder = path.parent().map_or_else(snipsync_whisper::models::models_dir, Path::to_path_buf);
    open_nearest(&folder, &snipsync_whisper::models::models_dir())
}

/// GPU 用の部品の保存先（Python 版 `cudalibs.cuda_dir()`。Rust 版は、まだ GPU の部品を取得しない）。
#[tauri::command]
pub fn open_gpu_folder() -> Result<(), String> {
    let base = crate::prefs::app_dir();
    open_nearest(&base.join("cuda"), &base)
}

/// 出力フォルダーなど、決まったフォルダーを開く。
#[tauri::command]
pub fn open_folder(path: String) -> Result<(), String> {
    let p = PathBuf::from(&path);
    open_nearest(&p, &p)
}

/// 保存先のフォルダーを選ぶ窓。取り消したら None。
#[tauri::command]
pub async fn pick_folder(app: AppHandle, title: String) -> Option<String> {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().set_title(title).blocking_pick_folder()
    })
    .await
    .ok()
    .flatten()
    .and_then(|f| f.into_path().ok())
    .map(|p| p.to_string_lossy().into_owned())
}

/// 知らせの窓（Python 版 `QMessageBox.warning`・`critical`）。閉じるのを待たない。
#[tauri::command]
pub fn message_box(app: AppHandle, title: String, text: String, error: bool) {
    let kind = if error { MessageDialogKind::Error } else { MessageDialogKind::Warning };
    app.dialog().message(text).title(title).kind(kind).show(|_| {});
}

/// 2 択の確認の窓。最初のボタン（yes）を押したら true。
#[tauri::command]
pub async fn ask(app: AppHandle, title: String, text: String, yes: String, no: String) -> bool {
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .message(text)
            .title(title)
            .kind(MessageDialogKind::Warning)
            .buttons(MessageDialogButtons::OkCancelCustom(yes, no))
            .blocking_show()
    })
    .await
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nearest_existing_folder_is_found() {
        let base = std::env::temp_dir();
        assert_eq!(nearest_folder(&base), Some(base.clone()));
        assert_eq!(
            nearest_folder(&base.join("snipsync-no-such").join("deeper")),
            Some(base.clone())
        );
        // ドライブの頭しか無いなら、None（Python 版も fallback を作って開く）
        let root = base.ancestors().last().unwrap_or(&base).to_path_buf();
        assert_eq!(nearest_folder(&root.join("snipsync-no-such-root-dir")), None);
    }
}
