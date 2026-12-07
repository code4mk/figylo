//! Where a project's credentials live.
//!
//! The OS keychain — Keychain on macOS, the Credential Manager on Windows, the
//! Secret Service on Linux — and nowhere else. A project key written into
//! `figyman.db` would be one careless backup, one screen share or one support
//! ticket away from being somebody else's, and a settings file is worse.
//!
//! **There is no fallback to a file.** A machine whose keychain will not open
//! cannot sync, and says so. Quietly writing the key somewhere readable instead
//! would be exactly the trade this module exists to refuse.
//!
//! What is *not* here yet: the value of a variable marked secret. Those stay in
//! SQLite and are simply never pushed — the row travels with an empty value. It
//! is half of what `docs/API-CLIENT.md` promises, and the half that matters for
//! sync; the other half is noted there as outstanding.
//!
//! # Asking the keychain costs a dialog
//!
//! On macOS a keychain item carries an access-control list naming the
//! applications allowed to read it, and reading one that is not on the list
//! raises the system's *"Figylo wants to use your confidential information"*
//! panel, with a password box in it. A binary that has been rebuilt — or
//! signed ad-hoc, or not signed at all — is a *different application* as far as
//! the ACL is concerned, so "Always Allow" does not survive the next build.
//!
//! That dialog is not ours to suppress. What is ours is **how often we ask**,
//! and the two rules below are the whole of it.
//!
//! - **Ask for a secret at most once per launch.** Every value this module
//!   hands out is kept in [`cache`] afterwards, so a turn loop that wants the
//!   embedding key on every message asks the keychain on the first one and
//!   never again. Writing a credential seeds the cache with what was written,
//!   so the usual path — type a key, save, use it — never reads at all.
//! - **Never ask merely to find out whether something is there.** A form that
//!   draws "Saved — replace?" wants a boolean, and on macOS a boolean can be
//!   had from the item's attributes without decrypting it, which is silent.
//!   That is [`exists`], and it is why the settings panel can poll.
//!
//! The cache is in memory, for the life of the process, and is never written
//! anywhere. It holds what the application is about to put in an HTTP header
//! regardless; what it changes is the number of times the user is interrupted.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use keyring::Entry;

/// Deliberately still spelled `figyterm`, after the rename to Figylo.
///
/// This is the keychain's lookup key, not a label — the OS finds a stored
/// credential by it, and nothing migrates an entry from one service name to
/// another. Renaming it would not move anybody's API keys to the new name; it
/// would hide them behind a name nothing looks under, and the app would report
/// no saved credentials on a machine that has them. The same goes for the
/// bundle identifier in `tauri.conf.json`, for the same reason.
const SERVICE: &str = "com.figyterm.figyman";

/// What a credential is called in the keychain.
#[derive(Clone, Copy)]
pub enum Credential {
    /// The project's publishable or service key.
    Key,
    /// The refresh token from a sign-in, which is what keeps a sync running
    /// past the hour the access token lasts.
    Refresh,
    /// Figy Atlas's Milvus token.
    ///
    /// Here rather than in the settings file, which is where the chat
    /// models' keys still live. That is not an inconsistency to copy: it is
    /// the older arrangement, and `FIGY-ATLAS.md` is explicit that the atlas
    /// does not repeat it. A Milvus token is write access to an index of
    /// somebody's whole source tree.
    MilvusToken,
    /// Figy Atlas's embedding-provider key.
    EmbeddingKey,
}

impl Credential {
    fn name(self, account: &str) -> String {
        match self {
            Credential::Key => format!("{account}:key"),
            Credential::Refresh => format!("{account}:refresh"),
            Credential::MilvusToken => format!("{account}:milvus"),
            Credential::EmbeddingKey => format!("{account}:embedding"),
        }
    }
}

/// The account the atlas's two credentials are stored under.
///
/// One per machine rather than one per project. A person has an embedding
/// provider and a vector store, not one of each per repository, and storing
/// the same token under forty project names would mean rotating it forty
/// times.
pub const ATLAS_ACCOUNT: &str = "figy-atlas";

/* ─── What this process has already asked ────────────────────────────────── */

/// Answers already had from the keychain, by entry name.
///
/// `Some(secret)` is a credential that was read or written; `None` is one
/// confirmed absent, which is worth remembering for the same reason — a
/// machine with no atlas configured would otherwise ask on every turn and get
/// the same nothing.
///
/// Not an `AgentState` field, because `sync.rs` wants it too and the two
/// should not be able to disagree about what is stored. One keychain, one
/// cache.
fn cache() -> &'static Mutex<HashMap<String, Option<String>>> {
    static CACHE: OnceLock<Mutex<HashMap<String, Option<String>>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// `None` when this process has not asked yet. The outer and inner options
/// mean different things: *unasked* against *asked, and there is nothing*.
fn cached(name: &str) -> Option<Option<String>> {
    cache().lock().ok()?.get(name).cloned()
}

fn remember(name: &str, secret: Option<String>) {
    if let Ok(mut map) = cache().lock() {
        map.insert(name.to_string(), secret);
    }
}

/// Throws away what this process has learned, so the next ask goes to the OS.
///
/// Nothing in the app calls this yet. It is here because a cache whose only
/// invalidation is "restart the application" is a cache somebody will one day
/// need to clear from a Sign out, and the method should exist before that day
/// rather than be improvised on it.
pub fn forget_everything_cached() {
    if let Ok(mut map) = cache().lock() {
        map.clear();
    }
}

fn entry(name: &str) -> Result<Entry, String> {
    Entry::new(SERVICE, name).map_err(|error| {
        format!("This machine's keychain would not open, so credentials cannot be stored: {error}")
    })
}

/* ─── Reading, writing, forgetting ───────────────────────────────────────── */

