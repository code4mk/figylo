//! Every read and write Figy Auth makes.
//!
//! Three rules hold throughout:
//!
//! - **Deletes are tombstones.** `deleted_at` is set and the row stays, so
//!   Trash can show it and a restore can bring it back. Events are the one
//!   exception; they are a local log, capped and pruned for real.
//! - **A write and everything it implies go in one transaction.** Deleting a
//!   client marks the collection, every live entry under it, *and* the event
//!   that remembers which ones — a crash between any two of those would leave
//!   a vault that cannot be put back the way it was.
//! - **A secret is written and read, never logged.** No error built here
//!   quotes one, and `secret` is not among the columns any list query selects.
//!
//! Ranks are not computed here. They arrive from `services/api/rank.ts`, where
//! the fractional-index arithmetic is already tested, and a second
//! implementation in Rust would be a second thing to get wrong.

use rusqlite::{params, Connection, OptionalExtension, Row};
use uuid::Uuid;

use super::model::{Account, Algorithm, Code, Collection, Event, Kind, Snapshot};
use super::schema::DEFAULT_COLLECTION;
use super::{now_ms, otp, VaultResult};

/// How long the event log keeps what it saw.
///
/// Ninety days answers "was that me, last quarter?" and stops short of being
/// a permanent record of when somebody signs in to what, which is not a thing
/// this app should accumulate on their behalf.
const EVENT_DAYS: i64 = 90;

/// How far either side of a stored counter a HOTP resync will look.
const RESYNC_WINDOW: u64 = 50;

fn sql<T>(result: rusqlite::Result<T>) -> VaultResult<T> {
    result.map_err(|e| e.to_string())
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}

// ─── Meta ────────────────────────────────────────────────────────────────────

pub fn get_meta(connection: &Connection, key: &str) -> VaultResult<Option<String>> {
    sql(connection
        .query_row("SELECT value FROM meta WHERE key = ?1", [key], |row| {
            row.get::<_, String>(0)
        })
        .optional())
}

pub fn set_meta(connection: &Connection, key: &str, value: &str) -> VaultResult<()> {
    sql(connection.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    ))?;
    Ok(())
}

/// Which collection the window was last looking at.
///
/// Falls back to the first live one when the stored id has been deleted, so
/// there is always somewhere to be — the same bargain `workspace_id` makes in
/// the API client's store.
fn selected_collection(connection: &Connection) -> VaultResult<String> {
    if let Some(chosen) = get_meta(connection, "selected_collection")? {
        let alive: Option<String> = sql(connection
            .query_row(
                "SELECT id FROM collections WHERE id = ?1 AND deleted_at IS NULL",
                [&chosen],
                |row| row.get(0),
            )
            .optional())?;
        if let Some(id) = alive {
            return Ok(id);
        }
    }

    let first: Option<String> = sql(connection
        .query_row(
            "SELECT id FROM collections WHERE deleted_at IS NULL ORDER BY rank, created_at LIMIT 1",
            [],
            |row| row.get(0),
        )
        .optional())?;
    Ok(first.unwrap_or_else(|| DEFAULT_COLLECTION.to_string()))
}

// ─── Events ──────────────────────────────────────────────────────────────────

/// Writes one line to the local log.
///
/// `detail` carries what the row would be useless without — the ids a delete
/// took down, the source an import came from. **Never a secret, never a code.**
pub fn record(
    connection: &Connection,
    kind: &str,
    account_id: Option<&str>,
    detail: Option<&str>,
) -> VaultResult<()> {
    sql(connection.execute(
        "INSERT INTO events (account_id, kind, at, detail) VALUES (?1, ?2, ?3, ?4)",
        params![account_id, kind, now_ms(), detail],
    ))?;
    Ok(())
}

/// Drops what is older than [`EVENT_DAYS`]. Called when the window opens,
/// which is often enough for a log nothing else reads.
pub fn prune_events(connection: &Connection) -> VaultResult<()> {
    let cutoff = now_ms() - EVENT_DAYS * 24 * 60 * 60 * 1000;
    sql(connection.execute("DELETE FROM events WHERE at < ?1", [cutoff]))?;
    Ok(())
}

/// The recent ones, newest first.
///
/// Joined to `accounts` without caring whether the entry is deleted: the
/// point of a log is the things that are no longer here.
pub fn events(connection: &Connection, limit: u32) -> VaultResult<Vec<Event>> {
    let mut statement = sql(connection.prepare(
        "SELECT e.id, e.kind, e.at, e.detail,
                coalesce(a.issuer, ''), coalesce(a.label, '')
           FROM events e
           LEFT JOIN accounts a ON a.id = e.account_id
          ORDER BY e.at DESC, e.id DESC
          LIMIT ?1",
    ))?;

    let rows = sql(statement.query_map([limit], |row| {
        let issuer: String = row.get(4)?;
        let label: String = row.get(5)?;
        Ok(Event {
            id: row.get(0)?,
            kind: row.get(1)?,
            at: row.get(2)?,
            name: match (issuer.is_empty(), label.is_empty()) {
                (true, true) => String::new(),
                (false, true) => issuer,
                (true, false) => label,
                (false, false) => format!("{issuer} · {label}"),
            },
            detail: row.get::<_, Option<String>>(3)?.unwrap_or_default(),
        })
    }))?;

    rows.collect::<rusqlite::Result<Vec<_>>>()
        .map_err(|e| e.to_string())
}

/// How many days of log there are, for the Activity pane's footnote.
pub fn event_span_days(connection: &Connection) -> VaultResult<i64> {
    let oldest: Option<i64> = sql(connection.query_row(
        "SELECT min(at) FROM events",
        [],
        |row| row.get(0),
    ))?;
    Ok(oldest.map_or(0, |at| (now_ms() - at) / (24 * 60 * 60 * 1000)))
}

