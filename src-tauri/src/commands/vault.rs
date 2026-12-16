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

use tauri::{AppHandle, State};

use crate::vault::model::{Algorithm, Code, Kind, Snapshot};
use crate::vault::queries::{self, NewAccount};
use crate::vault::{now_ms, uri, VaultResult, VaultState};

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
