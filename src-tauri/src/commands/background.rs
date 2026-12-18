//! The wallpapers the welcome screen can be given, kept on disk.
//!
//! Downloaded here rather than in the window. A picture is a few megabytes and
//! a video can be a hundred, and every one of those bytes would otherwise
//! cross the IPC boundary as a JSON array of numbers on its way to being
//! written. What goes back is a path, which the asset protocol serves to the
//! webview straight from disk — streamed, for a video, rather than held a
//! second time in the window's memory.
//!
//! One file per wallpaper, named by the id the window gave it, and the list of
//! them in a file beside the folder. The list was the window's business once,
//! kept with the settings in the webview's local storage — which is storage the
//! system is free to clear, and did. A preference survives being reset; a list
//! of addresses somebody went and found does not.

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, UNIX_EPOCH};
use tauri::{AppHandle, Manager};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// The whole download. A video over a hotel connection is a slow thing that is
/// still working, and a wallpaper is never urgent.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(600);

/// Past any wallpaper, and short of a film somebody pointed this at by mistake.
const MAX_BYTES: u64 = 256 * 1024 * 1024;

/// What the welcome screen can draw: the `content-type` it arrives under, the
/// extension it is kept as, and which element the window draws it with.
///
/// Only formats every webview this ships on plays. QuickTime is missing for
/// the reason the editor's preview leaves out TIFF: it plays in WKWebView and
/// nowhere else, so allowing it would mean a wallpaper on macOS and a black
/// rectangle on Linux.
const MEDIA: &[(&str, &str, &str)] = &[
    ("image/png", "png", "image"),
    ("image/jpeg", "jpg", "image"),
    ("image/webp", "webp", "image"),
    ("image/avif", "avif", "image"),
    ("image/gif", "gif", "image"),
    ("image/bmp", "bmp", "image"),
    ("video/mp4", "mp4", "video"),
    ("video/webm", "webm", "video"),
    ("video/ogg", "ogv", "video"),
];

/// A stored wallpaper, as the window needs it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Background {
    /// Where it is on disk; the window turns this into a URL the webview can
    /// read. Inside the asset protocol's scope, and nothing else is.
    pub path: String,
    /// `image` or `video` — which element draws it.
    pub kind: String,
    /// When it was written. A wallpaper re-fetched at the same address keeps
    /// the path it had, and a webview asked for a URL it has already seen is
    /// within its rights to draw the old one.
    pub version: u64,
}

fn figy_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let home = app
        .path()
        .home_dir()
        .map_err(|e| format!("Could not find your home folder: {e}"))?;
    let dir = home.join(".figyterm");
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    Ok(dir)
}

/// Beside the folder and not in it: `prune_backgrounds` sweeps that folder by
/// file name, and the list is not one of the wallpapers.
fn library_path(app: &AppHandle) -> Result<PathBuf, String> {
    Ok(figy_dir(app)?.join("backgrounds.json"))
}

fn backgrounds_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = figy_dir(app)?.join("backgrounds");
    fs::create_dir_all(&dir).map_err(|e| format!("Could not create {}: {e}", dir.display()))?;
    Ok(dir)
}

/// The id becomes a file name, so anything but a plain one would be the window
/// choosing a path of its own.
fn checked(id: &str) -> Result<&str, String> {
    let plain = !id.is_empty()
        && id.len() <= 64
        && id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_');
    if plain {
        Ok(id)
    } else {
        Err(format!("{id} is not a wallpaper name"))
    }
}

fn kind_for_extension(extension: &str) -> Option<&'static str> {
    MEDIA
        .iter()
        .find(|(_, ext, _)| *ext == extension)
        .map(|(_, _, kind)| *kind)
}

/// The format the address itself claims, when the server will not say.
///
/// Plenty of hosts answer for a file with `application/octet-stream` — object
/// storage does it by default, and so do GitHub's release assets — and
/// refusing those would mean refusing half the addresses anybody has. The name
/// at the end of the address is the next best evidence, and it is only
/// consulted when the `content-type` was no evidence at all.
fn extension_from_url(url: &str) -> Option<&'static str> {
    let name = url.split(['?', '#']).next()?.rsplit('/').next()?;
    let claimed = name.rsplit_once('.')?.1.to_ascii_lowercase();
    // The extensions people write that are not the ones files are kept under.
    let claimed = match claimed.as_str() {
        "jpeg" => "jpg",
        "ogg" => "ogv",
        other => other,
    };
    MEDIA
        .iter()
        .find(|(_, extension, _)| *extension == claimed)
        .map(|(_, extension, _)| *extension)
}

/// Every file this id could be stored as. The format is not known until the
/// server has answered, so the extension is part of what is looked up.
fn candidates(dir: &PathBuf, id: &str) -> Vec<PathBuf> {
    MEDIA
        .iter()
        .map(|(_, extension, _)| dir.join(format!("{id}.{extension}")))
        .collect()
}

fn written_at(path: &PathBuf) -> u64 {
    fs::metadata(path)
        .and_then(|meta| meta.modified())
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|since| since.as_millis() as u64)
        .unwrap_or(0)
}

fn describe(path: PathBuf) -> Option<Background> {
    let kind = kind_for_extension(path.extension()?.to_str()?)?;
    Some(Background {
        version: written_at(&path),
        path: path.to_string_lossy().to_string(),
        kind: kind.to_string(),
    })
}

fn too_large(bytes: u64) -> String {
    format!(
        "That file is {} MB — the limit is {} MB.",
        bytes / 1_048_576,
        MAX_BYTES / 1_048_576
    )
}

