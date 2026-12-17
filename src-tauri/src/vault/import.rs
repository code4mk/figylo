//! Reading what other authenticators export.
//!
//! Everything here normalises to [`uri::Parsed`], which is the one shape the
//! rest of the vault understands. Four formats, and the list is not ambitious:
//! it is what people actually have when they arrive.
//!
//! | From | What they hand you |
//! |---|---|
//! | Any QR code | one `otpauth://` link, or a file of them, one per line |
//! | Google Authenticator | `otpauth-migration://offline?data=…`, base64 protobuf |
//! | Aegis | its plain JSON export |
//! | 2FAS | its JSON backup |
//! | Bitwarden | its JSON export, where the TOTP hides in a login item |
//!
//! **The format is sniffed, not chosen.** A person exporting from Aegis knows
//! they used Aegis; making them say so in a dropdown is asking them to do the
//! parser's job. [`read`] tries each in turn and reports what it found.
//!
//! No error here quotes what it was given. An import that fails is a file full
//! of secrets, and the message about it goes in a log.

use serde_json::Value;

use super::model::{Algorithm, Kind};
use super::otp;
use super::uri::{self, Parsed};
use super::VaultResult;

/// What one file turned into.
pub struct Import {
    pub entries: Vec<Parsed>,
    /// How many lines or records could not be read. A count rather than the
    /// text, which would be the secrets this failed to parse.
    pub skipped: usize,
    /// Which parser answered, for the collection name the UI offers.
    pub source: &'static str,
}

/// Reads whatever this is.
///
/// Tries the formats in order of how distinctive they are, so a file that
/// could be two things is read as the one that says so explicitly.
pub fn read(text: &str) -> VaultResult<Import> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err("There is nothing to import.".into());
    }

    if trimmed.starts_with("otpauth-migration://") {
        return migration(trimmed);
    }
    if trimmed.starts_with('{') || trimmed.starts_with('[') {
        return json(trimmed);
    }
    uris(trimmed)
}

/// One `otpauth://` link, or a file of them.
fn uris(text: &str) -> VaultResult<Import> {
    let mut entries = Vec::new();
    let mut skipped = 0;

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        match uri::parse(line) {
            Ok(parsed) => entries.push(parsed),
            Err(_) => skipped += 1,
        }
    }

    if entries.is_empty() {
        return Err("No accounts could be read from this. It should be an otpauth:// link, or an export from another authenticator.".into());
    }
    Ok(Import {
        entries,
        skipped,
        source: "Imported",
    })
}

// ─── Google Authenticator ────────────────────────────────────────────────────

/// `otpauth-migration://offline?data=<base64 protobuf>`.
///
/// Google's export QR. The payload is a protobuf with four fields that matter,
/// and it is decoded by hand below rather than by adding `prost` and a build
/// step: it is one message, five scalar types, and sixty lines that can be
/// tested against payloads a real phone produced.
///
/// One QR holds about ten accounts, so a person with thirty has three of them
/// and pastes each in turn. The batch fields exist to say so — this reads them
/// and ignores them, because an import that refuses batch 2 of 3 until it has
/// seen batch 1 helps nobody.
fn migration(text: &str) -> VaultResult<Import> {
    let data = text
        .split_once("data=")
        .map(|(_, rest)| rest.split('&').next().unwrap_or(rest))
        .ok_or("This migration link carries no data.")?;

    let bytes = base64(&percent_decode(data))?;
    let mut entries = Vec::new();
    let mut skipped = 0;

    for record in fields(&bytes) {
        // Field 1, repeated: one account each.
        if record.number != 1 {
            continue;
        }
        let Payload::Bytes(body) = record.payload else {
            continue;
        };
        match account(body) {
            Some(parsed) => entries.push(parsed),
            None => skipped += 1,
        }
    }

    if entries.is_empty() {
        return Err("No accounts could be read from this migration link. Make sure the whole link was copied.".into());
    }
    Ok(Import {
        entries,
        skipped,
        source: "Google Authenticator",
    })
}

