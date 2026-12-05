//! `atlas_symbol` — where something is declared, asked in words.
//!
//! The gap this closes is the one `TOOLS.md` calls *"the gap worth closing
//! first"*. Between `grep`, which finds every mention of a name, and
//! `definition`, which needs a file and a line and column you do not have
//! yet, there was no way to ask the obvious first question of a codebase:
//! **where is the thing that does X?**
//!
//! | Question | `grep` answers with | this answers with |
//! |---|---|---|
//! | Where is `refreshToken` declared? | every call site, every import, the tests | **the declaration** |
//! | What refreshes the token? | nothing — that string is not in the file | **`refreshToken`, with its signature** |
//! | What structs are there? | a regex you have to write | **`kind: "struct"`** |
//!
//! The second row is the one that is new. `grep` matches text, so a question
//! in words only works if somebody happened to write those words. The index
//! holds each symbol under its name, the pieces of its name, its parent and
//! its path — see `atlas/terms.rs` — so "refresh token" finds `refreshToken`
//! and "atlas walker" finds the function in `atlas/walk.rs`.
//!
//! ## No language server required, and that is the point
//!
//! `definition` and `references` are better answers when they are available.
//! They need a server running, a file open, and a position in it. This needs
//! a SQLite file: it works on the first turn of a session, in a repository
//! whose language has no server installed, and across every language at once.
//!
//! ## What it deliberately does not return
//!
//! Bodies. A declaration is a path, a line and a signature — about 15 tokens
//! — and forty of them is cheaper than one `read`. The model that wants the
//! body has the path and the line to `read` it with, and by then it is
//! reading the right file. Returning bodies here would make the common case
//! (*which of these four is it?*) pay for the rare one.

use serde_json::{json, Value};

use super::output::{cap_lines, clip_line, clip_part, headline, headline_with, MAX_HEADLINE};
use super::{arg_str, arg_usize, Class, Tool, ToolContext, ToolError, ToolOutput, ToolSpec};
use crate::agent::atlas::search;
use crate::agent::atlas::service::State;

/// Enough to choose from, few enough to stay cheap.
///
/// At roughly 15 tokens a line, forty is about 600 — a tenth of what reading
/// the four candidate files would cost, and past it nobody is choosing from a
/// list any more.
const DEFAULT_LIMIT: usize = 20;
const MAX_LIMIT: usize = 40;

/// The kinds the parser emits, as the model is told about them.
///
/// Spelled out in the schema rather than left open, because a model guessing
/// `"fn"` or `"Function"` gets silence from an exact-match filter, and
/// silence here reads as *there are none*.
const KINDS: &[&str] = &[
    "function",
    "method",
    "class",
    "struct",
    "enum",
    "trait",
    "interface",
    "type",
    "module",
    "const",
    "macro",
];

pub struct AtlasSymbol;

