//! Getting a vault out of here, and back in.
//!
//! The vault on disk is plain text, by the decision in §3 of the plan. An
//! export is not, and the difference is not inconsistency: the database sits
//! in an app-data directory at `0600` on a machine somebody is logged into,
//! and a backup is a file they carry to a USB stick, a Time Machine volume or
//! an email to themselves. The moment it leaves this machine it is somewhere
//! nothing on this machine protects.
//!
//! # The file
//!
//! ```text
//! FIGYAUTH1       9 bytes, so the format is identifiable without the name
//! salt           16 bytes, random, for Argon2id
//! nonce          24 bytes, random, for XChaCha20-Poly1305
//! ciphertext     the rest: JSON, encrypted, with its 16-byte tag
//! ```
//!
//! Argon2id turns a passphrase into the key, at parameters that cost about a
//! second here and a great deal more in a rig trying millions. XChaCha20 for
//! the 24-byte nonce — large enough that a random one will not repeat, so
//! nonce reuse is not something anybody has to reason about — and because it
//! is constant-time without hardware AES, on machines we do not choose.
//!
//! The whole file is one sealed box rather than a record at a time: a backup
//! half of which decrypts is worse than one that does not, and streaming
//! would buy nothing on a file this size.
//!
//! # Restoring
//!
//! A backup goes back into a vault that already has collections in it, so
//! restoring matches **by name**: a collection called Acme restores into the
//! Acme that is already here, and one with no match arrives as a new
//! collection.
//!
//! Entries match **by secret**, which is the vault's own rule — one secret per
//! collection, enforced by a unique index. An account renamed since the backup
//! was taken is therefore recognised as the same account and keeps the name it
//! has here. Nothing is overwritten and nothing is deleted: a restore adds
//! what is missing, and that is all it can do.

use argon2::{Algorithm as KdfAlgorithm, Argon2, Params, Version};
use chacha20poly1305::aead::{Aead, KeyInit};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use super::model::{Algorithm, Kind};
use super::queries::{self, NewAccount};
use super::rank;
use super::uri;
use super::VaultResult;

const MAGIC: &[u8; 9] = b"FIGYAUTH1";
const SALT: usize = 16;
const NONCE: usize = 24;

/// OWASP's second recommended Argon2id profile: 19 MiB, two passes.
///
/// Chosen over the 64 MiB one because this also runs on the machines people
/// actually own, and a backup nobody makes because the app hangs for six
/// seconds is worth less than one at 19 MiB they make every month.
const MEMORY_KIB: u32 = 19 * 1024;
const PASSES: u32 = 2;
const LANES: u32 = 1;

/// The shortest passphrase this will seal a vault with.
///
/// Every secret you own, in one file, behind one string — there is no
/// strength meter here that would be honest, so there is a floor and a
/// sentence saying what the file is.
const MIN_PASSPHRASE: usize = 10;

#[derive(Serialize, Deserialize)]
pub struct Backup {
    pub version: u32,
    pub exported_at: i64,
    pub collections: Vec<BackupCollection>,
}

#[derive(Serialize, Deserialize)]
pub struct BackupCollection {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub accent: String,
    pub entries: Vec<BackupEntry>,
}

#[derive(Serialize, Deserialize)]
pub struct BackupEntry {
    pub issuer: String,
    pub label: String,
    pub secret: String,
    pub kind: Kind,
    pub algorithm: Algorithm,
    pub digits: u8,
    pub period: u32,
    #[serde(default)]
    pub counter: i64,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub pinned: bool,
}

/// What a restore did, in the numbers worth telling somebody.
#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Restored {
    pub added: usize,
    pub already_here: usize,
    pub collections_added: usize,
}

