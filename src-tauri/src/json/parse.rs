//! A JSON parser that remembers where everything was.
//!
//! `serde_json` would parse these files faster than this does and is already in
//! the tree. It is the wrong tool here for one reason: **it throws away the
//! positions**, and every question the viewer exists to answer is a question
//! about position. Which line is this key on, so the editor can jump there.
//! What order were the keys in, so the tree reads like the file. Where exactly
//! did it stop being valid, so the error points at a character rather than at a
//! file.
//!
//! So: a recursive-descent parser over the bytes, which is about three hundred
//! lines and gives all three.
//!
//! ## The shape, and why it is a flat arena
//!
//! Nodes live in one `Vec` and refer to each other by index. A tree of
//! `Box<Node>` would be one allocation per value — on a 40MB document that is
//! several million of them, and the allocator becomes the parser's dominant
//! cost. The arena is one growable buffer, and an index is four bytes where a
//! pointer is eight.
//!
//! Children hang off `first_child` and `next_sibling` rather than a `Vec` per
//! container, for the same reason: a `Vec<u32>` on every object is an
//! allocation on every object. Walking a container's children means following
//! the sibling chain, which is a pointer chase through memory that was filled
//! in order.
//!
//! **No node owns a string.** A key or a scalar is a byte range into the source
//! text, which the document keeps. Copying every key out would roughly double
//! the memory for a document made mostly of keys, which is what JSON usually
//! is.
//!
//! ## What it accepts that JSON does not
//!
//! Comments and trailing commas. Not out of permissiveness: `tsconfig.json` is
//! mapped to this language by `editor-lang.ts`, VS Code writes comments into it
//! by default, and a viewer that reported the project's own config as invalid
//! would be wrong about the commonest JSON file in the repository. `.jsonc` and
//! `.json5` map here too.
//!
//! Everything else is strict. A viewer that silently accepts `{a: 1}` teaches
//! you that your file is fine until something that is not this parser reads it.

use std::ops::Range;

/// How deep nesting may go before it is refused.
///
/// This parser recurses, so depth is stack. `[[[[[…]]]]]` a million deep is a
/// 40-byte file that would otherwise overflow it and take the process with it —
/// and "the window vanished" is the worst possible way to report a malformed
/// file. Five hundred is far past any document a person has written and far
/// below what the stack can take.
pub const MAX_DEPTH: u32 = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Object,
    Array,
    String,
    Number,
    Bool,
    Null,
}

impl Kind {
    /// The word the frontend draws. Matched as a string on the other side,
    /// so it is spelled once, here.
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Object => "object",
            Kind::Array => "array",
            Kind::String => "string",
            Kind::Number => "number",
            Kind::Bool => "boolean",
            Kind::Null => "null",
        }
    }

    pub fn is_container(self) -> bool {
        matches!(self, Kind::Object | Kind::Array)
    }
}

/// One value, and where it came from.
#[derive(Debug, Clone)]
pub struct Node {
    pub kind: Kind,
    /// The key this value was filed under, as a range into the source, with
    /// the quotes already stripped. `None` for array elements and for the root.
    pub key: Option<Range<usize>>,
    /// The raw text of the value. For a container this spans the brackets, so
    /// it is what a "copy this subtree" would hand back; for a scalar it is
    /// the literal as written, quotes included for a string.
    pub span: Range<usize>,
    /// 1-based, because everything shown to a person in this app is.
    pub line: u32,
    pub parent: Option<u32>,
    pub first_child: Option<u32>,
    pub next_sibling: Option<u32>,
    /// How many children a container has. Zero for a scalar.
    ///
    /// Kept rather than counted on demand: "1,482 items" is drawn on the
    /// collapsed row of every container on screen, and counting a chain of a
    /// million siblings to label one row is how a tree that scrolls smoothly
    /// stops doing so.
    pub children: u32,
}

/// Where a parse gave up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub line: u32,
    pub column: u32,
    /// Byte offset, so the editor can put the caret exactly there.
    pub offset: usize,
}

