//! Where Figy Auth's codes live.
//!
//! SQLite, in the app's data directory, owned by Rust — the same arrangement
//! `store/` makes for the API client, and a separate file on purpose. Three
//! reasons, in order of weight:
//!
//! 1. **`figyman.db` syncs.** Its tables carry outbox triggers and a Postgres
//!    mirror generated from `sync::TABLES`. Putting second factors in there
//!    would make "never push these rows" something a person has to remember
//!    for ever; a separate file makes it structural.
//! 2. **Different lifecycles.** `StoreState::replace_with` swaps the whole
//!    collections database to undo a sync. A vault must not be collateral.
//! 3. **Different durability.** A vault is written a few times a month and
//!    must never lose a write, so `synchronous = FULL` is free here and wrong
//!    for a canvas that autosaves on every stroke.
//!
//! # Secrets are stored in the clear
//!
//! `accounts.secret` is the base32 secret as text. Not encrypted, not in the
//! keychain, not behind a passphrase — decided 2026-12-16, with the argument
//! and the cost in `docs/figy-auth/README.md` §3. The short version: this is a
//! local developer tool for staging, CI and client accounts, and an unlock
//! gesture between a person and a code they need twenty times a day was judged
//! the worse trade. **Anything that can read this file has every second factor
//! in it.** Production and banking factors belong on a phone.
//!
//! What follows from that, and is not optional:
//!
//! - The file is `0600`, and so are its write-ahead log and index.
//! - It lives in the app data directory — never a project folder, never
//!   Documents.
//! - Nothing in this module tree puts a secret, an `otpauth://` URI or a code
//!   into a log line, an error string or a panic message.
//!
//! # Deletes are tombstones
//!
//! `deleted_at` is set and the row stays, because Trash and restore are
//! features: deleting a client should not be the end of twelve second factors
//! that took an afternoon to enrol. Nothing here carries `rev` or `device_id`,
//! which the API client's rows do — those exist for a sync this database is
//! deliberately outside of, and columns nothing reads are a schema that lies.

pub mod export;
pub mod import;
pub mod model;
pub mod otp;
pub mod queries;
pub mod rank;
pub mod scan;
pub mod schema;
pub mod uri;

use std::path::{Path, PathBuf};
use std::sync::Mutex;

use rusqlite::Connection;
use tauri::{AppHandle, Manager};

/// The vault's clock, which is the API client's clock.
///
/// Re-exported rather than written again: one `now_ms` in the process means
/// two databases cannot disagree about what time it is, and TOTP is a function
/// of the clock.
pub use crate::store::now_ms;

/// A vault failure, as the webview sees it.
///
/// One string, as the store's is. There is no remedy the UI can offer for a
/// database that will not open, and an enum pretending otherwise would be
/// decoration. **Nothing built into one of these may quote a secret.**
pub type VaultResult<T> = Result<T, String>;

/// The database, opened on first use.
#[derive(Default)]
pub struct VaultState {
    connection: Mutex<Option<Connection>>,
}

impl VaultState {
    /// Runs `work` against the open database, opening it on first use.
    ///
    /// Lazily, like the store: a terminal that never opens Figy Auth should
    /// not pay for its schema.
    pub fn with<T>(
        &self,
        app: &AppHandle,
        work: impl FnOnce(&Connection) -> VaultResult<T>,
    ) -> VaultResult<T> {
        let mut guard = self.connection.lock().map_err(|e| e.to_string())?;
        if guard.is_none() {
            *guard = Some(open(app)?);
        }
        let connection = guard.as_ref().expect("just opened");
        work(connection)
    }

    /// The same, for work that needs a transaction of its own.
    ///
    /// `rusqlite::Connection::transaction` takes `&mut self`, and import and
    /// restore both write many rows that have to land together or not at all.
    pub fn with_mut<T>(
        &self,
        app: &AppHandle,
        work: impl FnOnce(&mut Connection) -> VaultResult<T>,
    ) -> VaultResult<T> {
        let mut guard = self.connection.lock().map_err(|e| e.to_string())?;
        if guard.is_none() {
            *guard = Some(open(app)?);
        }
        let connection = guard.as_mut().expect("just opened");
        work(connection)
    }

    /// Where the database file is, for the Settings pane's "show in folder".
    pub fn data_path(&self, app: &AppHandle) -> VaultResult<PathBuf> {
        Ok(data_dir(app)?.join(FILE))
    }
}

const FILE: &str = "figyauth.db";

fn data_dir(app: &AppHandle) -> VaultResult<PathBuf> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| format!("No application data directory: {e}"))?;
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

