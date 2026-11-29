//! `glob` — find files by the shape of their name.
//!
//! The tool `ls` spent months telling the model to use, and which did
//! not exist. `TOOLS.md` §A has listed it since the registry was
//! designed; it was simply never built, so `ls`'s advice was a dead
//! end sitting in the cached prefix of every request of the session.
//! Phase 1 of `TOOL-PRESENTATION.md` pointed that advice at `grep`
//! instead, which was honest and was not the same thing.
//!
//! **Because `grep` answers a different question.** It searches what
//! is *inside* files: asked where the tests are, it can only look for
//! the word "test" in file contents and hand back every comment that
//! mentions testing. The question "which files are named like this"
//! has no answer in the registry without this tool, and it is one of
//! the two or three questions an agent opens a session with.
//!
//! It is also the cheapest tool here by some way. One walk, no file
//! is opened, and the result is a list of paths — a few hundred bytes
//! where `grep` over the same question returns matched lines from two
//! hundred files.

use serde_json::{json, Value};

use crate::filesystem::operations;

use super::grep::glob_matches;
use super::output::{cap_lines, headline};
use super::{arg_str, arg_usize, Class, Tool, ToolContext, ToolError, ToolOutput, ToolSpec};

/// How many paths come back by default, and at most.
const DEFAULT_LIMIT: usize = 100;
const MAX_LIMIT: usize = 400;

/// How many files the walk looks at before giving up.
///
/// Separate from the result limit, and much larger, because the two
/// are different numbers: a pattern matching four files in a
/// thirty-thousand-file repository still has to walk past the other
/// twenty-nine thousand to find them. A ceiling shared with the
/// result limit would have made `glob` an answer about the first
/// hundred files in the tree, which is not an answer about anything.
const SCAN_CEILING: usize = 40_000;

pub struct Glob;