impl Tool for AtlasSymbol {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "atlas_symbol",
            description: "Where something is declared, searched by meaning rather than by \
                text. Ask in words — \"refresh token\", \"atlas walker\" — and get \
                declarations with their signatures, not every mention. Finds \
                refreshToken from \"refresh token\", which grep cannot. Prefer it to \
                grepping a name when you want the definition, and to `definition` when \
                you do not already have a file and a line. Returns locations, never \
                bodies: read the file once this has told you which one.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "What you are looking for, in words or as a name."
                    },
                    "kind": {
                        "type": "string",
                        "description": "Only this sort of declaration.",
                        "enum": KINDS
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Most results to return. Defaults to 20, caps at 40."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
            class: Class::Read,
        }
    }

    fn call(&self, ctx: &ToolContext, args: &Value) -> Result<ToolOutput, ToolError> {
        let query = arg_str(args, "query", "atlas_symbol")?;
        let kind = args.get("kind").and_then(Value::as_str);
        let limit = arg_usize(args, "limit", DEFAULT_LIMIT, MAX_LIMIT);
        let atlas = ctx.atlas("atlas_symbol")?;
        let subject = clip_part(query.trim(), 60);

        if let Some(kind) = kind {
            if !KINDS.contains(&kind) {
                return Err(format!(
                    "atlas_symbol: no such kind: {kind} — one of {}",
                    KINDS.join(", ")
                ));
            }
        }

        // An index that has never been asked for is started by asking. The
        // app starts one when a session opens; this is for every other
        // caller, and it costs nothing when one is already running.
        if atlas.state() == State::Cold {
            atlas.start();
        }

        /*
          Degrading out loud.

          The tempting alternative is to return an empty list while the scan
          runs, and it is a trap: a model reads "no results" as *this does
          not exist in the repository* and acts on it. One wrong answer of
          that kind is worse than fifty honest refusals, because it is
          indistinguishable from a true one.

          So the unready states each say what they are and where to go
          instead. The cost is about twenty tokens.
        */
        let state = atlas.state();
        match &state {
            State::Indexing { .. } | State::Cold => {
                let progress = state
                    .percent()
                    .map(|percent| format!("still indexing ({percent}%)"))
                    .unwrap_or_else(|| "still indexing".to_string());
                return Ok(ToolOutput::line(headline(
                    &subject,
                    &format!("{progress} — use grep for now"),
                )));
            }
            State::Failed(why) => {
                return Ok(ToolOutput::line(headline(
                    &subject,
                    &clip_line(&format!("index unavailable: {why} — use grep"), MAX_HEADLINE),
                )));
            }
            State::Ready { .. } => {}
        }

        let found = atlas
            .search(&query, kind, limit)
            .map_err(|e| format!("atlas_symbol: {e}"))?;

        if found.is_empty() {
            // Said as a fact about the index rather than about the world.
            // "No declaration matches" invites a different query; "it does
            // not exist" would be a claim this tool cannot make — a symbol
            // in a language with no grammar has no row here.
            return Ok(ToolOutput::line(headline(
                &subject,
                "no declaration matches — try grep for text, or fewer words",
            )));
        }

        let total = found.len();
        let files = {
            let mut paths: Vec<&str> = found.iter().map(|(path, _)| path.as_str()).collect();
            paths.sort_unstable();
            paths.dedup();
            paths.len()
        };

        let lines: Vec<String> = found
            .iter()
            .map(|(path, symbol)| {
                // `path:line` first, because that is what the next call —
                // `read`, `definition` — has to be given, and a transcript
                // is scanned down its left edge.
                let mut line = format!("{path}:{} {}", symbol.line, symbol.kind);
                if let Some(parent) = &symbol.parent {
                    line.push_str(&format!(" {parent}."));
                    line.push_str(&symbol.name);
                } else {
                    line.push(' ');
                    line.push_str(&symbol.name);
                }
                if !symbol.signature.is_empty() && symbol.signature != symbol.name {
                    line.push_str(" · ");
                    line.push_str(&clip_line(&symbol.signature, 120));
                }
                line
            })
            .collect();

        let (lines, note) = cap_lines(lines, MAX_LIMIT, "narrow the query or set `kind`");

        let mut body = lines.join("\n");
        if let Some(note) = note {
            body.push('\n');
            body.push_str(&note);
        }
        body.push('\n');

        let outcome = if total == 1 {
            "1 declaration".to_string()
        } else {
            format!("{total} declarations")
        };
        // `(index)` because a model should know an index can lag the files,
        // where a language server cannot. It is five tokens and it is the
        // difference between trusting this and verifying it.
        let scale = if files == 1 {
            "1 file (index)".to_string()
        } else {
            format!("{files} files (index)")
        };

        Ok(
            ToolOutput::new(headline_with(&subject, &outcome, &scale), body).with_detail(json!({
                "query": query,
                "kind": kind,
                "results": found
                    .iter()
                    .map(|(path, symbol)| json!({
                        "path": path,
                        "line": symbol.line,
                        "column": symbol.col,
                        "name": symbol.name,
                        "kind": symbol.kind,
                        "parent": symbol.parent,
                        "signature": symbol.signature,
                    }))
                    .collect::<Vec<_>>(),
            })),
        )
    }
}

/* ─── `atlas_search` ─────────────────────────────────────────────────────── */

/// Enough to choose from; past ten nobody is choosing.
const SEARCH_DEFAULT: usize = search::DEFAULT_LIMIT;
const SEARCH_MAX: usize = search::MAX_LIMIT;

