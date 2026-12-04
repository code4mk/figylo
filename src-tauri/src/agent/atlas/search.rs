//! `atlas_search` — the code itself, found by meaning.
//!
//! `atlas_symbol` answers *where is the thing called X*. This answers the
//! question that comes before it: **what in this repository does X**, when
//! nobody has written the word X anywhere. The two are complements and both
//! are kept: one reads a local file and costs nothing, this one costs a
//! vector and a round trip.
//!
//! ## Two searches, fused, then re-ranked here
//!
//! Milvus runs both halves of the hybrid search — the dense vector against
//! `dense`, the raw query text against the BM25-built `text_sparse` — and
//! fuses them with **reciprocal rank fusion**. What comes back is a ranking
//! by *similarity*, which is not the same thing as a ranking by *usefulness*,
//! and the gap between them is what this module is.
//!
//! RRF is kept at `k = 100` and not tuned by hand. `WeightedRanker` would let
//! us put a thumb on either half, and the task list is explicit that we do
//! not reach for it until phase 8's evaluation says to — a fusion tuned on a
//! hunch is a fusion tuned on whoever complained last.
//!
//! ## What the local re-rank knows that Milvus cannot
//!
//! Every fact below is already in SQLite, costs nothing to consult, and is
//! invisible to a vector index:
//!
//! | Rule | Why |
//! |---|---|
//! | A chunk whose **symbol name** matches the query goes up | Somebody asking "refresh token" who gets `refreshToken` back has their answer; similarity alone ranks a comment about tokens just as highly |
//! | **Tests go down**, unless the query asked for them | The house style names tests in whole sentences, so to BM25 a test is a better match for any question asked in words than the code it covers. The same defect `atlas_symbol` was fixed for, in a different index |
//! | **Recently-touched files go up** | What somebody is asking about is overwhelmingly what somebody has been working on |
//! | **At most two chunks per file** | Ten chunks of one file is one answer taking ten slots. The model can `read` the file; what it cannot do is see the other seven files |
//!
//! ## Nothing is quoted that might have moved
//!
//! The index is a snapshot and the files are not. A row whose file has
//! changed since it was indexed is **re-read from disk before it is shown**,
//! and if the chunk is no longer there it is dropped to a location with a
//! marker rather than quoted.
//!
//! This is the difference between a tool that is useful and one that is
//! dangerous. A confidently quoted body that no longer exists is worse than
//! no result: the model acts on it, the edit lands somewhere that has moved,
//! and nothing anywhere said the quote was old.

use std::collections::HashMap;
use std::path::Path;

use super::db::Db;
use super::walk;

/// One row as it came back from Milvus.
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    pub id: String,
    pub path: String,
    pub symbol: String,
    pub kind: String,
    pub lang: String,
    pub start_line: u32,
    pub end_line: u32,
    pub text: String,
    /// The fused score. Used for ordering inside a band and nothing else —
    /// an RRF score has no meaning anybody should be shown.
    pub score: f32,
}

/// How a hit stood up to being checked against the files on disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Freshness {
    /// The file has not moved since it was indexed. Quote it.
    Current,
    /// The file changed, and this chunk is still in it — the text here was
    /// re-read from disk, so it is current even though the row was not.
    Reread,
    /// The file changed and this chunk is no longer in it. **Location only**;
    /// the text must not be shown.
    Gone,
}

/// A hit, checked and placed.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub hit: Hit,
    pub freshness: Freshness,
}

/// Where the vectors are searched. A seam, because there is a network on the
/// other side of it and a test needs to stand there.
pub trait Searcher: Send + Sync {
    /// Hits for `query`, already fused by Milvus, in its order.
    fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>, String>;

    /// Where this searches, named — for an error somebody can act on.
    fn where_to(&self) -> String;
}

/// The two services, behind the one seam the tool knows about.
///
/// Synchronous, because the tools are: `session.rs` dispatches every tool
/// through `spawn_blocking`, so this blocks on a runtime handle rather than
/// being `async` itself. `web::Exa` set the pattern and the note there
/// explains it — `Handle::block_on` is allowed from a blocking thread and
/// panics inside an async one, which is exactly the distinction we want the
/// compiler and the runtime to enforce for us.
pub struct Remote {
    settings: super::settings::AtlasSettings,
    milvus_token: Option<String>,
    embedding_key: String,
    workspace: String,
    handle: tokio::runtime::Handle,
    /// The connection, opened on the first search and kept.
    ///
    /// A gRPC handshake and a version check per tool call would put a round
    /// trip in front of every question — and the version cannot have changed
    /// between two turns of one session.
    connected: std::sync::Mutex<Option<std::sync::Arc<super::store::Store>>>,
}

