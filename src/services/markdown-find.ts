/**
 * Finding text in the rendered Markdown preview.
 *
 * The editor has a find panel and it searches the *source* — which is
 * the right thing when you are editing and the wrong thing when you
 * are reading. A preview hides the syntax: `**done**` renders as
 * **done**, a link's URL is not on screen at all, and a table's pipes
 * are gone. Searching the source from the preview finds matches the
 * reader cannot see and misses words they are looking straight at.
 *
 * So this matches the rendered text, which means matching across the
 * text nodes the renderer produced rather than one string. The DOM
 * half of that lives in `MarkdownPreview`; the part worth testing is
 * here.
 */

export interface Span {
  start: number;
  end: number;
}

/**
 * Every occurrence of `query` in `text`, case-insensitively.
 *
 * Overlaps are not returned — a search for `aa` in `aaa` is one match
 * and then the rest, which is what every find box does and what
 * somebody pressing *next* expects.
 *
 * An empty or whitespace-only query matches nothing rather than
 * everything. A find box with nothing typed in it should not light up
 * the document.
 */
export function matchSpans(text: string, query: string): Span[] {
  const needle = query.toLowerCase();
  if (!needle.trim()) return [];

  const hay = text.toLowerCase();
  const spans: Span[] = [];
  let at = hay.indexOf(needle);
  while (at !== -1) {
    spans.push({ start: at, end: at + needle.length });
    at = hay.indexOf(needle, at + needle.length);
  }
  return spans;
}

/**
 * Where *next* goes from here.
 *
 * Wraps, in both directions, because a find that stops at the end is
 * a find that makes you scroll back to the top by hand. `-1` when
 * there is nothing to step through, which the caller reads as "no
 * current match" rather than as an index.
 */
export function step(current: number, total: number, by: 1 | -1): number {
  if (total <= 0) return -1;
  if (current < 0) return by === 1 ? 0 : total - 1;
  return (current + by + total) % total;
}

/** `3 of 12`, or what to say when there is nothing. */
export function countLabel(current: number, total: number): string {
  if (total === 0) return "no matches";
  return `${current + 1} of ${total}`;
}