/// Everything in the vault, or one collection of it.
pub fn gather(connection: &Connection, only: Option<&str>) -> VaultResult<Backup> {
    let mut collections = Vec::new();

    let everything = queries::accounts(connection, false)?;

    for collection in queries::collections(connection)? {
        if only.is_some_and(|id| id != collection.id) {
            continue;
        }

        let mut entries = Vec::new();
        for account in everything
            .iter()
            .filter(|account| account.collection_id == collection.id)
        {
            entries.push(BackupEntry {
                secret: queries::reveal(connection, &account.id)?,
                issuer: account.issuer.clone(),
                label: account.label.clone(),
                kind: account.kind,
                algorithm: account.algorithm,
                digits: account.digits,
                period: account.period,
                counter: account.counter,
                notes: account.notes.clone(),
                pinned: account.pinned,
            });
        }

        collections.push(BackupCollection {
            name: collection.name,
            description: collection.description,
            accent: collection.accent.unwrap_or_default(),
            entries,
        });
    }

    if collections.is_empty() {
        return Err("There is nothing here to export.".into());
    }
    Ok(Backup {
        version: 1,
        exported_at: super::now_ms(),
        collections,
    })
}

/// Seals a backup with a passphrase.
pub fn seal(backup: &Backup, passphrase: &str) -> VaultResult<Vec<u8>> {
    if passphrase.chars().count() < MIN_PASSPHRASE {
        return Err(format!(
            "That passphrase is too short. Use at least {MIN_PASSPHRASE} characters — this one file holds every code in the vault."
        ));
    }

    let plain = serde_json::to_vec(backup).map_err(|_| "This vault could not be packed up.")?;

    // Salt and nonce are drawn together, so there is one place where this
    // asks the OS for randomness and one place it can fail.
    let mut random = [0u8; SALT + NONCE];
    getrandom::fill(&mut random)
        .map_err(|_| "This computer would not provide the random bytes a backup needs.")?;
    let (salt, nonce) = random.split_at(SALT);
    let nonce = XNonce::try_from(nonce).map_err(|_| "This build's nonce size is wrong.")?;

    let key = derive(passphrase, salt)?;
    let sealed = XChaCha20Poly1305::new((&key).into())
        .encrypt(&nonce, plain.as_ref())
        .map_err(|_| "This vault could not be encrypted.")?;

    let mut file = Vec::with_capacity(MAGIC.len() + SALT + NONCE + sealed.len());
    file.extend_from_slice(MAGIC);
    file.extend_from_slice(salt);
    file.extend_from_slice(&nonce);
    file.extend_from_slice(&sealed);
    Ok(file)
}

/// Opens a sealed backup.
///
/// A wrong passphrase and a damaged file are told apart where they can be —
/// the magic and the length are checked first — but once the tag fails there
/// is no way to know which it was, and the message says both rather than
/// guessing.
pub fn open(file: &[u8], passphrase: &str) -> VaultResult<Backup> {
    if file.len() < MAGIC.len() + SALT + NONCE + 16 || &file[..MAGIC.len()] != MAGIC {
        return Err("This is not a Figy Auth backup.".into());
    }

    let salt = &file[MAGIC.len()..MAGIC.len() + SALT];
    let nonce = &file[MAGIC.len() + SALT..MAGIC.len() + SALT + NONCE];
    let sealed = &file[MAGIC.len() + SALT + NONCE..];

    let nonce = XNonce::try_from(nonce).map_err(|_| "This is not a Figy Auth backup.")?;
    let key = derive(passphrase, salt)?;
    let plain = XChaCha20Poly1305::new((&key).into())
        .decrypt(&nonce, sealed)
        .map_err(|_| {
            "This backup would not open. Either the passphrase is wrong, or the file has been damaged."
        })?;

    serde_json::from_slice(&plain)
        .map_err(|_| "This backup opened but could not be read. It may be from a later version.".into())
}

fn derive(passphrase: &str, salt: &[u8]) -> VaultResult<[u8; 32]> {
    let params = Params::new(MEMORY_KIB, PASSES, LANES, Some(32))
        .map_err(|_| "This build's encryption settings are wrong.")?;
    let mut key = [0u8; 32];
    Argon2::new(KdfAlgorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passphrase.as_bytes(), salt, &mut key)
        .map_err(|_| "That passphrase could not be used.")?;
    Ok(key)
}

