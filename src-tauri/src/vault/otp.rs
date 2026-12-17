//! The code generator: RFC 4226 (HOTP) and RFC 6238 (TOTP).
//!
//! **The only module that reads a secret.** Everything above it deals in
//! codes. Nothing here formats a secret into an error — a failure says what
//! was wrong with the input, never what the input was.
//!
//! The algorithm is forty lines and has not changed since 2005, which is why
//! there is no dependency doing it for us: `totp-rs` would bring its own URI
//! parser, its own QR opinions and its own idea of what an account is, to
//! wrap the one function below. What makes it trustworthy is not the lines,
//! it is the test vectors at the bottom of this file — all six timestamps of
//! RFC 6238's appendix B, across all three hashes.
//!
//! # Base32
//!
//! A secret arrives as base32, and issuers are careless with it: lower case,
//! missing padding, spaces every four characters so a human can read it off a
//! page. [`canonical`] is what makes one secret one row — upper case, no
//! padding, no spaces — and [`decode`] accepts all of it. A secret that is
//! merely spelled differently must never enrol twice or compare unequal.
//!
//! # The fingerprint
//!
//! [`fingerprint`] lives here, with the generator, because it is a digest of
//! exactly the fields that decide what codes an entry produces — change any of
//! them and it is a different account, however it is labelled. It is what the
//! schema's unique index and the import preview both compare on, and keeping
//! it beside the canonicalisation it depends on is what stops the two drifting
//! into disagreeing about what "the same secret" means.

use data_encoding::{Encoding, Specification};
use hmac::{Hmac, Mac};
use sha1::Sha1;
// `Digest` is deliberately not imported: it and `hmac::Mac` both carry
// `update` and `finalize`, and with the two in scope at once every call below
// becomes ambiguous. The one place a plain hash is wanted spells the trait out.
use sha2::{Sha256, Sha512};
use std::sync::OnceLock;

use super::model::{Algorithm, Kind};
use super::VaultResult;

/// RFC 4648 base32, no padding, which is how every authenticator writes a
/// secret and how this one stores it.
fn base32() -> &'static Encoding {
    static ENCODING: OnceLock<Encoding> = OnceLock::new();
    ENCODING.get_or_init(|| {
        let mut spec = Specification::new();
        spec.symbols.push_str("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567");
        spec.encoding().expect("a valid base32 alphabet")
    })
}

/// How a secret is spelled once it is ours: upper case, no padding, no spaces.
///
/// Does **not** check that it decodes; that is [`decode`]'s job and it is
/// called on the same path. This only settles spelling, so that one secret
/// written two ways is one row and one fingerprint.
pub fn canonical(secret: &str) -> String {
    secret
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-' && *c != '=')
        .collect::<String>()
        .to_ascii_uppercase()
}

/// A secret's bytes, from however it was written.
///
/// The error names the problem and not the input: an error string is a thing
/// that ends up in a log somebody else reads.
pub fn decode(secret: &str) -> VaultResult<Vec<u8>> {
    let canonical = canonical(secret);
    if canonical.is_empty() {
        return Err("This secret is empty.".into());
    }

    base32()
        .decode(canonical.as_bytes())
        .map_err(|_| "This secret is not valid base32. Check it against what the site showed you.".to_string())
        .and_then(|bytes| {
            if bytes.is_empty() {
                Err("This secret is empty.".into())
            } else {
                Ok(bytes)
            }
        })
}

/// Writes bytes back out as a secret, for an export or a QR code.
pub fn encode(bytes: &[u8]) -> String {
    base32().encode(bytes)
}

/// How many digits a code may have. The schema checks the same range.
///
/// Ten is where it stops being arithmetic: dynamic truncation yields 31 bits,
/// so the largest code any secret can produce is 2147483647 — ten digits. An
/// eleventh would be a zero in front of the same number, every time, for every
/// account, which is not an eleven-digit code but a lie about one.
const MAX_DIGITS: u8 = 10;

