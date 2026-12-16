//! Figy Auth's IPC surface. The vault itself is in `src/vault/`.
//!
//! Thin on purpose: every one of these is a lock, a call into `queries`, and
//! the answer. What is worth saying about the shape:
//!
//! - **No command returns a secret** except [`vault_reveal`], which is named
//!   for what it does and writes an event every time it is called.
//! - **`vault_add` takes a collection**, and there is no overload that does
//!   not. An entry with nowhere to be is the thing the whole two-level model
//!   exists to make impossible, and a command that quietly picked somewhere
//!   sensible would put it back.
//! - **Ranks arrive from the webview**, computed by `services/api/rank.ts`.
//!
//! `#[tauri::command(async)]` throughout, as the store's commands are: these
//! touch SQLite behind a mutex, and running them on the main thread would let
//! a slow disk block the window's event loop.

use std::sync::Mutex;
use tauri::{AppHandle, Manager, State};

use crate::vault::model::{Algorithm, Code, Event, Kind, Snapshot};
use crate::vault::queries::{self, NewAccount};
use crate::vault::{export, import, now_ms, rank, scan, uri, VaultResult, VaultState};

/// Everything the window needs to draw itself.
#[tauri::command(async)]
pub fn vault_bootstrap(app: AppHandle, state: State<'_, VaultState>) -> VaultResult<Snapshot> {
    state.with(&app, queries::snapshot)
}

/// Where the database is, for the Settings pane's "show in folder".
#[tauri::command(async)]
pub fn vault_path(app: AppHandle, state: State<'_, VaultState>) -> VaultResult<String> {
    Ok(state.data_path(&app)?.to_string_lossy().to_string())
}

// ─── Collections ─────────────────────────────────────────────────────────────

#[tauri::command(async)]
pub fn vault_collection_create(
    app: AppHandle,
    state: State<'_, VaultState>,
    name: String,
    description: String,
    accent: Option<String>,
    rank: String,
) -> VaultResult<String> {
    if name.trim().is_empty() {
        return Err("A collection needs a name.".into());
    }
    state.with(&app, |connection| {
        queries::create_collection(connection, &name, &description, accent.as_deref(), &rank)
    })
}

#[tauri::command(async)]
pub fn vault_collection_update(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
    name: String,
    description: String,
    accent: Option<String>,
) -> VaultResult<()> {
    if name.trim().is_empty() {
        return Err("A collection needs a name.".into());
    }
    state.with(&app, |connection| {
        queries::update_collection(connection, &id, &name, &description, accent.as_deref())
    })
}

/// Deletes a client's set and everything in it. Tombstones, so Trash can show
/// them and [`vault_collection_restore`] can put back exactly these.
#[tauri::command(async)]
pub fn vault_collection_delete(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
) -> VaultResult<()> {
    state.with(&app, |connection| {
        queries::delete_collection(connection, &id)
    })
}

#[tauri::command(async)]
pub fn vault_collection_restore(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
) -> VaultResult<()> {
    state.with(&app, |connection| {
        queries::restore_collection(connection, &id)
    })
}

#[tauri::command(async)]
pub fn vault_collection_reorder(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
    rank: String,
) -> VaultResult<()> {
    state.with(&app, |connection| {
        queries::reorder_collection(connection, &id, &rank)
    })
}

/// Remembers which collection the window is on, so it reopens there.
#[tauri::command(async)]
pub fn vault_collection_select(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
) -> VaultResult<()> {
    state.with(&app, |connection| {
        queries::set_meta(connection, "selected_collection", &id)
    })
}

// ─── Entries ─────────────────────────────────────────────────────────────────