/// `account` is the project URL: one machine may sync more than one project,
/// and the credentials must not be able to be confused for each other.
pub fn store(credential: Credential, account: &str, secret: &str) -> Result<(), String> {
    let name = credential.name(account);
    entry(&name)?
        .set_password(secret)
        .map_err(|error| format!("The keychain refused to store it: {error}"))?;

    // What was just written is what is stored, so nothing has to go and look.
    // This is the line that makes saving a key and then using it cost no
    // dialog at all.
    remember(&name, Some(secret.to_string()));
    Ok(())
}

/// `None` when there is nothing stored, which is not an error — it is what a
/// project that has never been connected looks like.
///
/// Asks the OS once per entry per launch; see the module header for why that
/// matters more than it looks.
pub fn read(credential: Credential, account: &str) -> Result<Option<String>, String> {
    let name = credential.name(account);
    if let Some(known) = cached(&name) {
        return Ok(known);
    }

    let secret = match entry(&name)?.get_password() {
        Ok(secret) => Some(secret),
        Err(keyring::Error::NoEntry) => None,
        Err(error) => return Err(format!("The keychain would not give it back: {error}")),
    };

    remember(&name, secret.clone());
    Ok(secret)
}

/// Whether a credential is stored, without reading it.
///
/// This is what a form wants: "Saved — replace?" needs a boolean, not a key,
/// and on macOS the boolean is free while the key costs a password panel. The
/// settings panel polls this every two seconds and it must stay silent.
///
/// Falls back to a full [`read`] when the quiet question cannot be answered —
/// on a platform with no cheap form of it, or when the query itself fails.
/// That is the old behaviour, which is the right thing to degrade to: a wrong
/// "no key saved" over a machine that has one is worse than a dialog.
pub fn exists(credential: Credential, account: &str) -> Result<bool, String> {
    let name = credential.name(account);
    if let Some(known) = cached(&name) {
        return Ok(known.is_some());
    }
    // Only a positive answer is taken on its own. A negative one goes on to
    // `read`, which costs nothing when there is really nothing there — an
    // entry that does not exist has no secret to decrypt and so no dialog.
    if quietly_present(&name) == Some(true) {
        return Ok(true);
    }
    Ok(read(credential, account)?.is_some())
}

/// Forgetting a project. A credential that is already gone is not a failure.
pub fn forget(credential: Credential, account: &str) -> Result<(), String> {
    let name = credential.name(account);

    // Deleting also reads, down in the platform layer, so a delete of
    // something known to be absent is a dialog bought for nothing.
    if let Some(None) = cached(&name) {
        return Ok(());
    }

    match entry(&name)?.delete_credential() {
        Ok(()) | Err(keyring::Error::NoEntry) => {
            remember(&name, None);
            Ok(())
        }
        Err(error) => Err(format!("The keychain would not forget it: {error}")),
    }
}

/* ─── The quiet question ─────────────────────────────────────────────────── */

/// Whether the keychain holds this entry, asked in a way that does not
/// decrypt it. `None` means the question could not be put.
///
/// macOS raises its access panel when the *data* of an item is returned, not
/// when the item is found: `SecItemCopyMatching` asking for attributes alone
/// walks the same ACL and never prompts. `keyring`'s macOS backend has no such
/// call — every one of its reads goes through `find_generic_password`, which
/// always returns the password — so this goes to the framework directly.
///
/// The service and account below have to match what `keyring` writes, which is
/// why both come from the same two values `entry` uses.
#[cfg(target_os = "macos")]
fn quietly_present(name: &str) -> Option<bool> {
    use security_framework::item::{ItemClass, ItemSearchOptions, Limit};

    match ItemSearchOptions::new()
        .class(ItemClass::generic_password())
        .service(SERVICE)
        .account(name)
        .load_attributes(true)
        .limit(Limit::Max(1))
        .search()
    {
        Ok(found) => Some(!found.is_empty()),
        // `errSecItemNotFound`. Everything else — a locked keychain, a
        // malformed query — is "could not tell", and the caller reads.
        Err(error) if error.code() == -25300 => Some(false),
        Err(_) => None,
    }
}

/// Windows and the Secret Service do not put a dialog in front of a read, so
/// there is nothing to avoid and no second code path worth keeping true.
#[cfg(not(target_os = "macos"))]
fn quietly_present(_name: &str) -> Option<bool> {
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The names are the lookup, so a typo in one is a credential that
    /// silently stops being findable. They are asserted rather than trusted.
    #[test]
    fn each_credential_has_its_own_name_under_the_account() {
        let names = [
            Credential::Key.name("p"),
            Credential::Refresh.name("p"),
            Credential::MilvusToken.name("p"),
            Credential::EmbeddingKey.name("p"),
        ];
        assert_eq!(names, ["p:key", "p:refresh", "p:milvus", "p:embedding"]);

        let mut unique = names.to_vec();
        unique.sort();
        unique.dedup();
        assert_eq!(unique.len(), names.len(), "two credentials share a name");
    }

    /// The cache has to tell *nothing is stored* from *we have not asked*.
    ///
    /// Collapsing those two is the bug that would put the dialog back: a
    /// machine with no atlas would read as unasked on every turn and go to
    /// the keychain every time, which is exactly the case the panel polls.
    #[test]
    fn a_remembered_absence_is_an_answer_not_a_gap() {
        let name = "cache-test:absent";
        assert_eq!(cached(name), None, "nothing has been asked yet");

        remember(name, None);
        assert_eq!(cached(name), Some(None), "asked, and there is nothing");

        remember(name, Some("sk-123".to_string()));
        assert_eq!(cached(name), Some(Some("sk-123".to_string())));

        forget_everything_cached();
        assert_eq!(cached(name), None, "cleared is unasked again");
    }
}
