//! 設定の保存。
//!
//! - プリセットと前回の設定: Python 版 `presets.py` と同じ置き場（`%APPDATA%\SnipSync\presets.json`、APPDATA が
//!   無ければ `~/.snipsync/presets.json`）と形（`{"version": 1, "last_used": {...}, "presets": {名前: {...}}}`）。
//!   Python 版と Rust 版のどちらで保存しても、もう一方が読める。知らないキー（上の段）は消さずに残す。
//! - 窓の配置・仕切りの位置・画面の言語: 同じフォルダーの `window.json`（Python 版には無い。ハンドオフ §2.4 の 3）。
//!   presets.json の形を変えない（Python 版が読むファイルに、Python 版の知らない段を足さない）ため、別のファイルにした。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

/// presets.json の形の版（Python 版 `SCHEMA_VERSION`）。
pub const SCHEMA_VERSION: i64 = 1;

/// 保存する設定の名前（Python 版 `SETTING_KEYS`。画面の `Settings`（`src/state/app.ts`）の名前と同じ）。
pub const SETTING_KEYS: [&str; 25] = [
    "margin",
    "threshold",
    "export",
    "srt",
    "model",
    "output_dir",
    "gpu",
    "snap_srt",
    "cut_mode",
    "silence",
    "speed",
    "hotwords",
    "diarize",
    "speakers",
    "speaker_labels",
    "markers",
    "line_chars",
    "txt",
    "md",
    "run_folder",
    "punctuate",
    "reading",
    "language",
    "multilingual",
    "review",
];

/// アプリの設定の置き場（Python 版 `_store_path` の親）。
pub fn app_dir_from(appdata: Option<&std::ffi::OsStr>, home: &Path) -> PathBuf {
    match appdata {
        Some(base) if !base.is_empty() => Path::new(base).join("SnipSync"),
        _ => home.join(".snipsync"),
    }
}

pub fn app_dir() -> PathBuf {
    let home = std::env::home_dir().unwrap_or_default();
    app_dir_from(std::env::var_os("APPDATA").as_deref(), &home)
}

fn store_path() -> PathBuf {
    app_dir().join("presets.json")
}

fn layout_path() -> PathBuf {
    app_dir().join("window.json")
}

/// presets.json を読む。無い・壊れている・オブジェクトでないときは、空の形（Python 版 `load_store`）。
pub fn load_store_from(path: &Path) -> Map<String, Value> {
    let mut store = fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str::<Value>(&s).ok())
        .and_then(|v| match v {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .unwrap_or_default();
    store.entry("version").or_insert(Value::from(SCHEMA_VERSION));
    store.entry("last_used").or_insert_with(|| Value::Object(Map::new()));
    store.entry("presets").or_insert_with(|| Value::Object(Map::new()));
    store
}

/// presets.json を書く（Python 版 `save_store` と同じく、字下げ 2・日本語はそのまま）。
/// 同じフォルダーの `.part` に書いてから置き換えるので、途中で失敗しても前のファイルは壊れない。
pub fn save_store_to(path: &Path, store: &Map<String, Value>) -> io::Result<()> {
    let text = serde_json::to_string_pretty(store).map_err(io::Error::other)?;
    write_atomic(path, &text)
}

fn write_atomic(path: &Path, text: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut tmp_name = path.file_name().unwrap_or_default().to_os_string();
    tmp_name.push(".part");
    let tmp = path.with_file_name(tmp_name);
    fs::write(&tmp, text)?;
    fs::rename(&tmp, path).inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

/// 設定のうち、保存する名前だけ（Python 版の `{k: v for k, v in settings.items() if k in SETTING_KEYS}`）。
pub fn filter_settings(settings: &Map<String, Value>) -> Map<String, Value> {
    settings
        .iter()
        .filter(|(k, _)| SETTING_KEYS.contains(&k.as_str()))
        .map(|(k, v)| (k.clone(), v.clone()))
        .collect()
}

fn object_mut<'a>(store: &'a mut Map<String, Value>, key: &str) -> &'a mut Map<String, Value> {
    let slot = store.entry(key).or_insert_with(|| Value::Object(Map::new()));
    if !slot.is_object() {
        *slot = Value::Object(Map::new());
    }
    slot.as_object_mut().expect("いまオブジェクトにした")
}

/// Python 版 `upsert_preset`。
pub fn upsert_preset(store: &mut Map<String, Value>, name: &str, settings: &Map<String, Value>) {
    object_mut(store, "presets").insert(name.to_owned(), Value::Object(filter_settings(settings)));
}

/// Python 版 `delete_preset`。
pub fn delete_preset(store: &mut Map<String, Value>, name: &str) {
    object_mut(store, "presets").remove(name);
}

/// Python 版 `set_last_used`。
pub fn set_last_used(store: &mut Map<String, Value>, settings: &Map<String, Value>) {
    store.insert("last_used".into(), Value::Object(filter_settings(settings)));
}

