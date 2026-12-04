//! tree-sitter: symbols, imports and chunk boundaries, in one pass.
//!
//! One parse produces all three, which is why they share a module. Walking
//! the tree three times for three answers would be three times the cost for
//! no clarity.
//!
//! ## The grammar set, and why it is small
//!
//! Six languages from five crates — Rust, TypeScript, TSX, JavaScript, Python
//! and Go. Measured on 2026-12-04, debug `rlib`s: tree-sitter core 2.7 MB,
//! typescript 3.4 MB (two grammars), rust 1.4 MB, python 0.7 MB, javascript
//! 0.6 MB, go 0.4 MB — about **9.2 MB** of debug artefacts and roughly **30
//! seconds** on a cold build. Both numbers are permanent, which is why the set
//! starts here rather than at the fourteen languages claude-context ships.
//!
//! **Nothing is lost by a language being absent.** A file with no grammar is
//! still walked, hashed and chunked — by [`super::chunk::windows`], into
//! overlapping line windows. It is searchable, just less precisely. That is
//! the bargain that lets the set grow on evidence rather than on a guess, and
//! the test at the bottom of this file holds us to it.
//!
//! ## Queries, not a visitor
//!
//! Each language brings two S-expression queries: one for definitions, one for
//! imports. A query is data — it can be read, corrected and extended by
//! somebody who has never seen this file — where a hand-written visitor per
//! language is six hundred lines of `match` that only its author can change.
//!
//! The capture convention is `@name` for the identifier and `@def.<kind>` for
//! the whole definition, so the kind comes out of the capture name rather than
//! a parallel table that can drift.

use tree_sitter::{Language, Node, Parser, Query, QueryCursor, StreamingIterator};

use super::chunk::{self, Chunk};

/// Bumped when a grammar or a query changes in a way that makes stored
/// symbols or chunks wrong. Stored in `state`; a bump re-parses the workspace.
pub const GRAMMAR_VERSION: &str = "1";

/// A declaration, as the atlas records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    /// `function`, `method`, `class`, `struct`, `enum`, `trait`, `interface`,
    /// `type`, `module`, `const`, `macro`.
    pub kind: String,
    /// 1-based, as `read` numbers them.
    pub line: u32,
    pub col: u32,
    pub end_line: u32,
    /// The class, struct, trait or impl this sits inside, where there is one.
    pub parent: Option<String>,
    /// The declaration without its body, on one line.
    pub signature: String,
}

/// An import exactly as it was written.
///
/// Resolving a specifier to a file in this repository needs the set of files,
/// which this module does not have and should not: it is one parse of one
/// file. Resolution — and the `test_of` edge that depends on it — belongs with
/// `atlas_impact` in phase 9, where it can be tested against the thing that
/// uses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Import {
    pub specifier: String,
    pub line: u32,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Parsed {
    pub symbols: Vec<Symbol>,
    pub imports: Vec<Import>,
    pub chunks: Vec<Chunk>,
}

/// Whether a grammar is compiled in for this language.
///
/// `false` is not a refusal — it routes the file to the window chunker.
pub fn supports(language: &str) -> bool {
    grammar(language).is_some()
}

struct Grammar {
    language: Language,
    definitions: &'static str,
    imports: &'static str,
}

fn grammar(language: &str) -> Option<Grammar> {
    let (language, definitions, imports) = match language {
        "rust" => (
            tree_sitter_rust::LANGUAGE.into(),
            RUST_DEFINITIONS,
            RUST_IMPORTS,
        ),
        "typescript" => (
            tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
            TYPESCRIPT_DEFINITIONS,
            JAVASCRIPT_IMPORTS,
        ),
        "tsx" => (
            tree_sitter_typescript::LANGUAGE_TSX.into(),
            TYPESCRIPT_DEFINITIONS,
            JAVASCRIPT_IMPORTS,
        ),
        "javascript" | "jsx" => (
            tree_sitter_javascript::LANGUAGE.into(),
            JAVASCRIPT_DEFINITIONS,
            JAVASCRIPT_IMPORTS,
        ),
        "python" => (
            tree_sitter_python::LANGUAGE.into(),
            PYTHON_DEFINITIONS,
            PYTHON_IMPORTS,
        ),
        "go" => (tree_sitter_go::LANGUAGE.into(), GO_DEFINITIONS, GO_IMPORTS),
        _ => return None,
    };
    Some(Grammar {
        language,
        definitions,
        imports,
    })
}

