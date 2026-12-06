//! `definition`, `references`, `diagnostics` — asking something that
//! understands the language.
//!
//! | Question | grep answers with | this answers with |
//! |---|---|---|
//! | Where is `claimFront` used? | ~200 hits, comments and strings included | **the 7 real references** |
//! | What is this symbol? | read the file and find out | **one range** |
//! | Did my edit break anything? | run the whole build | **the file's errors, now** |
//!
//! The saving is not incremental. A `references` that returns seven ranges
//! instead of two hundred textual hits is closer to 30× than 2×, on the
//! operation an agent performs most often — and `diagnostics` closes the
//! slowest loop an agent has, edit → build → read errors → fix, into a few
//! hundred tokens instead of a build log.
//!
//! All three go through `agent/code.rs` to the language server the app is
//! already running. See that file for why there is not a second one.
//!
//! **Positions are 1-based here and 0-based in LSP.** The model reads line
//! numbers out of `read` and `grep`, which number from one as every editor
//! does; the protocol numbers from zero. The conversion happens at the
//! frontend edge, once, and `read`'s numbering is what the model should be
//! copying from.

use serde_json::{json, Value};

use super::output::{cap_lines, clip_line, headline, headline_with};
use super::{arg_str, arg_usize, Class, Tool, ToolContext, ToolError, ToolOutput, ToolSpec};
use crate::agent::code::{Ask, Op};
use crate::filesystem::operations::{self, FileKind};

const MAX_REFERENCES: usize = 60;
const MAX_DIAGNOSTICS: usize = 40;

/// Everything these three need to ask: the file, its text, and a position.
fn prepare(
    ctx: &ToolContext,
    args: &Value,
    tool: &str,
    positioned: bool,
) -> Result<(Ask, String), ToolError> {
    let raw = arg_str(args, "path", tool)?;
    let path = ctx.resolve(&raw)?;
    let shown = ctx.display(&path);

    let file = operations::read_text_file(&path).map_err(|e| format!("{tool}: {e}"))?;
    match file.kind {
        FileKind::Missing => return Err(format!("{tool}: no such file: {shown}")),
        FileKind::Text => {}
        _ => return Err(format!("{tool}: {shown} is not a text file")),
    }

    let (line, column) = if positioned {
        let line = arg_usize(args, "line", 0, u32::MAX as usize);
        if args.get("line").is_none() {
            return Err(format!(
                "{tool}: `line` is required — the line the symbol is on, as `read` \
                 numbered it"
            ));
        }
        (line as u32, arg_usize(args, "column", 1, u32::MAX as usize) as u32)
    } else {
        (1, 1)
    };

    Ok((
        Ask {
            id: String::new(),
            op: Op::Definition,
            path: path.to_string_lossy().to_string(),
            text: file.content,
            line,
            column,
        },
        shown,
    ))
}

/// `file:///a/b/c.rs` → `src/c.rs`, against the project root.
fn location_line(ctx: &ToolContext, value: &Value) -> Option<String> {
    let uri = value
        .get("uri")
        .or_else(|| value.get("targetUri"))
        .and_then(Value::as_str)?;
    let range = value
        .get("range")
        .or_else(|| value.get("targetSelectionRange"))
        .or_else(|| value.get("targetRange"))?;
    let line = range.get("start")?.get("line")?.as_u64()? + 1;
    let column = range.get("start")?.get("character")?.as_u64()? + 1;

    let path = uri.strip_prefix("file://").unwrap_or(uri);
    let decoded = path.replace("%20", " ");
    let shown = ctx.display(std::path::Path::new(&decoded));
    Some(format!("{shown}:{line}:{column}"))
}

/// One location, or a list of them, as a flat list.
fn locations(value: &Value) -> Vec<&Value> {
    match value {
        Value::Array(items) => items.iter().collect(),
        Value::Null => Vec::new(),
        single => vec![single],
    }
}

pub struct Definition;

