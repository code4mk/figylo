/**
 * Syntax colour for a block of code in the transcript: the hook that
 * fetches it, and the span that draws it.
 *
 * Both here rather than in `FigyBlocks` with the rest of the
 * transcript's parts, because `FigyToolViews` needs the same two and
 * `FigyBlocks` already imports *it*. A component in the file that
 * imports you is a cycle, and the one thing both files want is small
 * enough to be its own.
 *
 * The parse itself is synchronous and quick; *getting* the grammar is
 * a dynamic `import()`, because the editor's language table is built
 * that way so a window that opens one `.tsx` file does not also pay
 * for Rust, Python and SQL. So this is a hook rather than a function:
 * the first row of a given language renders plain and colours in on
 * the next frame, and every row after it is already loaded.
 */

import { useEffect, useState } from "react";
import { useThemeStore } from "../../stores/themeStore";
import { highlightLines, languageOf, type Span } from "../../services/figycode-highlight";

/**
 * `code` coloured line by line, or `null` until it is — or for ever,
 * where there is no grammar for `path`.
 *
 * Callers must draw something sensible for `null`, and the sensible
 * thing is the plain text they drew before this existed. A spinner
 * over a code block, for colour, would be worse than grey.
 */
export function useHighlight(code: string, path: string | undefined): Span[][] | null {
  const dark = useThemeStore((state) => state.theme) === "dark";
  const [spans, setSpans] = useState<Span[][] | null>(null);

  useEffect(() => {
    if (!path) {
      setSpans(null);
      return;
    }

    /*
      The result of a parse that is no longer wanted is dropped.

      A row whose file changes — the live `write` preview, which
      changes on every token — starts a parse per change, and they
      can finish out of order. Without this, an early parse landing
      late would paint the file as it was two seconds ago.
    */
    let current = true;
    highlightLines(code, languageOf(path), dark).then((lines) => {
      if (current) setSpans(lines);
    });
    return () => {
      current = false;
    };
  }, [code, path, dark]);

  return spans;
}

/**
 * One line of code, in whatever colours the grammar gave it.
 *
 * `spans` absent means the grammar has not loaded, or there is none
 * for this file, or the parse failed — and the answer to all three is
 * the same: the text, as it was drawn before any of this existed. No
 * spinner, no skeleton. A row that is grey for one frame and coloured
 * the next is a row nobody notices; a row that announces it is
 * thinking about colour is a row nobody forgives.
 *
 * The colour rides in `style` rather than a class, because
 * `syntaxHighlighter` hands back the colour itself — it was built for
 * the minimap's canvas, where a class name is no use. That turns out
 * to be exactly right here too: these spans inherit nothing from the
 * editor's stylesheet and cannot be broken by a change to it.
 */
/**
 * A file arriving, coloured as it arrives.
 *
 * Its own component rather than a `Coloured` per line in the caller,
 * because this one re-parses on every token the model sends and the
 * hook has to sit somewhere that re-renders for that. The text is
 * already the tail of the file by the time it gets here, so what is
 * parsed is at most the fourteen lines on screen — not the whole
 * file, forty times a second.
 *
 * The lines are `div`s inside the `pre` so the box can fill from the
 * bottom. See `.figy-tool-live.code`: a fixed height and
 * `justify-content: flex-end` is what stopped this pushing the page
 * down a line at a time.
 */
export function Writing({ text, path }: { text: string; path: string }) {
  const colours = useHighlight(text, path);
  const lines = text.split("\n");

  return (
    <pre className="figy-tool-live code">
      {lines.map((line, i) => (
        <div key={i}>
          <Coloured spans={colours?.[i]} text={line} />
        </div>
      ))}
    </pre>
  );
}

export function Coloured({ spans, text }: { spans?: Span[]; text: string }) {
  if (!spans) return <>{text}</>;
  return (
    <>
      {spans.map((span, i) =>
        span.color ? (
          <span key={i} style={{ color: span.color }}>
            {span.text}
          </span>
        ) : (
          <span key={i}>{span.text}</span>
        )
      )}
    </>
  );
}
