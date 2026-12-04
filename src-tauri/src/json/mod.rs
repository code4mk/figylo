//! A parsed JSON document, and the windows the viewer reads it through.
//!
//! The rule this module exists to enforce: **the document stays here.** The
//! webview never receives the tree, only the few hundred rows it is about to
//! draw. That is the whole reason the parse is in Rust at all — parsing with
//! `serde_json` and then handing the result across IPC would be strictly worse
//! than `JSON.parse`, because Tauri's IPC *is* JSON: the model would be
//! serialised and parsed a second time, in the engine we were trying to spare.
//!
//! What crosses the boundary instead is a request for a window — the children
//! of one path, from row 200 to row 400 — and a few hundred small structs come
//! back. A 40MB file and a 4KB file produce the same traffic, because both are
//! showing you one screenful.
//!
//! ## Paths are the identity, indices are the shortcut
//!
//! A row carries both. The index is where the node is in the arena and is what
//! the next request should quote, because resolving it is free. The path is
//! `$.dependencies["lucide-react"]`, and it is what the *frontend* keys its
//! expansion state by — because an index is only meaningful until the next
//! re-parse, and the document is re-parsed every time the typing stops.
//!
//! Which collapsed rows should still be collapsed after an edit is a question
//! about the document, not about this particular parse of it, and the path is
//! the only form of the answer that survives.

pub mod graph;
pub mod parse;

use std::ops::Range;

use serde::Serialize;

use parse::{Kind, Node, ParseError, Tree};

/// How much of a scalar a row shows before it is cut.
///
/// A row is one line in a pane that is often 320px wide. Past this the text is
/// being truncated by CSS, which costs the bytes of sending it and gives
/// nothing back. The full value is one click away — the row can copy it, and
/// the editor has the file.
pub const MAX_PREVIEW: usize = 200;

/// The most rows one request may ask for.
///
/// The frontend draws a window of what is visible plus a margin; anything
/// larger is a frontend bug rather than a request worth serving, and serving it
/// would put a megabyte of rows on the IPC thread.
pub const MAX_ROWS: u32 = 1_000;

/// A parsed document, kept whole.
pub struct Document {
    source: String,
    tree: Tree,
}

/// One line of the tree, as the frontend draws it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Row {
    /// The arena index. Quote it back to ask about this node.
    pub id: u32,
    pub path: String,
    /// The key, for an object's member. `None` inside an array, where the
    /// index is what names it and the frontend already knows the index.
    pub key: Option<String>,
    pub kind: &'static str,
    /// The value, for a scalar; the shape and size, for a container.
    pub preview: String,
    pub line: u32,
    /// Children, for a container. Zero otherwise, which is also how the
    /// frontend knows whether to draw a twisty.
    pub children: u32,
    /// Whether the preview was cut.
    pub truncated: bool,
}

/// What a search found.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Hit {
    pub id: u32,
    pub path: String,
    pub line: u32,
    pub preview: String,
    /// Whether the query matched the key or the value, which is worth drawing
    /// differently: a hit on a key is a place in the structure, a hit on a
    /// value is a piece of data.
    pub in_key: bool,
}

/// What `open` answers with.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub ok: bool,
    pub error: Option<Failure>,
    /// Values in the document, the root included.
    pub nodes: u32,
    pub bytes: u64,
    /// The root's own row, so the first screen costs one call rather than two.
    pub root: Option<Row>,
    pub lines: u32,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Failure {
    pub message: String,
    pub line: u32,
    pub column: u32,
}

impl From<ParseError> for Failure {
    fn from(error: ParseError) -> Self {
        Self {
            message: error.message,
            line: error.line,
            column: error.column,
        }
    }
}

impl Document {
    /// Parses `text`, or returns what was wrong with it.
    pub fn open(text: String) -> Result<Self, Failure> {
        match parse::parse(&text) {
            Ok(tree) => Ok(Self { source: text, tree }),
            Err(error) => Err(error.into()),
        }
    }

    pub fn nodes(&self) -> u32 {
        self.tree.nodes.len() as u32
    }