/// 画面に渡す、保存してある設定（前回の設定とプリセット）。値の検査（範囲・選択肢）は画面の側
/// （`src/state/settings.ts` の `normalize`。Python 版 `SettingsModel._normalize`）が行う。
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Prefs {
    pub last_used: Value,
    pub presets: Value,
    pub layout: Layout,
}

/// 窓の配置（物理ピクセル）。最大化していたときは、最大化する前の位置と大きさを残す。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowGeometry {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub maximized: bool,
}

/// window.json の中身。画面の側が持つもの（言語・仕切り）と、Rust の側が持つもの（窓）を 1 つにする。
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Layout {
    pub lang: Option<String>,
    pub window: Option<WindowGeometry>,
    /// ファイル一覧の幅（px）。
    pub files_width: Option<f64>,
    /// 設定の欄の幅（px）。
    pub settings_width: Option<f64>,
    /// 波形と字幕の欄の高さの比。
    pub work_ratio: Option<[f64; 2]>,
    /// ログの欄の高さ（px。0 は隠している）。
    pub log_height: Option<f64>,
}

pub fn load_layout_from(path: &Path) -> Layout {
    fs::read_to_string(path).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

pub fn save_layout_to(path: &Path, layout: &Layout) -> io::Result<()> {
    let text = serde_json::to_string_pretty(layout).map_err(io::Error::other)?;
    write_atomic(path, &text)
}

pub fn load_layout() -> Layout {
    load_layout_from(&layout_path())
}

/// 窓の配置だけを書き換える（言語・仕切りは、ファイルにあるものを残す）。
pub fn save_window(geometry: WindowGeometry) -> io::Result<()> {
    let path = layout_path();
    let mut layout = load_layout_from(&path);
    if geometry.maximized {
        // 最大化した大きさで上書きしない（元に戻したときの大きさを残す）
        match layout.window.as_mut() {
            Some(w) => w.maximized = true,
            None => layout.window = Some(geometry),
        }
    } else {
        layout.window = Some(geometry);
    }
    save_layout_to(&path, &layout)
}

/// 起動したとき: 保存した位置と大きさに戻して、窓を出す（tauri.conf.json で、窓は隠して作る）。
/// 保存した位置が、いまつながっている画面の外なら、位置は戻さない（外した画面の上に開かない）。
pub fn restore_window(window: &tauri::WebviewWindow) {
    if let Some(g) = load_layout().window {
        let on_screen = window.available_monitors().is_ok_and(|ms| {
            ms.iter().any(|m| {
                let (p, s) = (m.position(), m.size());
                let (w, h) = (
                    i32::try_from(s.width).unwrap_or(i32::MAX),
                    i32::try_from(s.height).unwrap_or(i32::MAX),
                );
                g.x >= p.x
                    && g.y >= p.y
                    && g.x < p.x.saturating_add(w)
                    && g.y < p.y.saturating_add(h)
            })
        });
        if g.width >= 200 && g.height >= 200 {
            let _ = window.set_size(tauri::PhysicalSize::new(g.width, g.height));
        }
        if on_screen {
            let _ = window.set_position(tauri::PhysicalPosition::new(g.x, g.y));
        }
        if g.maximized {
            let _ = window.maximize();
        }
    }
    let _ = window.show();
}

/// 閉じるとき: 窓の位置と大きさを保存する（最小化しているときは、位置が画面の外なので保存しない）。
pub fn remember_window(window: &tauri::Window) {
    if window.is_minimized().unwrap_or(false) {
        return;
    }
    let maximized = window.is_maximized().unwrap_or(false);
    if let (Ok(pos), Ok(size)) = (window.outer_position(), window.inner_size()) {
        let _ = save_window(WindowGeometry {
            x: pos.x,
            y: pos.y,
            width: size.width,
            height: size.height,
            maximized,
        });
    }
}

// ── 画面から呼ぶコマンド ──

#[tauri::command]
pub fn load_prefs() -> Prefs {
    let store = load_store_from(&store_path());
    let get = |k: &str| {
        store.get(k).filter(|v| v.is_object()).cloned().unwrap_or_else(|| Value::Object(Map::new()))
    };
    Prefs { last_used: get("last_used"), presets: get("presets"), layout: load_layout() }
}

/// プリセットを保存し、保存後のプリセットの一覧を返す。
#[tauri::command]
pub fn save_preset(name: String, settings: Map<String, Value>) -> Result<Value, String> {
    let path = store_path();
    let mut store = load_store_from(&path);
    upsert_preset(&mut store, &name, &settings);
    save_store_to(&path, &store).map_err(|e| e.to_string())?;
    Ok(store.get("presets").cloned().unwrap_or_default())
}

/// プリセットを消し、消したあとのプリセットの一覧を返す。
#[tauri::command]
pub fn delete_preset_named(name: String) -> Result<Value, String> {
    let path = store_path();
    let mut store = load_store_from(&path);
    delete_preset(&mut store, &name);
    save_store_to(&path, &store).map_err(|e| e.to_string())?;
    Ok(store.get("presets").cloned().unwrap_or_default())
}

/// 前回の設定を保存する（窓を閉じるとき。Python 版 `exit_now`）。
#[tauri::command]
pub fn save_last_used(settings: Map<String, Value>) -> Result<(), String> {
    let path = store_path();
    let mut store = load_store_from(&path);
    set_last_used(&mut store, &settings);
    save_store_to(&path, &store).map_err(|e| e.to_string())
}

/// 画面の側の配置（言語・仕切り）を保存する。窓の位置と大きさは、Rust の側が閉じるときに書く。
#[tauri::command]
pub fn save_layout(layout: Layout) -> Result<(), String> {
    let path = layout_path();
    let window = load_layout_from(&path).window;
    save_layout_to(&path, &Layout { window, ..layout }).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir =
            std::env::temp_dir().join(format!("snipsync-prefs-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn obj(v: Value) -> Map<String, Value> {
        v.as_object().unwrap().clone()
    }

    #[test]
    fn missing_or_broken_file_gives_the_empty_shape() {
        let dir = temp_dir("broken");
        let p = dir.join("presets.json");
        assert_eq!(
            Value::Object(load_store_from(&p)),
            serde_json::json!({"version": 1, "last_used": {}, "presets": {}})
        );
        fs::write(&p, "[1, 2").unwrap();
        assert_eq!(load_store_from(&p).len(), 3);
        fs::write(&p, "[1, 2]").unwrap();
        assert_eq!(load_store_from(&p)["presets"], serde_json::json!({}));
    }

    #[test]
    fn reads_a_file_written_by_the_python_version_and_keeps_unknown_keys() {
        // Python 版 json.dumps(store, ensure_ascii=False, indent=2) の出力と同じ形
        let dir = temp_dir("python");
        let p = dir.join("presets.json");
        let python = "{\n  \"version\": 1,\n  \"presets\": {\n    \"large-v3, GPU-on, 話者自動分離\": {\n      \"margin\": 0.2,\n      \"model\": \"large-v3\",\n      \"speed\": 8.0\n    }\n  },\n  \"last_used\": {\n    \"margin\": 0.2,\n    \"threshold\": 4.0\n  },\n  \"future\": [1]\n}";
        fs::write(&p, python).unwrap();
        let mut store = load_store_from(&p);
        assert_eq!(store["presets"]["large-v3, GPU-on, 話者自動分離"]["model"], "large-v3");
        set_last_used(
            &mut store,
            &obj(serde_json::json!({"margin": 0.5, "lang": "en", "review": true})),
        );
        save_store_to(&p, &store).unwrap();
        let back: Value = serde_json::from_str(&fs::read_to_string(&p).unwrap()).unwrap();
        assert_eq!(back["future"], serde_json::json!([1]));
        assert_eq!(back["presets"]["large-v3, GPU-on, 話者自動分離"]["speed"], 8.0);
        // 保存する名前だけが残る（lang は設定ではない）
        assert_eq!(back["last_used"], serde_json::json!({"margin": 0.5, "review": true}));
        // 浮動小数は Python と同じく 8.0 と書く（整数にしない）
        assert!(fs::read_to_string(&p).unwrap().contains("\"speed\": 8.0"));
        assert!(!dir.join("presets.json.part").exists());
    }

    #[test]
    fn presets_are_filtered_and_can_be_deleted() {
        let mut store = Map::new();
        upsert_preset(&mut store, "a", &obj(serde_json::json!({"model": "small", "unknown": 1})));
        assert_eq!(store["presets"], serde_json::json!({"a": {"model": "small"}}));
        delete_preset(&mut store, "a");
        delete_preset(&mut store, "missing");
        assert_eq!(store["presets"], serde_json::json!({}));
    }

    #[test]
    fn setting_keys_match_the_python_list() {
        // Python 版 presets.SETTING_KEYS（25 個）。gui/settings.py の Settings の全項目と同じ集合
        let mut keys = SETTING_KEYS.to_vec();
        keys.sort_unstable();
        keys.dedup();
        assert_eq!(keys.len(), 25);
    }

    #[test]
    fn layout_roundtrips_and_tolerates_missing_fields() {
        let dir = temp_dir("layout");
        let p = dir.join("window.json");
        assert_eq!(load_layout_from(&p), Layout::default());
        fs::write(&p, r#"{"lang":"en","filesWidth":300}"#).unwrap();
        let l = load_layout_from(&p);
        assert_eq!(l.lang.as_deref(), Some("en"));
        assert_eq!(l.files_width, Some(300.0));
        assert_eq!(l.window, None);
        save_layout_to(&p, &Layout { log_height: Some(0.0), ..l.clone() }).unwrap();
        assert_eq!(load_layout_from(&p).log_height, Some(0.0));
    }

    #[test]
    fn app_dir_follows_python() {
        let home = Path::new(r"C:\Users\x");
        assert_eq!(
            app_dir_from(Some(std::ffi::OsStr::new(r"C:\A")), home),
            PathBuf::from(r"C:\A\SnipSync")
        );
        assert_eq!(app_dir_from(Some(std::ffi::OsStr::new("")), home), home.join(".snipsync"));
        assert_eq!(app_dir_from(None, home), home.join(".snipsync"));
    }
}