/// Adds an entry from its parts, as the "type it in by hand" form sends them.
#[allow(clippy::too_many_arguments)]
#[tauri::command(async)]
pub fn vault_add(
    app: AppHandle,
    state: State<'_, VaultState>,
    collection_id: String,
    issuer: String,
    label: String,
    kind: Kind,
    secret: String,
    algorithm: Algorithm,
    digits: u8,
    period: u32,
    counter: i64,
    notes: String,
    rank: String,
) -> VaultResult<String> {
    if label.trim().is_empty() && issuer.trim().is_empty() {
        return Err("Give this entry a name, so you can tell it apart from the others.".into());
    }

    state.with(&app, |connection| {
        queries::create_account(
            connection,
            &NewAccount {
                collection_id: collection_id.clone(),
                issuer: issuer.clone(),
                label: label.clone(),
                kind,
                secret: secret.clone(),
                algorithm,
                digits,
                period,
                counter,
                notes: notes.clone(),
                rank: rank.clone(),
            },
        )
    })
}

/// Adds an entry from a pasted `otpauth://` link — the ordinary path, since
/// that is what a QR code carries.
#[tauri::command(async)]
pub fn vault_add_uri(
    app: AppHandle,
    state: State<'_, VaultState>,
    collection_id: String,
    uri: String,
    rank: String,
) -> VaultResult<String> {
    let parsed = uri::parse(&uri)?;

    state.with(&app, |connection| {
        queries::create_account(
            connection,
            &NewAccount {
                collection_id: collection_id.clone(),
                issuer: parsed.issuer.clone(),
                label: parsed.label.clone(),
                kind: parsed.kind,
                secret: parsed.secret.clone(),
                algorithm: parsed.algorithm,
                digits: parsed.digits,
                period: parsed.period,
                counter: parsed.counter,
                notes: String::new(),
                rank: rank.clone(),
            },
        )
    })
}

/// Everything about an entry except its secret: changing that is a different
/// account, not an edit.
#[allow(clippy::too_many_arguments)]
#[tauri::command(async)]
pub fn vault_update(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
    issuer: String,
    label: String,
    notes: String,
    icon: Option<String>,
    pinned: bool,
) -> VaultResult<()> {
    state.with(&app, |connection| {
        queries::update_account(
            connection,
            &id,
            &issuer,
            &label,
            &notes,
            icon.as_deref(),
            pinned,
        )
    })
}

#[tauri::command(async)]
pub fn vault_move(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
    collection_id: String,
    rank: String,
) -> VaultResult<()> {
    state.with(&app, |connection| {
        queries::move_account(connection, &id, &collection_id, &rank)
    })
}

#[tauri::command(async)]
pub fn vault_reorder(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
    rank: String,
) -> VaultResult<()> {
    state.with(&app, |connection| {
        queries::reorder_account(connection, &id, &rank)
    })
}

#[tauri::command(async)]
pub fn vault_delete(app: AppHandle, state: State<'_, VaultState>, id: String) -> VaultResult<()> {
    state.with(&app, |connection| queries::delete_account(connection, &id))
}

#[tauri::command(async)]
pub fn vault_restore(app: AppHandle, state: State<'_, VaultState>, id: String) -> VaultResult<()> {
    state.with(&app, |connection| queries::restore_account(connection, &id))
}

// ─── Codes ───────────────────────────────────────────────────────────────────

/// The codes for everything on screen, in one call.
///
/// The clock is read here rather than taken from the webview: a window whose
/// JavaScript clock has drifted would otherwise ask for codes from the wrong
/// period and be told, convincingly, that they are current.
#[tauri::command(async)]
pub fn vault_codes(
    app: AppHandle,
    state: State<'_, VaultState>,
    ids: Vec<String>,
) -> VaultResult<Vec<Code>> {
    let at = now_ms();
    state.with(&app, |connection| queries::codes(connection, &ids, at))
}

/// Records that a code was copied — for the "last used" line and the sort.
#[tauri::command(async)]
pub fn vault_used(app: AppHandle, state: State<'_, VaultState>, id: String) -> VaultResult<()> {
    state.with(&app, |connection| queries::touch(connection, &id))
}

/// Advances a counter-based entry. The counter is committed before the code
/// comes back.
#[tauri::command(async)]
pub fn vault_advance(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
) -> VaultResult<Code> {
    state.with(&app, |connection| queries::advance(connection, &id))
}

