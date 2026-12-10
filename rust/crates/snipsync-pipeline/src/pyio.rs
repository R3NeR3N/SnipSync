//! Python 版（Windows）のファイルの読み書きと、同じバイト列にするための小物。
//!
//! Python 版は、字幕・文字起こし・書き換えた XML をテキストモード（`open(..., "w")`・`write_text`・
//! `ElementTree.write`）で書く。Windows では改行 `\n` が `\r\n` になる。読むとき（`read_text`）は、`\r\n` と
//! `\r` を `\n` にする。

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

/// Python の `Path.write_text(text, encoding="utf-8")`（Windows）。
pub(crate) fn write_text(path: &Path, text: &str) -> io::Result<()> {
    fs::write(path, text.replace('\n', "\r\n"))
}

/// Python の `Path.read_text(encoding="utf-8")`（改行を `\n` にそろえる）。UTF-8 でなければ失敗。
pub(crate) fn read_text(path: &Path) -> io::Result<String> {
    let text = String::from_utf8(fs::read(path)?)
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    Ok(text.replace("\r\n", "\n").replace('\r', "\n"))
}

/// Python の `str(Path(p))`（Windows）: 区切りを `\` にそろえた文字列。
pub(crate) fn win_str(path: &Path) -> String {
    path.to_string_lossy().replace('/', "\\")
}

/// Python の `PureWindowsPath` の `==`（大文字・小文字と、区切りの `/`・`\` を区別しない）。
pub(crate) fn same_path(a: &Path, b: &Path) -> bool {
    let norm = |p: &Path| win_str(p).trim_end_matches('\\').to_lowercase();
    norm(a) == norm(b)
}

/// Python の `shutil.rmtree(path, ignore_errors=True)`。
pub(crate) fn rmtree_quiet(path: &Path) {
    let _ = fs::remove_dir_all(path);
}

/// Python の `shutil.move(src, dst)`（dst は無いものとする）。名前の付け替えができない（別のドライブ）ときは、
/// 写してから元を消す。
pub(crate) fn move_path(src: &Path, dst: &Path) -> io::Result<()> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        Err(_) if src.is_dir() => {
            copy_tree(src, dst)?;
            fs::remove_dir_all(src)
        }
        Err(_) => {
            fs::copy(src, dst)?;
            fs::remove_file(src)
        }
    }
}

fn copy_tree(src: &Path, dst: &Path) -> io::Result<()> {
    fs::create_dir(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let to: PathBuf = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_tree(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), &to)?;
        }
    }
    Ok(())
}

/// 消す（無ければ何もしない。Python の `unlink(missing_ok=True)` と、失敗を握りつぶす `try: … except: pass`）。
pub(crate) fn remove_quiet(path: &Path) {
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}