    pub fn bytes(&self) -> u64 {
        self.source.len() as u64
    }

    pub fn lines(&self) -> u32 {
        self.source.lines().count().max(1) as u32
    }

    pub fn root_row(&self) -> Row {
        self.row(self.tree.root)
    }

    /// The node a path names, if the document still has one there.
    ///
    /// Returns `None` rather than an error for a path that no longer resolves,
    /// because that is the ordinary case after an edit: a key was renamed and
    /// the row that was expanded under it is simply gone.
    pub fn resolve(&self, path: &str) -> Option<u32> {
        let mut index = self.tree.root;
        for step in steps(path)? {
            index = match step {
                Step::Key(name) => self.tree.children(index).find(|child| {
                    /*
                      Compared against the key as a person reads it, because
                      that is what a path carries: `$["a \"b\""]` holds the
                      escapes of the *path*, not of the source. Keys with no
                      backslash — which is nearly all of them — are compared
                      without allocating, so resolving a path inside an object
                      of a hundred thousand keys does not build a hundred
                      thousand strings.
                    */
                    match self.key_of(*child) {
                        None => false,
                        Some(key) if !key.contains('\\') => key == name,
                        Some(key) => unescape(key) == *name,
                    }
                })?,
                Step::Index(position) => self.tree.children(index).nth(position)?,
            };
        }
        Some(index)
    }

    /// A window of a container's children.
    ///
    /// `offset` walks the sibling chain, which is a pointer chase rather than
    /// an index — the price of not holding a `Vec` per container. Scrolling is
    /// sequential, so in practice this walks the distance between two
    /// consecutive windows.
    pub fn rows(&self, parent: u32, offset: u32, limit: u32) -> Vec<Row> {
        let limit = limit.min(MAX_ROWS) as usize;

        /*
          The parent's path is built once and the children's are grown from it.

          `path_of` walks *up* from a node, and for an array element each step
          asks the parent which position the child is at — which is a walk
          along the sibling chain. Calling it per row made the cost of a window
          quadratic in how far down the array it was: two hundred rows at
          offset forty thousand is eight million steps, every time the list
          scrolls. Here the position is already in hand from `enumerate`.
        */
        let base = self.path_of(parent);
        self.tree
            .children(parent)
            .enumerate()
            .skip(offset as usize)
            .take(limit)
            .map(|(position, index)| {
                let path = match self.key_of(index) {
                    Some(key) => format!("{base}{}", key_step(key)),
                    None => format!("{base}[{position}]"),
                };
                self.row_at(index, path)
            })
            .collect()
    }

    /// Everything matching `query`, by key or by value, case ignored.
    ///
    /// Capped, and the cap is reported rather than hidden: "the first 500 of
    /// 12,000" is a usable answer, and twelve thousand rows is not.
    pub fn search(&self, query: &str, limit: u32) -> (Vec<Hit>, u32) {
        let needle = query.trim().to_lowercase();
        if needle.is_empty() {
            return (Vec::new(), 0);
        }

        let mut hits = Vec::new();
        let mut total = 0u32;

        for index in 0..self.tree.nodes.len() as u32 {
            let node = self.tree.node(index);
            let in_key = self
                .key_of(index)
                .map(|key| key.to_lowercase().contains(&needle))
                .unwrap_or(false);
            let in_value = !node.kind.is_container()
                && self.raw(&node.span).to_lowercase().contains(&needle);

            if !in_key && !in_value {
                continue;
            }
            total += 1;
            if hits.len() < limit.min(MAX_ROWS) as usize {
                hits.push(Hit {
                    id: index,
                    path: self.path_of(index),
                    line: node.line,
                    preview: self.preview(index).0,
                    in_key,
                });
            }
        }

        (hits, total)
    }