/// A parsed document: the arena, and the root's index.
#[derive(Debug)]
pub struct Tree {
    pub nodes: Vec<Node>,
    pub root: u32,
}

impl Tree {
    pub fn node(&self, index: u32) -> &Node {
        &self.nodes[index as usize]
    }

    /// A container's children, in document order.
    pub fn children(&self, index: u32) -> ChildIter<'_> {
        ChildIter {
            tree: self,
            next: self.node(index).first_child,
        }
    }
}

pub struct ChildIter<'a> {
    tree: &'a Tree,
    next: Option<u32>,
}

impl Iterator for ChildIter<'_> {
    type Item = u32;

    fn next(&mut self) -> Option<u32> {
        let current = self.next?;
        self.next = self.tree.node(current).next_sibling;
        Some(current)
    }
}

/// Parses `source`, or says where it stopped.
pub fn parse(source: &str) -> Result<Tree, ParseError> {
    let mut parser = Parser {
        bytes: source.as_bytes(),
        pos: 0,
        line: 1,
        line_start: 0,
        nodes: Vec::new(),
    };

    parser.skip_trivia()?;
    let root = parser.value(None, None, 0)?;
    parser.skip_trivia()?;

    if parser.pos < parser.bytes.len() {
        return Err(parser.error("there is more than one value in this file"));
    }

    Ok(Tree {
        nodes: parser.nodes,
        root,
    })
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
    line: u32,
    /// Offset of the current line's first byte, so a column is a subtraction
    /// rather than a backwards scan.
    line_start: usize,
    nodes: Vec<Node>,
}