/// Downloads what is at `url` and keeps it as `id`, replacing what that id had.
///
/// Every refusal is a sentence worth showing: an address somebody typed is
/// wrong in a particular way, and "that didn't work" answers none of them.
#[tauri::command(async)]
pub async fn save_background(app: AppHandle, id: String, url: String) -> Result<Background, String> {
    checked(&id)?;

    let client = reqwest::Client::builder()
        .connect_timeout(CONNECT_TIMEOUT)
        .timeout(REQUEST_TIMEOUT)
        .user_agent(concat!("Figylo/", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| format!("Could not create HTTP client: {e}"))?;

    let response = client.get(&url).send().await.map_err(|e| {
        if e.is_timeout() {
            "That address took too long to answer.".to_string()
        } else if e.is_connect() {
            "That address could not be reached.".to_string()
        } else {
            format!("That address could not be fetched: {e}")
        }
    })?;

    let status = response.status();
    if !status.is_success() {
        return Err(format!("That address answered {}.", status.as_u16()));
    }

    let content_type = response
        .headers()
        .get(reqwest::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();

    // A type we know settles it. One that says nothing — no header at all, or
    // the `application/octet-stream` that object storage answers with — sends
    // the question to the address. A type that says something else, `text/html`
    // most of all, is believed: that is a page, not a picture.
    let unhelpful = content_type.is_empty()
        || content_type.starts_with("application/")
        || content_type.starts_with("binary/");

    let extension = MEDIA
        .iter()
        .find(|(mime, _, _)| *mime == content_type)
        .map(|(_, extension, _)| *extension)
        .or_else(|| if unhelpful { extension_from_url(&url) } else { None })
        .ok_or_else(|| {
            if content_type.is_empty() {
                "That address did not say what it answered with, and its name does not end in a format Figylo can draw.".to_string()
            } else {
                format!("{content_type} is not a picture or video Figylo can draw.")
            }
        })?;

    // Before the body, when the server says so: the point of a limit is not
    // having the thing in memory.
    if let Some(length) = response.content_length() {
        if length > MAX_BYTES {
            return Err(too_large(length));
        }
    }

    let bytes = response
        .bytes()
        .await
        .map_err(|e| format!("That file could not be downloaded: {e}"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(too_large(bytes.len() as u64));
    }

    // The same id in another format is the same wallpaper, and two files for
    // it would leave the older one to be found first.
    remove_background(app.clone(), id.clone())?;

    let path = backgrounds_dir(&app)?.join(format!("{id}.{extension}"));
    fs::write(&path, &bytes).map_err(|e| format!("Could not save that file: {e}"))?;

    describe(path).ok_or_else(|| "That file could not be stored.".to_string())
}

#[tauri::command]
pub fn read_background(app: AppHandle, id: String) -> Option<Background> {
    checked(&id).ok()?;
    let dir = backgrounds_dir(&app).ok()?;
    let path = candidates(&dir, &id).into_iter().find(|path| path.is_file())?;
    describe(path)
}

#[tauri::command]
pub fn remove_background(app: AppHandle, id: String) -> Result<(), String> {
    checked(&id)?;
    let dir = backgrounds_dir(&app)?;
    for path in candidates(&dir, &id) {
        if path.is_file() {
            fs::remove_file(&path).map_err(|e| format!("Could not remove {}: {e}", path.display()))?;
        }
    }
    Ok(())
}

/// A wallpaper on the list: what it is called and where it came from.
///
/// The bytes are not here. An entry outlives its file — a list copied to
/// another machine is a list of addresses worth fetching again — and that is
/// the whole reason the address is kept rather than thrown away after the
/// first download.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Wallpaper {
    id: String,
    label: String,
    url: String,
}

/// The wallpapers somebody added, and which one the welcome screen is showing.
///
/// `selected` can name one of these or one of the three Figylo ships, which
/// the window knows about and this does not.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    selected: Option<String>,
    added: Vec<Wallpaper>,
}

/// The list, or an empty one.
///
/// Never an error: a file that is missing, unreadable or was written by
/// something else reads as no wallpapers, which is where everybody starts.
#[tauri::command]
pub fn read_library(app: AppHandle) -> Library {
    library_path(&app)
        .and_then(|path| fs::read_to_string(path).map_err(|e| e.to_string()))
        .ok()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

/// Writes the list, whole.
///
/// Through a temporary file and a rename, because the alternative to an old
/// list is not a new one — it is half a list, from a write that was interrupted
/// by the shutdown this file exists to survive.
#[tauri::command]
pub fn write_library(app: AppHandle, library: Library) -> Result<(), String> {
    let path = library_path(&app)?;
    let json = serde_json::to_string_pretty(&library).map_err(|e| e.to_string())?;
    let writing = path.with_extension("writing");
    fs::write(&writing, json).map_err(|e| format!("Could not save your wallpapers: {e}"))?;
    fs::rename(&writing, &path).map_err(|e| format!("Could not save your wallpapers: {e}"))
}

/// Throws away every file whose id is no longer on the window's list.
///
/// A delete that failed, a wallpaper from a version that named its files
/// differently: without this they are megabytes nobody can see or reach.
#[tauri::command]
pub fn prune_backgrounds(app: AppHandle, keep: Vec<String>) -> Result<(), String> {
    let entries = fs::read_dir(backgrounds_dir(&app)?).map_err(|e| e.to_string())?;
    for path in entries
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.is_file())
    {
        let id = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .unwrap_or_default()
            .to_string();
        if !keep.contains(&id) {
            let _ = fs::remove_file(&path);
        }
    }
    Ok(())
}