    /// The path from the root to `index`, in the form the frontend keys on.
    pub fn path_of(&self, index: u32) -> String {
        // Walk up collecting, then reverse: a node knows its parent and not
        // its depth, so there is no way to fill a string front to back.
        let mut parts: Vec<String> = Vec::new();
        let mut current = index;
        while let Some(parent) = self.tree.node(current).parent {
            parts.push(match self.key_of(current) {
                Some(key) => key_step(key),
                None => {
                    let position = self
                        .tree
                        .children(parent)
                        .position(|child| child == current)
                        .unwrap_or(0);
                    format!("[{position}]")
                }
            });
            current = parent;
        }
        parts.reverse();
        format!("${}", parts.concat())
    }

    /// The raw text of a node, for copying it out whole.
    pub fn text_of(&self, index: u32) -> &str {
        self.raw(&self.tree.node(index).span)
    }

    /* ─── What the two views read the document through ──────────────────── */

    pub(crate) fn node_at(&self, index: u32) -> &Node {
        self.tree.node(index)
    }

    pub(crate) fn child_indices(&self, index: u32) -> impl Iterator<Item = u32> + '_ {
        self.tree.children(index)
    }

    /// The key as a person reads it, escapes resolved.
    pub(crate) fn display_key(&self, index: u32) -> Option<String> {
        self.key_of(index).map(unescape)
    }

    /// A scalar as written, with a string's quotes taken off.
    ///
    /// The quotes are the row's job to imply, not the value's to carry: a
    /// column of `"a"`, `"b"`, `"c"` spends a fifth of its width on
    /// punctuation that is the same on every line.
    pub(crate) fn scalar_text(&self, index: u32) -> &str {
        let node = self.tree.node(index);
        if node.kind == Kind::String {
            self.string_body(index)
        } else {
            self.raw(&node.span)
        }
    }

    fn row(&self, index: u32) -> Row {
        self.row_at(index, self.path_of(index))
    }

    fn row_at(&self, index: u32, path: String) -> Row {
        let node = self.tree.node(index);
        let (preview, truncated) = self.preview(index);
        Row {
            id: index,
            path,
            key: self.display_key(index),
            kind: node.kind.as_str(),
            preview,
            line: node.line,
            children: node.children,
            truncated,
        }
    }

    fn key_of(&self, index: u32) -> Option<&str> {
        self.tree
            .node(index)
            .key
            .clone()
            .map(|range| self.raw(&range))
    }

    fn raw(&self, range: &Range<usize>) -> &str {
        &self.source[range.clone()]
    }

    /// What the row shows to the right of the key.
    fn preview(&self, index: u32) -> (String, bool) {
        let node = self.tree.node(index);
        match node.kind {
            // The count is the preview. A container's contents are one click
            // away and putting a slice of them here would be a second,
            // worse rendering of the thing below it.
            Kind::Object => (plural(node.children, "key", "keys"), false),
            Kind::Array => (plural(node.children, "item", "items"), false),
            Kind::String => clip(&unescape(self.string_body(index))),
            _ => clip(self.raw(&node.span)),
        }
    }

    /// A string node's contents, quotes excluded.
    fn string_body(&self, index: u32) -> &str {
        let span = &self.tree.node(index).span;
        let inner = span.start + 1..span.end.saturating_sub(1).max(span.start + 1);
        self.raw(&inner)
    }
}

fn plural(count: u32, one: &str, many: &str) -> String {
    format!("{count} {}", if count == 1 { one } else { many })
}

fn clip(text: &str) -> (String, bool) {
    if text.chars().count() <= MAX_PREVIEW {
        return (text.to_string(), false);
    }
    (text.chars().take(MAX_PREVIEW).collect(), true)
}

/// A key as it appears in a path.
///
/// `.name` where the key would survive being written that way, and
/// `["odd one"]` where it would not. Both forms are understood coming back in,
/// so a path copied out of the viewer can be pasted into a search.
fn key_step(key: &str) -> String {
    let plain = !key.is_empty()
        && !key.starts_with(|c: char| c.is_ascii_digit())
        && key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '$');
    if plain {
        format!(".{key}")
    } else {
        format!("[{}]", quote(&unescape(key)))
    }
}