/// Finds where a drifted token actually is, from a code read off it.
#[tauri::command(async)]
pub fn vault_resync(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
    code: String,
) -> VaultResult<i64> {
    state.with(&app, |connection| {
        queries::resync(connection, &id, &code)
    })
}

/// The secret itself, for the reveal panel and for a QR somebody's phone will
/// read. Writes an event on every call.
#[tauri::command(async)]
pub fn vault_reveal(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
) -> VaultResult<String> {
    state.with(&app, |connection| queries::reveal(connection, &id))
}

// ─── In and out ──────────────────────────────────────────────────────────────

/// What an import would do, without doing it.
///
/// **No secret is in here.** The preview carries what somebody needs to decide
/// — who the account is with, and whether it is already in the vault — and
/// then [`vault_import_apply`] reads the same text again in Rust. Sending the
/// parsed secrets out to the window so they could be sent back would put every
/// secret in the file through the webview twice for no reason at all.
#[derive(serde::Serialize)]
pub struct ImportPreview {
    pub source: String,
    pub unreadable: usize,
    pub rows: Vec<ImportRow>,
}

#[derive(serde::Serialize)]
pub struct ImportRow {
    pub issuer: String,
    pub label: String,
    /// `new`, `here` (already in the chosen collection) or `elsewhere`.
    pub status: String,
    /// Which collection it is already in, when that is not the chosen one.
    pub collection: String,
}

/// Either what somebody pasted, or a file they chose.
///
/// A chosen file is read **here**, not in the window. An export from another
/// authenticator is a file full of secrets, and there is no reason for it to
/// pass through the webview on its way to a parser that lives in Rust.
fn source(text: &str, path: Option<&str>) -> VaultResult<String> {
    let Some(path) = path else {
        return Ok(text.to_string());
    };

    // A picture is a screenshot of a setup QR, which decodes to the same
    // links a text export holds — so it becomes text here and everything
    // downstream is unchanged.
    let path = std::path::Path::new(path);
    if scan::is_picture(path) {
        return scan::read(path);
    }
    std::fs::read_to_string(path).map_err(|_| "That file could not be read.".to_string())
}

#[tauri::command(async)]
pub fn vault_import_preview(
    app: AppHandle,
    state: State<'_, VaultState>,
    collection_id: String,
    text: String,
    path: Option<String>,
) -> VaultResult<ImportPreview> {
    let found = import::read(&source(&text, path.as_deref())?)?;

    state.with(&app, |connection| {
        let collections = queries::collections(connection)?;
        let here = queries::accounts(connection, false)?;

        let mut rows = Vec::with_capacity(found.entries.len());
        for entry in &found.entries {
            let existing = here.iter().find(|account| {
                queries::reveal(connection, &account.id)
                    .is_ok_and(|secret| secret == entry.secret)
            });

            let (status, collection) = match existing {
                Some(account) if account.collection_id == collection_id => {
                    ("here", String::new())
                }
                Some(account) => (
                    "elsewhere",
                    collections
                        .iter()
                        .find(|candidate| candidate.id == account.collection_id)
                        .map(|candidate| candidate.name.clone())
                        .unwrap_or_default(),
                ),
                None => ("new", String::new()),
            };

            rows.push(ImportRow {
                issuer: entry.issuer.clone(),
                label: entry.label.clone(),
                status: status.to_string(),
                collection,
            });
        }

        Ok(ImportPreview {
            source: found.source.to_string(),
            unreadable: found.skipped,
            rows,
        })
    })
}

