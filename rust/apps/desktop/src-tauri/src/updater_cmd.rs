//! 更新の確認・取得・入れ替えのコマンド（Python 版 gui/dialogs.py の UpdateDialog と、main_window.py の auto_check_updates の、
//! 画面に依存しない側）。中身は snipsync-updater（本体）と snipsync-whisper（AI モデル）にあり、ここは受け口。
//! 取得の進み具合は、出来事 update:progress（{done, total}。終わったら両方 null）で届く。
//!
//! 本体の更新は、その版の NSIS のインストーラーを一時フォルダーへ取って照合し、起動してからアプリを閉じる
//! （入れ終わると、インストーラーが新しい版を起動する）。
//!
//! 試験用の口: テスト・デバッグのビルドと、feature `update-test-server` を付けたビルドだけ、環境変数
//! `SNIPSYNC_UPDATE_TEST_SERVER`（`http://127.0.0.1:<ポート>`）で、確認と取得の相手を手元のサーバーに替えられる。
//! 製品版（build-release.ps1 の既定）には入らない（build-release.ps1 が exe にこの名前が無いことを確かめる）。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use serde::Serialize;
use snipsync_updater::findings::{self, ModelFinding, ModelsCheck};
use snipsync_updater::release::{self, Release};
use snipsync_updater::state::{self, UpdateState};
use snipsync_updater::{UpdateError, install};
use snipsync_whisper::models::{self, DownloadError, ModelUpdate};
use snipsync_whisper::transcriber::Stop;
use tauri::{AppHandle, Emitter, State};

/// 最後の確認で見つかったもの（入れ替え・取り直しは、画面から渡された値ではなく、これを使う）。
#[derive(Default)]
struct Found {
    release: Option<Release>,
    models: Vec<ModelUpdate>,
    /// 取得して照合が済んだインストーラー（update_install が起動する）。
    installer: Option<PathBuf>,
}

#[derive(Default)]
pub struct Updates {
    found: Mutex<Found>,
    /// 取得の途中（2 つ目の取得を始めない）。
    busy: AtomicBool,
    /// 「停止」を押した。
    stop: Arc<AtomicBool>,
}