impl Remote {
    pub fn new(
        settings: super::settings::AtlasSettings,
        milvus_token: Option<String>,
        embedding_key: String,
        workspace: String,
        handle: tokio::runtime::Handle,
    ) -> Self {
        Self {
            settings,
            milvus_token,
            embedding_key,
            workspace,
            handle,
            connected: std::sync::Mutex::new(None),
        }
    }

    /// The connection, opening one if this is the first ask.
    ///
    /// A failure is **not** cached. Milvus coming back up between two turns
    /// is the ordinary case — somebody starts the container — and a cached
    /// failure would make the tool stay broken for the rest of the session
    /// with no way to retry but a restart.
    async fn store(&self) -> Result<std::sync::Arc<super::store::Store>, String> {
        if let Ok(guard) = self.connected.lock() {
            if let Some(store) = guard.as_ref() {
                return Ok(std::sync::Arc::clone(store));
            }
        }
        let opened = std::sync::Arc::new(
            super::store::Store::connect(&self.settings, self.milvus_token.as_deref()).await?,
        );
        if let Ok(mut guard) = self.connected.lock() {
            *guard = Some(std::sync::Arc::clone(&opened));
        }
        Ok(opened)
    }
}

impl Searcher for Remote {
    fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>, String> {
        if !self.settings.usable() {
            return Err(format!(
                "the atlas is not configured: still needs {}",
                self.settings.missing().join(", ")
            ));
        }

        self.handle.block_on(async {
            // The query is embedded with the same model the chunks were, or
            // the two vectors are not in the same space and the dense half
            // returns noise that looks like results.
            let embedder =
                super::embed::Embedder::new(&self.settings, self.embedding_key.clone())?;
            let embedded = embedder.embed(&[query.to_string()]).await?;
            let dense = embedded
                .vectors
                .into_iter()
                .next()
                .filter(|vector| !vector.is_empty())
                .ok_or("the embedding provider returned no vector for the query")?;

            self.store()
                .await?
                .search(&self.workspace, query, dense, limit)
                .await
        })
    }

    fn where_to(&self) -> String {
        super::settings::host_of(&self.settings.milvus_uri)
    }
}

/// The RRF constant. Fixed until phase 8 says otherwise, on purpose.
pub const RRF_K: i64 = 100;

/// How many rows to ask Milvus for, before the local re-rank thins them.
///
/// Deliberately more than we will show. The per-file cap and the test
/// demotion both *remove* rows, so asking for exactly ten and capping to two
/// a file can leave four results on a query that had thirty good ones.
pub const FETCH_MULTIPLIER: usize = 4;

/// Ten is where a list stops being something anybody reads.
pub const DEFAULT_LIMIT: usize = 10;
pub const MAX_LIMIT: usize = 20;

/// How many results get their body shown. See [`render`].
pub const WITH_BODIES: usize = 3;

/// Lines of one body, before it is elided in the middle.
pub const MAX_BODY_LINES: usize = 60;

/// At most this many chunks of any one file.
///
/// Two rather than one: the second is often the thing that makes the first
/// make sense — a function and its caller, a struct and its impl. Ten chunks
/// of one file is one answer occupying ten slots.
pub const PER_FILE: usize = 2;

/// A file changed within this long counts as recently touched.
const RECENT_SECONDS: i64 = 60 * 60 * 24 * 3;

/// Re-ranks what Milvus returned, using what SQLite already knows.
///
/// Stable within a band: the fused order is preserved among rows that score
/// the same locally, so two identical queries produce identical output and a
/// test can assert on it.
pub fn rerank(hits: Vec<Hit>, query: &str, facts: &Facts, limit: usize) -> Vec<Hit> {
    let wants_tests = asks_for_tests(query);
    let words = query_words(query);

    let mut scored: Vec<(usize, u8, std::cmp::Reverse<u32>, usize)> = hits
        .iter()
        .enumerate()
        .map(|(position, hit)| {
            let band = band_of(hit, &words, wants_tests, facts);
            // Position is the tie-break, which keeps the fused order inside
            // a band and makes the whole thing deterministic.
            (position, band, std::cmp::Reverse(0), position)
        })
        .collect();
    scored.sort_by_key(|(_, band, _, position)| (*band, *position));

    let mut seen: HashMap<&str, usize> = HashMap::new();
    let mut kept = Vec::with_capacity(limit);
    for (index, _, _, _) in scored {
        let hit = &hits[index];
        let count = seen.entry(hit.path.as_str()).or_insert(0);
        if *count >= PER_FILE {
            continue;
        }
        *count += 1;
        kept.push(hit.clone());
        if kept.len() >= limit {
            break;
        }
    }
    kept
}