/// Adds everything new in `text` to one collection, in one transaction.
///
/// An import that half-happened is the worst outcome here: somebody would have
/// to work out which of forty accounts arrived before deciding whether it is
/// safe to turn the old authenticator off.
#[tauri::command(async)]
pub fn vault_import_apply(
    app: AppHandle,
    state: State<'_, VaultState>,
    collection_id: String,
    text: String,
    path: Option<String>,
) -> VaultResult<usize> {
    let found = import::read(&source(&text, path.as_deref())?)?;

    state.with_mut(&app, |connection| {
        let transaction = connection
            .transaction()
            .map_err(|_| "The vault would not open for writing.")?;

        let mut ranks: Vec<String> = queries::accounts(&transaction, false)?
            .into_iter()
            .filter(|account| account.collection_id == collection_id)
            .map(|account| account.rank)
            .collect();
        ranks.sort();

        let here: Vec<_> = queries::accounts(&transaction, false)?
            .into_iter()
            .filter(|account| account.collection_id == collection_id)
            .collect();

        let mut added = 0;
        for entry in &found.entries {
            let duplicate = here.iter().any(|account| {
                queries::reveal(&transaction, &account.id)
                    .is_ok_and(|secret| secret == entry.secret)
            });
            if duplicate {
                continue;
            }

            let next = rank::after(&ranks);
            queries::create_account(
                &transaction,
                &NewAccount {
                    collection_id: collection_id.clone(),
                    issuer: entry.issuer.clone(),
                    label: entry.label.clone(),
                    secret: entry.secret.clone(),
                    kind: entry.kind,
                    algorithm: entry.algorithm,
                    digits: entry.digits,
                    period: entry.period,
                    counter: entry.counter,
                    notes: String::new(),
                    rank: next.clone(),
                },
            )?;
            ranks.push(next);
            added += 1;
        }

        queries::record(
            &transaction,
            "import",
            None,
            Some(&format!("{} from {}", added, found.source)),
        )?;
        transaction
            .commit()
            .map_err(|_| "The import could not be saved.")?;
        Ok(added)
    })
}

/// Writes an encrypted backup to a path the person chose.
///
/// The file is written here rather than handed to the webview as bytes: a
/// backup that passes through JavaScript is a backup in the renderer's heap,
/// and there is no reason for it to go there.
#[tauri::command(async)]
pub fn vault_export_backup(
    app: AppHandle,
    state: State<'_, VaultState>,
    path: String,
    passphrase: String,
    collection_id: Option<String>,
) -> VaultResult<usize> {
    let sealed = state.with(&app, |connection| {
        let backup = export::gather(connection, collection_id.as_deref())?;
        export::seal(&backup, &passphrase)
    })?;

    std::fs::write(&path, &sealed).map_err(|e| format!("The backup could not be written: {e}"))?;
    state.with(&app, |connection| {
        queries::set_meta(connection, "backed_up_at", &now_ms().to_string())
    })?;
    Ok(sealed.len())
}

#[tauri::command(async)]
pub fn vault_restore_backup(
    app: AppHandle,
    state: State<'_, VaultState>,
    path: String,
    passphrase: String,
) -> VaultResult<export::Restored> {
    let file = std::fs::read(&path).map_err(|_| "That file could not be read.".to_string())?;
    let backup = export::open(&file, &passphrase)?;
    state.with_mut(&app, |connection| export::restore(connection, &backup))
}

/// Every account as plain `otpauth://` links.
///
/// The window makes somebody type a word before calling this, which is the
/// only protection a plain-text export can have.
#[tauri::command(async)]
pub fn vault_export_plain(
    app: AppHandle,
    state: State<'_, VaultState>,
    path: String,
    collection_id: Option<String>,
) -> VaultResult<usize> {
    let text = state.with(&app, |connection| {
        export::plain(connection, collection_id.as_deref())
    })?;

    std::fs::write(&path, &text).map_err(|e| format!("The file could not be written: {e}"))?;
    state.with(&app, |connection| {
        queries::record(connection, "export_plain", None, None)
    })?;
    Ok(text.lines().count())
}

/// One account as a QR code, for a phone's camera.
#[tauri::command(async)]
pub fn vault_qr(
    app: AppHandle,
    state: State<'_, VaultState>,
    id: String,
) -> VaultResult<String> {
    state.with(&app, |connection| {
        queries::record(connection, "reveal_qr", Some(&id), None)?;
        export::qr(connection, &id)
    })
}