/// Puts a backup back, adding only.
pub fn restore(connection: &mut Connection, backup: &Backup) -> VaultResult<Restored> {
    let transaction = connection
        .transaction()
        .map_err(|_| "The vault would not open for writing.")?;

    let mut done = Restored::default();

    for collection in &backup.collections {
        let existing = queries::collections(&transaction)?
            .into_iter()
            .find(|candidate| candidate.name.eq_ignore_ascii_case(&collection.name));

        let id = match existing {
            Some(found) => found.id,
            None => {
                done.collections_added += 1;
                let ranks: Vec<String> = queries::collections(&transaction)?
                    .into_iter()
                    .map(|existing| existing.rank)
                    .collect();
                queries::create_collection(
                    &transaction,
                    &collection.name,
                    &collection.description,
                    Some(collection.accent.as_str()).filter(|accent| !accent.is_empty()),
                    &rank::after(&ranks),
                )?
            }
        };

        let mut ranks: Vec<String> = queries::accounts(&transaction, false)?
            .into_iter()
            .filter(|account| account.collection_id == id)
            .map(|account| account.rank)
            .collect();
        ranks.sort();

        let here: Vec<_> = queries::accounts(&transaction, false)?
            .into_iter()
            .filter(|account| account.collection_id == id)
            .collect();

        for entry in &collection.entries {
            // By secret alone, because that is the vault's own rule: one
            // secret per collection, enforced by a unique index. Matching on
            // the name as well would call a renamed account new, and the
            // insert would then be refused and take the whole restore down
            // with it — which is how this was found.
            //
            // It also means a renamed account keeps the name it has here.
            // That is the promise: a restore adds what is missing and touches
            // nothing else.
            let duplicate = here.iter().any(|candidate| {
                queries::reveal(&transaction, &candidate.id)
                    .is_ok_and(|secret| secret == entry.secret)
            });
            if duplicate {
                done.already_here += 1;
                continue;
            }

            let rank = rank::after(&ranks);
            let new_id = queries::create_account(
                &transaction,
                &NewAccount {
                    collection_id: id.clone(),
                    issuer: entry.issuer.clone(),
                    label: entry.label.clone(),
                    secret: entry.secret.clone(),
                    kind: entry.kind,
                    algorithm: entry.algorithm,
                    digits: entry.digits,
                    period: entry.period,
                    counter: entry.counter,
                    notes: entry.notes.clone(),
                    rank: rank.clone(),
                },
            )?;
            ranks.push(rank);

            if entry.pinned {
                queries::update_account(
                    &transaction,
                    &new_id,
                    &entry.issuer,
                    &entry.label,
                    &entry.notes,
                    None,
                    true,
                )?;
            }
            done.added += 1;
        }
    }

    queries::record(
        &transaction,
        "restore",
        None,
        Some(&format!("{} added, {} already here", done.added, done.already_here)),
    )?;
    transaction
        .commit()
        .map_err(|_| "The restore could not be saved.")?;
    Ok(done)
}

/// Every account as plain `otpauth://` links, one per line.
///
/// This is the file that opens in any other authenticator and in a text
/// editor, which is both why it exists and why the UI makes somebody type a
/// word before it is written.
pub fn plain(connection: &Connection, only: Option<&str>) -> VaultResult<String> {
    let backup = gather(connection, only)?;
    let mut out = String::new();

    for collection in &backup.collections {
        for entry in &collection.entries {
            out.push_str(&uri::format(&uri::Parsed {
                kind: entry.kind,
                issuer: entry.issuer.clone(),
                label: entry.label.clone(),
                secret: entry.secret.clone(),
                algorithm: entry.algorithm,
                digits: entry.digits,
                period: entry.period,
                counter: entry.counter,
            }));
            out.push('\n');
        }
    }
    Ok(out)
}