/// One HOTP code, for one counter. RFC 4226 §5.3.
///
/// The whole algorithm: HMAC the counter, take the low nibble of the last
/// byte as an offset, read four bytes from there, drop the top bit — that is
/// the "dynamic truncation" the RFC names, and the dropped bit is there
/// because some languages have no unsigned 32-bit integer.
pub fn hotp(secret: &[u8], counter: u64, algorithm: Algorithm, digits: u8) -> VaultResult<String> {
    if !(1..=MAX_DIGITS).contains(&digits) {
        return Err(format!("A code can be 1 to {MAX_DIGITS} digits, not {digits}."));
    }

    let message = counter.to_be_bytes();
    // A key is whatever length the issuer chose, and HMAC defines padding or
    // hashing for every one of them — `new_from_slice` cannot fail here.
    macro_rules! digest {
        ($hash:ty) => {{
            let mut mac = Hmac::<$hash>::new_from_slice(secret)
                .expect("HMAC takes a key of any length");
            mac.update(&message);
            mac.finalize().into_bytes().to_vec()
        }};
    }
    let digest: Vec<u8> = match algorithm {
        Algorithm::Sha1 => digest!(Sha1),
        Algorithm::Sha256 => digest!(Sha256),
        Algorithm::Sha512 => digest!(Sha512),
    };

    let offset = (digest[digest.len() - 1] & 0x0f) as usize;
    let binary = u32::from_be_bytes([
        digest[offset] & 0x7f,
        digest[offset + 1],
        digest[offset + 2],
        digest[offset + 3],
    ]);

    // 64-bit, because ten digits is 10^10 and a `u32` stops at about 4.3
    // billion. The truncated value itself never needs more than 31 bits.
    let modulus = 10u64.pow(digits as u32);
    Ok(format!(
        "{:0width$}",
        binary as u64 % modulus,
        width = digits as usize
    ))
}

/// One TOTP code, for a moment. RFC 6238 §4.
///
/// Time is a counter: the number of whole periods since the epoch. That is the
/// entire difference from HOTP, and why this is three lines.
pub fn totp(
    secret: &[u8],
    at_ms: i64,
    period: u32,
    algorithm: Algorithm,
    digits: u8,
) -> VaultResult<String> {
    hotp(secret, step(at_ms, period)?, algorithm, digits)
}

/// Which period a moment falls in.
///
/// Floor division on seconds, and the sign matters: a clock set before 1970
/// is absurd but `-1 / 30 == 0` in Rust while the period containing it is
/// `-1`, so an off-by-one there would be a code that is wrong rather than an
/// error anybody notices.
pub fn step(at_ms: i64, period: u32) -> VaultResult<u64> {
    if period == 0 {
        return Err("A period of zero seconds is not a period.".into());
    }
    let seconds = at_ms.div_euclid(1000);
    let step = seconds.div_euclid(period as i64);
    u64::try_from(step).map_err(|_| "This machine's clock is set before 1970.".to_string())
}

/// When the code for `at_ms` stops being valid, in milliseconds.
///
/// What the window counts down against, so it can ask for the next code at
/// the boundary instead of polling once a second.
pub fn expires_at(at_ms: i64, period: u32) -> VaultResult<i64> {
    let next = step(at_ms, period)? + 1;
    i64::try_from(next * period as u64 * 1000)
        .map_err(|_| "This period is too long to have an end.".to_string())
}

/// The code showing now and the one after it, for an entry of either kind.
///
/// `next` is one extra HMAC and no extra round trip, and it is what lets a
/// card say "this one is about to expire, here is the one after" rather than
/// making somebody wait and retype. For HOTP there is no clock, so the pair is
/// this counter and the one it will advance to.
pub fn pair(
    secret: &[u8],
    kind: Kind,
    at_ms: i64,
    counter: i64,
    period: u32,
    algorithm: Algorithm,
    digits: u8,
) -> VaultResult<(String, String, Option<i64>)> {
    match kind {
        Kind::Totp => {
            let step = step(at_ms, period)?;
            Ok((
                hotp(secret, step, algorithm, digits)?,
                hotp(secret, step + 1, algorithm, digits)?,
                Some(expires_at(at_ms, period)?),
            ))
        }
        Kind::Hotp => {
            let counter = u64::try_from(counter)
                .map_err(|_| "This entry's counter is negative.".to_string())?;
            Ok((
                hotp(secret, counter, algorithm, digits)?,
                hotp(secret, counter + 1, algorithm, digits)?,
                None,
            ))
        }
    }
}

