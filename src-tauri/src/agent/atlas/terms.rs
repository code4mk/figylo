//! Turning identifiers into words, so that asking for "refresh token" finds
//! `refreshToken`.
//!
//! This is the whole difference between a symbol search and `grep`. A person
//! — or a model acting for one — asks in words. Code is written in
//! `camelCase`, `snake_case`, `SCREAMING_SNAKE` and `kebab-case`, and a
//! literal search for `refresh token` finds none of them.
//!
//! SQLite's `unicode61` tokenizer already splits on `_` and `-`, because
//! neither is alphanumeric. It does **not** split `refreshToken`, because
//! there is no separator there to split on — the boundary is a case change,
//! which a tokenizer that knows nothing about programming has no reason to
//! treat as one. So we do that part here, before the text reaches FTS5, and
//! store the pieces alongside the original.
//!
//! ## What gets indexed
//!
//! For a symbol named `refreshToken` in `src/auth/token.rs` on `TokenStore`:
//!
//! ```text
//! refreshToken refresh Token TokenStore Token Store src auth token
//! ```
//!
//! The original spelling is kept as well as the pieces, because an exact
//! query for `refreshToken` should match strongly, and a query for `token`
//! should match at all. Both are true only if both forms are in the index.
//!
//! ## Why the path is in there
//!
//! "the parser's entry point" is a plausible question and names no symbol in
//! it. The directory and file names are the one piece of human-written
//! vocabulary attached to every symbol for free, and `src/agent/atlas/parse.rs`
//! contributes `agent`, `atlas`, `parse` — which is what that question is
//! made of.
//!
//! ## Non-Latin identifiers
//!
//! Splitting is by Unicode case, through `char::is_uppercase`, and a word
//! ends only at ASCII punctuation or whitespace — see [`separates`] for the
//! bug that rule exists to prevent. Scripts with no case — Bengali, Arabic,
//! CJK — have no case boundary to split on, so an identifier written in one
//! survives whole rather than being chopped at arbitrary points.
//!
//! One caveat, recorded because it is invisible from here: `unicode61` has
//! its own opinion, and it *does* treat a combining mark as a separator. So
//! a Bengali name is one term to this module and several to SQLite. Search
//! still works, because the query goes through the same tokenizer as the
//! index and the two split identically — but the terms stored and the terms
//! indexed are not the same list, and anyone adding a `tokenize=` option to
//! the FTS5 table should know that before changing one and not the other.

/// Whether a character ends a word.
///
/// Only ASCII punctuation and whitespace do. Everything else continues the
/// word, and the reason is a bug this module shipped with for about ten
/// minutes: `is_alphanumeric()` is false for a **combining mark**, so
/// `রিফ্রেশ` — which carries a virama (হসন্ত, U+09CD) between two
/// consonants — was split into `রিফ` and `রেশ`, two pieces that are not
/// words in any language.
///
/// Phrasing the rule as "ASCII punctuation separates" rather than
/// "non-alphanumeric separates" keeps every mark, joiner and sign that a
/// script needs attached to the letters it belongs to, without this file
/// having to carry a list of them per script.
fn separates(character: char) -> bool {
    character.is_whitespace() || (character.is_ascii() && !character.is_ascii_alphanumeric())
}