// ─── Reading ─────────────────────────────────────────────────────────────────

/// Everything the window needs to draw itself, in one call.
pub fn snapshot(connection: &Connection) -> VaultResult<Snapshot> {
    prune_events(connection)?;

    Ok(Snapshot {
        collections: collections(connection)?,
        accounts: accounts(connection, false)?,
        trash: accounts(connection, true)?,
        selected: selected_collection(connection)?,
    })
}

pub fn collections(connection: &Connection) -> VaultResult<Vec<Collection>> {
    let mut statement = sql(connection.prepare(
        "SELECT c.id, c.name, c.description, c.accent, c.icon, c.rank,
                (SELECT count(*) FROM accounts a
                  WHERE a.collection_id = c.id AND a.deleted_at IS NULL),
                c.created_at, c.updated_at
           FROM collections c
          WHERE c.deleted_at IS NULL
          ORDER BY c.rank, c.created_at",
    ))?;

    let rows = sql(statement.query_map([], |row| {
        Ok(Collection {
            id: row.get(0)?,
            name: row.get(1)?,
            description: row.get(2)?,
            accent: row.get(3)?,
            icon: row.get(4)?,
            rank: row.get(5)?,
            count: row.get(6)?,
            created_at: row.get(7)?,
            updated_at: row.get(8)?,
        })
    }))?;

    sql(rows.collect())
}

/// The live entries, or the tombstoned ones for Trash.
///
/// `secret` is not in the select list. It is not an oversight to be corrected
/// later: the window has no use for it, and a column that never leaves Rust
/// cannot leak from the webview.
pub fn accounts(connection: &Connection, deleted: bool) -> VaultResult<Vec<Account>> {
    let order = if deleted {
        "deleted_at DESC"
    } else {
        "pinned DESC, rank, created_at"
    };
    let mut statement = sql(connection.prepare(&format!(
        "SELECT id, collection_id, issuer, label, kind, algorithm, digits, period,
                counter, notes, icon, pinned, rank, last_used_at, use_count,
                created_at, updated_at, deleted_at
           FROM accounts
          WHERE deleted_at IS {}
          ORDER BY {order}",
        if deleted { "NOT NULL" } else { "NULL" }
    )))?;

    let rows = sql(statement.query_map([], read_account))?;
    let mut accounts: Vec<Account> = sql(rows.collect())?;

    for account in &mut accounts {
        account.tags = tags_of(connection, &account.id)?;
    }
    Ok(accounts)
}

fn read_account(row: &Row) -> rusqlite::Result<Account> {
    let kind: String = row.get(4)?;
    let algorithm: String = row.get(5)?;
    Ok(Account {
        id: row.get(0)?,
        collection_id: row.get(1)?,
        issuer: row.get(2)?,
        label: row.get(3)?,
        // The column is checked by the schema, so an unknown value here is a
        // database somebody has edited by hand; fall back rather than fail the
        // whole snapshot and leave them with a window that will not open.
        kind: Kind::parse(&kind).unwrap_or(Kind::Totp),
        algorithm: Algorithm::parse(&algorithm).unwrap_or_default(),
        digits: row.get(6)?,
        period: row.get(7)?,
        counter: row.get(8)?,
        notes: row.get(9)?,
        icon: row.get(10)?,
        pinned: row.get::<_, i64>(11)? != 0,
        rank: row.get(12)?,
        tags: Vec::new(),
        last_used_at: row.get(13)?,
        use_count: row.get(14)?,
        created_at: row.get(15)?,
        updated_at: row.get(16)?,
        deleted_at: row.get(17)?,
    })
}

fn tags_of(connection: &Connection, account_id: &str) -> VaultResult<Vec<String>> {
    let mut statement = sql(connection.prepare(
        "SELECT t.name FROM tags t
           JOIN account_tags at ON at.tag_id = t.id
          WHERE at.account_id = ?1
          ORDER BY t.name",
    ))?;
    let rows = sql(statement.query_map([account_id], |row| row.get(0)))?;
    sql(rows.collect())
}

// ─── Collections ─────────────────────────────────────────────────────────────

pub fn create_collection(
    connection: &Connection,
    name: &str,
    description: &str,
    accent: Option<&str>,
    rank: &str,
) -> VaultResult<String> {
    let id = new_id();
    let now = now_ms();
    sql(connection.execute(
        "INSERT INTO collections (id, name, description, accent, rank, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        params![id, name.trim(), description, accent, rank, now],
    ))?;
    Ok(id)
}

pub fn update_collection(
    connection: &Connection,
    id: &str,
    name: &str,
    description: &str,
    accent: Option<&str>,
) -> VaultResult<()> {
    let changed = sql(connection.execute(
        "UPDATE collections
            SET name = ?2, description = ?3, accent = ?4, updated_at = ?5
          WHERE id = ?1 AND deleted_at IS NULL",
        params![id, name.trim(), description, accent, now_ms()],
    ))?;
    if changed == 0 {
        return Err("That collection is not here any more.".into());
    }
    Ok(())
}

pub fn reorder_collection(connection: &Connection, id: &str, rank: &str) -> VaultResult<()> {
    sql(connection.execute(
        "UPDATE collections SET rank = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, rank, now_ms()],
    ))?;
    Ok(())
}