/// One account as a QR code, for a phone's camera.
///
/// SVG rather than a bitmap: the window can scale it to whatever the camera
/// wants without a blurry zoom, and it crosses the IPC as text.
pub fn qr(connection: &Connection, id: &str) -> VaultResult<String> {
    let account = queries::accounts(connection, false)?
        .into_iter()
        .find(|account| account.id == id)
        .ok_or("That entry is not here any more.")?;

    let link = uri::format(&uri::Parsed {
        kind: account.kind,
        issuer: account.issuer,
        label: account.label,
        secret: queries::reveal(connection, id)?,
        algorithm: account.algorithm,
        digits: account.digits,
        period: account.period,
        counter: account.counter,
    });

    let code = qrcode::QrCode::new(link.as_bytes())
        .map_err(|_| "This account could not be turned into a QR code.")?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .quiet_zone(true)
        .min_dimensions(240, 240)
        .dark_color(qrcode::render::svg::Color("#000000"))
        .light_color(qrcode::render::svg::Color("#ffffff"))
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vault::schema;

    /// Same reason as `Parsed`'s hand-written `Debug`: `unwrap_err` would
    /// need one on `Backup`, and a backup is every secret in the vault.
    fn refusal(file: &[u8], passphrase: &str) -> String {
        match open(file, passphrase) {
            Err(message) => message,
            Ok(_) => panic!("expected this backup not to open"),
        }
    }

    const PASS: &str = "correct horse battery";

    fn in_collection(connection: &Connection, collection: &str) -> Vec<crate::vault::model::Account> {
        queries::accounts(connection, false)
            .unwrap()
            .into_iter()
            .filter(|account| account.collection_id == collection)
            .collect()
    }

    fn vault() -> Connection {
        let mut connection = Connection::open_in_memory().unwrap();
        schema::migrate(&mut connection).unwrap();
        connection
    }

    fn add(connection: &Connection, collection: &str, issuer: &str, secret: &str) -> String {
        let mut ranks: Vec<String> = queries::accounts(connection, false)
            .unwrap()
            .into_iter()
            .filter(|account| account.collection_id == collection)
            .map(|account| account.rank)
            .collect();
        ranks.sort();

        queries::create_account(
            connection,
            &NewAccount {
                collection_id: collection.to_string(),
                issuer: issuer.to_string(),
                label: "ops@acme.test".to_string(),
                secret: secret.to_string(),
                kind: Kind::Totp,
                algorithm: Algorithm::Sha1,
                digits: 6,
                period: 30,
                counter: 0,
                notes: String::new(),
                rank: rank::after(&ranks),
            },
        )
        .unwrap()
    }

    fn collection(connection: &Connection, name: &str, description: &str, accent: &str) -> String {
        let ranks: Vec<String> = queries::collections(connection)
            .unwrap()
            .into_iter()
            .map(|existing| existing.rank)
            .collect();
        queries::create_collection(
            connection,
            name,
            description,
            Some(accent),
            &rank::after(&ranks),
        )
        .unwrap()
    }

    #[test]
    fn a_vault_survives_the_round_trip() {
        let connection = vault();
        add(&connection, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        add(&connection, schema::DEFAULT_COLLECTION, "AWS", "KRSXG5CTMVRXEZLU");

        let sealed = seal(&gather(&connection, None).unwrap(), PASS).unwrap();
        let opened = open(&sealed, PASS).unwrap();

        assert_eq!(opened.collections.len(), 1);
        let entries = &opened.collections[0].entries;
        assert_eq!(entries.len(), 2);
        assert!(entries.iter().any(|e| e.secret == "JBSWY3DPEHPK3PXP"));
    }

    #[test]
    fn the_wrong_passphrase_opens_nothing() {
        let connection = vault();
        add(&connection, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        let sealed = seal(&gather(&connection, None).unwrap(), PASS).unwrap();

        let message = refusal(&sealed, "correct horse batteryx");
        assert!(message.contains("passphrase is wrong"), "{message}");
    }

    /// The tag is the whole point of an AEAD: a file somebody edited must not
    /// decrypt to something that looks like a vault.
    #[test]
    fn a_tampered_backup_is_refused() {
        let connection = vault();
        add(&connection, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        let mut sealed = seal(&gather(&connection, None).unwrap(), PASS).unwrap();

        let last = sealed.len() - 1;
        sealed[last] ^= 0x01;
        assert!(open(&sealed, PASS).is_err());

        let middle = sealed.len() / 2;
        sealed[last] ^= 0x01;
        sealed[middle] ^= 0x80;
        assert!(open(&sealed, PASS).is_err());
    }

    #[test]
    fn a_backup_is_not_readable_as_text() {
        let connection = vault();
        add(&connection, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        let sealed = seal(&gather(&connection, None).unwrap(), PASS).unwrap();

        let as_text = String::from_utf8_lossy(&sealed);
        assert!(!as_text.contains("JBSWY3DPEHPK3PXP"));
        assert!(!as_text.contains("GitHub"), "not even the issuer is in the clear");
        assert!(as_text.starts_with("FIGYAUTH1"));
    }

    /// Two backups of the same vault with the same passphrase must not be the
    /// same bytes — otherwise the salt or the nonce is not being drawn fresh,
    /// and identical files would say to anybody holding both that nothing
    /// changed between them.
    #[test]
    fn two_backups_of_one_vault_are_different_files() {
        let connection = vault();
        add(&connection, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        let backup = gather(&connection, None).unwrap();

        let first = seal(&backup, PASS).unwrap();
        let second = seal(&backup, PASS).unwrap();
        assert_ne!(first, second);
        assert!(open(&first, PASS).is_ok() && open(&second, PASS).is_ok());
    }

    #[test]
    fn a_short_passphrase_is_refused_with_the_reason() {
        let connection = vault();
        add(&connection, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        let message = match seal(&gather(&connection, None).unwrap(), "hunter2") {
            Err(message) => message,
            Ok(_) => panic!("expected a short passphrase to be refused"),
        };
        assert!(message.contains("too short"), "{message}");
    }

    #[test]
    fn a_file_that_is_not_a_backup_says_so() {
        assert!(open(b"nothing like a backup at all, really", PASS).is_err());
        assert!(open(&[], PASS).is_err());
    }

    #[test]
    fn one_collection_can_be_exported_on_its_own() {
        let connection = vault();
        let other = collection(&connection, "Acme", "", "#fbbf24");
        add(&connection, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        add(&connection, &other, "AWS", "KRSXG5CTMVRXEZLU");

        let only = gather(&connection, Some(&other)).unwrap();
        assert_eq!(only.collections.len(), 1);
        assert_eq!(only.collections[0].name, "Acme");
        assert_eq!(only.collections[0].entries[0].issuer, "AWS");
    }

    #[test]
    fn restoring_into_an_empty_vault_brings_everything_back() {
        let source = vault();
        let acme = collection(&source, "Acme", "The one", "#fbbf24");
        add(&source, &acme, "GitHub", "JBSWY3DPEHPK3PXP");
        add(&source, &acme, "AWS", "KRSXG5CTMVRXEZLU");
        let backup = gather(&source, None).unwrap();

        let mut target = vault();
        let done = restore(&mut target, &backup).unwrap();
        assert_eq!(done.added, 2);
        assert_eq!(done.already_here, 0);
        assert_eq!(done.collections_added, 1, "Personal already exists by name");

        let collections = queries::collections(&target).unwrap();
        let restored = collections.iter().find(|c| c.name == "Acme").unwrap();
        assert_eq!(restored.description, "The one");
        assert_eq!(in_collection(&target, &restored.id).len(), 2);
    }

    /// The case this will actually be used in: a restore onto a vault that has
    /// been used since the backup was taken.
    #[test]
    fn restoring_twice_adds_nothing_the_second_time() {
        let source = vault();
        add(&source, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        let backup = gather(&source, None).unwrap();

        let mut target = vault();
        assert_eq!(restore(&mut target, &backup).unwrap().added, 1);

        let second = restore(&mut target, &backup).unwrap();
        assert_eq!(second.added, 0);
        assert_eq!(second.already_here, 1);
        assert_eq!(
            queries::accounts(&target, false).unwrap().len(),
            1,
            "the account is not doubled"
        );
    }

    /// An account renamed since the backup was taken is the same account.
    /// Restoring must neither rename it back — that is a change nobody asked
    /// for — nor add a second copy, which the vault's unique index would
    /// refuse anyway, taking the whole restore down with it.
    #[test]
    fn an_account_renamed_since_the_backup_keeps_its_new_name() {
        let source = vault();
        let id = add(&source, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        queries::update_account(&source, &id, "GitHub", "old@acme.test", "", None, false).unwrap();
        let backup = gather(&source, None).unwrap();

        let mut target = vault();
        restore(&mut target, &backup).unwrap();
        let here = queries::accounts(&target, false).unwrap();
        let restored = &here[0];
        queries::update_account(
            &target,
            &restored.id,
            "GitHub",
            "new@acme.test",
            "renamed since",
            None,
            true,
        )
        .unwrap();

        let second = restore(&mut target, &backup).unwrap();
        assert_eq!(second.added, 0);
        assert_eq!(second.already_here, 1);

        let after = queries::accounts(&target, false).unwrap();
        assert_eq!(after.len(), 1, "not doubled");
        assert_eq!(after[0].label, "new@acme.test", "and not renamed back");
        assert!(after[0].pinned);
    }

    #[test]
    fn a_collection_restores_into_the_one_that_shares_its_name() {
        let source = vault();
        let acme = collection(&source, "Acme", "", "#fbbf24");
        add(&source, &acme, "GitHub", "JBSWY3DPEHPK3PXP");
        let backup = gather(&source, None).unwrap();

        let mut target = vault();
        let here = collection(&target, "acme", "mine", "#60a5fa");
        let done = restore(&mut target, &backup).unwrap();

        assert_eq!(done.collections_added, 0, "matched by name, case ignored");
        assert_eq!(in_collection(&target, &here).len(), 1);
        let kept = queries::collections(&target)
            .unwrap()
            .into_iter()
            .find(|c| c.id == here)
            .unwrap();
        assert_eq!(kept.description, "mine", "the local one keeps its own details");
        assert_eq!(kept.accent.as_deref(), Some("#60a5fa"));
    }

    #[test]
    fn a_plain_export_is_links_one_per_line() {
        let connection = vault();
        add(&connection, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");
        add(&connection, schema::DEFAULT_COLLECTION, "AWS", "KRSXG5CTMVRXEZLU");

        let text = plain(&connection, None).unwrap();
        let lines: Vec<_> = text.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(lines.iter().all(|line| line.starts_with("otpauth://totp/")));

        // And it reads back in, which is the only thing that makes it an
        // export rather than a wall of text.
        let back = crate::vault::import::read(&text).unwrap();
        assert_eq!(back.entries.len(), 2);
    }

    #[test]
    fn a_qr_code_is_an_svg_of_the_account() {
        let connection = vault();
        let id = add(&connection, schema::DEFAULT_COLLECTION, "GitHub", "JBSWY3DPEHPK3PXP");

        let svg = qr(&connection, &id).unwrap();
        assert!(svg.starts_with("<?xml") || svg.starts_with("<svg"), "{}", &svg[..40]);
        assert!(
            !svg.contains("JBSWY3DPEHPK3PXP"),
            "the secret is in the squares, not in the markup"
        );
    }

    /// A vault with a collection but no accounts in it still exports: the
    /// collection and its name are worth keeping, and a restore that brings
    /// back an empty client is not a failed restore.
    #[test]
    fn an_empty_collection_still_travels() {
        let source = vault();
        collection(&source, "Acme", "no accounts yet", "#fbbf24");

        let backup = gather(&source, None).unwrap();
        let mut target = vault();
        let done = restore(&mut target, &backup).unwrap();

        assert_eq!(done.added, 0);
        assert_eq!(done.collections_added, 1);
        assert!(queries::collections(&target)
            .unwrap()
            .iter()
            .any(|c| c.name == "Acme"));
    }
}