/// When the vault was last backed up, in milliseconds, if it ever was.
#[tauri::command(async)]
pub fn vault_backed_up_at(
    app: AppHandle,
    state: State<'_, VaultState>,
) -> VaultResult<Option<i64>> {
    state.with(&app, |connection| {
        Ok(queries::get_meta(connection, "backed_up_at")?
            .and_then(|value| value.parse().ok()))
    })
}

// ─── The local log ───────────────────────────────────────────────────────────

/// The recent events, newest first, for the Activity pane.
#[tauri::command(async)]
pub fn vault_events(
    app: AppHandle,
    state: State<'_, VaultState>,
    limit: Option<u32>,
) -> VaultResult<Vec<Event>> {
    // A cap the window cannot raise: this list is read, not processed, and a
    // request for every row in a three-month log is a request nobody meant.
    let limit = limit.unwrap_or(100).min(500);
    state.with(&app, |connection| queries::events(connection, limit))
}

/// How many days of log there are. Pruned to 90, so this tops out there.
#[tauri::command(async)]
pub fn vault_event_days(app: AppHandle, state: State<'_, VaultState>) -> VaultResult<i64> {
    state.with(&app, queries::event_span_days)
}

// ─── The clock ───────────────────────────────────────────────────────────────

/// What a clock check found.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Drift {
    /// Milliseconds this computer is ahead of the server. Negative is behind.
    pub offset_ms: i64,
    /// Where the time came from, to be named on screen.
    pub source: String,
}

/// Cloudflare's trace endpoint: no account, no key, no body worth parsing.
///
/// Only the `Date` header is read, and the request is a `HEAD`, so the answer
/// is a few hundred bytes and carries nothing about the person asking beyond
/// the fact that somebody asked.
const TIME_SOURCE: &str = "https://cloudflare.com/cdn-cgi/trace";

/// How far out the clock has to be before it is worth saying anything.
///
/// A TOTP step is thirty seconds and the server checks a window either side,
/// so a few seconds is invisible. Ten is where codes start being refused at
/// the edges of a step.
pub const DRIFT_THRESHOLD_MS: i64 = 10_000;

/// Compares this computer's clock to a server's, **when asked**.
///
/// Never automatic, and never on a timer. A TOTP vault that quietly calls out
/// to the internet is a TOTP vault that tells somebody's network when they
/// are looking at their second factors, and the entire point of generating
/// codes locally is that nothing has to know that.
///
/// So this is a button in Settings, behind a preference that is off until it
/// is turned on, and the round trip is halved rather than ignored: the
/// header's time was true somewhere in the middle of the request, not at the
/// end of it.
#[tauri::command(async)]
pub async fn vault_drift() -> VaultResult<Drift> {
    let before = now_ms();
    let response = reqwest::Client::new()
        .head(TIME_SOURCE)
        .timeout(std::time::Duration::from_secs(8))
        .send()
        .await
        .map_err(|_| "The clock could not be checked — nothing answered.".to_string())?;
    let after = now_ms();

    let header = response
        .headers()
        .get(reqwest::header::DATE)
        .and_then(|value| value.to_str().ok())
        .ok_or("That server did not say what time it is.")?;

    let server = httpdate::parse_http_date(header)
        .map_err(|_| "That server's clock could not be read.".to_string())?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| "That server's clock is before 1970.".to_string())?
        .as_millis() as i64;

    Ok(Drift {
        offset_ms: (before + after) / 2 - server,
        source: "cloudflare.com".to_string(),
    })
}

// ─── Scanning ────────────────────────────────────────────────────────────────

/// The decoded text of the last scan, waiting to be added or dropped.
///
/// # Why this is held at all
///
/// A framed scan cannot be repeated. The viewfinder is gone by the time
/// somebody reads the preview, and the screen behind it has moved on — the
/// setup page may well have been closed. So "scan, look, decide" needs the
/// one capture's text to survive the looking.
///
/// It stays in Rust. The window is told who the accounts are with and
/// nothing else, which is the whole point of holding it here rather than
/// handing it over and asking for it back.
///
/// It is dropped when it is used, when the dialog closes, and when the app
/// stops — a secret kept no longer than the decision it is waiting on.
#[derive(Default)]
pub struct ScanState {
    held: Mutex<Option<String>>,
}