/// Deletes a client's set, and everything in it, in one transaction.
///
/// The ids of the entries that went down are written into the event's
/// `detail`, because a restore has to put back *exactly those* — not every
/// tombstoned entry that happens to name this collection, which would also
/// resurrect the ones deleted by hand last month.
///
/// The last live collection cannot go: `collection_id` is `NOT NULL`, so a
/// vault with no collection is a vault nothing can be added to. Renaming is
/// how somebody gets rid of *Personal*.
pub fn delete_collection(connection: &Connection, id: &str) -> VaultResult<()> {
    let live: i64 = sql(connection.query_row(
        "SELECT count(*) FROM collections WHERE deleted_at IS NULL",
        [],
        |row| row.get(0),
    ))?;
    if live <= 1 {
        return Err("This is the only collection left. Rename it instead — there has to be somewhere for a new entry to go.".into());
    }

    let transaction = sql(connection.unchecked_transaction())?;
    let now = now_ms();

    let doomed: Vec<String> = {
        let mut statement = sql(transaction.prepare(
            "SELECT id FROM accounts WHERE collection_id = ?1 AND deleted_at IS NULL",
        ))?;
        let rows = sql(statement.query_map([id], |row| row.get(0)))?;
        sql(rows.collect())?
    };

    sql(transaction.execute(
        "UPDATE accounts SET deleted_at = ?2, updated_at = ?2
          WHERE collection_id = ?1 AND deleted_at IS NULL",
        params![id, now],
    ))?;
    let changed = sql(transaction.execute(
        "UPDATE collections SET deleted_at = ?2, updated_at = ?2
          WHERE id = ?1 AND deleted_at IS NULL",
        params![id, now],
    ))?;
    if changed == 0 {
        return Err("That collection is not here any more.".into());
    }

    sql(transaction.execute(
        "INSERT INTO events (account_id, kind, at, detail) VALUES (NULL, ?1, ?2, ?3)",
        params!["collection_delete", now, format!("{id}\n{}", doomed.join("\n"))],
    ))?;

    sql(transaction.commit())
}

/// Puts back a collection and the entries that went down with it.
pub fn restore_collection(connection: &Connection, id: &str) -> VaultResult<()> {
    let transaction = sql(connection.unchecked_transaction())?;
    let now = now_ms();

    let changed = sql(transaction.execute(
        "UPDATE collections SET deleted_at = NULL, updated_at = ?2
          WHERE id = ?1 AND deleted_at IS NOT NULL",
        params![id, now],
    ))?;
    if changed == 0 {
        return Err("That collection is not in the trash.".into());
    }

    // The newest delete of this collection is the one being undone. An older
    // one is a different afternoon, and its entries have their own story.
    let detail: Option<String> = sql(transaction
        .query_row(
            "SELECT detail FROM events
              WHERE kind = 'collection_delete' AND detail LIKE ?1
              ORDER BY at DESC LIMIT 1",
            [format!("{id}%")],
            |row| row.get(0),
        )
        .optional())?
    .flatten();

    if let Some(detail) = detail {
        for entry in detail.lines().skip(1).filter(|line| !line.is_empty()) {
            sql(transaction.execute(
                "UPDATE accounts SET deleted_at = NULL, updated_at = ?2 WHERE id = ?1",
                params![entry, now],
            ))?;
        }
    }

    sql(transaction.commit())
}

// ─── Entries ─────────────────────────────────────────────────────────────────

/// What an entry is made of, on the way in.
///
/// A struct rather than nine arguments, because the call site is a Tauri
/// command deserialising exactly this from the webview.
pub struct NewAccount {
    pub collection_id: String,
    pub issuer: String,
    pub label: String,
    pub kind: Kind,
    pub secret: String,
    pub algorithm: Algorithm,
    pub digits: u8,
    pub period: u32,
    pub counter: i64,
    pub notes: String,
    pub rank: String,
}

/// Adds an entry to a collection, refusing what cannot work.
///
/// The secret is decoded here, not merely stored: an entry that will fail to
/// generate must fail now, in front of somebody who still has the QR code on
/// screen, rather than in six weeks when they need the code.
pub fn create_account(connection: &Connection, new: &NewAccount) -> VaultResult<String> {
    otp::decode(&new.secret)?;

    let exists: i64 = sql(connection.query_row(
        "SELECT count(*) FROM collections WHERE id = ?1 AND deleted_at IS NULL",
        [&new.collection_id],
        |row| row.get(0),
    ))?;
    if exists == 0 {
        return Err("That collection is not here any more.".into());
    }

    let secret = otp::canonical(&new.secret);
    let fingerprint = otp::fingerprint(&secret, new.kind, new.algorithm, new.digits, new.period);
    let id = new_id();
    let now = now_ms();

    let written = connection.execute(
        "INSERT INTO accounts (id, collection_id, issuer, label, kind, algorithm, digits,
                               period, counter, secret, fingerprint, notes, rank,
                               created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?14)",
        params![
            id,
            new.collection_id,
            new.issuer.trim(),
            new.label.trim(),
            new.kind.as_str(),
            new.algorithm.as_str(),
            new.digits,
            new.period,
            new.counter,
            secret,
            fingerprint,
            new.notes,
            new.rank,
            now,
        ],
    );

    match written {
        Ok(_) => Ok(id),
        // The unique index, which is the duplicate this is here to swallow.
        Err(rusqlite::Error::SqliteFailure(error, _))
            if error.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            Err("This account is already in this collection.".into())
        }
        Err(error) => Err(error.to_string()),
    }
}

/// Everything about an entry except its secret, which is not editable.
///
/// Changing a secret is not an edit, it is a different account: the codes
/// change, the fingerprint changes, and what the issuer thinks is enrolled
/// does not. Delete and add.
pub fn update_account(
    connection: &Connection,
    id: &str,
    issuer: &str,
    label: &str,
    notes: &str,
    icon: Option<&str>,
    pinned: bool,
) -> VaultResult<()> {
    let changed = sql(connection.execute(
        "UPDATE accounts
            SET issuer = ?2, label = ?3, notes = ?4, icon = ?5, pinned = ?6, updated_at = ?7
          WHERE id = ?1 AND deleted_at IS NULL",
        params![id, issuer.trim(), label.trim(), notes, icon, pinned as i64, now_ms()],
    ))?;
    if changed == 0 {
        return Err("That entry is not here any more.".into());
    }
    Ok(())
}