/// One `OtpParameters` message.
fn account(body: &[u8]) -> Option<Parsed> {
    let mut secret: Option<Vec<u8>> = None;
    let mut name = String::new();
    let mut issuer = String::new();
    let mut algorithm = Algorithm::Sha1;
    let mut digits = 6u8;
    let mut kind = Kind::Totp;
    let mut counter = 0i64;

    for field in fields(body) {
        match (field.number, field.payload) {
            (1, Payload::Bytes(value)) => secret = Some(value.to_vec()),
            (2, Payload::Bytes(value)) => name = String::from_utf8_lossy(value).into_owned(),
            (3, Payload::Bytes(value)) => issuer = String::from_utf8_lossy(value).into_owned(),
            // The enums are Google's own numbering, not ours, and 0 means
            // "unspecified" — which every reader treats as the default.
            (4, Payload::Varint(value)) => {
                algorithm = match value {
                    2 => Algorithm::Sha256,
                    3 => Algorithm::Sha512,
                    // 4 is MD5, which no issuer uses and we do not generate.
                    4 => return None,
                    _ => Algorithm::Sha1,
                }
            }
            (5, Payload::Varint(value)) => digits = if value == 2 { 8 } else { 6 },
            (6, Payload::Varint(value)) => kind = if value == 1 { Kind::Hotp } else { Kind::Totp },
            (7, Payload::Varint(value)) => counter = value as i64,
            _ => {}
        }
    }

    let secret = otp::encode(&secret?);
    if secret.is_empty() {
        return None;
    }

    // Google writes `Issuer:account` into the name as well, exactly as the URI
    // format does, and the same rule applies: the explicit field wins.
    let label = match name.split_once(':') {
        Some((prefix, rest)) if issuer.is_empty() || prefix.trim() == issuer => {
            rest.trim().to_string()
        }
        _ => name.trim().to_string(),
    };

    Some(Parsed {
        kind,
        issuer: issuer.trim().to_string(),
        label,
        secret,
        algorithm,
        digits,
        period: 30,
        counter,
    })
}

// ─── Protobuf, by hand ───────────────────────────────────────────────────────

enum Payload<'a> {
    Varint(u64),
    Bytes(&'a [u8]),
}

struct Field<'a> {
    number: u32,
    payload: Payload<'a>,
}

/// Walks a protobuf message, yielding the fields it understands.
///
/// Stops at the first byte it cannot make sense of rather than guessing:
/// half a payload read as accounts would be accounts with wrong secrets,
/// which is worse than an import that says it found nothing.
fn fields(bytes: &[u8]) -> Vec<Field<'_>> {
    let mut found = Vec::new();
    let mut at = 0usize;

    while at < bytes.len() {
        let Some((tag, next)) = varint(bytes, at) else {
            break;
        };
        at = next;
        let number = (tag >> 3) as u32;

        match tag & 0b111 {
            0 => {
                let Some((value, next)) = varint(bytes, at) else {
                    break;
                };
                at = next;
                found.push(Field {
                    number,
                    payload: Payload::Varint(value),
                });
            }
            2 => {
                let Some((length, next)) = varint(bytes, at) else {
                    break;
                };
                let start = next;
                let Some(end) = start.checked_add(length as usize) else {
                    break;
                };
                if end > bytes.len() {
                    break;
                }
                at = end;
                found.push(Field {
                    number,
                    payload: Payload::Bytes(&bytes[start..end]),
                });
            }
            // 64-bit and 32-bit fields: skipped, because nothing in this
            // message uses one, and a reader that stops at an unknown wire
            // type would break on the next field Google adds.
            1 => at += 8,
            5 => at += 4,
            _ => break,
        }
    }

    found
}

/// A base-128 varint, and where it ended.
fn varint(bytes: &[u8], mut at: usize) -> Option<(u64, usize)> {
    let mut value = 0u64;
    let mut shift = 0u32;

    loop {
        let byte = *bytes.get(at)?;
        at += 1;
        // Ten groups of seven bits is the most a u64 holds; more than that is
        // a malformed payload, not a very large number.
        if shift > 63 {
            return None;
        }
        value |= ((byte & 0x7f) as u64) << shift;
        if byte & 0x80 == 0 {
            return Some((value, at));
        }
        shift += 7;
    }
}