impl ScanState {
    fn keep(&self, text: String) {
        if let Ok(mut held) = self.held.lock() {
            *held = Some(text);
        }
    }

    fn take(&self) -> Option<String> {
        self.held.lock().ok().and_then(|mut held| held.take())
    }

    fn drop_it(&self) {
        if let Ok(mut held) = self.held.lock() {
            *held = None;
        }
    }
}

/// What a scan found, without saying what the secrets are.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Scanned {
    /// Who each account is with, in the order they would be added.
    pub rows: Vec<ImportRow>,
    /// How many are new, which is how many Add would add.
    pub new_count: usize,
    /// For the sentence on screen: `screen`, `frame`, or a file's name.
    pub source: String,
}

/// Reads the QR codes inside the viewfinder and holds what they say.
#[tauri::command(async)]
pub fn vault_scan_region(
    app: AppHandle,
    state: State<'_, VaultState>,
    scans: State<'_, ScanState>,
    collection_id: String,
) -> VaultResult<Scanned> {
    // Read before anything is hidden: a hidden window's geometry is not
    // reliably its last on-screen geometry on every platform.
    let here = app.clone();
    let geometry = on_main(&app, move || {
        let frame = here
            .get_webview_window(SCAN_LABEL)
            .ok_or_else(|| "The scanner is not open.".to_string())?;
        let position = frame
            .outer_position()
            .map_err(|_| "The scanner's position could not be read.".to_string())?;
        let size = frame
            .outer_size()
            .map_err(|_| "The scanner's size could not be read.".to_string())?;
        Ok::<_, String>((position, size))
    })??;

    let (position, size) = geometry;
    let found = out_of_shot(&app, || {
        scan::region(position.x, position.y, size.width, size.height)
    })?;
    let described = describe(&app, &state, &found, "frame", collection_id)?;
    scans.keep(found);
    Ok(described)
}

/// Reads every QR code on every screen and holds what they say.
#[tauri::command(async)]
pub fn vault_scan_screen(
    app: AppHandle,
    state: State<'_, VaultState>,
    scans: State<'_, ScanState>,
    collection_id: String,
) -> VaultResult<Scanned> {
    let found = out_of_shot(&app, scan::screen)?;
    let described = describe(&app, &state, &found, "screen", collection_id)?;
    scans.keep(found);
    Ok(described)
}

/// The same, for a picture somebody saved.
#[tauri::command(async)]
pub fn vault_scan_file(
    app: AppHandle,
    state: State<'_, VaultState>,
    scans: State<'_, ScanState>,
    collection_id: String,
    path: String,
) -> VaultResult<Scanned> {
    let name = std::path::Path::new(&path)
        .file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| "that picture".to_string());
    let found = scan::read(std::path::Path::new(&path))?;
    let described = describe(&app, &state, &found, &name, collection_id)?;
    scans.keep(found);
    Ok(described)
}