impl Updates {
    fn found(&self) -> std::sync::MutexGuard<'_, Found> {
        self.found.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// 配布した exe で動いているか（Python 版 `frozen()`）。開発中（debug）の exe は入れ替えない・片付けない。
fn frozen() -> bool {
    !cfg!(debug_assertions)
}

fn current_exe() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

fn current_version(app: &AppHandle) -> String {
    app.package_info().version.to_string()
}

/// 起動したときに、前回の更新で取得したインストーラーを片付ける（Python 版 app.py の `cleanup_old` にあたる）。
/// 配布した exe のときだけ。
pub fn cleanup_on_start() {
    if frozen() {
        install::cleanup(&install::update_dir());
    }
}

/// 試験用の手元のサーバー（`http://127.0.0.1:<ポート>`）。製品版では、この関数ごと無い（常に GitHub）。
#[cfg(any(debug_assertions, feature = "update-test-server"))]
fn test_server() -> Option<String> {
    std::env::var("SNIPSYNC_UPDATE_TEST_SERVER").ok().filter(|s| !s.is_empty())
}

/// 最新の版を読む（試験用のサーバーが指定されていれば、そこから）。
fn fetch_latest(version: &str) -> Result<Release, UpdateError> {
    #[cfg(any(debug_assertions, feature = "update-test-server"))]
    if let Some(base) = test_server() {
        return snipsync_updater::test_server::fetch_latest(&base, version);
    }
    release::fetch_latest(version)
}

/// インストーラーを取得する（試験用のサーバーが指定されていれば、そこから）。
fn download(
    release: &Release,
    dest: &Path,
    version: &str,
    on_progress: &mut dyn FnMut(Option<(u64, i64)>),
    stop: &AtomicBool,
) -> Result<PathBuf, UpdateError> {
    #[cfg(any(debug_assertions, feature = "update-test-server"))]
    if let Some(base) = test_server() {
        return snipsync_updater::test_server::download(
            &base,
            release,
            dest,
            version,
            on_progress,
            stop,
        );
    }
    install::download(release, dest, version, on_progress, stop)
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Notes {
    pub ja: String,
    pub en: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ReleaseView {
    pub version: String,
    /// 画面に出す説明文（言語ごと。Python 版 `notes_for` と、長すぎれば切って「…」、空ならタグ）。
    pub notes: Notes,
    pub size: i64,
    /// この場で更新できるか（Python 版 `can_install`。インストーラーで入れた版だけ）。できなければ「ダウンロードのページを開く」。
    pub can_install: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelView {
    pub key: String,
    pub size: u64,
}

/// 確認の結果（Python 版 `Findings`）。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateView {
    pub current: String,
    pub release: Option<ReleaseView>,
    pub app_error: String,
    pub models: Vec<ModelView>,
    pub models_checked: usize,
    pub models_failed: usize,
}

fn release_view(r: &Release) -> ReleaseView {
    let installable = frozen() && current_exe().is_ok_and(|exe| install::can_install(r, &exe));
    ReleaseView {
        version: r.version.clone(),
        notes: Notes {
            ja: findings::notes_shown(&r.notes, &r.tag, "ja"),
            en: findings::notes_shown(&r.notes, &r.tag, "en"),
        },
        size: r.size,
        can_install: installable,
    }
}

fn view(
    app: &AppHandle,
    found: &Found,
    app_error: String,
    checked: usize,
    failed: usize,
) -> UpdateView {
    UpdateView {
        current: current_version(app),
        release: found.release.as_ref().map(release_view),
        app_error,
        models: found
            .models
            .iter()
            .map(|m| ModelView { key: m.key.to_string(), size: m.size })
            .collect(),
        models_checked: checked,
        models_failed: failed,
    }
}

/// 起動時に確認するか（設定の「起動時に更新を確認する」）。
#[tauri::command]
pub fn update_auto_enabled() -> bool {
    UpdateState::load().check_enabled
}

#[tauri::command]
pub fn update_set_auto(on: bool) -> Result<(), String> {
    let mut s = UpdateState::load();
    s.check_enabled = on;
    s.save().map_err(|e| e.to_string())
}

/// 本体とモデルの更新を確認する（通信する）。manual が false（起動時の自動確認）なら、1 日 1 回まで・オフなら確認せず None、
/// 「通知しない」と決めた版を除く。確認したら last_check を書く（Python 版 `check_now`・`auto_check_updates`）。
#[tauri::command]
pub async fn update_check(
    app: AppHandle,
    state: State<'_, Updates>,
    manual: bool,
) -> Result<Option<UpdateView>, String> {
    let version = current_version(&app);
    let checked = tauri::async_runtime::spawn_blocking(move || {
        let mut prefs = UpdateState::load();
        if !manual && !state::check_due(&prefs, state::now()) {
            return None;
        }
        let mut model_check = None;
        let f = findings::collect(
            &prefs,
            manual,
            &version,
            || fetch_latest(&version).map_err(|e| e.to_string()),
            || {
                let c = models::find_model_updates(None);
                let out = ModelsCheck {
                    updates: c
                        .updates
                        .iter()
                        .map(|m| ModelFinding {
                            key: m.key.to_string(),
                            remote: m.remote.clone(),
                            size: m.size,
                        })
                        .collect(),
                    checked: c.checked,
                    failed: c.failed,
                };
                model_check = Some(c);
                out
            },
        );
        prefs.last_check = state::now();
        let _ = prefs.save(); // 書けなくても、確認の結果は見せる（Python 版も、書けなければ次の起動でまた確認するだけ）
        // collect が残したモデル（「通知しない」を除いたもの）だけを、取り直せるように覚える
        let models = model_check
            .map(|c| {
                c.updates
                    .into_iter()
                    .filter(|m| f.model_updates.iter().any(|x| x.key == m.key))
                    .collect()
            })
            .unwrap_or_default();
        Some((f, models))
    })
    .await
    .map_err(|e| e.to_string())?;
    let Some((f, models)) = checked else { return Ok(None) };
    let mut found = state.found();
    if let Some(old) = found.installer.take() {
        let _ = std::fs::remove_file(old); // 前の確認で取得したまま使わなかったもの
    }
    *found = Found { release: f.release, models, installer: None };
    Ok(Some(view(&app, &found, f.app_error, f.models_checked, f.models_failed)))
}

/// 見つかった本体の版を「通知しない」（Python 版 `_skip_app`）。
#[tauri::command]
pub fn update_skip_version(state: State<'_, Updates>) -> Result<(), String> {
    let Some(version) = state.found().release.as_ref().map(|r| r.version.clone()) else {
        return Ok(());
    };
    let mut s = UpdateState::load();
    s.skip_version = version;
    s.save().map_err(|e| e.to_string())
}

/// モデルの、いま見つかった版を「通知しない」（Python 版 `_skip_model`）。
#[tauri::command]
pub fn update_skip_model(state: State<'_, Updates>, key: String) -> Result<(), String> {
    let mut found = state.found();
    let Some(pos) = found.models.iter().position(|m| m.key == key) else { return Ok(()) };
    let m = found.models.remove(pos);
    let mut s = UpdateState::load();
    s.skip_models.insert(m.key.to_string(), snipsync_core::session::pyjson::Value::Str(m.remote));
    s.save().map_err(|e| e.to_string())
}

/// 取得の結果。cancelled は「停止」で止めたとき。error は利用者に見せる失敗の文（成功なら空）。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Transfer {
    pub ok: bool,
    pub cancelled: bool,
    pub error: String,
}

impl Transfer {
    fn done() -> Self {
        Self { ok: true, cancelled: false, error: String::new() }
    }
    fn cancelled() -> Self {
        Self { ok: false, cancelled: true, error: String::new() }
    }
    fn failed(error: String) -> Self {
        Self { ok: false, cancelled: false, error }
    }
}

#[derive(Clone, Serialize)]
struct Progress {
    done: Option<u64>,
    total: Option<u64>,
}

fn emit_progress(app: &AppHandle, done: Option<u64>, total: Option<u64>) {
    let _ = app.emit("update:progress", Progress { done, total });
}

/// 取得を 1 つずつにする（終わったら busy を下ろす）。
struct Busy<'a>(&'a AtomicBool);

impl<'a> Busy<'a> {
    fn take(flag: &'a AtomicBool) -> Option<Self> {
        flag.compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .ok()
            .map(|_| Self(flag))
    }
}

impl Drop for Busy<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// 新しい版のインストーラーを一時フォルダーへ取得して照合する（Python 版 `_install` の取得まで）。
/// 失敗・停止なら消す。起動は、未保存の字幕の確認のあとで update_install が行う。
#[tauri::command]
pub async fn update_download(
    app: AppHandle,
    state: State<'_, Updates>,
) -> Result<Transfer, String> {
    let Some(release) = state.found().release.clone() else {
        return Err("新しい版が見つかっていません".into());
    };
    let exe = current_exe()?;
    if !frozen() || !install::can_install(&release, &exe) {
        return Err("この場では入れ替えられません".into());
    }
    let Some(_busy) = Busy::take(&state.busy) else { return Err("取得の途中です".into()) };
    let stop = Arc::clone(&state.stop);
    stop.store(false, Ordering::SeqCst);
    let version = current_version(&app);
    let app2 = app.clone();
    let out = tauri::async_runtime::spawn_blocking(move || {
        let dest = install::installer_path(&install::update_dir(), &release);
        let mut on_progress = |p: Option<(u64, i64)>| match p {
            Some((done, total)) => {
                emit_progress(&app2, Some(done), u64::try_from(total).ok().filter(|t| *t > 0))
            }
            None => emit_progress(&app2, None, None),
        };
        let result = download(&release, &dest, &version, &mut on_progress, &stop);
        if result.is_err() {
            let _ = std::fs::remove_file(&dest);
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(match out {
        Ok(path) => {
            state.found().installer = Some(path);
            Transfer::done()
        }
        Err(UpdateError::Cancelled) => Transfer::cancelled(),
        Err(e) => Transfer::failed(e.to_string()),
    })
}

/// 取得したインストーラーを消す。
fn discard_installer(state: &Updates) {
    if let Some(path) = state.found().installer.take() {
        let _ = std::fs::remove_file(path);
    }
}

/// 取得した新しい版を使わない（未保存の字幕の確認で取り消したとき。Python 版 `_failed` の `.new` の片付け）。
#[tauri::command]
pub fn update_discard(state: State<'_, Updates>) {
    discard_installer(&state);
}

/// 取得済みのインストーラーを起動し、この窓を閉じる（Python 版 `_installed` の `swap_and_relaunch`・`exit_now`）。
/// インストーラーが入れ終わったら、新しい版を起動する。画面の側は、呼ぶ前に未保存の字幕の確認と設定の保存を
/// 済ませる。起動できなければインストーラーを消して Err（窓は閉じない）。
#[tauri::command]
pub fn update_install(
    app: AppHandle,
    window: tauri::Window,
    state: State<'_, Updates>,
) -> Result<(), String> {
    if !frozen() {
        return Err("この場では入れ替えられません".into());
    }
    let Some(installer) = state.found().installer.clone() else {
        return Err("新しい版を取得していません".into());
    };
    // 新しい版が、閉じる前と同じ位置に開くように、先に窓の配置を書く
    crate::prefs::remember_window(&window);
    if let Err(e) = install::run_installer(&installer) {
        discard_installer(&state);
        return Err(e.to_string());
    }
    app.exit(0);
    Ok(())
}

/// 取得を止める（Python 版 `_on_stop`）。次の読み取りの前に止まる。
#[tauri::command]
pub fn update_stop(state: State<'_, Updates>) {
    state.stop.store(true, Ordering::SeqCst);
}

/// AI モデルを取り直す（Python 版 `_update_model`）。済んだら、見つかったものから外す。
#[tauri::command]
pub async fn update_model(
    app: AppHandle,
    state: State<'_, Updates>,
    key: String,
) -> Result<Transfer, String> {
    let Some(m) = state.found().models.iter().find(|m| m.key == key).cloned() else {
        return Err(format!("{key} の更新は見つかっていません"));
    };
    let Some(_busy) = Busy::take(&state.busy) else { return Err("取得の途中です".into()) };
    let stop = Arc::clone(&state.stop);
    stop.store(false, Ordering::SeqCst);
    let app2 = app.clone();
    let out = tauri::async_runtime::spawn_blocking(move || {
        let flag = Arc::clone(&stop);
        let stopper = Stop::new(move || flag.load(Ordering::SeqCst));
        let mut on_progress =
            |done: u64, total: u64| emit_progress(&app2, Some(done), (total > 0).then_some(total));
        let r = models::apply_update(&m, &mut on_progress, &stopper);
        emit_progress(&app2, None, None);
        r
    })
    .await
    .map_err(|e| e.to_string())?;
    Ok(match out {
        Ok(_) => {
            state.found().models.retain(|m| m.key != key);
            Transfer::done()
        }
        Err(DownloadError::Cancelled) => Transfer::cancelled(),
        Err(e) => Transfer::failed(e.to_string()),
    })
}

/// 見つかった版のページを、既定のブラウザーで開く（Python 版 `webbrowser.open(r.page_url)`）。
/// 開くのは GitHub のこのリポジトリのページだけ（返事の html_url を、そのまま OS に渡さない）。
#[tauri::command]
pub fn update_open_page(state: State<'_, Updates>) -> Result<(), String> {
    let Some(url) = state.found().release.as_ref().map(|r| r.page_url.clone()) else {
        return Ok(());
    };
    let allowed = format!("https://github.com/{}/releases/", snipsync_updater::REPO);
    if !url.starts_with(&allowed) || url.chars().any(|c| c.is_whitespace() || c == '"') {
        return Err(format!("開けないページです: {url}"));
    }
    std::process::Command::new("explorer").arg(&url).spawn().map(|_| ()).map_err(|e| e.to_string())
}