/// `atlas_search` — the code itself, found by meaning.
///
/// The sibling of [`AtlasSymbol`], and the difference between them is the
/// difference between a name and a thing:
///
/// | Question | `atlas_symbol` | `atlas_search` |
/// |---|---|---|
/// | Where is `refreshToken`? | **the declaration** | the function, with its body |
/// | How does this app refresh tokens? | the one symbol, if it is named that | **the code that does it, wherever it is and whatever it is called** |
/// | Where do we retry a failed request? | nothing, unless something is called `retry` | **the loop that backs off**, named `attempt_again` |
///
/// The third row is the one that is new, and it is the whole argument. A
/// name search needs somebody to have chosen the word you are thinking of. A
/// vector search does not — which is why this one costs an embedding and a
/// round trip, and the other one is free.
///
/// ## It is not in the registry unless the feature is on
///
/// This tool spends money on every call. It exists in the model's tool list
/// only when the atlas is switched on and configured — see
/// `tools::LOCAL_ATLAS_TOOLS` — and even then it needs a `Searcher` in the
/// context. Two locks, because one of them is a list the model never sees
/// being wrong and the other is a line of code somebody could delete.
pub struct AtlasSearch;

impl Tool for AtlasSearch {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "atlas_search",
            description: "The code that does something, found by meaning rather than by \
                name. Ask what you would ask a colleague — \"how does this app refresh \
                tokens\", \"where do we retry a failed request\" — and get the relevant \
                code with its bodies, from across the repository at once. Use it when \
                you do not know what the thing is called, which is most of the time on \
                an unfamiliar codebase. Use atlas_symbol instead when you know the name \
                and want the declaration, and grep when you want every occurrence of an \
                exact string.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "query": {
                        "type": "string",
                        "description": "What you want the code to do, in a sentence."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Most results to return. Defaults to 10, caps at 20."
                    }
                },
                "required": ["query"],
                "additionalProperties": false
            }),
            // Read, not Net, and that is a decision rather than an oversight.
            // `Class::Net` makes the window ask before every call, and this
            // is a search the model will run several times a turn on a
            // feature the person switched on knowing what it costs. The
            // asking happened once, in the settings dialog, with a price on
            // it — see `atlas/settings.rs`.
            class: Class::Read,
        }
    }

    fn call(&self, ctx: &ToolContext, args: &Value) -> Result<ToolOutput, ToolError> {
        let query = arg_str(args, "query", "atlas_search")?;
        let limit = arg_usize(args, "limit", SEARCH_DEFAULT, SEARCH_MAX);
        let subject = clip_part(query.trim(), 60);
        let searcher = ctx.searcher("atlas_search")?;
        let atlas = ctx.atlas("atlas_search")?;

        /*
          Ask for more than will be shown.

          The per-file cap and the test demotion both *remove* rows, so
          asking for exactly ten and then capping to two a file can leave
          four results on a query that had thirty good ones. The extra rows
          cost Milvus almost nothing — they are already ranked — and they
          are thrown away here rather than sent anywhere.
        */
        let found = match searcher.search(&query, limit * search::FETCH_MULTIPLIER) {
            Ok(found) => found,
            Err(why) => {
                /*
                  Degrading out loud, and naming where it could not reach.

                  A one-line result rather than a hard error, because the
                  turn should continue: `atlas_symbol` and `grep` both still
                  work, and a model told which ones still work uses them. A
                  `ToolError` here would end the call with a stack trace
                  where a sentence belongs.
                */
                let where_to = searcher.where_to();
                // The host and the way out go in the headline, which is what
                // gets read; the server's own words go in the body, which is
                // what gets debugged. Both in the headline and it does not
                // fit — `assert_headline` caught exactly that.
                return Ok(ToolOutput::new(
                    headline(
                        &subject,
                        &clip_line(
                            &format!("{where_to} unreachable — use atlas_symbol or grep"),
                            MAX_HEADLINE.saturating_sub(subject.chars().count() + 4),
                        ),
                    ),
                    format!("{where_to}: {}\n", clip_line(&why, 200)),
                ));
            }
        };

        if found.is_empty() {
            /*
              An empty answer has two causes and they want opposite
              replies, so it says which.

              The index is **per project**: a workspace id is the hash of
              the folder, rows carry it, and every search filters on it. So
              somebody who embedded one repository and opened another gets
              a perfectly working search over nothing at all. Told only
              "nothing matches, try grep", a model does exactly that,
              learns the tool is useless, and never calls it again — on a
              repository whose owner is paying for an index of a different
              one.
            */
            if atlas
                .atlas()
                .db()
                .embedded_count(atlas.workspace())
                .is_ok_and(|embedded| embedded == 0)
            {
                // The headline is what gets read and is capped; the reason
                // goes in the body, which is what gets acted on.
                return Ok(ToolOutput::new(
                    headline(&subject, "this project is not embedded — use grep"),
                    "The vector index holds one project per folder, and this folder has \
                     nothing in it. Another project being indexed does not help here. \
                     `atlas_symbol` and `grep` both work regardless.\n"
                        .to_string(),
                ));
            }

            // About the index, not about the world. Nothing here can say a
            // thing does not exist: a file whose language has no grammar has
            // chunks but no symbols, and a chunk never embedded has neither.
            return Ok(ToolOutput::line(headline(
                &subject,
                "nothing in the index matches — try grep, or fewer words",
            )));
        }

        let facts = search::Facts::read(atlas.atlas().db(), atlas.workspace());
        let ranked = search::rerank(found, &query, &facts, limit);
        // And only now is anything quoted. See `atlas/search.rs`: a body
        // that was indexed before an edit is checked against the file, and
        // re-read or withheld.
        let placed = search::check(ranked, atlas.root(), atlas.atlas().db(), atlas.workspace());

        let files = {
            let mut paths: Vec<&str> = placed.iter().map(|one| one.hit.path.as_str()).collect();
            paths.sort_unstable();
            paths.dedup();
            paths.len()
        };
        let stale = placed
            .iter()
            .filter(|one| one.freshness == search::Freshness::Gone)
            .count();

        let body = search::render(&placed);

        let outcome = if placed.len() == 1 {
            "1 passage".to_string()
        } else {
            format!("{} passages", placed.len())
        };
        // The count of withheld bodies rides in the headline rather than
        // only in the body, because it changes how much the whole result
        // should be trusted and a headline is what gets read.
        let scale = match (files, stale) {
            (1, 0) => "1 file".to_string(),
            (files, 0) => format!("{files} files"),
            (files, stale) => format!("{files} files, {stale} changed since indexing"),
        };

        Ok(
            ToolOutput::new(headline_with(&subject, &outcome, &scale), body).with_detail(json!({
                "query": query,
                "results": placed
                    .iter()
                    .map(|one| json!({
                        "path": one.hit.path,
                        "startLine": one.hit.start_line,
                        "endLine": one.hit.end_line,
                        "symbol": one.hit.symbol,
                        "kind": one.hit.kind,
                        "stale": one.freshness == search::Freshness::Gone,
                    }))
                    .collect::<Vec<_>>(),
            })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::atlas::service::Indexer;
    use crate::agent::tools::assert_headline;
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("figy-atlas-tool-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        root
    }

    /// A project with a handful of declarations and a lot of mentions of one
    /// of them — the shape that makes `grep` the wrong tool.
    fn project(name: &str) -> PathBuf {
        let root = scratch(name);
        std::fs::write(
            root.join("src/auth.rs"),
            "struct TokenStore { inner: u8 }\n\
             impl TokenStore {\n\
             fn refreshToken(&mut self) -> u8 { 1 }\n\
             }\n\
             fn parseHeader() -> u8 { 2 }\n",
        )
        .unwrap();
        // Forty mentions of the name, and not one of them a declaration.
        let mentions = (0..40)
            .map(|n| format!("fn caller{n}() -> u8 {{ refreshToken() }}"))
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(root.join("src/callers.rs"), mentions).unwrap();
        root
    }

    fn ready(name: &str) -> (ToolContext, Arc<Indexer>) {
        let root = project(name);
        let indexer = Arc::new(Indexer::in_memory(root.clone()).unwrap());
        indexer.finish(indexer.scan_now());
        assert!(indexer.state().is_ready(), "{:?}", indexer.state());
        (
            ToolContext::new(root).with_atlas(Arc::clone(&indexer)),
            indexer,
        )
    }

    #[test]
    fn forty_grep_hits_for_a_name_become_one_declaration() {
        // The acceptance criterion, stated as a test. `grep refreshToken`
        // returns 41 lines here; this returns the one that declares it.
        let (ctx, _indexer) = ready("declarations");
        let out = AtlasSymbol
            .call(&ctx, &json!({ "query": "refreshToken" }))
            .unwrap();

        assert_headline(&out);
        assert!(out.headline.contains("1 declaration"), "{:?}", out.headline);
        assert!(out.body.contains("src/auth.rs:3"), "{}", out.body);
        assert!(
            !out.body.contains("callers.rs"),
            "a call site got in: {}",
            out.body
        );
    }

    #[test]
    fn a_question_in_words_finds_a_camel_case_declaration() {
        let (ctx, _indexer) = ready("words");
        let out = AtlasSymbol
            .call(&ctx, &json!({ "query": "refresh token" }))
            .unwrap();

        assert_headline(&out);
        assert!(out.body.contains("refreshToken"), "{}", out.body);
    }

    #[test]
    fn the_kind_filter_narrows_the_answer() {
        let (ctx, _indexer) = ready("kinds");
        let out = AtlasSymbol
            .call(&ctx, &json!({ "query": "token", "kind": "struct" }))
            .unwrap();

        assert_headline(&out);
        assert!(out.body.contains("TokenStore"), "{}", out.body);
        assert!(!out.body.contains("refreshToken"), "{}", out.body);
    }

    #[test]
    fn a_kind_the_parser_never_emits_is_rejected_with_the_list() {
        let (ctx, _indexer) = ready("badkind");
        let error = AtlasSymbol
            .call(&ctx, &json!({ "query": "token", "kind": "fn" }))
            .unwrap_err();

        // The list is in the error because the model's next move is to pick
        // from it, and a bare "no such kind" makes it guess twice.
        assert!(error.contains("no such kind"), "{error}");
        assert!(error.contains("function"), "{error}");
    }

    #[test]
    fn no_match_says_so_without_claiming_the_thing_does_not_exist() {
        let (ctx, _indexer) = ready("empty");
        let out = AtlasSymbol
            .call(&ctx, &json!({ "query": "quetzalcoatl" }))
            .unwrap();

        assert_headline(&out);
        assert!(out.headline.contains("no declaration matches"), "{:?}", out.headline);
        assert!(out.headline.contains("grep"), "it must name a way forward");
    }

    #[test]
    fn a_session_with_no_index_says_so_and_names_the_alternative() {
        let ctx = ToolContext::new(scratch("noindex"));
        let error = AtlasSymbol
            .call(&ctx, &json!({ "query": "anything" }))
            .unwrap_err();

        assert!(error.starts_with("atlas_symbol:"), "{error}");
        assert!(error.contains("grep"), "{error}");
    }

    #[test]
    fn an_index_still_building_says_so_rather_than_answering_nothing() {
        // The failure this prevents: an empty result reads to a model as
        // "this does not exist", and it acts on that.
        let root = project("building");
        let indexer = Arc::new(Indexer::in_memory(root.clone()).unwrap());
        // Left in `Indexing` on purpose — no scan is run.
        indexer.start();
        let ctx = ToolContext::new(root).with_atlas(Arc::clone(&indexer));

        // Catch it before the background scan of this tiny project finishes.
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            let out = AtlasSymbol
                .call(&ctx, &json!({ "query": "refreshToken" }))
                .unwrap();
            assert_headline(&out);

            if out.headline.contains("still indexing") {
                assert!(out.headline.contains("grep"), "{:?}", out.headline);
                break;
            }
            assert!(
                Instant::now() < deadline,
                "never observed an indexing state: {:?}",
                out.headline
            );
        }
    }

    #[test]
    fn a_broken_index_reports_the_reason_rather_than_an_empty_list() {
        let root = project("broken");
        let indexer = Arc::new(Indexer::in_memory(root.clone()).unwrap());
        indexer.finish(Err("the disk caught fire".into()));
        let ctx = ToolContext::new(root).with_atlas(indexer);

        let out = AtlasSymbol
            .call(&ctx, &json!({ "query": "refreshToken" }))
            .unwrap();

        assert_headline(&out);
        assert!(out.headline.contains("disk caught fire"), "{:?}", out.headline);
    }

    #[test]
    fn a_query_made_only_of_punctuation_is_answered_and_not_an_error() {
        // FTS5 would treat most of these as syntax. The tool must come back
        // with an answer rather than teach the model to avoid a shape.
        let (ctx, _indexer) = ready("hostile");
        for query in ["Result<T, E>", "NOT token", "***", "()"] {
            let out = AtlasSymbol.call(&ctx, &json!({ "query": query })).unwrap();
            assert_headline(&out);
        }
    }

    #[test]
    fn the_limit_is_capped_however_large_a_number_is_asked_for() {
        let (ctx, _indexer) = ready("cap");
        let out = AtlasSymbol
            .call(&ctx, &json!({ "query": "caller", "limit": 10_000 }))
            .unwrap();

        assert_headline(&out);
        assert!(
            out.body.lines().count() <= MAX_LIMIT + 1,
            "{} lines came back",
            out.body.lines().count()
        );
    }

    #[test]
    fn a_result_line_carries_what_the_next_call_needs() {
        let (ctx, _indexer) = ready("shape");
        let out = AtlasSymbol
            .call(&ctx, &json!({ "query": "parseHeader" }))
            .unwrap();

        let line = out.body.lines().next().unwrap();
        // `path:line` first, so `read` can be called with it directly.
        assert!(line.starts_with("src/auth.rs:5"), "{line}");
        assert!(line.contains("parseHeader"), "{line}");
    }
    /* ─── `atlas_search` ─────────────────────────────────────────────────── */

    use crate::agent::atlas::search::{Hit, Searcher};

    /// Milvus and an embedding provider, standing still.
    ///
    /// The seam exists because there is a network on the other side of it,
    /// and this is what stands there: a fixed list of hits, or a refusal. It
    /// is what lets every rule in `atlas/search.rs` and every sentence in
    /// this tool be tested without a server, a key, or a penny.
    type Asked = Arc<std::sync::Mutex<Vec<(String, usize)>>>;

    struct Canned {
        hits: Vec<Hit>,
        fails: Option<String>,
        /// Shared with the test, so what was asked for can be checked.
        asked: Asked,
    }

    impl Canned {
        fn with(hits: Vec<Hit>) -> Self {
            Self { hits, fails: None, asked: Asked::default() }
        }

        fn refusing(why: &str) -> Self {
            Self {
                hits: Vec::new(),
                fails: Some(why.to_string()),
                asked: Asked::default(),
            }
        }

        fn watching(self) -> (Self, Asked) {
            let asked = Arc::clone(&self.asked);
            (self, asked)
        }
    }

    impl Searcher for Canned {
        fn search(&self, query: &str, limit: usize) -> Result<Vec<Hit>, String> {
            self.asked
                .lock()
                .unwrap()
                .push((query.to_string(), limit));
            match &self.fails {
                Some(why) => Err(why.clone()),
                None => Ok(self.hits.clone()),
            }
        }

        fn where_to(&self) -> String {
            "milvus.example:19530".to_string()
        }
    }

    /// A hit pointing at a chunk that really exists in the scratch project,
    /// so the freshness check has something true to find.
    fn real_hit(root: &Path, path: &str, symbol: &str) -> Hit {
        let chunks = crate::agent::atlas::chunks_on_disk(root, path).unwrap_or_default();
        let (id, chunk) = chunks
            .into_iter()
            .find(|(_, chunk)| chunk.symbol.as_deref() == Some(symbol))
            .unwrap_or_else(|| panic!("no chunk for {symbol} in {path}"));
        Hit {
            id,
            path: path.to_string(),
            symbol: symbol.to_string(),
            kind: chunk.kind.clone(),
            lang: "rust".into(),
            start_line: chunk.start_line,
            end_line: chunk.end_line,
            text: chunk.text,
            score: 0.9,
        }
    }

    fn searching(name: &str, canned: Canned) -> (ToolContext, Arc<Indexer>, PathBuf) {
        let root = project(name);
        let indexer = Arc::new(Indexer::in_memory(root.clone()).unwrap());
        indexer.finish(indexer.scan_now());
        (
            ToolContext::new(root.clone())
                .with_atlas(Arc::clone(&indexer))
                .with_search(Arc::new(canned)),
            indexer,
            root,
        )
    }

    #[test]
    fn a_passage_comes_back_with_its_body_and_its_location() {
        let root = project("search-body");
        let indexer = Arc::new(Indexer::in_memory(root.clone()).unwrap());
        indexer.finish(indexer.scan_now());
        let hit = real_hit(&root, "src/auth.rs", "refreshToken");
        let ctx = ToolContext::new(root)
            .with_atlas(indexer)
            .with_search(Arc::new(Canned::with(vec![hit])));

        let out = AtlasSearch
            .call(&ctx, &json!({ "query": "how are tokens refreshed" }))
            .unwrap();

        assert_headline(&out);
        assert!(out.body.contains("src/auth.rs:"), "{}", out.body);
        assert!(out.body.contains("refreshToken"), "{}", out.body);
        assert!(out.headline.contains("1 passage"), "{}", out.headline);
    }

    #[test]
    fn it_asks_for_more_rows_than_it_will_show() {
        /*
          The per-file cap and the test demotion both *remove* rows after
          Milvus has ranked them, so asking for exactly what will be shown
          leaves four results on a query that had thirty good ones. The
          extra rows are already ranked and cost almost nothing.
        */
        let (canned, asked) = Canned::with(Vec::new()).watching();
        let (ctx, _indexer, _root) = searching("search-overfetch", canned);

        AtlasSearch
            .call(&ctx, &json!({ "query": "anything", "limit": 5 }))
            .unwrap();

        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert_eq!(asked[0].0, "anything");
        assert_eq!(asked[0].1, 5 * search::FETCH_MULTIPLIER);
    }

    #[test]
    fn the_query_reaches_the_provider_as_the_person_typed_it() {
        // Both halves depend on it: the dense half embeds it, and the sparse
        // half is analysed by Milvus with the same analyzer that built the
        // index. Anything we did to it here would have to be undone there.
        let (canned, asked) = Canned::with(Vec::new()).watching();
        let (ctx, _indexer, _root) = searching("search-verbatim", canned);

        let typed = "কীভাবে টোকেন রিফ্রেশ হয়";
        AtlasSearch.call(&ctx, &json!({ "query": typed })).unwrap();

        assert_eq!(asked.lock().unwrap()[0].0, typed);
    }

    #[test]
    fn milvus_being_unreachable_is_one_line_naming_where() {
        /*
          The task list asks for this by name, and the shape matters as much
          as the words: a `ToolError` would end the call where a sentence
          belongs. The turn continues, `atlas_symbol` and `grep` still work,
          and the model is told which ones do.
        */
        let (ctx, _indexer, _root) =
            searching("search-down", Canned::refusing("connection refused"));

        let out = AtlasSearch
            .call(&ctx, &json!({ "query": "how are tokens refreshed" }))
            .unwrap();

        assert_headline(&out);
        assert!(out.headline.contains("milvus.example:19530"), "{}", out.headline);
        assert!(out.headline.contains("atlas_symbol"), "{}", out.headline);
        // The server's own words are kept, in the body where they belong.
        assert!(out.body.contains("connection refused"), "{}", out.body);
    }

    #[test]
    fn with_milvus_down_the_free_tool_still_answers() {
        // The second half of the same promise: one tool degraded, not the
        // session. This is what "stop Milvus mid-session" looks like.
        let (ctx, _indexer, _root) =
            searching("search-degraded", Canned::refusing("connection refused"));

        let searched = AtlasSearch.call(&ctx, &json!({ "query": "token" })).unwrap();
        assert!(searched.headline.contains("unreachable"), "{}", searched.headline);

        let symbols = AtlasSymbol
            .call(&ctx, &json!({ "query": "refreshToken" }))
            .unwrap();
        assert!(symbols.body.contains("refreshToken"), "{}", symbols.body);
    }

    #[test]
    fn with_no_searcher_at_all_it_says_the_feature_is_off() {
        // The second lock. The tool is not in the registry when the feature
        // is off; this is what happens if something calls it anyway.
        let (ctx, _indexer) = ready("search-no-seam");
        let failed = AtlasSearch
            .call(&ctx, &json!({ "query": "anything" }))
            .unwrap_err();

        assert!(failed.contains("switched off"), "{failed}");
        assert!(failed.contains("atlas_symbol"), "{failed}");
    }

    /// The index is per project, and the failure that costs the most is
    /// the quietest: somebody embeds one repository, opens another, and
    /// the search works perfectly over nothing. Told only that nothing
    /// matched, a model greps, concludes the tool is useless, and stops
    /// calling it — while its owner pays for an index of somewhere else.
    #[test]
    fn a_project_that_was_never_embedded_says_so_rather_than_saying_no_match() {
        let (ctx, _indexer, _root) = searching("search-unembedded", Canned::with(Vec::new()));
        let out = AtlasSearch
            .call(&ctx, &json!({ "query": "quetzalcoatl" }))
            .unwrap();

        assert_headline(&out);
        assert!(out.headline.contains("not embedded"), "{}", out.headline);
        assert!(
            out.body.contains("one project per folder"),
            "the body has to say why, or it reads as the tool being broken: {}",
            out.body
        );
    }

    #[test]
    fn nothing_found_is_said_about_the_index_and_not_about_the_world() {
        // Nothing here can say a thing does not exist: a file whose language
        // has no grammar has chunks but no symbols, and a chunk never
        // embedded has neither.
        let (ctx, indexer, _root) = searching("search-empty", Canned::with(Vec::new()));

        // This project *has* been embedded, so an empty answer is an empty
        // answer rather than an empty index.
        let db = indexer.atlas().db();
        let workspace = indexer.workspace();
        let ids: Vec<String> = db
            .chunks_of(workspace, "src/auth.rs")
            .unwrap()
            .into_iter()
            .map(|chunk| chunk.chunk_id)
            .collect();
        assert!(!ids.is_empty(), "the fixture has chunks to mark");
        db.mark_embedded(workspace, &ids).unwrap();

        let out = AtlasSearch
            .call(&ctx, &json!({ "query": "quetzalcoatl" }))
            .unwrap();

        assert_headline(&out);
        assert!(out.headline.contains("nothing in the index"), "{}", out.headline);
    }

    #[test]
    fn a_body_that_the_file_no_longer_holds_is_never_quoted() {
        /*
          End to end, and the one that matters most: a stale row goes in,
          the file has moved past it, and what comes out is a location with
          a warning rather than code that is not there.
        */
        let root = project("search-stale");
        let indexer = Arc::new(Indexer::in_memory(root.clone()).unwrap());
        indexer.finish(indexer.scan_now());
        let hit = real_hit(&root, "src/auth.rs", "refreshToken");

        std::thread::sleep(Duration::from_millis(1100));
        std::fs::write(root.join("src/auth.rs"), "fn nothing_like_it() {}\n").unwrap();

        let ctx = ToolContext::new(root)
            .with_atlas(indexer)
            .with_search(Arc::new(Canned::with(vec![hit])));

        let out = AtlasSearch
            .call(&ctx, &json!({ "query": "how are tokens refreshed" }))
            .unwrap();

        assert!(!out.body.contains("fn refreshToken"), "stale code was quoted: {}", out.body);
        assert!(out.body.contains("changed since indexing"), "{}", out.body);
        assert!(out.headline.contains("1 changed since indexing"), "{}", out.headline);
    }

    #[test]
    fn a_whole_result_stays_inside_the_budget() {
        // ~1,500 tokens is the number the plan asks for. Past it this costs
        // more than the grep it replaces.
        let root = project("search-budget");
        let indexer = Arc::new(Indexer::in_memory(root.clone()).unwrap());
        indexer.finish(indexer.scan_now());

        let one = real_hit(&root, "src/auth.rs", "refreshToken");
        let hits: Vec<Hit> = (0..search::MAX_LIMIT)
            .map(|n| Hit {
                id: format!("{}-{n}", one.id),
                path: format!("src/file{n}.rs"),
                ..one.clone()
            })
            .collect();

        let ctx = ToolContext::new(root)
            .with_atlas(indexer)
            .with_search(Arc::new(Canned::with(hits)));

        let out = AtlasSearch
            .call(&ctx, &json!({ "query": "tokens", "limit": search::MAX_LIMIT }))
            .unwrap();

        let tokens = crate::agent::tools::output::approx_tokens(&out.text());
        assert!(tokens < 1_500, "a full result is {tokens} tokens");
    }
}
