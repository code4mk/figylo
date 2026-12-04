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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::atlas::service::Indexer;
    use crate::agent::tools::assert_headline;
    use std::path::PathBuf;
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
}