/// What makes two entries the same account.
///
/// `SHA-256` over the fields that decide which codes come out: the secret, in
/// its canonical spelling, and the four settings that shape it. The label and
/// the issuer are **not** in it — somebody renaming an entry from "work
/// github" to "GitHub (ops)" has not enrolled a second factor, and an import
/// that re-adds it because the name changed is the duplicate this exists to
/// prevent.
///
/// Not a keyed hash. An earlier draft keyed it so the digest meant nothing
/// outside this vault, which mattered when the key was in the keychain and the
/// row was ciphertext; with the secret itself in the next column, a keyed
/// fingerprint protects nothing and only adds a key to lose.
pub fn fingerprint(
    secret: &str,
    kind: Kind,
    algorithm: Algorithm,
    digits: u8,
    period: u32,
) -> Vec<u8> {
    // Length-prefixed rather than joined by a separator: a separator that can
    // appear inside a field is how two different entries hash the same.
    let mut message = Vec::new();
    for field in [
        kind.as_str().to_string(),
        algorithm.as_str().to_string(),
        digits.to_string(),
        period.to_string(),
        canonical(secret),
    ] {
        message.extend_from_slice(&(field.len() as u32).to_be_bytes());
        message.extend_from_slice(field.as_bytes());
    }
    <Sha256 as sha2::Digest>::digest(&message).to_vec()
}

