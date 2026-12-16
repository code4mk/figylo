//! The picture behind the welcome screen, kept on disk.
//!
//! The window does the downloading — it has the address, the network and the
//! person waiting — and hands the bytes here, so every launch after the first
//! draws the picture without going out to the internet for it.
//!
//! One picture at a time. The directory holds the one in use and nothing else,
//! which is what lets a read happen without the window having to say which file
//! it wants: settings remember an address, and an address is not a file name.

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::Serialize;
use std::fs;
use std::path::PathBuf;

fn backgrounds_dir() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".to_string());
    let dir = PathBuf::from(home).join(".figyterm").join("backgrounds");
    if !dir.exists() {
        let _ = fs::create_dir_all(&dir);
    }
    dir
}

/// The stored picture, base64 so the window can make a `src` of it.
///
/// `file` carries the extension it was saved under. The window turns that into
/// a MIME type rather than this doing it, because the table of which formats a
/// webview can draw is already there.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct StoredBackground {
    pub file: String,
    pub data: String,
}

/// The extension becomes a file name, so anything but a plain one would be the
/// window choosing a path of its own.
fn valid_extension(extension: &str) -> bool {
    !extension.is_empty()
        && extension.len() <= 5
        && extension.chars().all(|c| c.is_ascii_alphanumeric())
}

fn stored_file() -> Option<PathBuf> {
    fs::read_dir(backgrounds_dir())
        .ok()?
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .find(|path| path.is_file())
}

#[tauri::command]
pub fn save_background_image(extension: String, data: Vec<u8>) -> Result<(), String> {
    if !valid_extension(&extension) {
        return Err(format!("{extension} is not a picture format"));
    }
    clear_background_image()?;
    fs::write(
        backgrounds_dir().join(format!("background.{extension}")),
        data,
    )
    .map_err(|e| e.to_string())
}

/// `async` because base64 over a few megabytes is long enough to be felt on the
/// main thread, and a wallpaper is reliably a few megabytes.
#[tauri::command(async)]
pub fn read_background_image() -> Option<StoredBackground> {
    let path = stored_file()?;
    let bytes = fs::read(&path).ok()?;
    Some(StoredBackground {
        file: path.file_name()?.to_string_lossy().to_string(),
        data: BASE64.encode(&bytes),
    })
}

#[tauri::command]
pub fn clear_background_image() -> Result<(), String> {
    let entries = fs::read_dir(backgrounds_dir()).map_err(|e| e.to_string())?;
    for path in entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
    {
        fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}