/// Moves an entry to another client's set.
pub fn move_account(
    connection: &Connection,
    id: &str,
    collection_id: &str,
    rank: &str,
) -> VaultResult<()> {
    let moved = connection.execute(
        "UPDATE accounts SET collection_id = ?2, rank = ?3, updated_at = ?4
          WHERE id = ?1 AND deleted_at IS NULL",
        params![id, collection_id, rank, now_ms()],
    );

    match moved {
        Ok(0) => Err("That entry is not here any more.".into()),
        Ok(_) => Ok(()),
        Err(rusqlite::Error::SqliteFailure(error, _))
            if error.code == rusqlite::ErrorCode::ConstraintViolation =>
        {
            // Either the collection is gone, or the same account is already
            // in it — the foreign key and the unique index both land here.
            Err("That entry cannot go there: it is either already in that collection, or the collection is gone.".into())
        }
        Err(error) => Err(error.to_string()),
    }
}

pub fn reorder_account(connection: &Connection, id: &str, rank: &str) -> VaultResult<()> {
    sql(connection.execute(
        "UPDATE accounts SET rank = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, rank, now_ms()],
    ))?;
    Ok(())
}

pub fn delete_account(connection: &Connection, id: &str) -> VaultResult<()> {
    let now = now_ms();
    let changed = sql(connection.execute(
        "UPDATE accounts SET deleted_at = ?2, updated_at = ?2
          WHERE id = ?1 AND deleted_at IS NULL",
        params![id, now],
    ))?;
    if changed == 0 {
        return Err("That entry is not here any more.".into());
    }
    Ok(())
}

/// Takes an entry out of the trash, and its collection too if that went with
/// it — a restored entry with nowhere to be would not appear anywhere.
pub fn restore_account(connection: &Connection, id: &str) -> VaultResult<()> {
    let transaction = sql(connection.unchecked_transaction())?;
    let now = now_ms();

    let collection_id: Option<String> = sql(transaction
        .query_row(
            "SELECT collection_id FROM accounts WHERE id = ?1 AND deleted_at IS NOT NULL",
            [id],
            |row| row.get(0),
        )
        .optional())?;
    let Some(collection_id) = collection_id else {
        return Err("That entry is not in the trash.".into());
    };

    sql(transaction.execute(
        "UPDATE collections SET deleted_at = NULL, updated_at = ?2
          WHERE id = ?1 AND deleted_at IS NOT NULL",
        params![collection_id, now],
    ))?;
    sql(transaction.execute(
        "UPDATE accounts SET deleted_at = NULL, updated_at = ?2 WHERE id = ?1",
        params![id, now],
    ))?;

    sql(transaction.commit())
}

// ─── Codes ───────────────────────────────────────────────────────────────────

/// What one entry is showing now.
///
/// Reads the secret, uses it, drops it. The row that comes back has a code in
/// it and no secret, which is the boundary this whole service is arranged
/// around.
fn code_for(connection: &Connection, id: &str, at_ms: i64) -> VaultResult<Code> {
    let (secret, kind, algorithm, digits, period, counter) = sql(connection.query_row(
        "SELECT secret, kind, algorithm, digits, period, counter
           FROM accounts WHERE id = ?1 AND deleted_at IS NULL",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, u8>(3)?,
                row.get::<_, u32>(4)?,
                row.get::<_, i64>(5)?,
            ))
        },
    ))?;

    let kind = Kind::parse(&kind).ok_or("This entry's type is not one this build understands.")?;
    let algorithm = Algorithm::parse(&algorithm).unwrap_or_default();
    let bytes = otp::decode(&secret)?;
    let (code, next, expires_at) =
        otp::pair(&bytes, kind, at_ms, counter, period, algorithm, digits)?;

    Ok(Code {
        id: id.to_string(),
        code,
        next,
        expires_at,
    })
}

/// The codes for everything on screen, in one call.
///
/// An entry that cannot generate — a secret edited into the database by hand,
/// a kind from a newer build — is **left out rather than failing the batch**.
/// One broken row must not blank every card in the window.
pub fn codes(connection: &Connection, ids: &[String], at_ms: i64) -> VaultResult<Vec<Code>> {
    Ok(ids
        .iter()
        .filter_map(|id| code_for(connection, id, at_ms).ok())
        .collect())
}

/// Marks an entry as used, for the "last used" line and the sort.
pub fn touch(connection: &Connection, id: &str) -> VaultResult<()> {
    let now = now_ms();
    sql(connection.execute(
        "UPDATE accounts SET last_used_at = ?2, use_count = use_count + 1 WHERE id = ?1",
        params![id, now],
    ))?;
    record(connection, "used", Some(id), None)
}

/// Advances a counter-based entry and returns what it now shows.
///
/// **The counter is committed before the code is handed over.** A code shown
/// from a counter that was never written is how a vault and a bank end up
/// disagreeing about where the sequence is, and the person holding the phone
/// is the one who gets locked out.
pub fn advance(connection: &Connection, id: &str) -> VaultResult<Code> {
    let transaction = sql(connection.unchecked_transaction())?;

    let kind: String = sql(transaction.query_row(
        "SELECT kind FROM accounts WHERE id = ?1 AND deleted_at IS NULL",
        [id],
        |row| row.get(0),
    ))?;
    if Kind::parse(&kind) != Some(Kind::Hotp) {
        return Err("This entry generates codes from the clock; there is no counter to advance.".into());
    }

    sql(transaction.execute(
        "UPDATE accounts SET counter = counter + 1, updated_at = ?2 WHERE id = ?1",
        params![id, now_ms()],
    ))?;
    sql(transaction.commit())?;

    let code = code_for(connection, id, now_ms())?;
    touch(connection, id)?;
    Ok(code)
}

