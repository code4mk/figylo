//! The rows, as the webview sees them.
//!
//! camelCase across the boundary, like the rest of the app's types.
//!
//! **No type here carries a secret.** The window draws a list and shows codes;
//! the secret is read by `otp.rs`, used for one HMAC and dropped. Revealing
//! one is a separate command that says so in its name and writes an event.

use serde::{Deserialize, Serialize};

/// A company or a client, and the only container there is.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Collection {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Hex, tinting the rail row and the cards under it. Null is the service
    /// accent.
    pub accent: Option<String>,
    pub icon: Option<String>,
    pub rank: String,
    /// How many live entries are in it, so the rail needs no second query.
    pub count: i64,
    pub created_at: i64,
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Time-based, RFC 6238. Nearly everything.
    Totp,
    /// Counter-based, RFC 4226. A handful of banks, and hardware tokens.
    Hotp,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Totp => "totp",
            Kind::Hotp => "hotp",
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_lowercase().as_str() {
            "totp" => Some(Kind::Totp),
            "hotp" => Some(Kind::Hotp),
            _ => None,
        }
    }
}

/// The hash under the HMAC.
///
/// SHA-1 is the default and is not a mistake to be corrected: RFC 6238 names
/// it, every issuer's QR code assumes it, and HMAC-SHA-1 is not weakened by
/// the collision attacks that retired SHA-1 elsewhere.
#[derive(Serialize, Deserialize, Debug, Clone, Copy, PartialEq, Eq, Default)]
#[serde(rename_all = "UPPERCASE")]
pub enum Algorithm {
    /// The default, and the one an entry gets when a URI says nothing.
    #[default]
    Sha1,
    Sha256,
    Sha512,
}

impl Algorithm {
    pub fn as_str(self) -> &'static str {
        match self {
            Algorithm::Sha1 => "SHA1",
            Algorithm::Sha256 => "SHA256",
            Algorithm::Sha512 => "SHA512",
        }
    }

    /// Accepts what an `otpauth://` URI might spell it as, in any case, with
    /// or without the hyphen some issuers write.
    pub fn parse(text: &str) -> Option<Self> {
        match text.to_ascii_uppercase().replace('-', "").as_str() {
            "SHA1" => Some(Algorithm::Sha1),
            "SHA256" => Some(Algorithm::Sha256),
            "SHA512" => Some(Algorithm::Sha512),
            _ => None,
        }
    }
}

/// One account that issues codes, inside one collection.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Account {
    pub id: String,
    pub collection_id: String,
    /// Who issues the code — "GitHub", "AWS". Empty when the URI carried none.
    pub issuer: String,
    /// Which account it is — usually an email address or a username.
    pub label: String,
    pub kind: Kind,
    pub algorithm: Algorithm,
    pub digits: u8,
    pub period: u32,
    /// HOTP's position. Meaningless for TOTP and sent anyway, because a card
    /// that switches kind should not have to refetch.
    pub counter: i64,
    pub notes: String,
    pub icon: Option<String>,
    pub pinned: bool,
    pub rank: String,
    pub tags: Vec<String>,
    pub last_used_at: Option<i64>,
    pub use_count: i64,
    pub created_at: i64,
    pub updated_at: i64,
    /// Set while the entry is in the trash, with the time it was deleted.
    pub deleted_at: Option<i64>,
}

/// What a card draws, for one account, right now.
///
/// `next` is why this is three fields rather than one: an authenticator that
/// shows a code about to expire, with no way to see what comes after it, makes
/// people wait and retype. One extra HMAC, no extra round trip.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Code {
    pub id: String,
    pub code: String,
    pub next: String,
    /// Milliseconds since the epoch, when `code` stops being valid. The window
    /// counts down against this and asks again at the boundary, rather than
    /// polling Rust once a second for a number that changes twice a minute.
    ///
    /// Null for HOTP, which expires when it is used and not before.
    pub expires_at: Option<i64>,
}

/// Everything the window needs to draw itself, in one call.
///
/// One call rather than three, because three would paint three times — and it
/// is tens of rows, not the thousands an API collection tree can be.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub collections: Vec<Collection>,
    pub accounts: Vec<Account>,
    /// Tombstoned entries, newest first, for the Trash view.
    pub trash: Vec<Account>,
    /// The collection that was open when the window last closed.
    pub selected: String,
}

/// One line of the local log, as the Activity pane shows it.
///
/// The account's name is resolved here rather than in the window, because an
/// event about an entry that has since been deleted has no name to look up —
/// and a log that says "deleted" with nothing beside it is a log nobody can
/// read.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub id: i64,
    pub kind: String,
    pub at: i64,
    /// What the entry is called, or was called. Empty for events about the
    /// vault rather than about one account.
    pub name: String,
    pub detail: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_survives_a_round_trip_through_its_text() {
        for kind in [Kind::Totp, Kind::Hotp] {
            assert_eq!(Kind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(Kind::parse("TOTP"), Some(Kind::Totp));
        assert_eq!(Kind::parse("carrier-pigeon"), None);
    }

    #[test]
    fn an_algorithm_survives_a_round_trip_through_its_text() {
        for algorithm in [Algorithm::Sha1, Algorithm::Sha256, Algorithm::Sha512] {
            assert_eq!(Algorithm::parse(algorithm.as_str()), Some(algorithm));
        }
    }

    /// Issuers write it every way there is, and a URI that spells it
    /// `sha-256` is not an unsupported account.
    #[test]
    fn an_algorithm_is_read_however_an_issuer_spelled_it() {
        for spelling in ["sha256", "SHA-256", "Sha256", "sHa-256"] {
            assert_eq!(Algorithm::parse(spelling), Some(Algorithm::Sha256));
        }
        assert_eq!(Algorithm::parse("md5"), None);
    }

    /// The default is SHA-1 because every QR code assumes it; an entry built
    /// without one must not quietly become SHA-256 and fail at the issuer.
    #[test]
    fn the_default_algorithm_is_sha1() {
        assert_eq!(Algorithm::default(), Algorithm::Sha1);
    }
}