/// The pieces of one identifier, not including the identifier itself.
///
/// `refreshToken` → `[refresh, Token]`; `HTTPServer` → `[HTTP, Server]`;
/// `parse_url2` → `[parse, url2]`. A name with nothing to split returns
/// empty rather than a copy of itself — the caller already has the original.
pub fn split_identifier(name: &str) -> Vec<String> {
    let characters: Vec<char> = name.chars().collect();
    let mut pieces: Vec<String> = Vec::new();
    let mut current = String::new();

    for index in 0..characters.len() {
        let character = characters[index];

        // `_`, `-`, `.`, `::` and whitespace all end a piece. FTS5 would
        // split on these too; doing it here as well keeps the pieces we emit
        // consistent with the ones it indexes.
        if separates(character) {
            if !current.is_empty() {
                pieces.push(std::mem::take(&mut current));
            }
            continue;
        }

        // A case boundary, of which there are two kinds:
        //
        //   fooBar    → the upper after a lower starts a word
        //   HTTPServer → the upper *before* a lower ends a run of them
        //
        // The second is the one that is easy to get wrong. Splitting only on
        // "upper after lower" gives `HTTPServer` → `[HTTPServer]`, and
        // splitting on every upper gives `[H, T, T, P, Server]`. Both are
        // useless; the rule below gives `[HTTP, Server]`.
        if character.is_uppercase() && !current.is_empty() {
            let previous = characters[index - 1];
            let next_is_lower = characters
                .get(index + 1)
                .is_some_and(|next| next.is_lowercase());

            if previous.is_lowercase()
                || previous.is_numeric()
                || (previous.is_uppercase() && next_is_lower)
            {
                pieces.push(std::mem::take(&mut current));
            }
        }

        current.push(character);
    }

    if !current.is_empty() {
        pieces.push(current);
    }

    // One piece means there was nothing to split.
    if pieces.len() <= 1 {
        return Vec::new();
    }
    pieces
}

/// Everything a symbol should be findable by, as one string for FTS5.
///
/// Duplicates are dropped case-insensitively: `Token` and `token` index
/// identically, and emitting both only inflates the term frequency that BM25
/// then reads as significance.
pub fn terms_for(name: &str, parent: Option<&str>, path: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    let add = |word: &str, out: &mut Vec<String>, seen: &mut Vec<String>| {
        if word.is_empty() {
            return;
        }
        let folded = word.to_lowercase();
        if seen.contains(&folded) {
            return;
        }
        seen.push(folded);
        out.push(word.to_string());
    };

    add(name, &mut out, &mut seen);
    for piece in split_identifier(name) {
        add(&piece, &mut out, &mut seen);
    }

    if let Some(parent) = parent {
        add(parent, &mut out, &mut seen);
        for piece in split_identifier(parent) {
            add(&piece, &mut out, &mut seen);
        }
    }

    // The path, as words. The extension is dropped: `rs` on every Rust symbol
    // is a term that appears everywhere and therefore distinguishes nothing,
    // and BM25 would spend a column position on it.
    for segment in path.split(['/', '\\']) {
        let stem = segment.rsplit_once('.').map_or(segment, |(stem, _)| stem);
        add(stem, &mut out, &mut seen);
        for piece in split_identifier(stem) {
            add(&piece, &mut out, &mut seen);
        }
    }

    out.join(" ")
}

/// A person's question, as an FTS5 `MATCH` expression.
///
/// Three things are happening here, and the first is the one that matters
/// most: **every term is quoted**. FTS5's query language has operators —
/// `AND`, `OR`, `NOT`, `*`, `^`, `:`, `(`, `-` — and a query typed by a
/// person is not written in it. Unquoted, a search for `Result<T, E>` or for
/// `a-b` is a syntax error that surfaces as a failed tool call, and a search
/// for `NOT` means something nobody intended. Quoted, every one of them is
/// just text.
///
/// Then: each term gets a `*`, so `tok` finds `token`. And the terms are
/// combined with FTS5's implicit AND, so a two-word query narrows rather
/// than widens — asking for "refresh token" should not return everything
/// named `token`.
///
/// Returns `None` when the query has no searchable characters in it at all,
/// which is a question the caller should answer rather than ask SQLite.
pub fn match_query(query: &str) -> Option<String> {
    let terms = quoted_terms(query);
    if terms.is_empty() {
        return None;
    }
    Some(terms.join(" "))
}