/// Which band a hit lands in. Lower is better.
///
/// Bands rather than a weighted score, for the same reason `db.rs` ranks
/// symbols in bands: a weighted sum has coefficients, coefficients get tuned,
/// and nobody can say afterwards why a particular result moved. A band is a
/// rule somebody can read and argue with.
fn band_of(hit: &Hit, words: &[String], wants_tests: bool, facts: &Facts) -> u8 {
    let is_test = walk::is_test_path(&hit.path) || walk::is_test_symbol(&hit.path, None, &hit.symbol);
    if is_test && !wants_tests {
        // Down, never out. "Where is this tested" is a real question, and a
        // hidden result cannot be asked for.
        return 9;
    }

    let named = names_it(&hit.symbol, words);
    let recent = facts.recent(&hit.path);

    match (named, recent) {
        (true, true) => 0,
        (true, false) => 1,
        (false, true) => 2,
        (false, false) => 3,
    }
}

/// Whether this symbol is what the query asked for by name.
///
/// Compared on the **pieces** of the name rather than the whole, because the
/// query is in words and the symbol is not: "refresh token" has to match
/// `refreshToken`. `terms.rs` already splits identifiers for exactly this,
/// so the two sides agree by construction.
fn names_it(symbol: &str, words: &[String]) -> bool {
    if symbol.is_empty() || words.is_empty() {
        return false;
    }
    let pieces: Vec<String> = super::terms::split_identifier(symbol)
        .iter()
        .map(|piece| piece.to_lowercase())
        .collect();
    if pieces.is_empty() {
        return false;
    }
    // Every word of the query appears in the name. Not "any": one shared
    // word is what similarity already scores, and promoting on it would
    // promote everything.
    words
        .iter()
        .all(|word| pieces.iter().any(|piece| piece == word))
}

pub(crate) fn query_words(query: &str) -> Vec<String> {
    super::terms::split_identifier(query)
        .iter()
        .map(|word| word.to_lowercase())
        .filter(|word| word.len() > 1)
        .collect()
}

/// Whether the query is about tests, so they should not be pushed down.
///
/// A short, literal list rather than anything clever. The cost of missing a
/// phrasing is that tests rank where they always ranked; the cost of being
/// clever here is a rule nobody can predict.
fn asks_for_tests(query: &str) -> bool {
    let lowered = query.to_lowercase();
    ["test", "tests", "spec", "specs", "tested", "testing"]
        .iter()
        .any(|word| {
            lowered
                .split(|c: char| !c.is_alphanumeric())
                .any(|piece| piece == *word)
        })
}

/// What SQLite knows about this project that Milvus does not.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// Path to when it was last modified, from the walk.
    touched: HashMap<String, i64>,
    now: i64,
}

impl Facts {
    /// Everything needed for one re-rank, read in one go.
    pub fn read(db: &Db, workspace: &str) -> Self {
        Self {
            touched: db
                .files(workspace)
                .unwrap_or_default()
                .into_values()
                .map(|row| (row.path, row.mtime))
                .collect(),
            now: super::now(),
        }
    }

    pub fn recent(&self, path: &str) -> bool {
        self.touched
            .get(path)
            .is_some_and(|mtime| self.now - mtime < RECENT_SECONDS)
    }

    /// For tests: a project where these paths were touched a moment ago.
    #[cfg(test)]
    pub fn with_recent(paths: &[&str]) -> Self {
        let now = super::now();
        Self {
            touched: paths.iter().map(|path| (path.to_string(), now)).collect(),
            now,
        }
    }
}