// ─── The queries ────────────────────────────────────────────────────────────

const RUST_DEFINITIONS: &str = r#"
(function_item name: (identifier) @name) @def.function
(struct_item name: (type_identifier) @name) @def.struct
(enum_item name: (type_identifier) @name) @def.enum
(trait_item name: (type_identifier) @name) @def.trait
(type_item name: (type_identifier) @name) @def.type
(mod_item name: (identifier) @name) @def.module
(macro_definition name: (identifier) @name) @def.macro
(const_item name: (identifier) @name) @def.const
(static_item name: (identifier) @name) @def.const
"#;

const RUST_IMPORTS: &str = r#"
(use_declaration argument: (_) @specifier)
"#;

const TYPESCRIPT_DEFINITIONS: &str = r#"
(function_declaration name: (identifier) @name) @def.function
(generator_function_declaration name: (identifier) @name) @def.function
(class_declaration name: (type_identifier) @name) @def.class
(interface_declaration name: (type_identifier) @name) @def.interface
(type_alias_declaration name: (type_identifier) @name) @def.type
(enum_declaration name: (identifier) @name) @def.enum
(method_definition name: (property_identifier) @name) @def.method
(public_field_definition
  name: (property_identifier) @name
  value: [(arrow_function) (function_expression)]) @def.method
(variable_declarator
  name: (identifier) @name
  value: [(arrow_function) (function_expression)]) @def.function
"#;

const JAVASCRIPT_DEFINITIONS: &str = r#"
(function_declaration name: (identifier) @name) @def.function
(generator_function_declaration name: (identifier) @name) @def.function
(class_declaration name: (identifier) @name) @def.class
(method_definition name: (property_identifier) @name) @def.method
(variable_declarator
  name: (identifier) @name
  value: [(arrow_function) (function_expression)]) @def.function
"#;