impl Tool for Glob {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "glob",
            description: "Find files by the shape of their name: `*.rs`, \
                `src/**/*.test.ts`, `**/Cargo.toml`. Returns paths, fastest \
                first to say, and opens nothing. Use it when you know what a \
                file is called but not where it is; use `grep` when you know \
                what is written inside it. Respects .gitignore.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "pattern": {
                        "type": "string",
                        "description":
                            "A glob. `*` matches within one path segment, `**` \
                             crosses them, `?` is exactly one character. A \
                             pattern with no `/` in it matches the file's name \
                             anywhere in the tree, so `*.rs` finds every Rust \
                             file."
                    },
                    "limit": {
                        "type": "integer",
                        "description": "Maximum paths. Default 100, maximum 400."
                    }
                },
                "required": ["pattern"],
                "additionalProperties": false
            }),
            class: Class::Read,
        }
    }

    fn call(&self, ctx: &ToolContext, args: &Value) -> Result<ToolOutput, ToolError> {
        let pattern = arg_str(args, "pattern", "glob")?;
        let limit = arg_usize(args, "limit", DEFAULT_LIMIT, MAX_LIMIT);

        let (files, walk_truncated) = operations::list_files(ctx.root(), SCAN_CEILING, false);

        /*
          Sorted, and sorted here rather than relied upon.

          The walk's order is the filesystem's, which differs between
          machines and after a write. Two identical calls a turn apart
          must produce the same bytes or the second one rewrites the
          cache for nothing.
        */
        let mut hits: Vec<String> = files
            .into_iter()
            .filter(|path| glob_matches(&pattern, path))
            .collect();
        hits.sort_unstable();

        if hits.is_empty() {
            return Ok(ToolOutput::line(headline(
                &format!("`{pattern}`"),
                if walk_truncated {
                    "no matches in the first part of the tree"
                } else {
                    "no files match"
                },
            ))
            .with_detail(json!({ "pattern": pattern, "matches": 0 })));
        }

        let total = hits.len();
        let (kept, note) = cap_lines(hits, limit, "narrow the pattern");

        let mut body = format!("{}\n", kept.join("\n"));
        if let Some(note) = note {
            body.push_str(&note);
            body.push('\n');
        }
        if walk_truncated {
            body.push_str(
                "--- the walk stopped early: this repository is very large, so there \
                 may be matches it did not reach ---\n",
            );
        }

        Ok(ToolOutput::new(
            headline(
                &format!("`{pattern}`"),
                &format!("{total} file{}", if total == 1 { "" } else { "s" }),
            ),
            body,
        )
        .with_detail(json!({
            // The same view `git_status` draws: a list of paths is a
            // list of paths, and two layouts for one shape would be
            // two things to keep in step.
            "view": "files",
            "items": kept.iter().map(|path| json!({ "path": path })).collect::<Vec<_>>(),
            "pattern": pattern,
            "matches": total,
        })))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::assert_headline;
    use std::fs;

    fn scratch(name: &str) -> ToolContext {
        let dir = std::env::temp_dir().join(format!("figy-glob-{name}"));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src/deep")).unwrap();
        fs::create_dir_all(dir.join("docs")).unwrap();
        fs::write(dir.join("Cargo.toml"), "x").unwrap();
        fs::write(dir.join("src/main.rs"), "x").unwrap();
        fs::write(dir.join("src/lib.rs"), "x").unwrap();
        fs::write(dir.join("src/deep/inner.rs"), "x").unwrap();
        fs::write(dir.join("src/main.test.ts"), "x").unwrap();
        fs::write(dir.join("docs/README.md"), "x").unwrap();
        ToolContext::new(fs::canonicalize(&dir).unwrap())
    }

    #[test]
    fn a_bare_extension_finds_them_at_any_depth() {
        // What everybody means by `*.rs`, and the reason `glob` is not
        // the same question as `grep`.
        let out = Glob.call(&scratch("ext"), &json!({ "pattern": "*.rs" })).unwrap();
        assert_headline(&out);
        assert_eq!(out.headline, "`*.rs` — 3 files");
        assert!(out.body.contains("src/main.rs"));
        assert!(out.body.contains("src/deep/inner.rs"));
        assert!(!out.body.contains("Cargo.toml"));
    }

    #[test]
    fn a_rooted_pattern_stays_rooted() {
        let out = Glob.call(&scratch("rooted"), &json!({ "pattern": "src/*.rs" })).unwrap();
        assert_headline(&out);
        // `*` does not cross a separator, so the nested one is out.
        assert!(!out.body.contains("deep/inner.rs"), "got: {}", out.body);
        assert_eq!(out.headline, "`src/*.rs` — 2 files");
    }

    #[test]
    fn double_star_crosses_separators() {
        let out = Glob
            .call(&scratch("deep"), &json!({ "pattern": "src/**/*.rs" }))
            .unwrap();
        assert_headline(&out);
        assert!(out.body.contains("src/deep/inner.rs"));
    }

    #[test]
    fn nothing_matching_is_an_answer_rather_than_an_error() {
        let out = Glob
            .call(&scratch("empty"), &json!({ "pattern": "*.py" }))
            .unwrap();
        assert_headline(&out);
        assert_eq!(out.headline, "`*.py` — no files match");
        assert_eq!(out.detail.unwrap()["matches"], 0);
    }

    #[test]
    fn the_same_call_twice_is_the_same_bytes() {
        // The filesystem's order differs between machines and after a
        // write; an unstable result rewrites the cache for nothing.
        let ctx = scratch("stable");
        let first = Glob.call(&ctx, &json!({ "pattern": "*.rs" })).unwrap().text();
        let second = Glob.call(&ctx, &json!({ "pattern": "*.rs" })).unwrap().text();
        assert_eq!(first, second);
    }

    #[test]
    fn a_long_list_is_capped_and_says_how_to_narrow_it() {
        let ctx = scratch("many");
        for i in 0..50 {
            fs::write(ctx.root().join(format!("f{i:03}.txt")), "x").unwrap();
        }
        let out = Glob
            .call(&ctx, &json!({ "pattern": "*.txt", "limit": 10 }))
            .unwrap();
        assert_headline(&out);
        // The headline counts what matched, not what was shown — a
        // count of ten over fifty matches is the kind of answer that
        // gets acted on wrongly.
        assert_eq!(out.headline, "`*.txt` — 50 files");
        assert!(out.body.contains("40 more lines"));
        assert!(out.body.contains("narrow the pattern"));
    }

    #[test]
    fn a_missing_pattern_is_named_rather_than_guessed_at() {
        let err = Glob.call(&scratch("noargs"), &json!({})).unwrap_err();
        assert_eq!(err, "glob: `pattern` is required");
    }

    #[test]
    fn the_result_is_a_list_of_paths_the_window_can_draw() {
        let out = Glob.call(&scratch("view"), &json!({ "pattern": "*.rs" })).unwrap();
        let detail = out.detail.unwrap();
        assert_eq!(detail["view"], "files");
        assert_eq!(detail["items"].as_array().unwrap().len(), 3);
    }
}