/// Runs a capture with every Figylo window off the screen.
///
/// # Why all of them, not just the frame
///
/// A capture photographs what is in front of the person, and Figylo is in
/// front of them: the Add dialog they pressed the button in is sitting over
/// the browser holding the QR. The frame hiding itself is not enough, because
/// the window behind the frame is the one covering the code.
///
/// Clicking anything in the viewfinder also makes Figylo the active
/// application, and macOS brings an activated app's windows forward as a
/// group — so by the moment Scan is pressed, the main window may have risen
/// over the browser even if it was behind it a second earlier.
///
/// So the screen is cleared of this app and nothing else. Every other app is
/// left exactly as it is, which is the point: what gets read is the browser,
/// the password manager, the terminal — whatever is actually showing the
/// code.
///
/// Windows already hidden stay hidden; only what was showing is put back.
fn out_of_shot<T>(app: &AppHandle, work: impl FnOnce() -> VaultResult<T>) -> VaultResult<T> {
    // Labels rather than windows, because what is hidden here is shown again
    // from another closure on another thread, and a label is the part of a
    // window that travels.
    let here = app.clone();
    let showing: Vec<String> = on_main(app, move || {
        let showing: Vec<String> = here
            .webview_windows()
            .into_iter()
            .filter(|(_, window)| window.is_visible().unwrap_or(false))
            .map(|(label, _)| label)
            .collect();

        for label in &showing {
            if let Some(window) = here.get_webview_window(label) {
                let _ = window.hide();
            }
        }
        showing
    })?;

    /*
      The compositor's pause, not ours, and the reason the capture stays off
      the main thread: `hide` returns when a window has been told to go, not
      when the screen has been drawn again without it. A capture taken too
      early catches the windows still there, which looks exactly like a QR
      code that will not read — and sleeping on the main thread would be
      sleeping on the thread that has to do the redrawing.
    */
    std::thread::sleep(std::time::Duration::from_millis(140));

    let outcome = work();

    // Put back before the result is unwrapped: a capture that found nothing
    // must not leave somebody's windows hidden on the way out.
    let here = app.clone();
    let _ = on_main(app, move || {
        for label in showing {
            if let Some(window) = here.get_webview_window(&label) {
                let _ = window.show();
            }
        }
    });

    outcome
}

/// Turns decoded QR text into rows the window may see.
fn describe(
    app: &AppHandle,
    state: &State<'_, VaultState>,
    text: &str,
    source: &str,
    collection_id: String,
) -> VaultResult<Scanned> {
    let found = import::read(text)?;

    state.with(app, |connection| {
        let collections = queries::collections(connection)?;
        let here = queries::accounts(connection, false)?;

        let mut rows = Vec::with_capacity(found.entries.len());
        let mut new_count = 0;

        for entry in &found.entries {
            let existing = here.iter().find(|account| {
                queries::reveal(connection, &account.id).is_ok_and(|secret| secret == entry.secret)
            });

            let (status, collection) = match existing {
                Some(account) if account.collection_id == collection_id => ("here", String::new()),
                Some(account) => (
                    "elsewhere",
                    collections
                        .iter()
                        .find(|candidate| candidate.id == account.collection_id)
                        .map(|candidate| candidate.name.clone())
                        .unwrap_or_default(),
                ),
                None => {
                    new_count += 1;
                    ("new", String::new())
                }
            };

            rows.push(ImportRow {
                issuer: entry.issuer.clone(),
                label: entry.label.clone(),
                status: status.to_string(),
                collection,
            });
        }

        Ok(Scanned {
            rows,
            new_count,
            source: source.to_string(),
        })
    })
}

/// Adds what the held scan found, and lets go of it.
#[tauri::command(async)]
pub fn vault_add_scanned(
    app: AppHandle,
    state: State<'_, VaultState>,
    scans: State<'_, ScanState>,
    collection_id: String,
) -> VaultResult<usize> {
    let held = scans
        .take()
        .ok_or("That scan has expired. Scan again.".to_string())?;
    vault_import_apply(app, state, collection_id, held, None)
}

/// Lets go of a held scan without adding it.
#[tauri::command]
pub fn vault_scan_forget(scans: State<'_, ScanState>) {
    scans.drop_it();
}

// ─── The viewfinder ──────────────────────────────────────────────────────────

/// Matches the capability file's `main-*`, so the viewfinder may talk back.
const SCAN_LABEL: &str = "main-auth-scan";

/// Runs `work` on the main thread and waits for its answer.
///
/// # Why this exists
///
/// `#[tauri::command(async)]` runs on a tokio worker, and AppKit refuses to
/// be touched from anywhere but the main thread — it does not fail politely,
/// it traps, which stops the whole app with `Must only be used from the main
/// thread` and no window left to report it in.
///
/// Most of Tauri's window calls are safe from any thread because they post a
/// message to the event loop and wait. Creating a window and talking to a raw
/// `NSWindow` are not: those run where they are called.
///
/// The wait is the point — the caller needs the result — and it is only ever
/// done from a worker. Calling this *from* the main thread would wait for a
/// thread that is already busy waiting, so it must not be used in a
/// synchronous command.
fn on_main<T: Send + 'static>(
    app: &AppHandle,
    work: impl FnOnce() -> T + Send + 'static,
) -> VaultResult<T> {
    let (done, wait) = std::sync::mpsc::channel();
    app.run_on_main_thread(move || {
        let _ = done.send(work());
    })
    .map_err(|_| "The window could not be reached.".to_string())?;

    wait.recv()
        .map_err(|_| "The window did not answer.".to_string())
}