/// Checks each hit against the file it came from, and re-reads what moved.
///
/// The check itself is the one the scan uses — size and mtime against the
/// stored row — so a repository nobody has touched costs one `stat` a file
/// and opens nothing. Only a file that has actually changed is read and
/// re-chunked.
///
/// A chunk id is a hash of its own text, so **a chunk that is still on disk
/// under the same id is current by definition.** That is what makes this
/// cheap enough to do at all: there is no diffing, only a lookup.
pub fn check(hits: Vec<Hit>, root: &Path, db: &Db, workspace: &str) -> Vec<Placed> {
    let stored = db.files(workspace).unwrap_or_default();
    // One re-chunk per changed file, however many of its chunks are in the
    // results. The per-file cap means this is at most two.
    let mut rechunked: HashMap<String, HashMap<String, String>> = HashMap::new();

    hits.into_iter()
        .map(|hit| {
            let moved = match stored.get(&hit.path) {
                Some(row) => !still_matches(root, &hit.path, row),
                // No row at all: the file is not in the index any more, so
                // nothing here can vouch for the text.
                None => true,
            };

            if !moved {
                return Placed {
                    hit,
                    freshness: Freshness::Current,
                };
            }

            let fresh = rechunked
                .entry(hit.path.clone())
                .or_insert_with(|| {
                    super::chunks_on_disk(root, &hit.path)
                        .unwrap_or_default()
                        .into_iter()
                        .map(|(id, chunk)| (id, chunk.text))
                        .collect()
                })
                .get(&hit.id)
                .cloned();

            match fresh {
                Some(text) => Placed {
                    hit: Hit { text, ..hit },
                    freshness: Freshness::Reread,
                },
                None => Placed {
                    hit: Hit {
                        text: String::new(),
                        ..hit
                    },
                    freshness: Freshness::Gone,
                },
            }
        })
        .collect()
}

/// Whether the file on disk is still the one that was indexed.
fn still_matches(root: &Path, path: &str, row: &super::db::FileRow) -> bool {
    let Ok(meta) = std::fs::metadata(root.join(path)) else {
        return false;
    };
    // `walk::modified_millis`, not a second conversion written here. The
    // first version of this used seconds, which made every unchanged file
    // read as changed — silently, with nothing failing and the output
    // quietly getting worse.
    meta.len() == row.size && walk::modified_millis(&meta) == row.mtime
}

/// The results, graded: bodies for the first few, one line for the rest.
///
/// **The grading is the whole budget argument.** Ten bodies at sixty lines
/// is six hundred lines, which is most of a context window spent on a list
/// somebody is choosing from. Three bodies answer the question outright most
/// of the time; the other seven are there so that when they do not, the model
/// knows where to `read` next. A typical result comes in under ~1,500 tokens
/// and the test says so.
pub fn render(placed: &[Placed]) -> String {
    let mut out = String::new();

    for (rank, one) in placed.iter().enumerate() {
        let Placed { hit, freshness } = one;
        let where_it_is = format!("{}:{}-{}", hit.path, hit.start_line, hit.end_line);
        let what = if hit.symbol.is_empty() {
            hit.kind.clone()
        } else {
            format!("{} {}", hit.kind, hit.symbol)
        };

        if *freshness == Freshness::Gone {
            /*
              The whole reason this module checks anything.

              The chunk was indexed and the file has since moved past it. The
              location is still worth having — it is where the thing used to
              be, which is usually within a few lines of where it is now —
              but the text is not, and saying so costs six words.
            */
            out.push_str(&format!(
                "{where_it_is} {what} — changed since indexing; read it\n"
            ));
            continue;
        }

        if rank < WITH_BODIES {
            out.push_str(&format!("{where_it_is} {what}\n"));
            out.push_str(&elide(&hit.text, MAX_BODY_LINES));
            out.push('\n');
        } else {
            out.push_str(&format!("{where_it_is} {what}\n"));
        }
    }

    out
}