/// Finds where a counter-based entry's token actually is, from a code the
/// person read off it, and writes that back.
pub fn resync(connection: &Connection, id: &str, code: &str) -> VaultResult<i64> {
    let (secret, algorithm, digits, counter) = sql(connection.query_row(
        "SELECT secret, algorithm, digits, counter
           FROM accounts WHERE id = ?1 AND kind = 'hotp' AND deleted_at IS NULL",
        [id],
        |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, u8>(2)?,
                row.get::<_, i64>(3)?,
            ))
        },
    ))?;

    let bytes = otp::decode(&secret)?;
    let from = u64::try_from(counter).map_err(|_| "This entry's counter is negative.".to_string())?;
    let found = otp::resync(
        &bytes,
        code,
        from,
        RESYNC_WINDOW,
        Algorithm::parse(&algorithm).unwrap_or_default(),
        digits,
    )?;

    let Some(found) = found else {
        return Err(format!(
            "That code does not match anything within {RESYNC_WINDOW} steps of where this entry is. Check it was typed correctly."
        ));
    };

    // The code they read has been used, so the next one is where to carry on.
    let next = found as i64 + 1;
    sql(connection.execute(
        "UPDATE accounts SET counter = ?2, updated_at = ?3 WHERE id = ?1",
        params![id, next, now_ms()],
    ))?;
    record(connection, "resync", Some(id), None)?;
    Ok(next)
}