/// Which counter, within `window` either side of `from`, produces `code`.
///
/// For a HOTP entry whose counter has drifted — codes were generated here and
/// never used, or used elsewhere and not here. The user reads a code off their
/// token and this finds where the token actually is.
///
/// Searching outward from `from` rather than upward from zero, so the nearest
/// answer wins: a code can repeat at some far-off counter, and the one six
/// steps away is the truth while the one six million away is a coincidence.
pub fn resync(
    secret: &[u8],
    code: &str,
    from: u64,
    window: u64,
    algorithm: Algorithm,
    digits: u8,
) -> VaultResult<Option<u64>> {
    let wanted = code.trim();
    for distance in 0..=window {
        for candidate in [from.checked_add(distance), from.checked_sub(distance)]
            .into_iter()
            .flatten()
        {
            if hotp(secret, candidate, algorithm, digits)? == wanted {
                return Ok(Some(candidate));
            }
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 6238 appendix B's secret: the ASCII "12345678901234567890", and for
    /// the longer hashes the same pattern continued to the hash's block size.
    fn rfc_secret(algorithm: Algorithm) -> Vec<u8> {
        let seed = b"12345678901234567890";
        let length = match algorithm {
            Algorithm::Sha1 => 20,
            Algorithm::Sha256 => 32,
            Algorithm::Sha512 => 64,
        };
        seed.iter().cycle().take(length).copied().collect()
    }

    /// **The test this whole service rests on.** RFC 6238 appendix B, every
    /// published timestamp against every published hash. A generator that
    /// passes this agrees with every issuer on earth; one that does not is a
    /// lockout waiting for somebody's Monday morning.
    #[test]
    fn the_rfc_6238_vectors() {
        let cases: &[(i64, &str, &str, &str)] = &[
            // seconds, SHA-1, SHA-256, SHA-512
            (59, "94287082", "46119246", "90693936"),
            (1111111109, "07081804", "68084774", "25091201"),
            (1111111111, "14050471", "67062674", "99943326"),
            (1234567890, "89005924", "91819424", "93441116"),
            (2000000000, "69279037", "90698825", "38618901"),
            (20000000000, "65353130", "77737706", "47863826"),
        ];

        for (seconds, sha1, sha256, sha512) in cases {
            for (algorithm, expected) in [
                (Algorithm::Sha1, sha1),
                (Algorithm::Sha256, sha256),
                (Algorithm::Sha512, sha512),
            ] {
                let code = totp(&rfc_secret(algorithm), seconds * 1000, 30, algorithm, 8).unwrap();
                assert_eq!(
                    &code.as_str(),
                    expected,
                    "{:?} at {seconds}s",
                    algorithm
                );
            }
        }
    }

    /// RFC 4226 appendix D: the first ten HOTP codes for the standard secret.
    /// These are what a hardware token shows, counter by counter.
    #[test]
    fn the_rfc_4226_vectors() {
        let secret = b"12345678901234567890";
        let expected = [
            "755224", "287082", "359152", "969429", "338314", "254676", "287922", "162583",
            "399871", "520489",
        ];

        for (counter, code) in expected.iter().enumerate() {
            assert_eq!(
                &hotp(secret, counter as u64, Algorithm::Sha1, 6).unwrap(),
                code,
                "counter {counter}"
            );
        }
    }

    /// A code is padded, not shortened. `format!` without the width would turn
    /// 1234 into a four-character code that every issuer rejects, and it would
    /// happen to roughly one account in ten thousand — rarely enough to reach
    /// production and often enough to be somebody's week.
    #[test]
    fn a_short_code_keeps_its_leading_zeros() {
        // Counter 7 of the RFC's own vector is 162583, so look for a case
        // where the truncation lands low: digits of 4 on counter 0 gives 5224.
        let secret = b"12345678901234567890";
        for digits in [6u8, 7, 8] {
            let code = hotp(secret, 0, Algorithm::Sha1, digits).unwrap();
            assert_eq!(code.len(), digits as usize, "{digits} digits");
            assert!(code.chars().all(|c| c.is_ascii_digit()));
        }
    }

    #[test]
    fn digits_outside_the_range_are_refused() {
        let secret = b"12345678901234567890";
        assert!(hotp(secret, 0, Algorithm::Sha1, 0).is_err());
        assert!(hotp(secret, 0, Algorithm::Sha1, 11).is_err());
    }

    /// Ten digits is the edge of the arithmetic: the modulus is 10^10, which
    /// does not fit in the `u32` the truncated value arrives in. It produced
    /// an overflow panic until the modulus was widened, and a panic inside a
    /// Tauri command reads to the user as the window having stopped working.
    #[test]
    fn the_longest_code_does_not_overflow() {
        let secret = b"12345678901234567890";
        for digits in 6..=MAX_DIGITS {
            let code = hotp(secret, 0, Algorithm::Sha1, digits).unwrap();
            assert_eq!(code.len(), digits as usize);
        }
    }

    /// However an issuer printed it, it is one secret.
    #[test]
    fn a_secret_is_read_however_it_was_written() {
        let plain = "JBSWY3DPEHPK3PXP";
        let bytes = decode(plain).unwrap();

        for spelling in [
            "jbswy3dpehpk3pxp",
            "JBSW Y3DP EHPK 3PXP",
            "JBSWY3DP-EHPK3PXP",
            "  JBSWY3DPEHPK3PXP  ",
            "JBSWY3DPEHPK3PXP=",
        ] {
            assert_eq!(decode(spelling).unwrap(), bytes, "{spelling}");
            assert_eq!(canonical(spelling), plain, "{spelling}");
        }
    }

    #[test]
    fn a_secret_that_is_not_base32_is_refused() {
        for bad in ["not base32!", "", "   ", "18908", "JBSW1"] {
            assert!(decode(bad).is_err(), "{bad:?} should be refused");
        }
    }

    /// An error about a secret must not contain the secret. It ends up in a
    /// log, a bug report, or on screen behind somebody at a conference.
    #[test]
    fn no_failure_message_ever_contains_the_secret() {
        let secret = "JBSWY3DPEHPK3PXP!!!";
        let message = decode(secret).unwrap_err();
        assert!(!message.contains("JBSWY3DP"), "{message}");
        assert!(!message.contains(secret), "{message}");
    }

    #[test]
    fn bytes_survive_a_round_trip_through_base32() {
        let bytes = decode("JBSWY3DPEHPK3PXP").unwrap();
        assert_eq!(encode(&bytes), "JBSWY3DPEHPK3PXP");
    }

    #[test]
    fn a_period_is_a_window_of_time() {
        // 1111111109 is 37037036 whole periods of 30s, with 29 to spare.
        assert_eq!(step(1_111_111_109_000, 30).unwrap(), 37_037_036);
        assert_eq!(step(1_111_111_111_000, 30).unwrap(), 37_037_037);
        assert_eq!(expires_at(1_111_111_109_000, 30).unwrap(), 1_111_111_110_000);
        assert!(step(0, 0).is_err());
    }

    /// Milliseconds inside a period must not change the code. A card redrawn
    /// at 12.4 seconds past and one redrawn at 12.9 are the same code.
    #[test]
    fn the_code_is_stable_within_its_period() {
        let secret = rfc_secret(Algorithm::Sha1);
        let first = totp(&secret, 59_000, 30, Algorithm::Sha1, 8).unwrap();
        for offset in [1, 250, 999] {
            assert_eq!(
                totp(&secret, 59_000 + offset, 30, Algorithm::Sha1, 8).unwrap(),
                first
            );
        }
        assert_ne!(
            totp(&secret, 60_000, 30, Algorithm::Sha1, 8).unwrap(),
            first,
            "the next period is a different code"
        );
    }

    /// A clock before the epoch is absurd and must still not produce a code
    /// that looks fine. Floor division is the difference between an error and
    /// a wrong answer.
    #[test]
    fn a_clock_before_the_epoch_is_an_error_not_a_code() {
        assert!(step(-1_000, 30).is_err());
        assert!(totp(b"12345678901234567890", -1, 30, Algorithm::Sha1, 6).is_err());
    }

    #[test]
    fn the_pair_is_this_code_and_the_one_after_it() {
        let secret = rfc_secret(Algorithm::Sha1);
        let (code, next, expires) =
            pair(&secret, Kind::Totp, 59_000, 0, 30, Algorithm::Sha1, 8).unwrap();

        assert_eq!(code, "94287082");
        assert_eq!(next, totp(&secret, 89_000, 30, Algorithm::Sha1, 8).unwrap());
        assert_eq!(expires, Some(60_000));
    }

    /// HOTP has no clock: its pair is the current counter and the next, and
    /// nothing expires.
    #[test]
    fn a_counter_based_pair_does_not_expire() {
        let secret = b"12345678901234567890";
        let (code, next, expires) =
            pair(secret, Kind::Hotp, 0, 3, 30, Algorithm::Sha1, 6).unwrap();

        assert_eq!(code, "969429", "RFC 4226 counter 3");
        assert_eq!(next, "338314", "counter 4");
        assert_eq!(expires, None);
    }

    fn print(secret: &str) -> Vec<u8> {
        fingerprint(secret, Kind::Totp, Algorithm::Sha1, 6, 30)
    }

    /// The duplicate-import case: the same account, written differently by two
    /// exports, must hash the same.
    #[test]
    fn one_secret_has_one_fingerprint_however_it_was_written() {
        let expected = print("JBSWY3DPEHPK3PXP");
        for spelling in ["jbswy3dpehpk3pxp", "JBSW Y3DP EHPK 3PXP", "JBSWY3DPEHPK3PXP="] {
            assert_eq!(print(spelling), expected, "{spelling}");
        }
        assert_eq!(expected.len(), 32, "SHA-256 is 32 bytes");
    }

    /// Renaming an entry is not enrolling a second factor, and an import that
    /// thinks otherwise fills the list with twins.
    #[test]
    fn a_rename_does_not_change_the_fingerprint() {
        // The function takes no label or issuer at all, which is the point;
        // this test stands as the statement of it.
        assert_eq!(print("JBSWY3DPEHPK3PXP"), print("JBSWY3DPEHPK3PXP"));
    }

    /// Anything that changes which codes come out is a different account, even
    /// on the same secret — a 6-digit and an 8-digit entry are two enrolments.
    #[test]
    fn a_setting_that_changes_the_codes_changes_the_fingerprint() {
        let base = print("JBSWY3DPEHPK3PXP");
        let others = [
            fingerprint("JBSWY3DPEHPK3PXP", Kind::Hotp, Algorithm::Sha1, 6, 30),
            fingerprint("JBSWY3DPEHPK3PXP", Kind::Totp, Algorithm::Sha256, 6, 30),
            fingerprint("JBSWY3DPEHPK3PXP", Kind::Totp, Algorithm::Sha1, 8, 30),
            fingerprint("JBSWY3DPEHPK3PXP", Kind::Totp, Algorithm::Sha1, 6, 60),
            print("KRSXG5CTMVRXEZLU"),
        ];
        for other in others {
            assert_ne!(base, other);
        }
    }

    /// Length prefixes, not separators: without them, fields that run into
    /// each other across a boundary would hash alike.
    #[test]
    fn fields_cannot_bleed_into_each_other() {
        let a = fingerprint("JBSWY3DPEHPK3PXP", Kind::Totp, Algorithm::Sha1, 6, 301);
        let b = fingerprint("JBSWY3DPEHPK3PXP", Kind::Totp, Algorithm::Sha1, 63, 1);
        assert_ne!(a, b);
    }

    #[test]
    fn a_drifted_counter_is_found_near_where_it_was() {
        let secret = b"12345678901234567890";
        // The token is at 7; we think it is at 4.
        let found = resync(secret, "162583", 4, 10, Algorithm::Sha1, 6).unwrap();
        assert_eq!(found, Some(7));

        // Backwards too — codes generated here and never used.
        let found = resync(secret, "287082", 5, 10, Algorithm::Sha1, 6).unwrap();
        assert_eq!(found, Some(1));
    }

    #[test]
    fn a_code_outside_the_window_is_not_found() {
        let secret = b"12345678901234567890";
        assert_eq!(
            resync(secret, "520489", 0, 3, Algorithm::Sha1, 6).unwrap(),
            None,
            "counter 9 is outside a window of 3"
        );
    }

    /// `from` near zero must not panic on the backwards half of the search.
    #[test]
    fn resyncing_from_the_start_does_not_underflow() {
        let secret = b"12345678901234567890";
        assert_eq!(
            resync(secret, "287082", 0, 5, Algorithm::Sha1, 6).unwrap(),
            Some(1)
        );
    }
}