fn quote(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        if ch == '"' || ch == '\\' {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push('"');
    out
}

enum Step {
    Key(String),
    Index(usize),
}

/// Reads a path back into steps. `None` for anything that is not one.
fn steps(path: &str) -> Option<Vec<Step>> {
    let bytes: Vec<char> = path.chars().collect();
    if bytes.first() != Some(&'$') {
        return None;
    }
    let mut out = Vec::new();
    let mut at = 1usize;

    while at < bytes.len() {
        match bytes[at] {
            '.' => {
                at += 1;
                let start = at;
                while at < bytes.len() && bytes[at] != '.' && bytes[at] != '[' {
                    at += 1;
                }
                if at == start {
                    return None;
                }
                out.push(Step::Key(bytes[start..at].iter().collect()));
            }
            '[' => {
                at += 1;
                if at < bytes.len() && bytes[at] == '"' {
                    at += 1;
                    let mut key = String::new();
                    loop {
                        match bytes.get(at)? {
                            '\\' => {
                                key.push(*bytes.get(at + 1)?);
                                at += 2;
                            }
                            '"' => {
                                at += 1;
                                break;
                            }
                            other => {
                                key.push(*other);
                                at += 1;
                            }
                        }
                    }
                    if bytes.get(at) != Some(&']') {
                        return None;
                    }
                    at += 1;
                    out.push(Step::Key(key));
                } else {
                    let start = at;
                    while at < bytes.len() && bytes[at] != ']' {
                        at += 1;
                    }
                    let number: String = bytes[start..at].iter().collect();
                    out.push(Step::Index(number.parse().ok()?));
                    at += 1;
                }
            }
            _ => return None,
        }
    }
    Some(out)
}

/// A JSON string's escapes, resolved for display.
///
/// Control characters come back as their escape sequence rather than as
/// themselves: a row is one line, and a value containing a real newline would
/// otherwise break the layout of the tree it is drawn in.
pub fn unescape(text: &str) -> String {
    if !text.contains('\\') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push_str("\\n"),
            Some('r') => out.push_str("\\r"),
            Some('t') => out.push_str("\\t"),
            Some('b') => out.push_str("\\b"),
            Some('f') => out.push_str("\\f"),
            Some('"') => out.push('"'),
            Some('/') => out.push('/'),
            Some('\\') => out.push('\\'),
            Some('u') => {
                let hex: String = chars.by_ref().take(4).collect();
                match u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    // A lone surrogate is legal in JSON and is not a character.
                    // Showing the escape is more honest than showing U+FFFD.
                    None => out.push_str(&format!("\\u{hex}")),
                    Some(c) if (c as u32) < 0x20 => out.push_str(&format!("\\u{hex}")),
                    Some(c) => out.push(c),
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(source: &str) -> Document {
        Document::open(source.to_string()).expect("this should parse")
    }

    const SAMPLE: &str = r#"{
      "name": "figylo",
      "version": "1.2.0",
      "scripts": { "dev": "vite", "test": "node run.mjs" },
      "keywords": ["editor", "terminal", "agent"],
      "private": true,
      "weird key": 1,
      "2fa": false
    }"#;

    #[test]
    fn the_root_row_says_what_the_document_is() {
        let row = doc(SAMPLE).root_row();
        assert_eq!(row.kind, "object");
        assert_eq!(row.preview, "7 keys");
        assert_eq!(row.path, "$");
        assert_eq!(row.line, 1);
    }

    #[test]
    fn a_window_of_children_is_the_slice_it_asked_for() {
        let document = doc(SAMPLE);
        let rows = document.rows(document.resolve("$").unwrap(), 1, 2);
        let keys: Vec<_> = rows.iter().map(|row| row.key.clone().unwrap()).collect();
        assert_eq!(keys, ["version", "scripts"]);
    }

    #[test]
    fn asking_past_the_end_gives_nothing_rather_than_failing() {
        let document = doc(SAMPLE);
        assert!(document.rows(0, 500, 10).is_empty());
    }

    #[test]
    fn a_window_cannot_ask_for_more_than_the_cap() {
        let big: String = format!("[{}]", vec!["1"; 3_000].join(","));
        let document = doc(&big);
        assert_eq!(document.rows(0, 0, 50_000).len(), MAX_ROWS as usize);
    }

    #[test]
    fn a_container_previews_as_its_size_and_not_its_contents() {
        let document = doc(SAMPLE);
        let rows = document.rows(0, 0, 10);
        let by_key = |name: &str| {
            rows.iter()
                .find(|row| row.key.as_deref() == Some(name))
                .unwrap()
        };
        assert_eq!(by_key("scripts").preview, "2 keys");
        assert_eq!(by_key("keywords").preview, "3 items");
        assert_eq!(by_key("name").preview, "figylo");
        assert_eq!(by_key("private").preview, "true");
    }

    #[test]
    fn one_child_is_singular() {
        assert_eq!(doc(r#"{"a": 1}"#).root_row().preview, "1 key");
        assert_eq!(doc("[1]").root_row().preview, "1 item");
        assert_eq!(doc("[]").root_row().preview, "0 items");
    }

    /* ─── Paths ────────────────────────────────────────────────────────── */

    #[test]
    fn a_path_uses_a_dot_where_it_can_and_brackets_where_it_must() {
        let document = doc(SAMPLE);
        let paths: Vec<String> = document
            .rows(0, 0, 10)
            .iter()
            .map(|row| row.path.clone())
            .collect();
        assert!(paths.contains(&"$.name".to_string()));
        assert!(paths.contains(&r#"$["weird key"]"#.to_string()));
        // A key that starts with a digit would not read back as a dot step.
        assert!(paths.contains(&r#"$["2fa"]"#.to_string()));
    }

    #[test]
    fn an_array_element_is_named_by_its_position() {
        let document = doc(SAMPLE);
        let keywords = document.resolve("$.keywords").unwrap();
        let rows = document.rows(keywords, 0, 10);
        assert_eq!(rows[1].path, "$.keywords[1]");
        assert_eq!(rows[1].key, None, "an index is not a key");
        assert_eq!(rows[1].preview, "terminal");
    }

    #[test]
    fn every_path_the_viewer_writes_resolves_back_to_the_node_it_came_from() {
        // The round trip is the whole contract: the frontend keys its
        // expansion state on these strings and asks for them again after the
        // next re-parse.
        let document = doc(SAMPLE);
        for index in 0..document.nodes() {
            let path = document.path_of(index);
            assert_eq!(
                document.resolve(&path),
                Some(index),
                "{path} did not come back"
            );
        }
    }

    #[test]
    fn a_windows_paths_are_the_ones_path_of_would_have_built() {
        // `rows` grows them from the parent's instead of walking up per row,
        // which is the difference between a window costing the same wherever
        // it is in a long array and costing more the further down it goes.
        let big = format!(
            "[{}]",
            (0..500).map(|i| format!(r#"{{"n": {i}}}"#)).collect::<Vec<_>>().join(",")
        );
        let document = doc(&big);
        for offset in [0u32, 1, 199, 400] {
            for row in document.rows(0, offset, 5) {
                assert_eq!(row.path, document.path_of(row.id), "at offset {offset}");
                assert_eq!(document.resolve(&row.path), Some(row.id));
            }
        }
    }

    #[test]
    fn a_window_deep_in_an_object_still_names_its_keys_properly() {
        let document = doc(SAMPLE);
        let rows = document.rows(0, 5, 2);
        assert_eq!(rows[0].path, r#"$["weird key"]"#);
        assert_eq!(rows[1].path, r#"$["2fa"]"#);
    }

    #[test]
    fn a_path_that_no_longer_exists_is_none_rather_than_an_error() {
        let document = doc(SAMPLE);
        assert_eq!(document.resolve("$.gone"), None);
        assert_eq!(document.resolve("$.keywords[99]"), None);
        assert_eq!(document.resolve("not a path"), None);
    }

    #[test]
    fn a_nested_path_walks_all_the_way_down() {
        let document = doc(SAMPLE);
        let index = document.resolve("$.scripts.test").unwrap();
        assert_eq!(document.text_of(index), r#""node run.mjs""#);
    }

    /* ─── Search ───────────────────────────────────────────────────────── */

    #[test]
    fn search_finds_keys_and_values_and_says_which() {
        let document = doc(SAMPLE);

        let (hits, total) = document.search("test", 50);
        assert_eq!(total, 1);
        assert!(hits[0].in_key, "`test` is a key here");
        assert_eq!(hits[0].path, "$.scripts.test");

        let (hits, total) = document.search("editor", 50);
        assert_eq!(total, 1);
        assert!(!hits[0].in_key, "`editor` is a value here");
        assert_eq!(hits[0].path, "$.keywords[0]");
    }

    #[test]
    fn search_ignores_case() {
        assert_eq!(doc(SAMPLE).search("FIGYLO", 10).1, 1);
    }

    #[test]
    fn search_reports_how_many_it_did_not_return() {
        let many = format!("[{}]", vec![r#""needle""#; 100].join(","));
        let (hits, total) = doc(&many).search("needle", 10);
        assert_eq!(hits.len(), 10);
        assert_eq!(total, 100);
    }

    #[test]
    fn an_empty_query_finds_nothing_rather_than_everything() {
        assert_eq!(doc(SAMPLE).search("   ", 10).1, 0);
    }

    #[test]
    fn a_container_is_not_matched_by_its_own_contents() {
        // `scripts` spans the text of both its values; matching on the span
        // would make every ancestor of every hit a hit as well.
        let (_, total) = doc(SAMPLE).search("vite", 10);
        assert_eq!(total, 1);
    }

    /* ─── Scalars as text ──────────────────────────────────────────────── */

    #[test]
    fn a_long_value_is_cut_and_says_so() {
        let long = format!(r#"{{"a": "{}"}}"#, "x".repeat(500));
        let document = doc(&long);
        let row = &document.rows(0, 0, 1)[0];
        assert_eq!(row.preview.chars().count(), MAX_PREVIEW);
        assert!(row.truncated);
    }

    #[test]
    fn a_newline_in_a_value_stays_one_row() {
        let document = doc(r#"{"a": "one\ntwo"}"#);
        let row = &document.rows(0, 0, 1)[0];
        assert_eq!(row.preview, "one\\ntwo");
        assert!(!row.preview.contains('\n'));
    }

    #[test]
    fn the_escapes_a_person_meant_are_resolved() {
        let document = doc(r#"{"a": "quote \" slash \\ unicode é"}"#);
        assert_eq!(document.rows(0, 0, 1)[0].preview, r#"quote " slash \ unicode é"#);
    }

    #[test]
    fn a_lone_surrogate_is_shown_as_what_was_written() {
        // It is legal JSON and it is not a character. U+FFFD would be a lie
        // about the file's contents.
        assert_eq!(unescape(r#"\ud800"#), r#"\ud800"#);
    }

    #[test]
    fn an_escaped_key_is_readable_in_a_row_and_quoted_in_a_path() {
        let document = doc(r#"{"a \"b\"": 1}"#);
        let row = &document.rows(0, 0, 1)[0];
        assert_eq!(row.key.as_deref(), Some(r#"a "b""#));
        assert_eq!(row.path, r#"$["a \"b\""]"#);
        assert_eq!(document.resolve(&row.path), Some(1));
    }

    /* ─── Failure ──────────────────────────────────────────────────────── */

    #[test]
    fn a_broken_document_reports_where_rather_than_that() {
        // `.err()` rather than `.unwrap_err()`, which would need `Debug` on
        // the document — and a derived one prints the whole source, so a
        // failing test on a 40MB file would print 40MB.
        let failure = Document::open("{\n  \"a\": \n}".into()).err().unwrap();
        assert_eq!(failure.line, 3);
        assert!(!failure.message.is_empty());
    }

    #[test]
    fn the_size_of_the_document_is_reported_in_what_it_actually_is() {
        let document = doc(SAMPLE);
        assert_eq!(document.bytes(), SAMPLE.len() as u64);
        assert_eq!(document.lines(), 9);
        // The root, its seven members, and the five values inside `scripts`
        // and `keywords`.
        assert_eq!(document.nodes(), 13);
    }
}