/// The secret itself, for the one screen that shows it and for an export.
///
/// Every call writes an event. That is the whole reason this is a separate
/// function from the ones above rather than a flag on them.
pub fn reveal(connection: &Connection, id: &str) -> VaultResult<String> {
    let secret: String = sql(connection.query_row(
        "SELECT secret FROM accounts WHERE id = ?1 AND deleted_at IS NULL",
        [id],
        |row| row.get(0),
    ))?;
    record(connection, "revealed", Some(id), None)?;
    Ok(secret)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::schema;

    fn vault() -> Connection {
        let connection = Connection::open_in_memory().unwrap();
        connection.pragma_update(None, "foreign_keys", "ON").unwrap();
        schema::migrate(&connection).unwrap();
        connection
    }

    fn entry(connection: &Connection, collection: &str, label: &str, secret: &str) -> String {
        create_account(
            connection,
            &NewAccount {
                collection_id: collection.into(),
                issuer: "Acme".into(),
                label: label.into(),
                kind: Kind::Totp,
                secret: secret.into(),
                algorithm: Algorithm::Sha1,
                digits: 6,
                period: 30,
                counter: 0,
                notes: String::new(),
                rank: "V".into(),
            },
        )
        .unwrap()
    }

    #[test]
    fn a_fresh_vault_draws_itself() {
        let connection = vault();
        let snapshot = snapshot(&connection).unwrap();

        assert_eq!(snapshot.collections.len(), 1);
        assert_eq!(snapshot.collections[0].name, "Personal");
        assert_eq!(snapshot.collections[0].count, 0);
        assert_eq!(snapshot.selected, DEFAULT_COLLECTION);
        assert!(snapshot.accounts.is_empty());
    }

    #[test]
    fn an_entry_joins_its_collection() {
        let connection = vault();
        entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");

        let snapshot = snapshot(&connection).unwrap();
        assert_eq!(snapshot.accounts.len(), 1);
        assert_eq!(snapshot.collections[0].count, 1);
    }

    /// The same secret, twice, in one client's set.
    #[test]
    fn a_duplicate_is_refused_in_words_a_person_can_act_on() {
        let connection = vault();
        entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");

        let again = create_account(
            &connection,
            &NewAccount {
                collection_id: DEFAULT_COLLECTION.into(),
                issuer: "Acme".into(),
                // A different label: it is the secret that makes it the same
                // account, not what somebody called it.
                label: "operations@acme.test".into(),
                kind: Kind::Totp,
                secret: "jbswy3dp ehpk3pxp".into(),
                algorithm: Algorithm::Sha1,
                digits: 6,
                period: 30,
                counter: 0,
                notes: String::new(),
                rank: "W".into(),
            },
        );

        let message = again.unwrap_err();
        assert!(message.contains("already in this collection"), "{message}");
        assert!(!message.contains("JBSW"), "{message}");
    }

    #[test]
    fn a_secret_that_cannot_generate_is_refused_at_the_door() {
        let connection = vault();
        let bad = create_account(
            &connection,
            &NewAccount {
                collection_id: DEFAULT_COLLECTION.into(),
                issuer: String::new(),
                label: "ops@acme.test".into(),
                kind: Kind::Totp,
                secret: "not base32!".into(),
                algorithm: Algorithm::Sha1,
                digits: 6,
                period: 30,
                counter: 0,
                notes: String::new(),
                rank: "V".into(),
            },
        );
        assert!(bad.is_err());
        assert!(snapshot(&connection).unwrap().accounts.is_empty());
    }

    #[test]
    fn an_entry_cannot_be_added_to_a_collection_that_is_gone() {
        let connection = vault();
        let acme = create_collection(&connection, "Acme Corp", "", None, "W").unwrap();
        delete_collection(&connection, &acme).unwrap();

        let orphan = create_account(
            &connection,
            &NewAccount {
                collection_id: acme,
                issuer: String::new(),
                label: "ops@acme.test".into(),
                kind: Kind::Totp,
                secret: "JBSWY3DPEHPK3PXP".into(),
                algorithm: Algorithm::Sha1,
                digits: 6,
                period: 30,
                counter: 0,
                notes: String::new(),
                rank: "V".into(),
            },
        );
        assert!(orphan.is_err());
    }

    /// The cascade, and the restore that has to undo exactly it.
    #[test]
    fn deleting_a_client_takes_their_entries_and_restoring_brings_them_back() {
        let connection = vault();
        let acme = create_collection(&connection, "Acme Corp", "", None, "W").unwrap();
        let aws = entry(&connection, &acme, "aws@acme.test", "JBSWY3DPEHPK3PXP");
        let github = entry(&connection, &acme, "github@acme.test", "KRSXG5CTMVRXEZLU");

        delete_collection(&connection, &acme).unwrap();
        let after = snapshot(&connection).unwrap();
        assert_eq!(after.collections.len(), 1, "only Personal is left");
        assert!(after.accounts.is_empty());
        assert_eq!(after.trash.len(), 2);

        restore_collection(&connection, &acme).unwrap();
        let back = snapshot(&connection).unwrap();
        assert_eq!(back.collections.len(), 2);
        let ids: Vec<&str> = back.accounts.iter().map(|a| a.id.as_str()).collect();
        assert!(ids.contains(&aws.as_str()));
        assert!(ids.contains(&github.as_str()));
        assert!(back.trash.is_empty());
    }

    /// The reason the delete records ids instead of letting restore guess: an
    /// entry thrown away last month must stay thrown away.
    #[test]
    fn restoring_a_client_does_not_resurrect_what_was_deleted_before() {
        let connection = vault();
        let acme = create_collection(&connection, "Acme Corp", "", None, "W").unwrap();
        let old = entry(&connection, &acme, "old@acme.test", "JBSWY3DPEHPK3PXP");
        let kept = entry(&connection, &acme, "kept@acme.test", "KRSXG5CTMVRXEZLU");

        delete_account(&connection, &old).unwrap();
        delete_collection(&connection, &acme).unwrap();
        restore_collection(&connection, &acme).unwrap();

        let back = snapshot(&connection).unwrap();
        let ids: Vec<&str> = back.accounts.iter().map(|a| a.id.as_str()).collect();
        assert_eq!(ids, vec![kept.as_str()], "the old entry stays in the trash");
        assert_eq!(back.trash.len(), 1);
    }

    #[test]
    fn the_last_collection_cannot_be_deleted() {
        let connection = vault();
        let message = delete_collection(&connection, DEFAULT_COLLECTION).unwrap_err();
        assert!(message.contains("only collection"), "{message}");
        assert_eq!(snapshot(&connection).unwrap().collections.len(), 1);
    }

    #[test]
    fn restoring_an_entry_brings_back_the_collection_it_needs() {
        let connection = vault();
        let acme = create_collection(&connection, "Acme Corp", "", None, "W").unwrap();
        let aws = entry(&connection, &acme, "aws@acme.test", "JBSWY3DPEHPK3PXP");

        delete_collection(&connection, &acme).unwrap();
        restore_account(&connection, &aws).unwrap();

        let back = snapshot(&connection).unwrap();
        assert_eq!(back.accounts.len(), 1);
        assert!(back.collections.iter().any(|c| c.id == acme));
    }

    #[test]
    fn an_entry_moves_between_clients() {
        let connection = vault();
        let acme = create_collection(&connection, "Acme Corp", "", None, "W").unwrap();
        let id = entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");

        move_account(&connection, &id, &acme, "V").unwrap();
        let snapshot = snapshot(&connection).unwrap();
        assert_eq!(snapshot.accounts[0].collection_id, acme);
        assert_eq!(
            snapshot.collections.iter().find(|c| c.id == acme).unwrap().count,
            1
        );
    }

    /// Moving onto a set that already holds the same account is the duplicate
    /// case again, and must say so rather than failing as a constraint.
    #[test]
    fn an_entry_cannot_move_onto_its_own_twin() {
        let connection = vault();
        let acme = create_collection(&connection, "Acme Corp", "", None, "W").unwrap();
        let here = entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");
        entry(&connection, &acme, "ops@acme.test", "JBSWY3DPEHPK3PXP");

        let message = move_account(&connection, &here, &acme, "X").unwrap_err();
        assert!(message.contains("already in that collection"), "{message}");
    }

    #[test]
    fn a_code_comes_back_without_its_secret() {
        let connection = vault();
        let id = entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");

        let codes = codes(&connection, &[id.clone()], 59_000).unwrap();
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].code.len(), 6);
        assert_ne!(codes[0].code, codes[0].next);
        assert_eq!(codes[0].expires_at, Some(60_000));

        let serialised = serde_json::to_string(&codes[0]).unwrap();
        assert!(!serialised.contains("JBSW"), "{serialised}");
    }

    /// One unreadable row must not blank every card in the window.
    #[test]
    fn a_broken_entry_does_not_take_the_batch_down_with_it() {
        let connection = vault();
        let good = entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");
        let bad = entry(&connection, DEFAULT_COLLECTION, "bad@acme.test", "KRSXG5CTMVRXEZLU");
        // As if somebody had edited the file by hand.
        connection
            .execute("UPDATE accounts SET secret = 'not base32!' WHERE id = ?1", [&bad])
            .unwrap();

        let codes = codes(&connection, &[good.clone(), bad, "no-such-entry".into()], 59_000).unwrap();
        assert_eq!(codes.len(), 1);
        assert_eq!(codes[0].id, good);
    }

    #[test]
    fn a_counter_is_written_before_its_code_is_handed_over() {
        let connection = vault();
        let id = create_account(
            &connection,
            &NewAccount {
                collection_id: DEFAULT_COLLECTION.into(),
                issuer: "Bank".into(),
                label: "ops@acme.test".into(),
                kind: Kind::Hotp,
                secret: "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into(),
                algorithm: Algorithm::Sha1,
                digits: 6,
                period: 30,
                counter: 0,
                notes: String::new(),
                rank: "V".into(),
            },
        )
        .unwrap();

        let first = advance(&connection, &id).unwrap();
        let stored: i64 = connection
            .query_row("SELECT counter FROM accounts WHERE id = ?1", [&id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored, 1, "the counter is on disk, not merely in the answer");
        assert_eq!(first.expires_at, None, "a counter does not expire");

        let second = advance(&connection, &id).unwrap();
        assert_ne!(first.code, second.code);
    }

    #[test]
    fn a_time_based_entry_has_no_counter_to_advance() {
        let connection = vault();
        let id = entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");
        assert!(advance(&connection, &id).is_err());
    }

    #[test]
    fn a_drifted_token_is_resynced_from_a_code() {
        let connection = vault();
        let secret = "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ";
        let id = create_account(
            &connection,
            &NewAccount {
                collection_id: DEFAULT_COLLECTION.into(),
                issuer: "Bank".into(),
                label: "ops@acme.test".into(),
                kind: Kind::Hotp,
                secret: secret.into(),
                algorithm: Algorithm::Sha1,
                digits: 6,
                period: 30,
                counter: 0,
                notes: String::new(),
                rank: "V".into(),
            },
        )
        .unwrap();

        // The token is at 7; the vault thinks it is at 0.
        let bytes = otp::decode(secret).unwrap();
        let shown = otp::hotp(&bytes, 7, Algorithm::Sha1, 6).unwrap();

        assert_eq!(resync(&connection, &id, &shown).unwrap(), 8);
        let stored: i64 = connection
            .query_row("SELECT counter FROM accounts WHERE id = ?1", [&id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored, 8, "the code they read has been used");
    }

    #[test]
    fn a_resync_that_finds_nothing_says_so_without_moving_the_counter() {
        let connection = vault();
        let id = create_account(
            &connection,
            &NewAccount {
                collection_id: DEFAULT_COLLECTION.into(),
                issuer: "Bank".into(),
                label: "ops@acme.test".into(),
                kind: Kind::Hotp,
                secret: "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into(),
                algorithm: Algorithm::Sha1,
                digits: 6,
                period: 30,
                counter: 3,
                notes: String::new(),
                rank: "V".into(),
            },
        )
        .unwrap();

        assert!(resync(&connection, &id, "000000").is_err());
        let stored: i64 = connection
            .query_row("SELECT counter FROM accounts WHERE id = ?1", [&id], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored, 3);
    }

    #[test]
    fn revealing_a_secret_is_always_recorded() {
        let connection = vault();
        let id = entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");

        assert_eq!(reveal(&connection, &id).unwrap(), "JBSWY3DPEHPK3PXP");
        let revealed: i64 = connection
            .query_row(
                "SELECT count(*) FROM events WHERE kind = 'revealed' AND account_id = ?1",
                [&id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(revealed, 1);
    }

    /// Every way this module can fail, with a secret in the vault, and none
    /// of the messages may contain it.
    ///
    /// An error string travels further than anything else here: into a log,
    /// a screenshot, a bug report, a support thread. The messages are written
    /// to name the problem rather than the input, and this is what keeps that
    /// true as they are edited. After the one `agent::atlas::probe` keeps over
    /// its credential.
    #[test]
    fn no_failure_anywhere_in_this_module_quotes_a_secret() {
        const SECRET: &str = "JBSWY3DPEHPK3PXP";

        let connection = vault();
        let acme = create_collection(&connection, "Acme Corp", "", None, "W").unwrap();
        let totp = entry(&connection, &acme, "ops@acme.test", SECRET);
        let hotp = create_account(
            &connection,
            &NewAccount {
                collection_id: acme.clone(),
                issuer: "Bank".into(),
                label: "token@acme.test".into(),
                kind: Kind::Hotp,
                secret: "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ".into(),
                algorithm: Algorithm::Sha1,
                digits: 6,
                period: 30,
                counter: 0,
                notes: String::new(),
                rank: "X".into(),
            },
        )
        .unwrap();

        let duplicate = NewAccount {
            collection_id: acme.clone(),
            issuer: "Acme".into(),
            label: "ops@acme.test".into(),
            kind: Kind::Totp,
            secret: SECRET.into(),
            algorithm: Algorithm::Sha1,
            digits: 6,
            period: 30,
            counter: 0,
            notes: String::new(),
            rank: "Y".into(),
        };
        let undecodable = NewAccount {
            secret: format!("{SECRET}!!"),
            rank: "Z".into(),
            ..duplicate_of(&duplicate)
        };
        let homeless = NewAccount {
            collection_id: "no-such-collection".into(),
            ..duplicate_of(&duplicate)
        };

        let failures = [
            create_account(&connection, &duplicate).err(),
            create_account(&connection, &undecodable).err(),
            create_account(&connection, &homeless).err(),
            update_collection(&connection, "gone", "Name", "", None).err(),
            delete_collection(&connection, "gone").err(),
            restore_collection(&connection, &acme).err(),
            update_account(&connection, "gone", "", "x", "", None, false).err(),
            move_account(&connection, &totp, "gone", "V").err(),
            delete_account(&connection, "gone").err(),
            restore_account(&connection, &totp).err(),
            advance(&connection, &totp).err(),
            resync(&connection, &hotp, "000000").err(),
            resync(&connection, &totp, "000000").err(),
            code_for(&connection, "gone", now_ms()).err(),
        ];

        let mut seen = 0;
        for failure in failures.into_iter().flatten() {
            seen += 1;
            assert!(!failure.contains(SECRET), "{failure}");
            assert!(!failure.contains("JBSW"), "{failure}");
            assert!(!failure.contains("GEZD"), "{failure}");
        }
        assert_eq!(seen, 14, "every call above must actually have failed");

        // And the last collection, which needs the other one gone first.
        delete_collection(&connection, &acme).unwrap();
        let last = delete_collection(&connection, DEFAULT_COLLECTION).unwrap_err();
        assert!(!last.contains("JBSW"), "{last}");
    }

    /// `NewAccount` is deliberately not `Clone`: it holds a secret, and a type
    /// that copies itself around is one more place for one to end up. The
    /// tests need copies, so they say so here rather than deriving it.
    fn duplicate_of(new: &NewAccount) -> NewAccount {
        NewAccount {
            collection_id: new.collection_id.clone(),
            issuer: new.issuer.clone(),
            label: new.label.clone(),
            kind: new.kind,
            secret: new.secret.clone(),
            algorithm: new.algorithm,
            digits: new.digits,
            period: new.period,
            counter: new.counter,
            notes: new.notes.clone(),
            rank: new.rank.clone(),
        }
    }

    /// Nothing written to the log may be a secret — the log is the thing most
    /// likely to be read by somebody who should not see one.
    #[test]
    fn no_event_ever_carries_a_secret() {
        let connection = vault();
        let acme = create_collection(&connection, "Acme Corp", "", None, "W").unwrap();
        let id = entry(&connection, &acme, "ops@acme.test", "JBSWY3DPEHPK3PXP");
        touch(&connection, &id).unwrap();
        reveal(&connection, &id).unwrap();
        delete_collection(&connection, &acme).unwrap();

        let mut statement = connection
            .prepare("SELECT kind, coalesce(detail, '') FROM events")
            .unwrap();
        let rows: Vec<(String, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap();

        assert!(!rows.is_empty());
        for (kind, detail) in rows {
            assert!(!detail.contains("JBSW"), "{kind}: {detail}");
        }
    }

    #[test]
    fn the_log_forgets_what_is_older_than_a_quarter() {
        let connection = vault();
        connection
            .execute(
                "INSERT INTO events (account_id, kind, at) VALUES (NULL, 'used', ?1)",
                [now_ms() - 100 * 24 * 60 * 60 * 1000],
            )
            .unwrap();
        record(&connection, "used", None, None).unwrap();

        prune_events(&connection).unwrap();
        let left: i64 = connection
            .query_row("SELECT count(*) FROM events", [], |row| row.get(0))
            .unwrap();
        assert_eq!(left, 1);
    }

    #[test]
    fn the_window_reopens_where_it_was_left() {
        let connection = vault();
        let acme = create_collection(&connection, "Acme Corp", "", None, "W").unwrap();
        set_meta(&connection, "selected_collection", &acme).unwrap();
        assert_eq!(snapshot(&connection).unwrap().selected, acme);

        // …and falls back when that collection is gone, rather than opening on
        // nothing.
        delete_collection(&connection, &acme).unwrap();
        assert_eq!(snapshot(&connection).unwrap().selected, DEFAULT_COLLECTION);
    }
    #[test]
    fn the_log_reads_newest_first_and_names_the_account() {
        let connection = vault();
        let id = entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");
        record(&connection, "copy", Some(&id), None).unwrap();
        record(&connection, "reveal", Some(&id), None).unwrap();
        record(&connection, "import", None, Some("3 from Aegis")).unwrap();

        let log = events(&connection, 10).unwrap();
        assert_eq!(log[0].kind, "import", "newest first");
        assert_eq!(log[0].name, "", "a vault-wide event names no account");
        assert_eq!(log[0].detail, "3 from Aegis");

        let about_entry = log.iter().find(|e| e.kind == "reveal").unwrap();
        assert_eq!(about_entry.name, "Acme \u{b7} ops@acme.test");
    }

    /// The whole point of a log is the things that are no longer there.
    #[test]
    fn the_log_keeps_naming_an_entry_after_it_is_deleted() {
        let connection = vault();
        let id = entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");
        record(&connection, "copy", Some(&id), None).unwrap();
        delete_account(&connection, &id).unwrap();

        let log = events(&connection, 10).unwrap();
        let copied = log.iter().find(|e| e.kind == "copy").unwrap();
        assert_eq!(copied.name, "Acme \u{b7} ops@acme.test");
    }

    #[test]
    fn the_log_is_capped_at_what_was_asked_for() {
        let connection = vault();
        for _ in 0..20 {
            record(&connection, "copy", None, None).unwrap();
        }
        assert_eq!(events(&connection, 5).unwrap().len(), 5);
        assert_eq!(events(&connection, 0).unwrap().len(), 0);
    }

    #[test]
    fn no_log_line_carries_a_secret() {
        let connection = vault();
        let id = entry(&connection, DEFAULT_COLLECTION, "ops@acme.test", "JBSWY3DPEHPK3PXP");
        reveal(&connection, &id).unwrap();
        touch(&connection, &id).unwrap();

        for event in events(&connection, 50).unwrap() {
            let line = format!("{} {} {}", event.kind, event.name, event.detail);
            assert!(!line.contains("JBSWY3DPEHPK3PXP"), "{line}");
        }
    }

    #[test]
    fn an_empty_log_spans_no_days() {
        let connection = vault();
        assert_eq!(event_span_days(&connection).unwrap(), 0);
    }

}