fn open(app: &AppHandle) -> VaultResult<Connection> {
    open_at(&data_dir(app)?.join(FILE))
}

/// Opens, configures and migrates the vault at `path`.
///
/// Separate from [`open`] so the tests can work against a temporary file
/// rather than the real data directory — permissions are part of what is being
/// tested, and an in-memory database has none.
fn open_at(path: &Path) -> VaultResult<Connection> {
    let connection = Connection::open(path).map_err(|e| format!("{}: {e}", path.display()))?;

    // WAL so a read cannot block a write, and foreign keys on because SQLite
    // ignores every one of them otherwise — the default is off, which turns a
    // schema's guarantees into documentation.
    connection
        .pragma_update(None, "journal_mode", "WAL")
        .map_err(|e| e.to_string())?;
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .map_err(|e| e.to_string())?;
    // FULL rather than the store's NORMAL. Enrolling a second factor is a
    // thing you cannot redo without going back to the issuer's website, and
    // this database is written a few times a month: an fsync per write costs
    // nothing anybody will ever notice and buys durability against the machine
    // losing power, not merely against the process dying.
    connection
        .pragma_update(None, "synchronous", "FULL")
        .map_err(|e| e.to_string())?;

    schema::migrate(&connection)?;
    restrict(path);
    Ok(connection)
}

/// Takes the file away from everyone but its owner.
///
/// After `migrate`, because the write-ahead log and its index are created by
/// the first write and cannot be chmod'ed before they exist.
///
/// This does not make a plaintext vault safe — a backup, a synced folder or
/// anything running as this user still reads it, which is the whole of §3's
/// argument. It stops the *other* accounts on a shared machine, it costs one
/// syscall, and a failure is not worth refusing to open over: a vault that
/// will not start because a filesystem has no permission bits helps nobody.
#[cfg(unix)]
fn restrict(path: &Path) {
    use std::os::unix::fs::PermissionsExt;

    for companion in [path.to_path_buf(), with_suffix(path, "-wal"), with_suffix(path, "-shm")] {
        if companion.exists() {
            let _ = std::fs::set_permissions(&companion, std::fs::Permissions::from_mode(0o600));
        }
    }
}

/// Windows has no mode bits; the file inherits the data directory's ACL, which
/// is already per-user.
#[cfg(not(unix))]
fn restrict(_path: &Path) {}

/// `figyauth.db` → `figyauth.db-wal`, which is not what `with_extension` does.
#[cfg(unix)]
fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_os_string();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A real file rather than `:memory:`, because permissions are the point.
    fn temp_path(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("figyauth-test-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.join(FILE)
    }

    #[test]
    fn opening_creates_a_migrated_database() {
        let path = temp_path("open");
        let connection = open_at(&path).unwrap();

        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert!(version > 0);

        let foreign_keys: i64 = connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get(0))
            .unwrap();
        assert_eq!(foreign_keys, 1, "foreign keys must be enforced");
    }

    /// Reopening is the ordinary case — every launch after the first — and it
    /// must not re-run a migration or re-seed anything.
    #[test]
    fn reopening_changes_nothing() {
        let path = temp_path("reopen");
        {
            let first = open_at(&path).unwrap();
            first
                .execute(
                    "INSERT INTO collections (id, name, rank, created_at, updated_at)
                     VALUES ('c', 'Acme Corp', 'W', 1, 1)",
                    [],
                )
                .unwrap();
        }

        let second = open_at(&path).unwrap();
        let collections: i64 = second
            .query_row("SELECT count(*) FROM collections", [], |row| row.get(0))
            .unwrap();
        assert_eq!(collections, 2, "the seeded one, and the one just added");
    }

    #[cfg(unix)]
    #[test]
    fn the_database_is_readable_only_by_its_owner() {
        use std::os::unix::fs::PermissionsExt;

        let path = temp_path("permissions");
        let connection = open_at(&path).unwrap();
        // Force the write-ahead log into existence, so there is something to
        // have restricted.
        connection
            .execute(
                "INSERT INTO collections (id, name, rank, created_at, updated_at)
                 VALUES ('c', 'Acme Corp', 'W', 1, 1)",
                [],
            )
            .unwrap();
        restrict(&path);

        for file in [path.clone(), with_suffix(&path, "-wal")] {
            if !file.exists() {
                continue;
            }
            let mode = std::fs::metadata(&file).unwrap().permissions().mode();
            assert_eq!(
                mode & 0o077,
                0,
                "{} is readable by somebody else",
                file.display()
            );
        }
    }
}
