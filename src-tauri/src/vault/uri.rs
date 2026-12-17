//! `otpauth://` — the format behind every QR code an issuer shows you.
//!
//! Never standardised; what exists is Google's wiki page from 2011 and
//! fifteen years of everybody copying it, so this parser is written to be
//! generous about what it accepts and exact about what it emits. A URI that
//! some site generated slightly wrong is not a reason to make somebody type
//! their secret by hand.
//!
//! The shape:
//!
//! ```text
//! otpauth://totp/GitHub:ops@acme.test?secret=JBSW…&issuer=GitHub&digits=6
//!           ^kind ^──── label ─────^  ^──────── parameters ────────^
//! ```
//!
//! # The issuer is in the URI twice
//!
//! Historically it is a prefix on the label, `Issuer:account`; later it became
//! a parameter as well, and both are still emitted by live sites. They
//! disagree more often than anyone would like. The parameter wins here —
//! it is the one that cannot be confused by a label with a colon in it, which
//! is the other thing that happens, because plenty of accounts are named with
//! one.

use super::model::{Algorithm, Kind};
use super::otp;
use super::VaultResult;

/// An `otpauth://` URI, taken apart. Everything an entry needs and nothing it
/// does not: no id, no collection, no rank — those belong to the vault, not
/// to the thing somebody pasted.
#[derive(Clone, PartialEq, Eq)]
pub struct Parsed {
    pub kind: Kind,
    pub issuer: String,
    pub label: String,
    /// Canonical base32, already checked to decode.
    pub secret: String,
    pub algorithm: Algorithm,
    pub digits: u8,
    pub period: u32,
    pub counter: i64,
}

const SCHEME: &str = "otpauth://";

/// Reads a URI, or says what is wrong with it in a sentence somebody can act
/// on.
///
/// **No error message quotes the URI**: it carries the secret, and an error
/// is a thing that gets logged, screenshotted and pasted into a bug report.
/// Written out by hand so that `{:?}` cannot print a secret.
///
/// A derive here would put every secret one `dbg!`, one `unwrap` on a
/// `Result<Parsed, _>` and one `assert_eq!` failure away from a terminal
/// someone is screen-sharing. The secret's length is worth keeping — it is
/// what you want when an import looks wrong — and its value never is.
impl std::fmt::Debug for Parsed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Parsed")
            .field("kind", &self.kind)
            .field("issuer", &self.issuer)
            .field("label", &self.label)
            .field("secret", &format_args!("<{} chars>", self.secret.len()))
            .field("algorithm", &self.algorithm)
            .field("digits", &self.digits)
            .field("period", &self.period)
            .field("counter", &self.counter)
            .finish()
    }
}

pub fn parse(uri: &str) -> VaultResult<Parsed> {
    let trimmed = uri.trim();
    let rest = strip_scheme(trimmed).ok_or("This is not an otpauth:// link.")?;

    let (kind_text, rest) = rest.split_once('/').unwrap_or((rest, ""));
    let kind = Kind::parse(kind_text)
        .ok_or("This link is neither a totp nor a hotp one, so there is nothing to generate.")?;

    let (label_part, query) = rest.split_once('?').unwrap_or((rest, ""));
    let parameters = query_pairs(query);

    let secret = parameters
        .iter()
        .find(|(key, _)| key == "secret")
        .map(|(_, value)| value.clone())
        .ok_or("This link carries no secret, so it cannot generate codes.")?;
    // Decoded and thrown away: this is the check that a secret which cannot
    // work is refused at the door rather than at the moment somebody needs it.
    otp::decode(&secret)?;

    let (label_issuer, label) = split_label(&percent_decode(label_part));
    let issuer = parameters
        .iter()
        .find(|(key, _)| key == "issuer")
        .map(|(_, value)| value.clone())
        .filter(|value| !value.is_empty())
        .unwrap_or(label_issuer);

    let number = |name: &str| -> Option<u64> {
        parameters
            .iter()
            .find(|(key, _)| key == name)
            .and_then(|(_, value)| value.parse().ok())
    };

    let digits = number("digits").unwrap_or(6);
    if !(1..=10).contains(&digits) {
        return Err(format!("This link asks for {digits}-digit codes, which is not a length any authenticator produces."));
    }

    let period = number("period").unwrap_or(30);
    if period == 0 {
        return Err("This link asks for a period of zero seconds.".into());
    }

    Ok(Parsed {
        kind,
        issuer,
        label,
        secret: otp::canonical(&secret),
        algorithm: parameters
            .iter()
            .find(|(key, _)| key == "algorithm")
            .and_then(|(_, value)| Algorithm::parse(value))
            .unwrap_or_default(),
        digits: digits as u8,
        period: period as u32,
        counter: number("counter").unwrap_or(0) as i64,
    })
}