/// Base64, standard and URL alphabets, padded or not — the migration payload
/// arrives percent-encoded inside a URI and people paste it in every state.
fn base64(text: &str) -> VaultResult<Vec<u8>> {
    let cleaned: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    let mut bytes = Vec::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;

    for character in cleaned.chars() {
        let value = match character {
            'A'..='Z' => character as u32 - 'A' as u32,
            'a'..='z' => character as u32 - 'a' as u32 + 26,
            '0'..='9' => character as u32 - '0' as u32 + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            '=' => continue,
            _ => return Err("This migration link is not valid base64.".into()),
        };
        buffer = (buffer << 6) | value;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            bytes.push((buffer >> bits) as u8);
        }
    }

    if bytes.is_empty() {
        return Err("This migration link carries no data.".into());
    }
    Ok(bytes)
}

/// Enough percent-decoding for a base64 payload inside a query string.
fn percent_decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut at = 0;

    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let Ok(byte) = u8::from_str_radix(&text[at + 1..at + 3], 16) {
                out.push(byte as char);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at] as char);
        at += 1;
    }
    out
}

// ─── JSON exports ────────────────────────────────────────────────────────────

/// Aegis, 2FAS or Bitwarden, told apart by the key they hang everything off.
fn json(text: &str) -> VaultResult<Import> {
    let value: Value = serde_json::from_str(text)
        .map_err(|_| "This file is not valid JSON.".to_string())?;

    // Matched on `db` alone rather than on `db.entries`: an encrypted Aegis
    // export has `db` as a string, and it has to reach `aegis` to be told
    // apart from a file we simply do not know.
    if value.get("db").is_some() {
        return aegis(&value);
    }
    if value.get("services").is_some() {
        return twofas(&value);
    }
    if value.get("items").is_some() {
        return bitwarden(&value);
    }
    Err("This JSON is not an export this build recognises. Aegis, 2FAS and Bitwarden are the ones it reads.".into())
}