/// A body capped in the middle rather than at the end.
///
/// The middle, because a function's first lines are its signature and its
/// last are what it returns — the two parts most likely to answer the
/// question. Cutting the tail throws away the half that says what came of
/// it all.
fn elide(text: &str, max: usize) -> String {
    let lines: Vec<&str> = text.lines().collect();
    if lines.len() <= max {
        return lines.join("\n");
    }
    let head = max * 2 / 3;
    let tail = max - head;
    let dropped = lines.len() - max;

    let mut out: Vec<String> = lines[..head].iter().map(|l| l.to_string()).collect();
    out.push(format!("… {dropped} lines elided …"));
    out.extend(lines[lines.len() - tail..].iter().map(|l| l.to_string()));
    out.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(path: &str, symbol: &str, score: f32) -> Hit {
        Hit {
            id: format!("{path}:{symbol}"),
            path: path.to_string(),
            symbol: symbol.to_string(),
            kind: "function".into(),
            lang: "rust".into(),
            start_line: 1,
            end_line: 10,
            text: format!("fn {symbol}() {{}}"),
            score,
        }
    }

    fn paths(hits: &[Hit]) -> Vec<&str> {
        hits.iter().map(|hit| hit.path.as_str()).collect()
    }

    #[test]
    fn a_symbol_the_query_named_comes_first() {
        // Similarity alone ranks a comment about tokens as highly as the
        // function that refreshes one. This is the rule that fixes that.
        let hits = vec![
            hit("src/notes.rs", "tokenNotes", 0.9),
            hit("src/auth.rs", "refreshToken", 0.5),
        ];
        let ranked = rerank(hits, "refresh token", &Facts::default(), 10);
        assert_eq!(paths(&ranked), vec!["src/auth.rs", "src/notes.rs"]);
    }

    #[test]
    fn a_question_in_words_matches_a_camel_case_name() {
        // The point of comparing the pieces rather than the whole string.
        let hits = vec![
            hit("src/other.rs", "unrelated", 0.9),
            hit("src/http.rs", "parse_header_value", 0.1),
        ];
        let ranked = rerank(hits, "parse header value", &Facts::default(), 10);
        assert_eq!(ranked[0].path, "src/http.rs");
    }

    #[test]
    fn one_shared_word_is_not_a_name_match() {
        // Promoting on any shared word promotes everything, and the band
        // stops meaning anything.
        let hits = vec![hit("src/a.rs", "tokenBucket", 0.5)];
        let ranked = rerank(hits, "refresh token", &Facts::default(), 10);
        // Still returned — just not promoted over anything.
        assert_eq!(ranked.len(), 1);
        assert!(!names_it("tokenBucket", &query_words("refresh token")));
    }

    #[test]
    fn tests_go_down_unless_the_query_asked_for_them() {
        /*
          The same defect `atlas_symbol` was fixed for, in a different index:
          the house style names a test in a whole sentence, so to BM25 a test
          is a better match for any question asked in words than the code it
          covers.
        */
        let hits = vec![
            hit("src/auth_test.rs", "a_token_is_refreshed_when_it_expires", 0.9),
            hit("src/auth.rs", "refresh", 0.2),
        ];

        let ranked = rerank(hits.clone(), "how is a token refreshed", &Facts::default(), 10);
        assert_eq!(ranked[0].path, "src/auth.rs");
        // Down, never out: "where is this tested" is a real question.
        assert_eq!(ranked.len(), 2);

        let asked = rerank(hits, "token refresh tests", &Facts::default(), 10);
        assert_eq!(asked[0].path, "src/auth_test.rs");
    }

    #[test]
    fn a_recently_touched_file_outranks_an_identical_one_that_is_cold() {
        // What somebody is asking about is overwhelmingly what somebody has
        // been working on.
        let hits = vec![hit("src/cold.rs", "handle", 0.9), hit("src/warm.rs", "handle", 0.9)];
        let ranked = rerank(hits, "handling", &Facts::with_recent(&["src/warm.rs"]), 10);
        assert_eq!(ranked[0].path, "src/warm.rs");
    }

    #[test]
    fn one_file_never_takes_more_than_two_slots() {
        // Ten chunks of one file is one answer occupying ten slots, and the
        // model cannot see the seven files it crowded out.
        let hits: Vec<Hit> = (0..8)
            .map(|n| hit("src/big.rs", &format!("thing{n}"), 0.9))
            .chain((0..3).map(|n| hit(&format!("src/other{n}.rs"), "thing", 0.1)))
            .collect();

        let ranked = rerank(hits, "thing", &Facts::default(), 10);
        let from_big = ranked.iter().filter(|h| h.path == "src/big.rs").count();

        assert_eq!(from_big, PER_FILE);
        assert_eq!(ranked.len(), 5, "{:?}", paths(&ranked));
    }

    #[test]
    fn the_same_query_twice_gives_the_same_order() {
        // Two identical sessions must produce identical transcripts, or
        // nothing above this can be tested and nothing can be cached.
        let hits: Vec<Hit> = (0..20)
            .map(|n| hit(&format!("src/f{n}.rs"), "same", 0.5))
            .collect();

        let once = rerank(hits.clone(), "same thing", &Facts::default(), 10);
        let twice = rerank(hits, "same thing", &Facts::default(), 10);
        assert_eq!(paths(&once), paths(&twice));
    }

    #[test]
    fn asking_for_nothing_returns_nothing_rather_than_panicking() {
        assert!(rerank(Vec::new(), "", &Facts::default(), 10).is_empty());
        assert!(!asks_for_tests(""));
        assert!(query_words("").is_empty());
    }

    #[test]
    fn a_word_that_merely_contains_test_is_not_a_question_about_tests() {
        // `latest`, `contest`, `testament`. Matched on whole words, which is
        // why this splits rather than using `contains`.
        assert!(!asks_for_tests("the latest token"));
        assert!(!asks_for_tests("contest winner"));
        assert!(asks_for_tests("where is this tested"));
        assert!(asks_for_tests("auth.test.ts"));
    }

    /* ─── Grading and quoting ───────────────────────────────────────────── */

    fn placed(path: &str, text: &str, freshness: Freshness) -> Placed {
        Placed {
            hit: Hit {
                text: text.to_string(),
                ..hit(path, "thing", 0.5)
            },
            freshness,
        }
    }

    #[test]
    fn the_first_few_get_bodies_and_the_rest_get_a_line() {
        let rows: Vec<Placed> = (0..8)
            .map(|n| placed(&format!("src/f{n}.rs"), "fn a() {}\nfn b() {}", Freshness::Current))
            .collect();
        let shown = render(&rows);

        // Three bodies.
        assert_eq!(shown.matches("fn a() {}").count(), WITH_BODIES);
        // And every one of the eight is at least located.
        for n in 0..8 {
            assert!(shown.contains(&format!("src/f{n}.rs:1-10")), "{shown}");
        }
    }

    #[test]
    fn a_chunk_whose_file_moved_past_it_is_located_and_not_quoted() {
        /*
          The failure this whole module exists to prevent. A confidently
          quoted body that no longer exists is worse than no result: the
          model acts on it, the edit lands somewhere that has moved, and
          nothing anywhere said the quote was old.
        */
        let rows = vec![placed("src/gone.rs", "fn old() {}", Freshness::Gone)];
        let shown = render(&rows);

        assert!(!shown.contains("fn old()"), "{shown}");
        assert!(shown.contains("src/gone.rs:1-10"), "{shown}");
        assert!(shown.contains("changed since indexing"), "{shown}");
    }

    #[test]
    fn a_long_body_is_cut_in_the_middle_and_says_how_much() {
        // The middle, because a function's signature and its return are the
        // two parts most likely to answer the question.
        let body: String = (1..=200).map(|n| format!("line {n}\n")).collect();
        let cut = elide(&body, MAX_BODY_LINES);

        assert!(cut.contains("line 1\n"), "{cut}");
        assert!(cut.contains("line 200"), "the tail was thrown away");
        assert!(cut.contains("140 lines elided"), "{cut}");
        assert_eq!(cut.lines().count(), MAX_BODY_LINES + 1);
    }

    #[test]
    fn a_body_inside_the_cap_is_left_whole() {
        let body = "fn a() {}\nfn b() {}";
        assert_eq!(elide(body, MAX_BODY_LINES), body);
    }

    #[test]
    fn a_typical_result_fits_in_the_budget() {
        /*
          The number the task list asks for by name. Ten results, three with
          forty-line bodies — a realistic good answer — has to come in under
          about 1,500 tokens, or this tool costs more than the grep it
          replaces.
        */
        let body: String = (1..=40).map(|n| format!("    let value_{n} = compute(n);\n")).collect();
        let rows: Vec<Placed> = (0..DEFAULT_LIMIT)
            .map(|n| placed(&format!("src/module/file{n}.rs"), &body, Freshness::Current))
            .collect();

        let tokens = super::super::super::tools::output::approx_tokens(&render(&rows));
        assert!(tokens < 1_500, "a typical result is {tokens} tokens");
    }

    /* ─── Against real files ────────────────────────────────────────────── */

    fn scratch(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("figy-atlas-search-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        root
    }

    #[test]
    fn an_untouched_file_is_quoted_as_it_stands() {
        let root = scratch("untouched");
        std::fs::write(root.join("src/a.rs"), "fn alpha() -> u8 { 1 }\n").unwrap();

        let atlas = super::super::Atlas::in_memory().unwrap();
        let workspace = super::super::Atlas::workspace_id(&root);
        atlas.scan(&root, &super::super::Watch::none()).unwrap();

        let chunks = super::super::chunks_on_disk(&root, "src/a.rs").unwrap();
        let (id, chunk) = chunks.first().cloned().expect("a chunk");

        let checked = check(
            vec![Hit {
                id,
                text: chunk.text.clone(),
                ..hit("src/a.rs", "alpha", 0.9)
            }],
            &root,
            atlas.db(),
            &workspace,
        );

        assert_eq!(checked[0].freshness, Freshness::Current);
        assert_eq!(checked[0].hit.text, chunk.text);
    }

    #[test]
    fn a_chunk_that_survived_an_edit_elsewhere_is_re_read_rather_than_dropped() {
        /*
          The case that makes this worth doing rather than just marking
          everything in a changed file as stale. Somebody edits the bottom of
          a file; the function at the top is untouched and still perfectly
          quotable. Dropping it would make the tool useless in any repository
          somebody is actually working in.
        */
        let root = scratch("edited-elsewhere");
        std::fs::write(
            root.join("src/a.rs"),
            "fn alpha() -> u8 { 1 }\n\nfn omega() -> u8 { 2 }\n",
        )
        .unwrap();

        let atlas = super::super::Atlas::in_memory().unwrap();
        let workspace = super::super::Atlas::workspace_id(&root);
        atlas.scan(&root, &super::super::Watch::none()).unwrap();

        let before = super::super::chunks_on_disk(&root, "src/a.rs").unwrap();
        let (alpha_id, alpha) = before
            .iter()
            .find(|(_, chunk)| chunk.symbol.as_deref() == Some("alpha"))
            .cloned()
            .expect("alpha");

        // Edit the other end of the file, and make sure the stat changes.
        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(
            root.join("src/a.rs"),
            "fn alpha() -> u8 { 1 }\n\nfn omega() -> u8 { 99999 }\n",
        )
        .unwrap();

        let checked = check(
            vec![Hit {
                id: alpha_id,
                text: alpha.text.clone(),
                ..hit("src/a.rs", "alpha", 0.9)
            }],
            &root,
            atlas.db(),
            &workspace,
        );

        assert_eq!(checked[0].freshness, Freshness::Reread);
        assert!(checked[0].hit.text.contains("alpha"), "{:?}", checked[0].hit.text);
    }

    #[test]
    fn a_chunk_the_file_no_longer_holds_is_dropped_to_a_location() {
        let root = scratch("rewritten");
        std::fs::write(root.join("src/a.rs"), "fn alpha() -> u8 { 1 }\n").unwrap();

        let atlas = super::super::Atlas::in_memory().unwrap();
        let workspace = super::super::Atlas::workspace_id(&root);
        atlas.scan(&root, &super::super::Watch::none()).unwrap();

        let (id, chunk) = super::super::chunks_on_disk(&root, "src/a.rs")
            .unwrap()
            .first()
            .cloned()
            .expect("a chunk");

        std::thread::sleep(std::time::Duration::from_millis(1100));
        std::fs::write(root.join("src/a.rs"), "fn completely_different() {}\n").unwrap();

        let checked = check(
            vec![Hit {
                id,
                text: chunk.text,
                ..hit("src/a.rs", "alpha", 0.9)
            }],
            &root,
            atlas.db(),
            &workspace,
        );

        assert_eq!(checked[0].freshness, Freshness::Gone);
        assert!(checked[0].hit.text.is_empty(), "stale text survived the check");
    }

    #[test]
    fn a_file_that_was_deleted_is_a_location_and_not_a_quote() {
        let root = scratch("deleted");
        std::fs::write(root.join("src/a.rs"), "fn alpha() -> u8 { 1 }\n").unwrap();

        let atlas = super::super::Atlas::in_memory().unwrap();
        let workspace = super::super::Atlas::workspace_id(&root);
        atlas.scan(&root, &super::super::Watch::none()).unwrap();
        std::fs::remove_file(root.join("src/a.rs")).unwrap();

        let checked = check(
            vec![Hit {
                id: "whatever".into(),
                text: "fn alpha() -> u8 { 1 }".into(),
                ..hit("src/a.rs", "alpha", 0.9)
            }],
            &root,
            atlas.db(),
            &workspace,
        );

        assert_eq!(checked[0].freshness, Freshness::Gone);
        assert!(checked[0].hit.text.is_empty());
    }
}