const JAVASCRIPT_IMPORTS: &str = r#"
(import_statement source: (string (string_fragment) @specifier))
(export_statement source: (string (string_fragment) @specifier))
(call_expression
  function: (identifier) @require
  arguments: (arguments (string (string_fragment) @specifier))
  (#eq? @require "require"))
"#;

const PYTHON_DEFINITIONS: &str = r#"
(function_definition name: (identifier) @name) @def.function
(class_definition name: (identifier) @name) @def.class
"#;

const PYTHON_IMPORTS: &str = r#"
(import_statement name: (dotted_name) @specifier)
(import_from_statement module_name: (dotted_name) @specifier)
(import_from_statement module_name: (relative_import) @specifier)
"#;

const GO_DEFINITIONS: &str = r#"
(function_declaration name: (identifier) @name) @def.function
(method_declaration name: (field_identifier) @name) @def.method
(type_declaration (type_spec name: (type_identifier) @name)) @def.type
"#;

const GO_IMPORTS: &str = r#"
(import_spec path: (interpreted_string_literal) @specifier)
"#;

// ─── Parsing ────────────────────────────────────────────────────────────────

/// Parses `source`, returning symbols, imports and chunks.
///
/// `None` when there is no grammar for the language — the caller falls back to
/// windows. A file that *has* a grammar but will not parse cleanly is not
/// `None`: tree-sitter recovers from errors and yields what it could read,
/// which for a file somebody is midway through editing is most of it.
pub fn parse(path: &str, language: &str, source: &str) -> Option<Parsed> {
    let grammar = grammar(language)?;

    let mut parser = Parser::new();
    parser.set_language(&grammar.language).ok()?;
    let tree = parser.parse(source, None)?;
    let root = tree.root_node();

    let symbols = symbols_of(&grammar, root, source);
    let imports = imports_of(&grammar, root, source);
    let chunks = chunks_of(path, root, source, &symbols);

    Some(Parsed {
        symbols,
        imports,
        chunks,
    })
}

fn symbols_of(grammar: &Grammar, root: Node, source: &str) -> Vec<Symbol> {
    let Ok(query) = Query::new(&grammar.language, grammar.definitions) else {
        return Vec::new();
    };
    let names = query.capture_names();

    let mut found = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&query, root, source.as_bytes());

    while let Some(matched) = matches.next() {
        let mut name_node = None;
        let mut def_node = None;
        let mut kind = "";

        for capture in matched.captures() {
            let capture_name = names[capture.index as usize];
            if capture_name == "name" {
                name_node = Some(capture.node);
            } else if let Some(rest) = capture_name.strip_prefix("def.") {
                def_node = Some(capture.node);
                kind = rest;
            }
        }

        let (Some(name_node), Some(def_node)) = (name_node, def_node) else {
            continue;
        };
        let Ok(name) = name_node.utf8_text(source.as_bytes()) else {
            continue;
        };

        let start = def_node.start_position();
        found.push(Symbol {
            name: name.to_string(),
            kind: kind.to_string(),
            line: start.row as u32 + 1,
            col: start.column as u32 + 1,
            end_line: def_node.end_position().row as u32 + 1,
            parent: container_of(def_node, source),
            signature: signature_of(def_node, source),
        });
    }

    found.sort_by_key(|symbol| (symbol.line, symbol.col));
    found
}

fn imports_of(grammar: &Grammar, root: Node, source: &str) -> Vec<Import> {
    let Ok(query) = Query::new(&grammar.language, grammar.imports) else {
        return Vec::new();
    };
    let names = query.capture_names();

    let mut found = Vec::new();
    let mut cursor = QueryCursor::new();
    let mut matches = cursor.matches(&query, root, source.as_bytes());

    while let Some(matched) = matches.next() {
        for capture in matched.captures() {
            if names[capture.index as usize] != "specifier" {
                continue;
            }
            let Ok(text) = capture.node.utf8_text(source.as_bytes()) else {
                continue;
            };
            let specifier = text.trim_matches(['"', '\'', '`']).trim().to_string();
            if specifier.is_empty() {
                continue;
            }
            found.push(Import {
                specifier,
                line: capture.node.start_position().row as u32 + 1,
            });
        }
    }

    found.sort_by_key(|import| import.line);
    found.dedup();
    found
}

/// The named thing a definition sits inside: a class, an impl, a trait.
///
/// Walks up rather than tracking state on the way down, because a query match
/// arrives without its ancestry. For `impl Foo` the name is the type, which is
/// what somebody searching for `Foo::bar` has in mind.
fn container_of(node: Node, source: &str) -> Option<String> {
    let mut cursor = node.parent();
    while let Some(current) = cursor {
        let kind = current.kind();
        let interesting = matches!(
            kind,
            "impl_item"
                | "trait_item"
                | "class_declaration"
                | "class_definition"
                | "class_body"
                | "interface_declaration"
                | "mod_item"
        );
        if interesting {
            // `class_body` is the node a method actually hangs off; its parent
            // carries the name.
            let named = if kind == "class_body" {
                current.parent()
            } else {
                Some(current)
            };
            if let Some(named) = named {
                if let Some(name) = name_field(named, source) {
                    return Some(name);
                }
                // `impl Foo` has no `name` field — the type is the identity.
                if let Some(kind_node) = named.child_by_field_name("type") {
                    if let Ok(text) = kind_node.utf8_text(source.as_bytes()) {
                        return Some(text.to_string());
                    }
                }
            }
        }
        cursor = current.parent();
    }
    None
}

fn name_field(node: Node, source: &str) -> Option<String> {
    node.child_by_field_name("name")
        .and_then(|name| name.utf8_text(source.as_bytes()).ok())
        .map(String::from)
}

/// The declaration without its body, collapsed onto one line.
///
/// Everything from the start of the definition to the start of its body, which
/// for every language here is the useful half: `fn refresh(&mut self) ->
/// Result<Token>` rather than four hundred lines of it.
fn signature_of(node: Node, source: &str) -> String {
    let end = node
        .child_by_field_name("body")
        .map(|body| body.start_byte())
        .unwrap_or_else(|| {
            // No body — a type alias, a const. Stop at the end of the
            // declaration or the first newline, whichever comes first.
            let text = &source[node.start_byte()..node.end_byte()];
            node.start_byte() + text.find('\n').unwrap_or(text.len())
        });
    let end = end.min(source.len()).max(node.start_byte());
    chunk::collapse(&source[node.start_byte()..end])
        .trim_end_matches(['{', '=', ':'])
        .trim()
        .to_string()
}

// ─── Chunking ───────────────────────────────────────────────────────────────

/// One chunk per leaf definition, plus a header chunk for a container that has
/// chunked children.
///
/// Leaves rather than everything, because chunking a class *and* each of its
/// methods embeds the same lines twice: twice the index, twice the bill, and a
/// search that returns the same code at ranks one and two. The container still
/// gets a chunk of its own — its declaration and whatever sits above the first
/// method — so `class SessionStore` is findable even though its body is
/// indexed as methods.
fn chunks_of(path: &str, root: Node, source: &str, symbols: &[Symbol]) -> Vec<Chunk> {
    let lines: Vec<&str> = source.lines().collect();
    if lines.is_empty() || symbols.is_empty() {
        return chunk::windows(path, source);
    }

    let leaves: Vec<&Symbol> = symbols
        .iter()
        .filter(|symbol| !symbols.iter().any(|other| contains(symbol, other)))
        .collect();

    let mut chunks = Vec::new();

    for symbol in symbols {
        let children: Vec<&Symbol> = symbols
            .iter()
            .filter(|other| contains(symbol, other))
            .collect();

        if children.is_empty() {
            continue;
        }
        // A container: everything from its declaration to its first chunked
        // child.
        let first_child = children.iter().map(|child| child.line).min().unwrap_or(symbol.end_line);
        if first_child > symbol.line {
            let end = (first_child - 1).min(symbol.end_line);
            chunks.push(slice(path, symbol, "header", &lines, symbol.line, end, None));
        }
    }

    for symbol in leaves {
        let boundaries = statement_lines(root, symbol, source);
        let pieces = chunk::split_points(symbol.line, symbol.end_line, &boundaries);
        let total = pieces.len();
        for (index, (start, end)) in pieces.into_iter().enumerate() {
            let part = if total > 1 {
                Some((index + 1, total))
            } else {
                None
            };
            chunks.push(slice(path, symbol, &symbol.kind, &lines, start, end, part));
        }
    }

    chunks.sort_by_key(|chunk| (chunk.start_line, chunk.end_line));
    if chunks.is_empty() {
        return chunk::windows(path, source);
    }
    chunks
}

fn contains(outer: &Symbol, inner: &Symbol) -> bool {
    !std::ptr::eq(outer, inner)
        && (outer.line, outer.end_line) != (inner.line, inner.end_line)
        && outer.line <= inner.line
        && inner.end_line <= outer.end_line
}

fn slice(
    path: &str,
    symbol: &Symbol,
    kind: &str,
    lines: &[&str],
    start_line: u32,
    end_line: u32,
    part: Option<(usize, usize)>,
) -> Chunk {
    let from = (start_line.saturating_sub(1) as usize).min(lines.len());
    let to = (end_line as usize).min(lines.len());
    let body = if from < to { &lines[from..to] } else { &[][..] };

    chunk::from_lines(
        path,
        Some(&symbol.name),
        Some(&symbol.signature),
        kind,
        body,
        start_line,
        part,
    )
}

/// The lines at which a statement starts inside a symbol's body.
///
/// This is what "split at statement boundaries" means in practice: the named
/// children of the body node. Without them an oversized function is cut at
/// line 120 whatever is there, which is how a chunk ends up starting in the
/// middle of a `match` arm.
fn statement_lines(root: Node, symbol: &Symbol, source: &str) -> Vec<u32> {
    let Some(node) = node_at_line(root, symbol.line) else {
        return Vec::new();
    };
    let body = node
        .child_by_field_name("body")
        .or_else(|| node.child_by_field_name("consequence"))
        .unwrap_or(node);

    let mut lines = Vec::new();
    let mut cursor = body.walk();
    for child in body.named_children(&mut cursor) {
        lines.push(child.start_position().row as u32 + 1);
    }
    let _ = source;
    lines.sort_unstable();
    lines.dedup();
    lines
}

fn node_at_line(root: Node, line: u32) -> Option<Node> {
    let row = line.saturating_sub(1) as usize;
    let mut best: Option<Node> = None;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.start_position().row == row {
            let better = match best {
                None => true,
                Some(current) => node.byte_range().len() > current.byte_range().len(),
            };
            if better {
                best = Some(node);
            }
        }
        if node.start_position().row <= row && row <= node.end_position().row {
            let mut cursor = node.walk();
            for child in node.children(&mut cursor) {
                stack.push(child);
            }
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(parsed: &Parsed) -> Vec<&str> {
        parsed
            .symbols
            .iter()
            .map(|symbol| symbol.name.as_str())
            .collect()
    }

    fn find<'a>(parsed: &'a Parsed, name: &str) -> &'a Symbol {
        parsed
            .symbols
            .iter()
            .find(|symbol| symbol.name == name)
            .unwrap_or_else(|| panic!("no symbol called {name} in {:?}", names(parsed)))
    }

    #[test]
    fn rust_functions_structs_and_traits_come_out_with_their_signatures() {
        let source = r#"
use std::collections::HashMap;

pub struct Session {
    id: String,
}

impl Session {
    pub fn refresh(&mut self, now: u64) -> Result<Token, Error> {
        todo!()
    }
}

pub trait Store {
    fn get(&self, key: &str) -> Option<String>;
}

pub fn open(path: &str) -> Session {
    todo!()
}
"#;
        let parsed = parse("src/session.rs", "rust", source).expect("rust parses");

        assert!(names(&parsed).contains(&"Session"));
        assert!(names(&parsed).contains(&"refresh"));
        assert!(names(&parsed).contains(&"Store"));
        assert!(names(&parsed).contains(&"open"));

        let refresh = find(&parsed, "refresh");
        assert_eq!(refresh.kind, "function");
        assert_eq!(
            refresh.signature,
            "pub fn refresh(&mut self, now: u64) -> Result<Token, Error>"
        );
        // The impl block is the parent, so `Session::refresh` is recoverable.
        assert_eq!(refresh.parent.as_deref(), Some("Session"));

        let open = find(&parsed, "open");
        assert_eq!(open.parent, None, "a free function has no container");
    }

    #[test]
    fn rust_use_declarations_come_out_as_imports() {
        let source = "use std::collections::HashMap;\nuse crate::agent::atlas::walk;\n";
        let parsed = parse("a.rs", "rust", source).unwrap();

        let specifiers: Vec<&str> = parsed
            .imports
            .iter()
            .map(|import| import.specifier.as_str())
            .collect();
        assert!(specifiers.contains(&"std::collections::HashMap"));
        assert!(specifiers.contains(&"crate::agent::atlas::walk"));
    }

    #[test]
    fn typescript_classes_methods_and_arrow_functions_are_all_found() {
        let source = r#"
import { transport } from "./transport";
import type { Message } from "../protocol";

export interface Options {
  retries: number;
}

export class Client {
  connect(url: string): Promise<void> {
    return transport.open(url);
  }
}

export const enqueueRetry = (item: QueueItem, after: number) => {
  return item;
};

export function send(message: Message): void {}
"#;
        let parsed = parse("src/client.ts", "typescript", source).expect("typescript parses");

        assert!(names(&parsed).contains(&"Options"));
        assert!(names(&parsed).contains(&"Client"));
        assert!(names(&parsed).contains(&"connect"));
        assert!(names(&parsed).contains(&"send"));
        assert!(
            names(&parsed).contains(&"enqueueRetry"),
            "an arrow function assigned to a const is a function, and most of \
             a modern codebase is written that way"
        );

        assert_eq!(find(&parsed, "connect").parent.as_deref(), Some("Client"));
        assert_eq!(find(&parsed, "connect").kind, "method");

        let specifiers: Vec<&str> = parsed
            .imports
            .iter()
            .map(|import| import.specifier.as_str())
            .collect();
        assert_eq!(specifiers, vec!["./transport", "../protocol"]);
    }

    #[test]
    fn tsx_parses_with_jsx_in_the_body() {
        let source = r#"
export function Panel({ title }: Props) {
  return <div className="panel">{title}</div>;
}
"#;
        let parsed = parse("src/Panel.tsx", "tsx", source).expect("tsx parses");
        assert!(names(&parsed).contains(&"Panel"));
    }

    #[test]
    fn python_and_go_come_out_too() {
        let python = parse(
            "a.py",
            "python",
            "import os\nfrom .models import User\n\nclass Store:\n    def get(self, key):\n        return None\n",
        )
        .expect("python parses");
        assert!(names(&python).contains(&"Store"));
        assert!(names(&python).contains(&"get"));
        assert_eq!(find(&python, "get").parent.as_deref(), Some("Store"));
        let specifiers: Vec<&str> = python
            .imports
            .iter()
            .map(|import| import.specifier.as_str())
            .collect();
        assert!(specifiers.contains(&"os"));

        let go = parse(
            "a.go",
            "go",
            "package main\n\nimport \"fmt\"\n\nfunc Open(path string) error {\n\treturn nil\n}\n",
        )
        .expect("go parses");
        assert!(names(&go).contains(&"Open"));
        assert_eq!(
            go.imports.first().map(|import| import.specifier.as_str()),
            Some("fmt")
        );
    }

    #[test]
    fn a_language_with_no_grammar_is_not_refused_it_is_windowed() {
        // The bargain the small grammar set rests on. If this ever stops being
        // true, adding a language stops being optional.
        assert!(!supports("haskell"));
        assert!(parse("a.hs", "haskell", "main = putStrLn \"hi\"").is_none());

        let windows = chunk::windows("a.hs", "main = putStrLn \"hi\"");
        assert_eq!(windows.len(), 1);
        assert_eq!(windows[0].kind, "window");
    }

    #[test]
    fn a_file_with_a_syntax_error_still_yields_what_it_could_read() {
        // Somebody is midway through typing. tree-sitter recovers, and half an
        // index beats none.
        let source = r#"
pub fn good() -> u8 { 1 }

pub fn broken( -> {{{

pub fn also_good() -> u8 { 2 }
"#;
        let parsed = parse("a.rs", "rust", source).expect("a broken file still parses");
        let found = names(&parsed);
        assert!(
            found.contains(&"good") || found.contains(&"also_good"),
            "recovered nothing from {found:?}"
        );
    }

    #[test]
    fn a_class_and_its_methods_are_not_both_embedded_whole() {
        // Chunking both would embed the same lines twice: twice the index,
        // twice the bill, and the same code at ranks one and two.
        let source = r#"
export class Client {
  private url: string;

  connect(): void {
    one();
  }

  close(): void {
    two();
  }
}
"#;
        let parsed = parse("src/client.ts", "typescript", source).unwrap();

        let class_chunks: Vec<&Chunk> = parsed
            .chunks
            .iter()
            .filter(|chunk| chunk.symbol.as_deref() == Some("Client"))
            .collect();
        assert_eq!(class_chunks.len(), 1, "the class should get one chunk");
        assert_eq!(class_chunks[0].kind, "header");
        assert!(
            !class_chunks[0].text.contains("two()"),
            "the class header swallowed its methods"
        );

        let method_names: Vec<&str> = parsed
            .chunks
            .iter()
            .filter(|chunk| chunk.kind == "method")
            .filter_map(|chunk| chunk.symbol.as_deref())
            .collect();
        assert!(method_names.contains(&"connect"));
        assert!(method_names.contains(&"close"));
    }

    #[test]
    fn every_chunk_opens_with_a_header_naming_its_symbol() {
        // The line that makes the BM25 half of hybrid search work.
        let source = "pub fn refresh(&mut self) -> u8 {\n    1\n}\n";
        let parsed = parse("src/token.rs", "rust", source).unwrap();

        let chunk = parsed
            .chunks
            .iter()
            .find(|chunk| chunk.symbol.as_deref() == Some("refresh"))
            .expect("a chunk for refresh");
        let first_line = chunk.text.lines().next().unwrap();
        assert!(first_line.starts_with("src/token.rs · refresh · "));
        assert!(first_line.contains("pub fn refresh"));
    }

    #[test]
    fn a_three_hundred_line_function_splits_at_statement_boundaries() {
        // The acceptance case from the task list.
        let mut source = String::from("pub fn big() {\n");
        for index in 0..300 {
            source.push_str(&format!("    let value_{index} = compute({index});\n"));
        }
        source.push_str("}\n");

        let parsed = parse("src/big.rs", "rust", &source).unwrap();
        let pieces: Vec<&Chunk> = parsed
            .chunks
            .iter()
            .filter(|chunk| chunk.symbol.as_deref() == Some("big"))
            .collect();

        assert!(pieces.len() > 1, "a 300-line function stayed in one chunk");
        for piece in &pieces {
            assert!(
                piece.lines() <= chunk::MAX_CHUNK_LINES,
                "a piece of {} lines is over the budget",
                piece.lines()
            );
            // Every piece carries the parent symbol, so a fragment is legible.
            assert!(piece.text.starts_with("src/big.rs · big · "));
            assert!(piece.text.lines().next().unwrap().contains("part "));
        }

        // Each piece begins on a statement, not mid-expression.
        for piece in pieces.iter().skip(1) {
            let body_start = piece.text.lines().nth(1).unwrap_or("").trim();
            assert!(
                body_start.starts_with("let value_") || body_start == "}",
                "a piece began mid-statement: {body_start:?}"
            );
        }
    }

    #[test]
    fn a_file_of_nothing_but_constants_still_produces_chunks() {
        // No functions to chunk, but the file is not therefore invisible.
        let parsed = parse("src/config.rs", "rust", "pub const A: u8 = 1;\npub const B: u8 = 2;\n")
            .unwrap();
        assert!(!parsed.chunks.is_empty());
    }

    #[test]
    fn an_empty_file_parses_to_nothing_without_panicking() {
        let parsed = parse("empty.rs", "rust", "").unwrap();
        assert!(parsed.symbols.is_empty());
        assert!(parsed.chunks.is_empty());
    }

    #[test]
    fn the_grammar_set_is_what_the_module_doc_says_it_is() {
        for language in ["rust", "typescript", "tsx", "javascript", "jsx", "python", "go"] {
            assert!(supports(language), "{language} should have a grammar");
        }
        for language in ["haskell", "ruby", "php", "swift", "markdown", "json"] {
            assert!(!supports(language), "{language} unexpectedly has a grammar");
        }
    }

    #[test]
    fn every_query_compiles_against_its_grammar() {
        // A query with a node name the grammar does not have fails at
        // `Query::new`, silently yields nothing, and looks exactly like a file
        // with no symbols in it. This is the test that catches that.
        for language in ["rust", "typescript", "tsx", "javascript", "python", "go"] {
            let grammar = grammar(language).expect("a grammar");
            Query::new(&grammar.language, grammar.definitions)
                .unwrap_or_else(|e| panic!("{language} definitions query: {e:?}"));
            Query::new(&grammar.language, grammar.imports)
                .unwrap_or_else(|e| panic!("{language} imports query: {e:?}"));
        }
    }
}