/// The same question with the AND relaxed to an OR.
///
/// The narrow query is right and stays the default: "refresh token" should
/// not return everything named `token`. But the evaluation set — real
/// questions, typed as people type them — showed what the narrow query does
/// with a whole sentence, which is the shape `atlas_symbol` invites when it
/// says *in words*: **nothing at all, for every one of them**. No symbol's
/// indexed terms contain "our editor have a critical issue lets say when
/// open env then click other any file", and the implicit AND wants all of
/// it.
///
/// So the caller narrows first and widens only when narrowing found
/// nothing. A query that worked is never touched; a query that returned an
/// empty list — which was never the right answer to a question the index
/// has something to say about — gets BM25 over whatever terms do match.
///
/// ## Only a question is widened, never a name
///
/// `None` below [`QUESTION_WORDS`], and counted on the words somebody
/// typed rather than on the terms those words expand into. Asking for
/// `oldName` after `oldName` was renamed should return **nothing**, which
/// is the truth; widening it returns `newName`, because `oldName` splits
/// into `old` and `Name` and `Name` matches. That is the index answering
/// confidently about a symbol that is not there — the one thing phase 7
/// spends a whole freshness check to prevent — and it would arrive here
/// through the back door of a helpful-looking fallback.
///
/// A name is one word. A phrase is two or three, and a phrase that matches
/// nothing exactly is better answered with nothing than with everything
/// sharing its commonest word. A question is longer than that, and a
/// question is the only thing worth widening.
pub fn match_any(query: &str) -> Option<String> {
    if query.split(separates).filter(|w| !w.is_empty()).count() < QUESTION_WORDS {
        return None;
    }
    let terms = quoted_terms(query);
    if terms.len() < 2 {
        return None;
    }
    Some(terms.join(" OR "))
}

/// How many words make a question rather than a name or a phrase.
pub const QUESTION_WORDS: usize = 4;