impl Tool for Definition {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "definition",
            description: "Where a symbol is defined, from the language server rather than \
                from a text search. Give the file and the 1-based line and column of a \
                use of it — the numbers `read` and `grep` print. Exact where grep is a \
                guess.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File the symbol appears in." },
                    "line": { "type": "integer", "description": "1-based line, as `read` numbers them." },
                    "column": { "type": "integer", "description": "1-based column. Defaults to 1." }
                },
                "required": ["path", "line"],
                "additionalProperties": false
            }),
            class: Class::Read,
        }
    }

    fn call(&self, ctx: &ToolContext, args: &Value) -> Result<ToolOutput, ToolError> {
        let (mut ask, shown) = prepare(ctx, args, "definition", true)?;
        ask.op = Op::Definition;
        // The position goes on the row, and `ask` is consumed below.
        let at = format!("{shown}:{}:{}", ask.line, ask.column);
        let answer = ctx.lsp("definition")?.ask(ask).map_err(|e| format!("definition: {e}"))?;

        let found: Vec<String> = locations(&answer)
            .into_iter()
            .filter_map(|loc| location_line(ctx, loc))
            .collect();

        if found.is_empty() {
            return Ok(ToolOutput::line(headline(&at, "no definition found")));
        }

        /*
          A headline, where this used to return locations and nothing
          else — so the transcript put the first location on the row
          and then opened to the ones after it. With one definition,
          which is the usual answer, the row said where it was and the
          body was empty.

          One answer puts the place itself on the row, because that
          *is* the answer and it is short. Several put the count,
          because a row cannot hold them and the body can.
        */
        let total = found.len();
        let outcome = if total == 1 {
            format!("defined at {}", found[0])
        } else {
            format!("{total} definitions")
        };
        Ok(
            ToolOutput::new(headline(&at, &outcome), format!("{}\n", found.join("\n")))
                .with_detail(json!({
                    "view": "locations",
                    "count": total,
                    "items": found.iter().map(|line| split_location(line)).collect::<Vec<_>>(),
                })),
        )
    }
}

pub struct References;

impl Tool for References {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "references",
            description: "Every real use of a symbol, from the language server. Give the \
                file and the 1-based line and column of the symbol. Prefer this to \
                grepping a name: it excludes comments, strings and unrelated symbols \
                that happen to share the name, and it finds uses that are spelled \
                differently.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "File the symbol appears in." },
                    "line": { "type": "integer", "description": "1-based line, as `read` numbers them." },
                    "column": { "type": "integer", "description": "1-based column. Defaults to 1." }
                },
                "required": ["path", "line"],
                "additionalProperties": false
            }),
            class: Class::Read,
        }
    }

    fn call(&self, ctx: &ToolContext, args: &Value) -> Result<ToolOutput, ToolError> {
        let (mut ask, shown) = prepare(ctx, args, "references", true)?;
        ask.op = Op::References;
        let at = format!("{shown}:{}:{}", ask.line, ask.column);
        let answer = ctx.lsp("references")?.ask(ask).map_err(|e| format!("references: {e}"))?;

        let found: Vec<String> = locations(&answer)
            .into_iter()
            .filter_map(|loc| location_line(ctx, loc))
            .collect();

        if found.is_empty() {
            return Ok(ToolOutput::line(headline(&at, "no references")));
        }

        /*
          How many files, not just how many uses.

          Seven references in one file is a local rename; seven across
          five files is an afternoon. The count on its own does not
          tell those apart, and the number is already in hand — every
          line here starts `path:line:col`.
        */
        let total = found.len();
        let files = found
            .iter()
            .filter_map(|line| line.rsplit_once(':').and_then(|(rest, _)| rest.rsplit_once(':')))
            .map(|(path, _)| path.to_string())
            .collect::<std::collections::BTreeSet<_>>()
            .len()
            .max(1);

        let (kept, note) = cap_lines(found, MAX_REFERENCES, "ask about a narrower symbol");
        let head = headline(
            &at,
            &format!(
                "{total} reference{} in {files} file{}",
                if total == 1 { "" } else { "s" },
                if files == 1 { "" } else { "s" }
            ),
        );
        let mut body = format!("{}\n", kept.join("\n"));
        if let Some(note) = note {
            body.push_str(&note);
            body.push('\n');
        }
        /*
          `locations`, not `matches`.

          A match is a line of code with a number beside it, and that
          is what the view draws: a column of numbers and the text
          they point at. A reference has no text — the language
          server answers with positions — so every row came out as a
          line number next to the words "column 8", which is the
          gutter of a code block with no code in it.
        */
        Ok(ToolOutput::new(head, body).with_detail(json!({
            "view": "locations",
            "count": total,
            "files": files,
            "more": total.saturating_sub(kept.len()),
            "items": kept.iter().map(|line| split_location(line)).collect::<Vec<_>>(),
        })))
    }
}

