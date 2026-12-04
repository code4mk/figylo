//! What gets embedded, and what a chunk is allowed to look like.
//!
//! A chunk should be a function, not 512 characters that end mid-expression.
//! That is the whole argument for parsing before chunking, and
//! `docs/code-intillegence-idea/FIGY-ATLAS.md` is blunt about where the cost
//! falls: **this is where tree-sitter earns its build time**, not in symbol
//! extraction, where a regex or `universal-ctags` would do.
//!
//! This module owns the shape of a chunk and the two things that happen to
//! bodies which will not fit:
//!
//! - **Oversized bodies split at statement boundaries**, with the parent
//!   symbol repeated on each piece so a fragment is still legible. A 300-line
//!   function cut at an arbitrary line produces a chunk that begins in the
//!   middle of a `match` arm and means nothing to a reader or an embedding.
//! - **Anything unparseable falls back to a line window**, overlapped so a
//!   declaration straddling a boundary appears whole in one of them.
//!   Degraded, never skipped: a language we have no grammar for is still
//!   searchable, just less precisely.
//!
//! ## The header is not decoration
//!
//! Every chunk's embedded text opens with a line naming the file, the symbol
//! and its signature. Two reasons, and the second is the one that is easy to
//! miss:
//!
//! 1. The symbol name is the most informative token in the chunk. A body full
//!    of `self.inner.get(k)` says very little; `fn refresh_token` says what it
//!    is for.
//! 2. **It is what makes the BM25 half of hybrid search work.** Milvus builds
//!    the sparse vector from this same text, so a query naming a symbol finds
//!    it exactly, where a dense model would only find things that feel
//!    similar.

/// Above this, a chunk is split at statement boundaries.
///
/// Chosen to sit well inside the embedding input ceiling while staying large
/// enough that an ordinary function is one chunk. Most functions are far
/// below it; the ones above it are the ones worth splitting anyway.
pub const MAX_CHUNK_LINES: usize = 120;

/// The fallback window, for files with no grammar or no parse.
pub const WINDOW_LINES: usize = 60;

/// How much each window repeats of the one before it, so a declaration on a
/// boundary is whole somewhere.
pub const WINDOW_OVERLAP: usize = 10;

/// Bumped whenever the rules above change in a way that makes existing chunks
/// wrong. Stored in `state`; a bump re-chunks and, in phase 6, re-embeds.
pub const CHUNKER_VERSION: &str = "1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chunk {
    /// The symbol this is, where there is one. `None` for a window.
    pub symbol: Option<String>,
    /// `function`, `method`, `class`, `header`, or `window`.
    pub kind: String,
    /// 1-based, inclusive.
    pub start_line: u32,
    pub end_line: u32,
    /// What gets embedded and what BM25 indexes: the header line, then the
    /// source.
    pub text: String,
}

impl Chunk {
    pub fn lines(&self) -> usize {
        (self.end_line.saturating_sub(self.start_line) + 1) as usize
    }
}

/// The line a chunk's embedded text opens with.
///
/// `src/auth/token.rs · refresh_token · fn refresh_token(&mut self) -> Result<Token>`
pub fn header(path: &str, symbol: Option<&str>, signature: Option<&str>, part: Option<(usize, usize)>) -> String {
    let mut line = String::from(path);
    if let Some(symbol) = symbol {
        line.push_str(" · ");
        line.push_str(symbol);
    }
    if let Some(signature) = signature {
        let collapsed = collapse(signature);
        if !collapsed.is_empty() && Some(collapsed.as_str()) != symbol {
            line.push_str(" · ");
            line.push_str(&collapsed);
        }
    }
    if let Some((index, total)) = part {
        line.push_str(&format!(" · part {index} of {total}"));
    }
    line
}

/// A signature on one line, however it was written in the source.
///
/// A Rust function with its arguments one per line, or a TypeScript generic
/// spread over four, is still one signature — and a header with newlines in
/// it would break the one-line promise the format rests on.
pub fn collapse(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut last_was_space = false;
    for character in text.chars() {
        if character.is_whitespace() {
            if !last_was_space && !out.is_empty() {
                out.push(' ');
            }
            last_was_space = true;
        } else {
            out.push(character);
            last_was_space = false;
        }
    }
    out.trim_end().to_string()
}

/// Assembles a chunk from a line range of `source`.
pub fn from_lines(
    path: &str,
    symbol: Option<&str>,
    signature: Option<&str>,
    kind: &str,
    lines: &[&str],
    start_line: u32,
    part: Option<(usize, usize)>,
) -> Chunk {
    let body = lines.join("\n");
    let text = format!("{}\n{}", header(path, symbol, signature, part), body);
    Chunk {
        symbol: symbol.map(String::from),
        kind: kind.to_string(),
        start_line,
        end_line: start_line + lines.len().saturating_sub(1) as u32,
        text,
    }
}

/// Splits a line range into pieces no longer than [`MAX_CHUNK_LINES`],
/// preferring the supplied boundaries.
///
/// `boundaries` are 1-based line numbers at which a new statement starts —
/// from the AST where there is one. The splitter takes as many statements as
/// fit and cuts there; it only falls back to cutting mid-statement when a
/// single statement is itself longer than the budget, which is a generated
/// file or a very large match.
pub fn split_points(start_line: u32, end_line: u32, boundaries: &[u32]) -> Vec<(u32, u32)> {
    let total = (end_line.saturating_sub(start_line) + 1) as usize;
    if total <= MAX_CHUNK_LINES {
        return vec![(start_line, end_line)];
    }

    let mut pieces = Vec::new();
    let mut piece_start = start_line;

    loop {
        let remaining = (end_line.saturating_sub(piece_start) + 1) as usize;
        if remaining <= MAX_CHUNK_LINES {
            pieces.push((piece_start, end_line));
            break;
        }

        let budget_end = piece_start + MAX_CHUNK_LINES as u32 - 1;
        // The last statement boundary that still fits, and that is not where
        // we already are — otherwise a statement longer than the budget would
        // produce an empty piece and then loop forever.
        let cut = boundaries
            .iter()
            .copied()
            .rfind(|line| *line > piece_start && *line <= budget_end + 1);

        let piece_end = match cut {
            Some(line) => line - 1,
            None => budget_end,
        };
        pieces.push((piece_start, piece_end));
        piece_start = piece_end + 1;
    }

    pieces
}