/// Writes one back out, for an export or a QR code.
///
/// Emits the issuer in **both** places — the label prefix and the parameter —
/// because readers in the wild are split on which they honour, and an export
/// that only one of them understands is an export that loses the issuer.
pub fn format(entry: &Parsed) -> String {
    let label = if entry.issuer.is_empty() {
        percent_encode(&entry.label)
    } else {
        format!(
            "{}:{}",
            percent_encode(&entry.issuer),
            percent_encode(&entry.label)
        )
    };

    let mut uri = format!(
        "{SCHEME}{}/{label}?secret={}",
        entry.kind.as_str(),
        entry.secret
    );

    if !entry.issuer.is_empty() {
        uri.push_str(&format!("&issuer={}", percent_encode(&entry.issuer)));
    }
    // Only what differs from the defaults every reader assumes. A URI full of
    // `algorithm=SHA1&digits=6&period=30` is longer to scan as a QR code and
    // says nothing.
    if entry.algorithm != Algorithm::default() {
        uri.push_str(&format!("&algorithm={}", entry.algorithm.as_str()));
    }
    if entry.digits != 6 {
        uri.push_str(&format!("&digits={}", entry.digits));
    }
    match entry.kind {
        Kind::Totp if entry.period != 30 => {
            uri.push_str(&format!("&period={}", entry.period));
        }
        Kind::Hotp => uri.push_str(&format!("&counter={}", entry.counter)),
        _ => {}
    }

    uri
}

/// Case-insensitively, because `OTPAUTH://` happens.
fn strip_scheme(uri: &str) -> Option<&str> {
    uri.get(..SCHEME.len())
        .filter(|prefix| prefix.eq_ignore_ascii_case(SCHEME))
        .map(|_| &uri[SCHEME.len()..])
}

/// `Issuer:account` → `("Issuer", "account")`, and a bare label is all label.
///
/// Splits at the *first* colon only. `GitHub:ops:test@acme.test` is GitHub's
/// account named `ops:test@acme.test`, not an account called `test@acme.test`
/// at an issuer called `GitHub:ops`.
fn split_label(label: &str) -> (String, String) {
    match label.split_once(':') {
        Some((issuer, account)) => (issuer.trim().to_string(), account.trim().to_string()),
        None => (String::new(), label.trim().to_string()),
    }
}

fn query_pairs(query: &str) -> Vec<(String, String)> {
    query
        .split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
            (
                key.trim().to_ascii_lowercase(),
                percent_decode(value.trim()),
            )
        })
        .collect()
}

/// Enough of percent-decoding for what URIs actually carry: `%40` for the `@`
/// in an email address, `%20` for a space in an issuer's name.
///
/// A malformed escape is left as the literal text rather than refused — a
/// stray `%` in somebody's account name must not cost them the whole import.
fn percent_decode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut index = 0;

    while index < bytes.len() {
        match bytes[index] {
            b'%' if index + 2 < bytes.len() => {
                match u8::from_str_radix(&text[index + 1..index + 3], 16) {
                    Ok(byte) => {
                        out.push(byte as char);
                        index += 3;
                    }
                    Err(_) => {
                        out.push('%');
                        index += 1;
                    }
                }
            }
            b'+' => {
                out.push(' ');
                index += 1;
            }
            byte => {
                // Pushing by byte would split a multi-byte character; a label
                // in Bangla or Japanese is ordinary.
                let character = text[index..].chars().next().unwrap_or(byte as char);
                out.push(character);
                index += character.len_utf8();
            }
        }
    }

    out
}