impl<'a> Parser<'a> {
    fn error(&self, message: impl Into<String>) -> ParseError {
        ParseError {
            message: message.into(),
            line: self.line,
            // 1-based, and counted in bytes. A column that is wrong by a few
            // on a line of emoji is better than one that costs a scan of the
            // line to be right.
            column: (self.pos - self.line_start + 1) as u32,
            offset: self.pos,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn bump(&mut self) {
        if self.bytes.get(self.pos) == Some(&b'\n') {
            self.line += 1;
            self.line_start = self.pos + 1;
        }
        self.pos += 1;
    }

    /// Whitespace and comments, which this parser treats as the same thing.
    fn skip_trivia(&mut self) -> Result<(), ParseError> {
        loop {
            match self.peek() {
                Some(b' ' | b'\t' | b'\r' | b'\n') => self.bump(),
                Some(b'/') => match self.bytes.get(self.pos + 1) {
                    Some(b'/') => {
                        while let Some(byte) = self.peek() {
                            if byte == b'\n' {
                                break;
                            }
                            self.bump();
                        }
                    }
                    Some(b'*') => {
                        let opened = self.error("this block comment is never closed");
                        self.bump();
                        self.bump();
                        loop {
                            match self.peek() {
                                None => return Err(opened),
                                Some(b'*') if self.bytes.get(self.pos + 1) == Some(&b'/') => {
                                    self.bump();
                                    self.bump();
                                    break;
                                }
                                Some(_) => self.bump(),
                            }
                        }
                    }
                    _ => return Ok(()),
                },
                _ => return Ok(()),
            }
        }
    }

    /// Pushes a node and returns its index, wiring it to its parent.
    fn push(&mut self, node: Node) -> u32 {
        let index = self.nodes.len() as u32;
        self.nodes.push(node);
        index
    }

    fn value(
        &mut self,
        parent: Option<u32>,
        key: Option<Range<usize>>,
        depth: u32,
    ) -> Result<u32, ParseError> {
        if depth > MAX_DEPTH {
            return Err(self.error(format!(
                "nesting goes deeper than {MAX_DEPTH} levels, which is deeper than this can read"
            )));
        }

        let start = self.pos;
        let line = self.line;

        let kind = match self.peek() {
            Some(b'{') => Kind::Object,
            Some(b'[') => Kind::Array,
            Some(b'"') => Kind::String,
            Some(b't' | b'f') => Kind::Bool,
            Some(b'n') => Kind::Null,
            Some(b'-' | b'0'..=b'9') => Kind::Number,
            Some(_) => return Err(self.error("this is not where a value can start")),
            None => return Err(self.error("the file ends where a value was expected")),
        };

        // Pushed before the children, so a parent's index is always lower than
        // its children's — which is what makes "every node under this one" a
        // forward walk rather than a search.
        let index = self.push(Node {
            kind,
            key,
            span: start..start,
            line,
            parent,
            first_child: None,
            next_sibling: None,
            children: 0,
        });

        match kind {
            Kind::Object => self.container(index, depth, b'}')?,
            Kind::Array => self.container(index, depth, b']')?,
            Kind::String => {
                self.string()?;
            }
            Kind::Bool => self.literal_of(&[b"true", b"false"])?,
            Kind::Null => self.literal_of(&[b"null"])?,
            Kind::Number => self.number()?,
        }

        self.nodes[index as usize].span = start..self.pos;
        Ok(index)
    }

    /// An object or an array: they differ only in whether a member has a key.
    fn container(&mut self, index: u32, depth: u32, close: u8) -> Result<(), ParseError> {
        let is_object = close == b'}';
        self.bump(); // the opening bracket

        let mut last: Option<u32> = None;
        let mut count: u32 = 0;

        loop {
            self.skip_trivia()?;
            match self.peek() {
                None => {
                    return Err(self.error(if is_object {
                        "the file ends inside an object"
                    } else {
                        "the file ends inside an array"
                    }))
                }
                // A trailing comma left us here, which is allowed.
                Some(byte) if byte == close => {
                    self.bump();
                    break;
                }
                Some(_) => {}
            }

            let key = if is_object {
                if self.peek() != Some(b'"') {
                    return Err(self.error("a key has to be a quoted string"));
                }
                let range = self.string()?;
                self.skip_trivia()?;
                if self.peek() != Some(b':') {
                    return Err(self.error("this key has no colon after it"));
                }
                self.bump();
                self.skip_trivia()?;
                Some(range)
            } else {
                None
            };

            let child = self.value(Some(index), key, depth + 1)?;
            count += 1;
            match last {
                None => self.nodes[index as usize].first_child = Some(child),
                Some(previous) => self.nodes[previous as usize].next_sibling = Some(child),
            }
            last = Some(child);

            self.skip_trivia()?;
            match self.peek() {
                Some(b',') => self.bump(),
                Some(byte) if byte == close => {
                    self.bump();
                    break;
                }
                None => {
                    return Err(self.error("the file ends before this is closed"));
                }
                Some(_) => return Err(self.error("a comma or a closing bracket was expected")),
            }
        }

        self.nodes[index as usize].children = count;
        Ok(())
    }

    /// Consumes a string and returns the range of its contents, quotes
    /// excluded. The escapes are left exactly as written: unescaping is for
    /// the rows that get drawn, and most of these will never be one.
    fn string(&mut self) -> Result<Range<usize>, ParseError> {
        let opened = self.error("this string is never closed");
        self.bump(); // the opening quote
        let start = self.pos;

        loop {
            match self.peek() {
                None => return Err(opened),
                Some(b'"') => {
                    let end = self.pos;
                    self.bump();
                    return Ok(start..end);
                }
                Some(b'\\') => {
                    self.bump();
                    if self.peek().is_none() {
                        return Err(opened);
                    }
                    self.bump();
                }
                // A raw newline inside a string is the commonest way a
                // hand-edited file breaks, and reporting it here points at the
                // line it started on rather than at the end of the file.
                Some(b'\n') => return Err(opened),
                Some(_) => self.bump(),
            }
        }
    }

    fn literal_of(&mut self, allowed: &[&[u8]]) -> Result<(), ParseError> {
        for word in allowed {
            if self.bytes[self.pos..].starts_with(word) {
                for _ in 0..word.len() {
                    self.bump();
                }
                return Ok(());
            }
        }
        Err(self.error("this is not a value"))
    }

    fn number(&mut self) -> Result<(), ParseError> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.bump();
        }
        let digits_before = self.digits();
        if digits_before == 0 {
            return Err(self.error("this number has no digits"));
        }
        if self.peek() == Some(b'.') {
            self.bump();
            if self.digits() == 0 {
                return Err(self.error("this number ends with a decimal point"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.bump();
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.bump();
            }
            if self.digits() == 0 {
                return Err(self.error("this exponent has no digits"));
            }
        }
        debug_assert!(self.pos > start);
        Ok(())
    }

    fn digits(&mut self) -> usize {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.bump();
        }
        self.pos - start
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(source: &str) -> Tree {
        parse(source).expect("this should parse")
    }

    #[test]
    fn a_scalar_on_its_own_is_a_document() {
        let parsed = tree("42");
        assert_eq!(parsed.node(parsed.root).kind, Kind::Number);
        assert_eq!(parsed.nodes.len(), 1);
    }

    #[test]
    fn an_object_keeps_its_keys_in_the_order_they_were_written() {
        // The order is the whole reason this is not `serde_json::Value`, whose
        // map sorts unless a feature says otherwise. A config file read back
        // alphabetically is a different file to look at.
        let source = r#"{"zebra": 1, "apple": 2, "mango": 3}"#;
        let parsed = tree(source);
        let keys: Vec<&str> = parsed
            .children(parsed.root)
            .map(|index| {
                let range = parsed.node(index).key.clone().unwrap();
                &source[range]
            })
            .collect();
        assert_eq!(keys, ["zebra", "apple", "mango"]);
    }

    #[test]
    fn every_value_remembers_the_line_it_started_on() {
        let source = "{\n  \"a\": 1,\n  \"b\": {\n    \"c\": [\n      true\n    ]\n  }\n}";
        let parsed = tree(source);
        let line_of = |path: &[usize]| -> u32 {
            let mut index = parsed.root;
            for step in path {
                index = parsed.children(index).nth(*step).unwrap();
            }
            parsed.node(index).line
        };
        assert_eq!(line_of(&[]), 1);
        assert_eq!(line_of(&[0]), 2, "\"a\"");
        assert_eq!(line_of(&[1]), 3, "\"b\"");
        assert_eq!(line_of(&[1, 0]), 4, "\"c\"");
        assert_eq!(line_of(&[1, 0, 0]), 5, "true");
    }

    #[test]
    fn a_container_counts_its_children_once() {
        let parsed = tree(r#"{"a": [1, 2, 3], "b": {}}"#);
        assert_eq!(parsed.node(parsed.root).children, 2);
        let a = parsed.children(parsed.root).next().unwrap();
        assert_eq!(parsed.node(a).children, 3);
        let b = parsed.children(parsed.root).nth(1).unwrap();
        assert_eq!(parsed.node(b).children, 0);
    }

    #[test]
    fn a_span_is_the_text_the_value_was_written_as() {
        let source = r#"{"a": {"b": [1, 2]}}"#;
        let parsed = tree(source);
        let a = parsed.children(parsed.root).next().unwrap();
        assert_eq!(&source[parsed.node(a).span.clone()], r#"{"b": [1, 2]}"#);
        let b = parsed.children(a).next().unwrap();
        assert_eq!(&source[parsed.node(b).span.clone()], "[1, 2]");
    }

    #[test]
    fn a_parent_is_always_earlier_in_the_arena_than_its_children() {
        // Relied on elsewhere: "everything under this node" is a forward walk.
        let parsed = tree(r#"{"a": {"b": {"c": 1}}, "d": [[[2]]]}"#);
        for (index, node) in parsed.nodes.iter().enumerate() {
            if let Some(parent) = node.parent {
                assert!(parent < index as u32);
            }
        }
    }

    /* ─── What it accepts beyond the standard ──────────────────────────── */

    #[test]
    fn comments_are_skipped_because_tsconfig_has_them() {
        let parsed = tree(
            r#"{
              // which files
              "include": ["src"], /* and the rest */
              "strict": true
            }"#,
        );
        assert_eq!(parsed.node(parsed.root).children, 2);
    }

    #[test]
    fn a_trailing_comma_is_not_an_error() {
        assert_eq!(tree(r#"{"a": 1,}"#).node(0).children, 1);
        assert_eq!(tree("[1, 2, ]").node(0).children, 2);
    }

    #[test]
    fn a_comment_does_not_hide_the_line_a_value_is_on() {
        let parsed = tree("{\n  // a note\n  \"a\": 1\n}");
        let a = parsed.children(parsed.root).next().unwrap();
        assert_eq!(parsed.node(a).line, 3);
    }

    /* ─── Where it stops ───────────────────────────────────────────────── */

    #[test]
    fn an_unquoted_key_is_refused_with_its_position() {
        let error = parse("{\n  a: 1\n}").unwrap_err();
        assert_eq!(error.line, 2);
        assert_eq!(error.column, 3);
        assert!(error.message.contains("quoted"));
    }

    #[test]
    fn an_unclosed_string_points_at_where_it_opened() {
        // Not at the end of the file, which is where the parser noticed.
        let error = parse("{\n  \"a\": \"oops\n}").unwrap_err();
        assert_eq!(error.line, 2);
        assert!(error.message.contains("never closed"));
    }

    #[test]
    fn a_second_value_after_the_first_is_an_error() {
        let error = parse("{} {}").unwrap_err();
        assert!(error.message.contains("more than one value"));
    }

    #[test]
    fn nesting_past_the_limit_is_refused_rather_than_fatal() {
        // The point of the test is that this returns at all: the same input
        // without the depth check takes the process down with the stack.
        let deep = format!("{}1{}", "[".repeat(2_000), "]".repeat(2_000));
        let error = parse(&deep).unwrap_err();
        assert!(error.message.contains("deeper"));
    }

    #[test]
    fn the_numbers_that_are_not_numbers_are_refused() {
        for bad in ["01.", "-", "1e", "1.2.3", "+1"] {
            assert!(parse(bad).is_err(), "{bad} should not parse");
        }
    }

    #[test]
    fn the_numbers_that_are_numbers_are_accepted() {
        for good in ["0", "-1", "1.5", "1e10", "-2.5E-3", "1E+2"] {
            assert!(parse(good).is_ok(), "{good} should parse");
        }
    }

    #[test]
    fn an_empty_file_is_an_error_about_the_file_rather_than_a_panic() {
        let error = parse("   ").unwrap_err();
        assert_eq!(error.line, 1);
        assert!(error.message.contains("ends"));
    }

    /// What this costs on a file nobody would open in a text editor.
    ///
    /// Ignored, because a benchmark in a unit suite is a slow unit suite. Run
    /// it when touching this file:
    ///
    /// ```text
    /// cargo test --lib json::parse::tests::the_speed -- --ignored --nocapture
    /// ```
    ///
    /// The number it prints is the reason the parse is on this side of the IPC
    /// boundary at all. If it ever stops being comfortably faster than the
    /// webview could do the same work, the argument for this module is gone
    /// and it should go with it.
    #[test]
    #[ignore = "a benchmark, not a test"]
    fn the_speed_is_the_reason_this_is_in_rust() {
        let one = r#"{"id":12345,"name":"a reasonably typical record","tags":["alpha","beta"],"nested":{"flag":true,"score":-12.5e3,"note":null},"text":"some prose with an \"escape\" in it"}"#;
        let source = format!("[{}]", vec![one; 60_000].join(","));

        let started = std::time::Instant::now();
        let tree = parse(&source).expect("the generated document is valid");
        let took = started.elapsed();

        let mb = source.len() as f64 / (1024.0 * 1024.0);
        println!(
            "  {mb:.1}MB, {} nodes, {:?} ({:.0} MB/s)",
            tree.nodes.len(),
            took,
            mb / took.as_secs_f64()
        );
    }

    #[test]
    fn a_column_counts_from_the_start_of_its_own_line() {
        let error = parse("[\n\n\n  tru\n]").unwrap_err();
        assert_eq!(error.line, 4);
        assert_eq!(error.column, 3);
    }
}