/// The fallback: overlapping windows over a whole file.
///
/// For a language with no grammar, or a file that would not parse. The
/// overlap is what stops a declaration that straddles a boundary being
/// invisible in both windows.
pub fn windows(path: &str, source: &str) -> Vec<Chunk> {
    let lines: Vec<&str> = source.lines().collect();
    if lines.is_empty() {
        return Vec::new();
    }

    let mut chunks = Vec::new();
    let step = WINDOW_LINES.saturating_sub(WINDOW_OVERLAP).max(1);
    let mut start = 0usize;

    while start < lines.len() {
        let end = (start + WINDOW_LINES).min(lines.len());
        chunks.push(from_lines(
            path,
            None,
            None,
            "window",
            &lines[start..end],
            start as u32 + 1,
            None,
        ));
        if end == lines.len() {
            break;
        }
        start += step;
    }

    chunks
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_header_names_the_file_the_symbol_and_the_signature() {
        let line = header(
            "src/auth/token.rs",
            Some("refresh_token"),
            Some("fn refresh_token(&mut self) -> Result<Token>"),
            None,
        );
        assert_eq!(
            line,
            "src/auth/token.rs · refresh_token · fn refresh_token(&mut self) -> Result<Token>"
        );
        assert!(!line.contains('\n'));
    }

    #[test]
    fn a_signature_spread_over_four_lines_collapses_onto_one() {
        let signature = "fn refresh_token(\n    &mut self,\n    now: Instant,\n) -> Result<Token>";
        assert_eq!(
            collapse(signature),
            "fn refresh_token( &mut self, now: Instant, ) -> Result<Token>"
        );
        assert!(!header("a.rs", Some("x"), Some(signature), None).contains('\n'));
    }

    #[test]
    fn a_part_marker_says_which_piece_this_is() {
        let line = header("a.rs", Some("big"), None, Some((2, 3)));
        assert!(line.ends_with("· part 2 of 3"));
    }

    #[test]
    fn a_body_inside_the_budget_is_one_piece() {
        assert_eq!(split_points(10, 40, &[12, 20, 30]), vec![(10, 40)]);
    }

    #[test]
    fn an_oversized_body_is_cut_at_a_statement_boundary() {
        // Statements every 50 lines; the budget is 120, so the cut lands on
        // the last boundary that fits rather than at line 120 exactly.
        let boundaries: Vec<u32> = (1..=8).map(|n| 1 + n * 50).collect();
        let pieces = split_points(1, 400, &boundaries);

        assert!(pieces.len() > 1);
        for (start, end) in &pieces {
            assert!(
                (end - start + 1) as usize <= MAX_CHUNK_LINES,
                "piece {start}..{end} is over the budget"
            );
        }
        // Every cut is on a boundary.
        for window in pieces.windows(2) {
            assert!(
                boundaries.contains(&window[1].0),
                "cut at {} is not a statement boundary",
                window[1].0
            );
        }
    }

    #[test]
    fn the_pieces_cover_the_body_exactly_once() {
        let boundaries: Vec<u32> = (1..=20).map(|n| n * 30).collect();
        let pieces = split_points(1, 600, &boundaries);

        assert_eq!(pieces.first().unwrap().0, 1);
        assert_eq!(pieces.last().unwrap().1, 600);
        for window in pieces.windows(2) {
            assert_eq!(
                window[0].1 + 1,
                window[1].0,
                "a gap or an overlap between pieces"
            );
        }
    }

    #[test]
    fn a_single_statement_longer_than_the_budget_still_terminates() {
        // The generated-file case. No boundary fits, so the splitter cuts on
        // the budget rather than looping for ever.
        let pieces = split_points(1, 500, &[1]);
        assert!(pieces.len() >= 4);
        assert_eq!(pieces.last().unwrap().1, 500);
    }

    #[test]
    fn windows_overlap_so_nothing_falls_between_them() {
        let source = (1..=200)
            .map(|n| format!("line {n}"))
            .collect::<Vec<_>>()
            .join("\n");
        let chunks = windows("weird.qqq", &source);

        assert!(chunks.len() > 1);
        assert_eq!(chunks[0].start_line, 1);
        assert_eq!(chunks.last().unwrap().end_line, 200);
        for pair in chunks.windows(2) {
            assert!(
                pair[1].start_line <= pair[0].end_line,
                "window starting at {} leaves a gap after {}",
                pair[1].start_line,
                pair[0].end_line
            );
        }
    }

    #[test]
    fn a_short_file_is_one_window() {
        let chunks = windows("a.qqq", "one\ntwo\nthree");
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].kind, "window");
        assert_eq!(chunks[0].start_line, 1);
        assert_eq!(chunks[0].end_line, 3);
        assert!(chunks[0].text.starts_with("a.qqq\n"));
    }

    #[test]
    fn an_empty_file_produces_no_chunks() {
        assert!(windows("empty.rs", "").is_empty());
    }
}