fn string(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn number(value: &Value, key: &str) -> Option<u64> {
    value.get(key).and_then(Value::as_u64)
}

/// Aegis's plain export. An encrypted one has `db` as a string rather than an
/// object, and is refused with a sentence saying what to do about it.
fn aegis(value: &Value) -> VaultResult<Import> {
    let db = value.get("db").expect("checked by the caller");
    if db.is_string() {
        return Err("This Aegis export is encrypted. Export it again with encryption turned off, import it here, then delete the file.".into());
    }

    let records = db
        .get("entries")
        .and_then(Value::as_array)
        .ok_or("This Aegis export has no entries in it.")?;

    let mut entries = Vec::new();
    let mut skipped = 0;

    for record in records {
        let info = record.get("info").unwrap_or(&Value::Null);
        let secret = string(info, "secret");
        if secret.is_empty() || otp::decode(&secret).is_err() {
            skipped += 1;
            continue;
        }

        let kind = Kind::parse(&string(record, "type")).unwrap_or(Kind::Totp);
        entries.push(Parsed {
            kind,
            issuer: string(record, "issuer"),
            label: string(record, "name"),
            secret: otp::canonical(&secret),
            algorithm: Algorithm::parse(&string(info, "algo")).unwrap_or_default(),
            digits: number(info, "digits").unwrap_or(6) as u8,
            period: number(info, "period").unwrap_or(30) as u32,
            counter: number(info, "counter").unwrap_or(0) as i64,
        });
    }

    done(entries, skipped, "Aegis")
}

/// 2FAS. Every service carries a parsed `otp` block and the secret beside it.
fn twofas(value: &Value) -> VaultResult<Import> {
    let records = value
        .get("services")
        .and_then(Value::as_array)
        .ok_or("This 2FAS backup has no services in it.")?;

    let mut entries = Vec::new();
    let mut skipped = 0;

    for record in records {
        let secret = string(record, "secret");
        if secret.is_empty() || otp::decode(&secret).is_err() {
            skipped += 1;
            continue;
        }

        let otp_block = record.get("otp").unwrap_or(&Value::Null);
        let issuer = {
            let named = string(otp_block, "issuer");
            if named.is_empty() {
                string(record, "name")
            } else {
                named
            }
        };

        entries.push(Parsed {
            kind: Kind::parse(&string(otp_block, "tokenType")).unwrap_or(Kind::Totp),
            issuer,
            label: string(otp_block, "account"),
            secret: otp::canonical(&secret),
            algorithm: Algorithm::parse(&string(otp_block, "algorithm")).unwrap_or_default(),
            digits: number(otp_block, "digits").unwrap_or(6) as u8,
            period: number(otp_block, "period").unwrap_or(30) as u32,
            counter: number(otp_block, "counter").unwrap_or(0) as i64,
        });
    }

    done(entries, skipped, "2FAS")
}

/// Bitwarden. The factor is one field on a login item, and most items have
/// none — a vault of two hundred passwords with six second factors in it is
/// the ordinary case, so items without one are not "skipped", they are simply
/// not accounts.
fn bitwarden(value: &Value) -> VaultResult<Import> {
    let records = value
        .get("items")
        .and_then(Value::as_array)
        .ok_or("This Bitwarden export has no items in it.")?;

    let mut entries = Vec::new();
    let mut skipped = 0;

    for record in records {
        let login = record.get("login").unwrap_or(&Value::Null);
        let totp = string(login, "totp");
        if totp.is_empty() {
            continue;
        }

        // It is either a whole otpauth:// link or a bare secret, depending on
        // what was pasted into Bitwarden in the first place.
        if let Ok(parsed) = uri::parse(&totp) {
            entries.push(parsed);
            continue;
        }
        if otp::decode(&totp).is_err() {
            skipped += 1;
            continue;
        }

        entries.push(Parsed {
            kind: Kind::Totp,
            issuer: string(record, "name"),
            label: string(login, "username"),
            secret: otp::canonical(&totp),
            algorithm: Algorithm::Sha1,
            digits: 6,
            period: 30,
            counter: 0,
        });
    }

    done(entries, skipped, "Bitwarden")
}

fn done(entries: Vec<Parsed>, skipped: usize, source: &'static str) -> VaultResult<Import> {
    if entries.is_empty() {
        return Err(format!(
            "No accounts could be read from this {source} export."
        ));
    }
    Ok(Import {
        entries,
        skipped,
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `unwrap_err` would need `Debug` on `Import`, and a type holding secrets
    /// deriving `Debug` is one `dbg!` away from a secret in a log.
    fn failure(text: &str) -> String {
        match read(text) {
            Err(message) => message,
            Ok(found) => panic!("expected a refusal, got {} accounts", found.entries.len()),
        }
    }

    /// A payload built the way Google builds one, so the decoder is tested
    /// against the wire format rather than against itself.
    fn migration_payload(accounts: &[(&[u8], &str, &str, u64, u64, u64)]) -> String {
        fn varint(value: u64, out: &mut Vec<u8>) {
            let mut value = value;
            loop {
                let mut byte = (value & 0x7f) as u8;
                value >>= 7;
                if value != 0 {
                    byte |= 0x80;
                }
                out.push(byte);
                if value == 0 {
                    break;
                }
            }
        }
        fn bytes(number: u32, value: &[u8], out: &mut Vec<u8>) {
            varint(((number as u64) << 3) | 2, out);
            varint(value.len() as u64, out);
            out.extend_from_slice(value);
        }
        fn scalar(number: u32, value: u64, out: &mut Vec<u8>) {
            varint((number as u64) << 3, out);
            varint(value, out);
        }

        let mut message = Vec::new();
        for (secret, name, issuer, algorithm, digits, kind) in accounts {
            let mut record = Vec::new();
            bytes(1, secret, &mut record);
            bytes(2, name.as_bytes(), &mut record);
            bytes(3, issuer.as_bytes(), &mut record);
            scalar(4, *algorithm, &mut record);
            scalar(5, *digits, &mut record);
            scalar(6, *kind, &mut record);
            bytes(1, &record, &mut message);
        }
        // version, batch_size, batch_index — read and ignored, and present
        // here so the decoder is seen stepping over them.
        scalar(2, 1, &mut message);
        scalar(3, 1, &mut message);
        scalar(4, 0, &mut message);

        const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut encoded = String::new();
        for chunk in message.chunks(3) {
            let b = [chunk[0], *chunk.get(1).unwrap_or(&0), *chunk.get(2).unwrap_or(&0)];
            let n = ((b[0] as u32) << 16) | ((b[1] as u32) << 8) | b[2] as u32;
            for i in 0..4 {
                if i <= chunk.len() {
                    encoded.push(ALPHABET[((n >> (18 - i * 6)) & 0x3f) as usize] as char);
                } else {
                    encoded.push('=');
                }
            }
        }
        format!("otpauth-migration://offline?data={encoded}")
    }

    #[test]
    fn a_google_export_reads() {
        // "12345678901234567890" is the RFC's own secret, so the entry this
        // produces can be checked against a known code elsewhere.
        let link = migration_payload(&[(
            b"12345678901234567890",
            "GitHub:ops@acme.test",
            "GitHub",
            1,
            1,
            2,
        )]);

        let found = read(&link).unwrap();
        assert_eq!(found.source, "Google Authenticator");
        assert_eq!(found.entries.len(), 1);
        assert_eq!(found.skipped, 0);

        let entry = &found.entries[0];
        assert_eq!(entry.issuer, "GitHub");
        assert_eq!(entry.label, "ops@acme.test", "the issuer prefix comes off");
        assert_eq!(entry.secret, "GEZDGNBVGY3TQOJQGEZDGNBVGY3TQOJQ");
        assert_eq!(entry.kind, Kind::Totp);
        assert_eq!(entry.digits, 6);
    }

    #[test]
    fn a_google_export_carries_its_settings() {
        let link = migration_payload(&[(
            b"12345678901234567890",
            "Bank",
            "Bank",
            3, // SHA-512
            2, // eight digits
            1, // counter-based
        )]);

        let entry = &read(&link).unwrap().entries[0];
        assert_eq!(entry.algorithm, Algorithm::Sha512);
        assert_eq!(entry.digits, 8);
        assert_eq!(entry.kind, Kind::Hotp);
    }

    #[test]
    fn several_accounts_come_out_of_one_link() {
        let link = migration_payload(&[
            (b"12345678901234567890", "one@acme.test", "Acme", 1, 1, 2),
            (b"09876543210987654321", "two@acme.test", "Acme", 1, 1, 2),
        ]);
        assert_eq!(read(&link).unwrap().entries.len(), 2);
    }

    #[test]
    fn a_truncated_migration_link_is_refused_rather_than_half_read() {
        let link = migration_payload(&[(b"12345678901234567890", "a", "A", 1, 1, 2)]);
        let half = &link[..link.len() / 2];
        failure(half);
    }

    #[test]
    fn a_file_of_links_reads_line_by_line() {
        let text = "\
# exported 2026-12-16
otpauth://totp/Acme:ops@acme.test?secret=JBSWY3DPEHPK3PXP&issuer=Acme

otpauth://totp/Acme:aws@acme.test?secret=KRSXG5CTMVRXEZLU&issuer=Acme
this line is not a link
";
        let found = read(text).unwrap();
        assert_eq!(found.entries.len(), 2);
        assert_eq!(found.skipped, 1, "the junk line is counted, not quoted");
    }

    #[test]
    fn one_pasted_link_is_an_import_of_one() {
        let found = read("otpauth://totp/ops@acme.test?secret=JBSWY3DPEHPK3PXP").unwrap();
        assert_eq!(found.entries.len(), 1);
    }

    #[test]
    fn an_aegis_export_reads() {
        let text = r#"{
          "version": 1,
          "db": { "version": 3, "entries": [
            { "type": "totp", "name": "ops@acme.test", "issuer": "GitHub",
              "info": { "secret": "JBSWY3DPEHPK3PXP", "algo": "SHA1", "digits": 6, "period": 30 } },
            { "type": "hotp", "name": "token", "issuer": "Bank",
              "info": { "secret": "KRSXG5CTMVRXEZLU", "algo": "SHA256", "digits": 8, "counter": 12 } },
            { "type": "totp", "name": "broken", "issuer": "X",
              "info": { "secret": "not base32!" } }
          ] }
        }"#;

        let found = read(text).unwrap();
        assert_eq!(found.source, "Aegis");
        assert_eq!(found.entries.len(), 2);
        assert_eq!(found.skipped, 1);
        assert_eq!(found.entries[0].issuer, "GitHub");
        assert_eq!(found.entries[1].kind, Kind::Hotp);
        assert_eq!(found.entries[1].algorithm, Algorithm::Sha256);
        assert_eq!(found.entries[1].counter, 12);
    }

    /// The commonest way an Aegis import goes wrong, and the one case where
    /// the fix is something the person has to do in the other app.
    #[test]
    fn an_encrypted_aegis_export_says_what_to_do_about_it() {
        let text = r#"{ "version": 1, "header": {}, "db": "x7Hs...base64..." }"#;
        let message = failure(text);
        assert!(message.contains("encryption turned off"), "{message}");
    }

    #[test]
    fn a_2fas_backup_reads() {
        let text = r#"{
          "services": [
            { "name": "GitHub", "secret": "JBSWY3DPEHPK3PXP",
              "otp": { "account": "ops@acme.test", "issuer": "GitHub",
                       "digits": 6, "period": 30, "algorithm": "SHA1", "tokenType": "TOTP" } },
            { "name": "No secret", "secret": "", "otp": {} }
          ]
        }"#;

        let found = read(text).unwrap();
        assert_eq!(found.source, "2FAS");
        assert_eq!(found.entries.len(), 1);
        assert_eq!(found.skipped, 1);
        assert_eq!(found.entries[0].label, "ops@acme.test");
    }

    /// 2FAS leaves the issuer blank more often than not; the service's name is
    /// the only thing that identifies it then.
    #[test]
    fn a_2fas_service_without_an_issuer_keeps_its_name() {
        let text = r#"{ "services": [
          { "name": "Acme Corp", "secret": "JBSWY3DPEHPK3PXP", "otp": { "account": "ops" } }
        ] }"#;
        assert_eq!(read(text).unwrap().entries[0].issuer, "Acme Corp");
    }

    #[test]
    fn a_bitwarden_export_reads_both_shapes() {
        let text = r#"{
          "items": [
            { "name": "No factor", "login": { "username": "a@b.test" } },
            { "name": "A link", "login": { "username": "ops@acme.test",
              "totp": "otpauth://totp/GitHub:ops@acme.test?secret=JBSWY3DPEHPK3PXP&issuer=GitHub" } },
            { "name": "Bare secret", "login": { "username": "aws@acme.test",
              "totp": "KRSXG5CTMVRXEZLU" } }
          ]
        }"#;

        let found = read(text).unwrap();
        assert_eq!(found.source, "Bitwarden");
        assert_eq!(found.entries.len(), 2);
        assert_eq!(
            found.skipped, 0,
            "an item with no second factor is not a failure"
        );
        assert_eq!(found.entries[0].issuer, "GitHub");
        assert_eq!(found.entries[1].issuer, "Bare secret");
        assert_eq!(found.entries[1].label, "aws@acme.test");
    }

    #[test]
    fn what_cannot_be_read_says_so_without_quoting_itself() {
        const SECRET: &str = "JBSWY3DPEHPK3PXP";
        let refusals = [
            failure(""),
            failure("   "),
            failure(&format!("this is not a link, {SECRET}")),
            failure(&format!("{{\"nothing\": \"{SECRET}\"}}")),
            failure("{ not json at all"),
            failure(&format!("otpauth-migration://offline?data=!!{SECRET}")),
        ];

        for refusal in refusals {
            assert!(!refusal.contains(SECRET), "{refusal}");
            assert!(!refusal.contains("JBSW"), "{refusal}");
        }
    }

    /// A varint longer than a u64 can hold is a malformed payload, not a very
    /// large number — and must not loop or wrap.
    #[test]
    fn a_runaway_varint_stops() {
        let bytes = vec![0xff; 32];
        assert_eq!(varint(&bytes, 0), None);
    }
}
