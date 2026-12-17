//! Appending to a list ordered by `rank`.
//!
//! Ranks are fractional indices, and the arithmetic for them lives in
//! `services/api/rank.ts`, where the window computes a key for every drag and
//! every insert. Rust does not normally need it: a rank arrives with the
//! command that creates a row.
//!
//! Import and restore are the exception. They add an unknown number of rows in
//! one transaction, so the keys have to be produced where the rows are, and
//! this is the smallest piece of that module that does it: **append only**.
//! Nothing here inserts between two neighbours, because nothing in Rust needs
//! to, and the general case is where the complexity is.
//!
//! [`append`] agrees digit for digit with `between(last, null)` in the
//! TypeScript, and the test below pins the sequence both produce.

/// ASCII-ordered, so string comparison is digit comparison. The same alphabet
/// as `rank.ts`, and it has to stay the same: these keys share a column.
const DIGITS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";

/// A key strictly above `last`, or the first key when there is none.
///
/// Takes the midpoint between the last key's leading digit and the top of the
/// alphabet, which leaves room above for the next one. Only when a digit is
/// already the highest there is does the key grow — `z` becomes `zV`, not
/// `{`.
pub fn append(last: Option<&str>) -> String {
    let Some(last) = last.filter(|key| !key.is_empty()) else {
        return midpoint(0).to_string();
    };

    let mut out = String::with_capacity(last.len() + 1);
    let mut rest = last.as_bytes();

    loop {
        let leading = rest
            .first()
            .map(|byte| position(*byte))
            .unwrap_or(0);

        // Room above this digit: take the middle of what is left and stop.
        if DIGITS.len() - leading > 1 {
            out.push(midpoint(leading));
            return out;
        }

        // The digit is already the highest; keep it and look at the next one.
        out.push(DIGITS[leading] as char);
        rest = &rest[1..];
    }
}

fn midpoint(low: usize) -> char {
    // Rounding to match `Math.round` in the TypeScript, which rounds .5 up.
    let middle = (low as f64 + DIGITS.len() as f64) / 2.0;
    DIGITS[(middle + 0.5) as usize % DIGITS.len()] as char
}

/// Where a byte sits in the alphabet. A key holding anything else is one
/// somebody edited by hand in a database browser; treating it as the lowest
/// digit keeps the list sorted rather than panicking over it.
fn position(byte: u8) -> usize {
    DIGITS.iter().position(|digit| *digit == byte).unwrap_or(0)
}

/// The key for a row appended after `ranks`, which must be in order.
pub fn after(ranks: &[String]) -> String {
    append(ranks.last().map(String::as_str))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The sequence `between(last, null)` produces in `rank.ts`, taken from
    /// that module and pinned here. If this ever disagrees, the two sides are
    /// writing keys into one column by two different rules.
    #[test]
    fn appending_matches_the_typescript() {
        let expected = ["V", "l", "t", "x", "z", "zV", "zl", "zt", "zx", "zz"];
        let mut key = None;
        let mut produced = Vec::new();

        for _ in 0..expected.len() {
            let next = append(key.as_deref());
            produced.push(next.clone());
            key = Some(next);
        }

        assert_eq!(produced, expected);
    }

    #[test]
    fn every_key_sorts_above_the_one_before_it() {
        let mut key = append(None);
        for _ in 0..500 {
            let next = append(Some(&key));
            assert!(next > key, "{next:?} must sort above {key:?}");
            key = next;
        }
    }

    /// The invariant the whole scheme rests on: a key ending in the lowest
    /// digit has nothing below it to subdivide, so `between` must never be
    /// handed one. Appending must not create one either.
    #[test]
    fn no_key_ends_in_the_lowest_digit() {
        let mut key = append(None);
        for _ in 0..500 {
            assert!(!key.ends_with('0'), "{key:?}");
            key = append(Some(&key));
        }
    }

    #[test]
    fn an_empty_list_and_an_empty_key_are_the_same_thing() {
        assert_eq!(append(None), "V");
        assert_eq!(append(Some("")), "V");
        assert_eq!(after(&[]), "V");
        assert_eq!(after(&["V".to_string(), "l".to_string()]), "t");
    }

    #[test]
    fn a_key_with_a_digit_outside_the_alphabet_still_appends_above_it() {
        let next = append(Some("!"));
        assert!(!next.is_empty());
        assert_eq!(next, "V", "read as the lowest digit, and appended past");
    }
}
