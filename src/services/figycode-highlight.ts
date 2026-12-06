/**
 * Syntax colour for the code in a transcript.
 *
 * The harness shows code in three places — a diff, a file it read, a
 * file it is writing — and all three were grey monospace. The editor
 * two panes over has had a full CodeMirror highlighter the whole
 * time, and the transcript had none of it, so the same file looked
 * like two different things depending on which window it was in.
 *
 * **This borrows CodeMirror's parser and colours and not its editor.**
 * A `read` of a 300-line file would otherwise be a 300-line editor
 * instance, with a document, a view, a selection, a scroll handler
 * and an input element — repeated for every row of a turn. What is
 * actually wanted is a parse and a colour per token, which is the
 * bottom two layers of CodeMirror and nothing above them: the lezer
 * tree, `highlightTree`, and `syntaxHighlighter` from the editor's
 * own theme.
 *
 * `syntaxHighlighter` exists because the minimap needed colours
 * rather than class names, and it is exactly what is needed here for
 * the same reason — these spans carry a `style`, not a stylesheet, so
 * they inherit nothing from the editor's DOM and cannot be broken by
 * it.
 */

import { highlightTree } from "@lezer/highlight";
import { syntaxHighlighter } from "../components/Editor/editorTheme";
import { languageFor, loadLanguage } from "./editor-lang";

/** A run of characters that share a colour. `null` is the default text. */
export interface Span {
  text: string;
  color: string | null;
}

/**
 * The most code this will parse.
 *
 * A lezer parse is linear and fast, and "fast" is not "free": the
 * transcript can hold thirty of these and they are parsed on the main
 * thread. 200k characters is a few megabytes of source, far past what
 * anybody reads in a transcript row, and past it the honest answer is
 * plain text — which is what the window showed before any of this.
 */
const MAX_CHARS = 200_000;

/**
 * Which language, from the path the code came from.
 *
 * Re-exported rather than reached for directly so callers do not all
 * have to know that the editor's own table is the source of truth
 * for this. It is: the transcript and the editor must agree about
 * what a `.mts` file is.
 */
export function languageOf(path: string): string {
  return languageFor(path);
}

/**
 * The language extensions already fetched, by id.
 *
 * `loadLanguage` is a dynamic `import()` and the module registry
 * caches the module — but it also returns a *new* extension each
 * call, and with it a new parser with a new cache. Four `read` rows
 * of four TypeScript files would each build their own. One per
 * language, for the life of the window.
 */
const parsers = new Map<string, Promise<Parser | null>>();

/** What `highlightLines` needs out of a language: something that parses. */
interface Parser {
  parse(input: string): Tree;
}

/** The shape of a lezer tree, to the extent this file touches one. */
type Tree = Parameters<typeof highlightTree>[0];

/**
 * The parser for a language id, or null where there is no grammar.
 *
 * `loadLanguage` hands back an `Extension`, which for a language is
 * either a `LanguageSupport` (with `.language.parser`) or a
 * `Language` (with `.parser` directly) depending on whether the
 * grammar is a real lezer one or a ported CodeMirror 5 mode. Both are
 * read structurally rather than by type, because the alternative is
 * importing the classes to `instanceof` against — which is the whole
 * editor chunk, pulled in to answer a question about a shape.
 */
function parserFor(languageId: string): Promise<Parser | null> {
  const already = parsers.get(languageId);
  if (already) return already;

  const loading = loadLanguage(languageId)
    .then((extension) => {
      if (!extension) return null;
      const holder = extension as { language?: { parser?: Parser }; parser?: Parser };
      return holder.language?.parser ?? holder.parser ?? null;
    })
    .catch(() => null);

  parsers.set(languageId, loading);
  return loading;
}

/**
 * `code`, coloured, one array of spans per line.
 *
 * Always as many arrays as `code` has lines, so a caller can zip the
 * result against its own rows without checking lengths — a diff draws
 * its own gutter and sign per line and only wants the colours.
 *
 * `null` when there is nothing to say: no grammar for the language,
 * a parse that threw, or more code than `MAX_CHARS`. Callers draw
 * plain text then, which is what they drew before this existed.
 */
export async function highlightLines(
  code: string,
  languageId: string,
  dark: boolean
): Promise<Span[][] | null> {
  if (code.length === 0 || code.length > MAX_CHARS) return null;
  if (languageId === "plaintext") return null;

  const parser = await parserFor(languageId);
  if (!parser) return null;

  let tree: Tree;
  try {
    tree = parser.parse(code);
  } catch {
    // A grammar that throws on a half-written file is a grammar doing
    // its job badly, and not a reason to show nothing.
    return null;
  }

  /*
    One pass, in document order.

    `highlightTree` only calls back for the ranges it has a colour
    for, so the gaps between them are the uncoloured text and have to
    be filled in here — walking a cursor and emitting whatever was
    skipped before each coloured run.
  */
  const spans: { from: number; to: number; color: string | null }[] = [];
  let at = 0;
  highlightTree(tree, syntaxHighlighter(dark), (from, to, color) => {
    if (from > at) spans.push({ from: at, to: from, color: null });
    spans.push({ from, to, color });
    at = to;
  });
  if (at < code.length) spans.push({ from: at, to: code.length, color: null });

  return splitLines(code, spans);
}

/**
 * The spans, cut at every newline.
 *
 * A token can straddle a line break — a block comment, a template
 * literal, a Python docstring — and the caller draws one row per
 * line, so a span that crosses one has to become two. Done here
 * rather than by the caller because getting it wrong is invisible
 * until a file with a long comment in it arrives.
 */
function splitLines(code: string, spans: { from: number; to: number; color: string | null }[]) {
  const lines: Span[][] = [[]];

  for (const span of spans) {
    const text = code.slice(span.from, span.to);
    const parts = text.split("\n");
    parts.forEach((part, i) => {
      if (i > 0) lines.push([]);
      if (part !== "") lines[lines.length - 1].push({ text: part, color: span.color });
    });
  }

  return lines;
}