/// Every word of a question as a quoted FTS5 prefix term, in order and
/// without repeats.
fn quoted_terms(query: &str) -> Vec<String> {
    let mut terms: Vec<String> = Vec::new();
    let mut seen: Vec<String> = Vec::new();

    for word in query.split(separates) {
        if word.is_empty() {
            continue;
        }
        let mut forms = vec![word.to_string()];
        forms.extend(split_identifier(word));

        for form in forms {
            let folded = form.to_lowercase();
            if seen.contains(&folded) {
                continue;
            }
            seen.push(folded);
            // A double quote inside a quoted FTS5 string is escaped by
            // doubling it. `is_alphanumeric` above means one cannot occur,
            // but the escape stays: this function's contract is that its
            // output is always valid, and the next person to relax the split
            // should not have to rediscover that.
            terms.push(format!("\"{}\"*", form.replace('"', "\"\"")));
        }
    }
    terms
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn camel_case_splits_at_the_case_change() {
        assert_eq!(split_identifier("refreshToken"), vec!["refresh", "Token"]);
    }

    #[test]
    fn an_acronym_stays_whole_and_the_word_after_it_separates() {
        // The case the naive rules both get wrong: splitting on "upper after
        // lower" gives one piece, splitting on every upper gives five.
        assert_eq!(split_identifier("HTTPServer"), vec!["HTTP", "Server"]);
        assert_eq!(split_identifier("parseJSONBody"), vec!["parse", "JSON", "Body"]);
    }

    #[test]
    fn snake_and_kebab_and_dots_all_separate() {
        assert_eq!(split_identifier("refresh_token"), vec!["refresh", "token"]);
        assert_eq!(split_identifier("refresh-token"), vec!["refresh", "token"]);
        assert_eq!(split_identifier("std::fmt"), vec!["std", "fmt"]);
    }

    #[test]
    fn a_plain_name_has_nothing_to_split() {
        assert!(split_identifier("token").is_empty());
        assert!(split_identifier("TOKEN").is_empty());
        assert!(split_identifier("").is_empty());
    }

    #[test]
    fn a_digit_ends_a_word() {
        assert_eq!(split_identifier("parse2Url"), vec!["parse2", "Url"]);
    }

    #[test]
    fn a_script_without_case_is_not_chopped_up() {
        // Bengali has no upper and lower case, so there is no boundary to
        // find and the identifier must survive whole. A rule that split on
        // anything non-ASCII would shred it.
        assert!(split_identifier("টোকেন").is_empty());
        assert_eq!(
            split_identifier("টোকেন_রিফ্রেশ"),
            vec!["টোকেন", "রিফ্রেশ"]
        );
    }

    #[test]
    fn the_terms_carry_the_name_its_pieces_its_parent_and_its_path() {
        let terms = terms_for("refreshToken", Some("TokenStore"), "src/auth/token.rs");
        for expected in [
            "refreshToken",
            "refresh",
            "Token",
            "TokenStore",
            "Store",
            "src",
            "auth",
        ] {
            assert!(
                terms.split(' ').any(|word| word == expected),
                "{expected:?} missing from {terms:?}"
            );
        }
    }

    #[test]
    fn a_term_is_not_indexed_twice_in_two_cases() {
        // `token` arrives from the name's pieces and again from the file
        // stem. Indexed twice it would read to BM25 as a term of double the
        // importance, which is a ranking signal nobody chose.
        let terms = terms_for("refreshToken", None, "src/auth/token.rs");
        let tokens: Vec<&str> = terms
            .split(' ')
            .filter(|word| word.eq_ignore_ascii_case("token"))
            .collect();
        assert_eq!(tokens.len(), 1, "in {terms:?}");
    }

    #[test]
    fn the_extension_is_not_a_term() {
        let terms = terms_for("main", None, "src/main.rs");
        assert!(
            !terms.split(' ').any(|word| word == "rs"),
            "the extension is on every symbol in the language and so says nothing: {terms:?}"
        );
    }

    #[test]
    fn two_words_become_an_and_of_two_prefixes() {
        assert_eq!(match_query("refresh token").unwrap(), "\"refresh\"* \"token\"*");
    }

    #[test]
    fn a_camel_case_query_searches_for_its_pieces_too() {
        let query = match_query("refreshToken").unwrap();
        assert!(query.contains("\"refreshToken\"*"));
        assert!(query.contains("\"refresh\"*"));
        assert!(query.contains("\"Token\"*"));
    }

    #[test]
    fn fts5_operators_in_a_query_are_text_and_not_syntax() {
        // Each of these is a syntax error or a silent change of meaning if
        // the terms are not quoted. The tool must not fail because somebody
        // searched for a Rust type.
        for hostile in ["Result<T, E>", "NOT token", "a AND b", "foo*", "x OR y", "-flag", "a:b"] {
            let query = match_query(hostile).expect("a query with words in it");
            assert!(
                !query.contains("* *") && query.starts_with('"'),
                "{hostile:?} produced {query:?}"
            );
            // Every bare operator is inside quotes.
            for operator in ["NOT", "AND", "OR"] {
                assert!(
                    !query.contains(&format!(" {operator} ")),
                    "{hostile:?} produced a bare {operator}: {query:?}"
                );
            }
        }
    }

    #[test]
    fn a_query_of_pure_punctuation_is_no_query_at_all() {
        assert!(match_query("***").is_none());
        assert!(match_query("").is_none());
        assert!(match_query("   ").is_none());
    }

    #[test]
    fn a_non_latin_query_survives_into_the_match_expression() {
        let query = match_query("টোকেন").expect("a Bengali word is a word");
        assert!(query.contains("টোকেন"), "{query:?}");
    }

    #[test]
    fn a_question_widens_to_an_or_over_its_words() {
        let query = match_any("why does the token refresh fail on reload")
            .expect("eight words is a question");
        assert!(query.contains(" OR "), "{query:?}");
        assert!(query.contains("\"token\"*"), "{query:?}");
    }

    #[test]
    fn a_name_is_never_widened_however_many_pieces_it_splits_into() {
        assert_eq!(match_any("refreshTokenFromCache"), None);
        assert_eq!(match_any("oldName"), None);
    }

    #[test]
    fn a_short_phrase_is_not_a_question() {
        assert_eq!(match_any("refresh token"), None);
        assert_eq!(match_any("chunk the file"), None);
    }

    #[test]
    fn the_widened_query_is_as_safely_quoted_as_the_narrow_one() {
        // Same hostile input as the narrow case: the OR must not let an
        // FTS5 operator through that the AND would have quoted away.
        let query = match_any("find NOT a-b OR \"c\" in it").expect("seven words");
        for operator in ["AND", "NEAR"] {
            assert!(!query.contains(&format!(" {operator} ")), "{query:?}");
        }
        assert!(
            query.matches(" OR ").count() + 1 == query.matches("\"*").count(),
            "every term is one quoted term joined by OR: {query:?}"
        );
    }
}
