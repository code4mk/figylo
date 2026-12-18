//! The window's settings, kept where they last.
//!
//! Opaque on purpose: what a setting means, what the defaults are and how an
//! older shape is migrated are all the window's business, and nothing here
//! would be improved by knowing. This is a file that holds whatever was given
//! to it and hands it back.
//!
//! The window keeps a copy in the webview's local storage as well, because
//! that one can be read without waiting and so is what the first paint uses.
//! See `src/stores/settingsStore.ts`.

use super::figy_home::{figy_dir, write_file};
use serde_json::Value;
use std::fs;
use std::path::PathBuf;
use tauri::AppHandle;

fn settings_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(figy_dir(app)?.join("settings.json"))
}

/// The stored settings, or nothing at all.
///
/// Nothing is an answer the window knows what to do with — it is a first
/// launch, and its own defaults are what it starts from. So a file that is
/// missing, unreadable or not JSON all come back the same way, rather than as
/// an error nobody could act on differently.
#[tauri::command]
pub fn read_settings(app: AppHandle) -> Option<Value> {
    settings_path(&app)
        .and_then(|path| fs::read_to_string(path).map_err(|e| e.to_string()))
        .ok()
        .and_then(|json| serde_json::from_str(&json).ok())
}

#[tauri::command]
pub fn write_settings(app: AppHandle, settings: Value) -> Result<(), String> {
    let path = settings_path(&app)?;
    let json = serde_json::to_string_pretty(&settings).map_err(|e| e.to_string())?;
    write_file(&path, &json)
}