/// Opens the viewfinder: a small frame that floats over everything.
///
/// Transparent, undecorated and always on top, so it can be dragged over a
/// QR code in a browser the way a magnifier is moved over print. It is not
/// resizable by a system edge on every platform, so it carries its own
/// corner grip.
#[tauri::command(async)]
pub fn vault_scan_open(app: AppHandle) -> VaultResult<()> {
    let here = app.clone();
    on_main(&app, move || build_viewfinder(&here))?
}

fn build_viewfinder(app: &AppHandle) -> VaultResult<()> {
    if let Some(open) = app.get_webview_window(SCAN_LABEL) {
        let _ = open.show();
        let _ = open.set_focus();
        return Ok(());
    }

    tauri::WebviewWindowBuilder::new(
        app,
        SCAN_LABEL,
        tauri::WebviewUrl::App("index.html?view=auth-scan".into()),
    )
    .title("Scan a QR code")
    .inner_size(360.0, 420.0)
    .min_inner_size(180.0, 240.0)
    .resizable(true)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    /*
      Over the whole machine, not over Figylo. Without this the frame lives on
      the desktop it was born on: switch to the space holding the browser, or
      to a full-screen Chrome, and the thing you are supposed to aim has
      stayed behind. A viewfinder you cannot carry to the thing you are
      pointing it at is not a viewfinder.
    */
    .visible_on_all_workspaces(true)
    .shadow(false)
    .skip_taskbar(true)
    .center()
    .build()
    .map_err(|_| "The scanner could not be opened.".to_string())?;

    #[cfg(target_os = "macos")]
    float_over_fullscreen(app);

    Ok(())
}

/// Lets the frame sit over a full-screen app as well as an ordinary one.
///
/// Tauri's `visible_on_all_workspaces` sets `CanJoinAllSpaces` and stops
/// there, which covers ordinary desktops and misses the case that matters
/// most: a browser in full screen gets a Space of its own, and only a window
/// marked `FullScreenAuxiliary` may float there. Without this the frame is
/// usable over a windowed Chrome and invisible over a full-screen one, which
/// is a confusing thing to hand somebody.
///
/// The two bits are added to whatever behaviour the window already has rather
/// than replacing it, so nothing Tauri set is quietly dropped.
///
/// Main thread only, which is why its one caller is already there.
#[cfg(target_os = "macos")]
fn float_over_fullscreen(app: &AppHandle) {
    use objc2::runtime::AnyObject;

    const CAN_JOIN_ALL_SPACES: usize = 1 << 0;
    const FULL_SCREEN_AUXILIARY: usize = 1 << 8;

    let Some(frame) = app.get_webview_window(SCAN_LABEL) else {
        return;
    };
    let Ok(handle) = frame.ns_window() else {
        return;
    };

    let ns_window = handle as *mut AnyObject;
    unsafe {
        let behaviour: usize = objc2::msg_send![ns_window, collectionBehavior];
        let _: () = objc2::msg_send![
            ns_window,
            setCollectionBehavior: behaviour | CAN_JOIN_ALL_SPACES | FULL_SCREEN_AUXILIARY
        ];
    }
}

/// Closes the viewfinder, if it is open.
#[tauri::command(async)]
pub fn vault_scan_close(app: AppHandle) -> VaultResult<()> {
    let here = app.clone();
    on_main(&app, move || {
        if let Some(open) = here.get_webview_window(SCAN_LABEL) {
            let _ = open.close();
        }
    })
}