pub struct Diagnostics;

impl Tool for Diagnostics {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "diagnostics",
            description: "The errors and warnings the language server has for a file, as \
                it stands on disk. Use it after an edit instead of running the build: it \
                answers in a few hundred tokens where a build log is thousands, and it \
                answers immediately.",
            parameters: json!({
                "type": "object",
                "properties": {
                    "path": { "type": "string", "description": "The file to check." }
                },
                "required": ["path"],
                "additionalProperties": false
            }),
            class: Class::Read,
        }
    }

    fn call(&self, ctx: &ToolContext, args: &Value) -> Result<ToolOutput, ToolError> {
        let (mut ask, shown) = prepare(ctx, args, "diagnostics", false)?;
        ask.op = Op::Diagnostics;
        let answer = ctx.lsp("diagnostics")?.ask(ask).map_err(|e| format!("diagnostics: {e}"))?;

        let items = answer.as_array().cloned().unwrap_or_default();
        if items.is_empty() {
            return Ok(ToolOutput::line(headline(&shown, "no errors or warnings")));
        }

        let lines: Vec<String> = items
            .iter()
            .map(|item| {
                let line = item
                    .get("range")
                    .and_then(|r| r.get("start"))
                    .and_then(|s| s.get("line"))
                    .and_then(Value::as_u64)
                    .unwrap_or(0)
                    + 1;
                // 1 error, 2 warning, 3 information, 4 hint.
                let severity = match item.get("severity").and_then(Value::as_u64) {
                    Some(1) => "error",
                    Some(2) => "warning",
                    Some(3) => "note",
                    _ => "hint",
                };
                let message = item
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or("(no message)")
                    .replace('\n', " ");
                format!("{line}: {severity}: {}", clip_line(&message, 200))
            })
            .collect();

        /*
          Errors counted separately, because they are a different
          fact from warnings.

          "Three problems" is the same sentence whether the build is
          broken or whether somebody left an unused import, and those
          are the two things a model most needs to tell apart after
          an edit. The row says which.
        */
        let errors = items
            .iter()
            .filter(|item| item.get("severity").and_then(Value::as_u64) == Some(1))
            .count();

        let total = lines.len();
        let (kept, note) = cap_lines(lines, MAX_DIAGNOSTICS, "fix these first and ask again");
        let head = headline_with(
            &shown,
            &format!("{total} problem{}", if total == 1 { "" } else { "s" }),
            &match errors {
                0 => "none of them errors".to_string(),
                n if n == total => String::new(),
                n => format!("{n} of them error{}", if n == 1 { "" } else { "s" }),
            },
        );
        let mut body = format!("{}\n", kept.join("\n"));
        if let Some(note) = note {
            body.push_str(&note);
            body.push('\n');
        }
        Ok(ToolOutput::new(head, body).with_detail(json!({
            "view": "problems",
            "path": shown,
            "count": total,
            "errors": errors,
            "items": kept.iter().map(|line| split_problem(line)).collect::<Vec<_>>(),
        })))
    }
}

/// `src/x.ts:42:8` → the three fields the window draws it from.
///
/// Split here rather than in the window because this is where the
/// shape was decided: `location_line` writes it, so this reads it, and
/// a change to one is a change to its neighbour.
fn split_location(line: &str) -> Value {
    let mut parts = line.rsplitn(3, ':');
    let column = parts.next().unwrap_or_default();
    let row = parts.next().unwrap_or_default();
    let path = parts.next().unwrap_or(line);
    json!({
        "path": path,
        "line": row.parse::<u32>().unwrap_or(0),
        "column": column.parse::<u32>().unwrap_or(0),
    })
}