/// The inverse, escaping only what would change the URI's meaning.
fn percent_encode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            ':' | '/' | '?' | '#' | '&' | '=' | '%' | '+' => {
                let mut buffer = [0u8; 4];
                for byte in character.encode_utf8(&mut buffer).as_bytes() {
                    out.push_str(&std::format!("%{byte:02X}"));
                }
            }
            ' ' => out.push_str("%20"),
            _ => out.push(character),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printing_a_parsed_entry_does_not_print_its_secret() {
        let parsed = parse("otpauth://totp/Acme:ops@acme.test?secret=JBSWY3DPEHPK3PXP").unwrap();
        let printed = format!("{parsed:?}");
        assert!(!printed.contains("JBSWY3DPEHPK3PXP"), "{printed}");
        assert!(printed.contains("<16 chars>"), "{printed}");
        assert!(printed.contains("ops@acme.test"), "{printed}");
    }

    const GITHUB: &str =
        "otpauth://totp/GitHub:ops@acme.test?secret=JBSWY3DPEHPK3PXP&issuer=GitHub";

    #[test]
    fn an_ordinary_uri_reads() {
        let parsed = parse(GITHUB).unwrap();
        assert_eq!(parsed.kind, Kind::Totp);
        assert_eq!(parsed.issuer, "GitHub");
        assert_eq!(parsed.label, "ops@acme.test");
        assert_eq!(parsed.secret, "JBSWY3DPEHPK3PXP");
        assert_eq!(parsed.algorithm, Algorithm::Sha1);
        assert_eq!(parsed.digits, 6);
        assert_eq!(parsed.period, 30);
    }

    #[test]
    fn the_defaults_are_the_ones_every_reader_assumes() {
        let parsed = parse("otpauth://totp/ops@acme.test?secret=JBSWY3DPEHPK3PXP").unwrap();
        assert_eq!(parsed.algorithm, Algorithm::Sha1);
        assert_eq!(parsed.digits, 6);
        assert_eq!(parsed.period, 30);
        assert_eq!(parsed.issuer, "", "no issuer anywhere means no issuer");
    }

    #[test]
    fn the_advanced_parameters_are_read() {
        let parsed = parse(
            "otpauth://totp/Acme:ops@acme.test?secret=JBSWY3DPEHPK3PXP\
             &algorithm=SHA512&digits=8&period=60",
        )
        .unwrap();
        assert_eq!(parsed.algorithm, Algorithm::Sha512);
        assert_eq!(parsed.digits, 8);
        assert_eq!(parsed.period, 60);
    }

    /// Plenty of accounts have a colon in the name, and the label is where
    /// that lands. Splitting on the last colon, or on every one, renames
    /// somebody's account for them.
    #[test]
    fn a_label_may_contain_a_colon() {
        let parsed =
            parse("otpauth://totp/Acme:ops:prod@acme.test?secret=JBSWY3DPEHPK3PXP").unwrap();
        assert_eq!(parsed.issuer, "Acme");
        assert_eq!(parsed.label, "ops:prod@acme.test");
    }

    /// The two places the issuer lives disagree in the wild. The parameter is
    /// the one that cannot be confused by a label.
    #[test]
    fn the_issuer_parameter_wins_over_the_label_prefix() {
        let parsed = parse(
            "otpauth://totp/Stale:ops@acme.test?secret=JBSWY3DPEHPK3PXP&issuer=GitHub",
        )
        .unwrap();
        assert_eq!(parsed.issuer, "GitHub");
        assert_eq!(parsed.label, "ops@acme.test");
    }

    /// …but an empty parameter is not an answer, and the prefix is still
    /// better than nothing.
    #[test]
    fn an_empty_issuer_parameter_falls_back_to_the_label() {
        let parsed =
            parse("otpauth://totp/GitHub:ops@acme.test?secret=JBSWY3DPEHPK3PXP&issuer=").unwrap();
        assert_eq!(parsed.issuer, "GitHub");
    }

    #[test]
    fn percent_escapes_are_decoded() {
        let parsed = parse(
            "otpauth://totp/Acme%20Corp:ops%40acme.test?secret=JBSWY3DPEHPK3PXP\
             &issuer=Acme%20Corp",
        )
        .unwrap();
        assert_eq!(parsed.issuer, "Acme Corp");
        assert_eq!(parsed.label, "ops@acme.test");
    }

    /// A label in a non-Latin script is ordinary, and decoding byte by byte
    /// would turn it into replacement characters.
    #[test]
    fn a_label_survives_in_any_script() {
        let entry = Parsed {
            kind: Kind::Totp,
            issuer: "প্রতিষ্ঠান".into(),
            label: "অফিস@acme.test".into(),
            secret: "JBSWY3DPEHPK3PXP".into(),
            algorithm: Algorithm::Sha1,
            digits: 6,
            period: 30,
            counter: 0,
        };
        assert_eq!(parse(&format(&entry)).unwrap(), entry);
    }

    #[test]
    fn a_counter_based_uri_keeps_its_counter() {
        let parsed =
            parse("otpauth://hotp/Bank:ops@acme.test?secret=JBSWY3DPEHPK3PXP&counter=42").unwrap();
        assert_eq!(parsed.kind, Kind::Hotp);
        assert_eq!(parsed.counter, 42);
    }

    #[test]
    fn the_scheme_may_be_shouted() {
        assert!(parse("OTPAUTH://TOTP/ops@acme.test?secret=JBSWY3DPEHPK3PXP").is_ok());
    }

    #[test]
    fn a_secret_spelled_loosely_is_still_read() {
        let parsed = parse("otpauth://totp/ops@acme.test?secret=jbsw y3dp ehpk 3pxp").unwrap();
        assert_eq!(parsed.secret, "JBSWY3DPEHPK3PXP");
    }

    #[test]
    fn what_cannot_work_is_refused_at_the_door() {
        for (uri, why) in [
            ("https://example.test/totp", "not an otpauth link"),
            ("otpauth://pigeon/ops?secret=JBSWY3DPEHPK3PXP", "unknown kind"),
            ("otpauth://totp/ops", "no secret"),
            ("otpauth://totp/ops?secret=", "empty secret"),
            ("otpauth://totp/ops?secret=not-base32!", "undecodable secret"),
            (
                "otpauth://totp/ops?secret=JBSWY3DPEHPK3PXP&digits=99",
                "impossible digits",
            ),
            (
                "otpauth://totp/ops?secret=JBSWY3DPEHPK3PXP&period=0",
                "zero period",
            ),
        ] {
            assert!(parse(uri).is_err(), "{why}: {uri} should be refused");
        }
    }

    /// The rule from the module docs, tested rather than trusted.
    #[test]
    fn no_failure_message_ever_contains_the_uri_or_its_secret() {
        for uri in [
            "otpauth://pigeon/ops?secret=JBSWY3DPEHPK3PXP",
            "otpauth://totp/ops?secret=JBSWY3DPEHPK3PXP&digits=99",
            "otpauth://totp/ops?secret=NOTBASE32!!",
        ] {
            let message = parse(uri).unwrap_err();
            assert!(!message.contains("JBSWY3DP"), "{message}");
            assert!(!message.contains("secret="), "{message}");
            assert!(!message.contains(uri), "{message}");
        }
    }

    #[test]
    fn a_uri_survives_a_round_trip() {
        for uri in [
            GITHUB,
            "otpauth://totp/Acme:ops@acme.test?secret=JBSWY3DPEHPK3PXP&issuer=Acme\
             &algorithm=SHA256&digits=8&period=60",
            "otpauth://hotp/Bank:ops@acme.test?secret=JBSWY3DPEHPK3PXP&issuer=Bank&counter=7",
        ] {
            let once = parse(uri).unwrap();
            let twice = parse(&format(&once)).unwrap();
            assert_eq!(once, twice, "{uri}");
        }
    }

    /// What we emit must be what the defaults already say, and no more: a QR
    /// code is scanned by a phone camera, and every redundant character is
    /// more of it to get wrong in bad light.
    #[test]
    fn formatting_leaves_out_what_is_already_the_default() {
        let formatted = format(&parse(GITHUB).unwrap());
        assert!(!formatted.contains("algorithm="), "{formatted}");
        assert!(!formatted.contains("digits="), "{formatted}");
        assert!(!formatted.contains("period="), "{formatted}");
        assert!(formatted.contains("issuer=GitHub"), "{formatted}");
        assert!(formatted.starts_with("otpauth://totp/GitHub:"), "{formatted}");
    }

    /// A counter is never a default: an exported HOTP entry that forgets where
    /// it was is an account that needs resyncing by hand.
    #[test]
    fn a_counter_is_always_written_out() {
        let entry = parse("otpauth://hotp/ops@acme.test?secret=JBSWY3DPEHPK3PXP").unwrap();
        assert!(format(&entry).contains("counter=0"));
    }
}
