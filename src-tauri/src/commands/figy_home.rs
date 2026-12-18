//! Figylo's own folder in the user's home, and the careful way files go into it.
//!
//! What lives here is what the window cannot afford to lose: its settings, and
//! the list of wallpapers somebody collected. The window has the webview's
//! local storage too, and that is where both of these used to live on their
//! own — storage the system clears when it decides the origin has gone cold,
//! and whose writes are flushed on a timer a shutdown does not wait for.

use std::fs;
use std::path::{Path, PathBuf};
use tauri::{AppHandle, Manager};

pub fn figy_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let home = app
        .path()
        .home_dir()
        .map_err(|e| format!("Could not find your home folder: {e}"))?;
    let dir = home.join(".figyterm");
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    Ok(dir)
}

/// Writes through a temporary file and a rename.
///
/// The alternative to an old file is not a new one — it is half a file, from a
/// write interrupted by the shutdown these files exist to survive. A rename is
/// the one operation a filesystem will not do by halves.
pub fn write_file(path: &Path, contents: &str) -> Result<(), String> {
    let writing = path.with_extension("writing");
    fs::write(&writing, contents).map_err(|e| format!("Could not write {}: {e}", path.display()))?;
    fs::rename(&writing, path).map_err(|e| format!("Could not write {}: {e}", path.display()))
}