/// `42: error: cannot find value` → its parts.
fn split_problem(line: &str) -> Value {
    let mut parts = line.splitn(3, ": ");
    let row = parts.next().unwrap_or_default();
    let severity = parts.next().unwrap_or("hint");
    let message = parts.next().unwrap_or_default();
    json!({
        "line": row.trim().parse::<u32>().unwrap_or(0),
        "severity": severity,
        "message": message,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::assert_headline;
    use crate::agent::code::Lsp;
    use std::sync::{Arc, Mutex};

    /// A language server that answers from a script.
    struct Fake {
        answer: Value,
        seen: Mutex<Option<Ask>>,
    }

    impl Lsp for Fake {
        fn ask(&self, ask: Ask) -> Result<Value, String> {
            *self.seen.lock().unwrap() = Some(ask);
            Ok(self.answer.clone())
        }
    }

    /// A project of its own per test: these run in parallel, and one
    /// `remove_dir_all` of a shared name takes the others' files with it.
    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("figy-lsp-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {\n    go();\n}\n").unwrap();
        std::fs::canonicalize(&dir).unwrap()
    }

    fn ctx_at(root: std::path::PathBuf, answer: Value) -> (ToolContext, Arc<Fake>) {
        let fake = Arc::new(Fake {
            answer,
            seen: Mutex::new(None),
        });
        let ctx = ToolContext::new(root).with_lsp(Arc::clone(&fake) as Arc<dyn Lsp>);
        (ctx, fake)
    }

    fn ctx_with(name: &str, answer: Value) -> (ToolContext, Arc<Fake>) {
        ctx_at(scratch(name), answer)
    }

    fn location(path: &str, line: u64) -> Value {
        json!({
            "uri": format!("file://{path}"),
            "range": { "start": { "line": line, "character": 7 },
                       "end": { "line": line, "character": 12 } }
        })
    }

    #[test]
    fn a_definition_comes_back_as_one_place_relative_to_the_project() {
        let root = scratch("definition");
        let (ctx, _) = ctx_at(
            root.clone(),
            location(&format!("{}/src/lib.rs", root.to_string_lossy()), 41),
        );

        let out = Definition
            .call(&ctx, &json!({ "path": "src/main.rs", "line": 2, "column": 5 }))
            .unwrap();
        // 0-based on the wire, 1-based everywhere the model reads.
        //
        // The location is the *body* now. It used to be the whole
        // result, which meant the transcript took it for the row's
        // summary and then had nothing left to open.
        assert_eq!(out.body.trim(), "src/lib.rs:42:8");
        assert_headline(&out);
        assert_eq!(out.headline, "src/main.rs:2:5 — defined at src/lib.rs:42:8");

        // The same shape `references` sends, because a definition is
        // one of the same thing: a place.
        let detail = out.detail.unwrap();
        assert_eq!(detail["view"], "locations");
        assert_eq!(detail["count"], 1);
        assert_eq!(detail["items"][0]["path"], "src/lib.rs");
        assert_eq!(detail["items"][0]["line"], 42);
        assert_eq!(detail["items"][0]["column"], 8);
    }

    #[test]
    fn the_position_goes_out_as_the_model_wrote_it() {
        // 1-based both ways here; the conversion is the frontend's, once.
        let (ctx, fake) = ctx_with("position", Value::Null);
        let _ = Definition.call(&ctx, &json!({ "path": "src/main.rs", "line": 2, "column": 5 }));
        let sent = fake.seen.lock().unwrap().clone().unwrap();
        assert_eq!((sent.line, sent.column), (2, 5));
        assert_eq!(sent.op, Op::Definition);
        // And the text travels with it, so the frontend needs no file access.
        assert!(sent.text.contains("fn main"));
    }

    #[test]
    fn nothing_found_is_an_answer_rather_than_an_error() {
        let (ctx, _) = ctx_with("nothing", Value::Null);
        let out = Definition
            .call(&ctx, &json!({ "path": "src/main.rs", "line": 1 }))
            .unwrap();
        assert_headline(&out);
        assert!(out.headline.contains("no definition found"), "{}", out.headline);
    }

    #[test]
    fn references_are_counted_and_listed() {
        let dir = scratch("references");
        let root = dir.to_string_lossy().to_string();
        let (ctx, _) = ctx_at(
            dir.clone(),
            json!([
                location(&format!("{root}/src/main.rs"), 1),
                location(&format!("{root}/src/other.rs"), 9),
            ]),
        );
        let out = References
            .call(&ctx, &json!({ "path": "src/main.rs", "line": 2 }))
            .unwrap();
        assert_headline(&out);
        assert!(out.headline.contains("2 references"), "{}", out.headline);
        assert!(out.text().contains(":2:8"));
        assert!(out.text().contains(":10:8"));

        /*
          Positions, not matches.

          The language server answers with places; there is no line of
          code to draw beside them. Sent as `matches` every row came
          out as a line number next to the words "column 8" — a code
          gutter with no code in it.
        */
        let detail = out.detail.unwrap();
        assert_eq!(detail["view"], "locations");
        assert_eq!(detail["count"], 2);
        assert_eq!(detail["files"], 2);
        assert_eq!(detail["more"], 0);
        assert_eq!(detail["items"][0]["path"], "src/main.rs");
        assert_eq!(detail["items"][0]["line"], 2);
        assert_eq!(detail["items"][0]["column"], 8);
    }

    #[test]
    fn a_long_reference_list_is_capped() {
        let dir = scratch("capped");
        let root = dir.to_string_lossy().to_string();
        let many: Vec<Value> = (0..200).map(|i| location(&format!("{root}/src/a.rs"), i)).collect();
        let (ctx, _) = ctx_at(dir, Value::Array(many));
        let out = References
            .call(&ctx, &json!({ "path": "src/main.rs", "line": 2 }))
            .unwrap();
        assert_headline(&out);
        assert!(out.headline.contains("200 references"), "{}", out.headline);
        assert!(out.text().contains("140 more lines"));
    }

    #[test]
    fn diagnostics_read_as_a_compiler_would_print_them() {
        let (ctx, _) = ctx_with("diagnostics", json!([
            { "range": { "start": { "line": 1, "character": 4 } },
              "severity": 1, "message": "cannot find function `go`" },
            { "range": { "start": { "line": 0, "character": 0 } },
              "severity": 2, "message": "unused import" }
        ]));
        let out = Diagnostics.call(&ctx, &json!({ "path": "src/main.rs" })).unwrap();
        assert!(out.text().contains("2 problems"));
        assert!(out.text().contains("2: error: cannot find function `go`"));
        assert!(out.text().contains("1: warning: unused import"));
    }

    #[test]
    fn a_clean_file_says_so_in_one_line() {
        // The cheapest possible answer to "did my edit break anything".
        let (ctx, _) = ctx_with("clean", json!([]));
        let out = Diagnostics.call(&ctx, &json!({ "path": "src/main.rs" })).unwrap();
        assert_headline(&out);
        assert_eq!(out.headline, "src/main.rs — no errors or warnings");
    }

    #[test]
    fn a_missing_line_says_where_to_get_one() {
        let (ctx, _) = ctx_with("no-line", Value::Null);
        let err = Definition.call(&ctx, &json!({ "path": "src/main.rs" })).unwrap_err();
        assert!(err.contains("`line` is required"));
        assert!(err.contains("read"));
    }

    #[test]
    fn a_context_with_no_editor_says_so_instead_of_hanging() {
        let ctx = ToolContext::new(scratch("no-editor"));
        let err = Diagnostics.call(&ctx, &json!({ "path": "src/main.rs" })).unwrap_err();
        assert!(err.contains("language server"), "got: {err}");
    }
}
