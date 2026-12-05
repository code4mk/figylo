/**
 * Pulling a model's thinking out of its answer.
 *
 * A reasoning model writes its working into the same content stream as
 * its prose, fenced in `<reasoning>` tags. Nothing in the harness knew
 * that, so the tags arrived in the transcript as literal text — angle
 * brackets and all — wrapped around half-sentences, between tool rows:
 *
 * ```
 * <reasoning>We need to explain the project. Languages: markdown 13,</reasoning>
 * <reasoning> tsx 8. So perhaps there is a folder "nextjs-app"? Let's</reasoning>
 * ```
 *
 * Which is the worst of both: unreadable as prose, and not marked as
 * the aside it is.
 *
 * ## Why the splitting is here and not in the component
 *
 * It is the part with the edge cases — a tag that never closes, two
 * fragments that are really one thought, text with no tags at all —
 * and a component is where edge cases go to be untested. The component
 * gets a list of segments and draws them.
 *
 * ## Why not strip it in the backend
 *
 * It was the first instinct, on the grounds that the history is the
 * cache prefix and re-sending the model's old thinking costs money
 * every turn. The ledger says otherwise: across 115 conversations,
 * reasoning is 4,735 characters — **0.3%** of the stored text, in 5
 * conversations. Roughly 1.2K tokens total, not per turn.
 *
 * So this is a reading problem, not a billing one, and it is fixed
 * where reading happens. Stripping it on the way in would also throw
 * away the one thing it is good for: seeing why the agent did what it
 * did, when it did something strange.
 */

/** One piece of an assistant turn: either its voice, or its working. */
export type Segment =
  | { kind: "prose"; text: string }
  | { kind: "reasoning"; text: string; open: boolean };

const OPEN = "<reasoning>";
const CLOSE = "</reasoning>";

/**
 * An assistant turn, split into prose and thinking.
 *
 * Consecutive reasoning blocks are **merged**, because the model does
 * not emit one block per thought — it emits one per chunk, and four
 * tags in a row are one thought that happened to be streamed in four
 * pieces. Drawing four collapsed asides where there was one thought is
 * the same noise the tags were, in a tidier font.
 *
 * `open: true` marks a block whose closing tag has not arrived. That
 * happens on every streaming turn, between the tag that opens the
 * thought and the one that ends it, and it must not render as raw
 * text for those few hundred milliseconds.
 *
 * Whitespace-only prose between two reasoning blocks is dropped, so
 * the newline separating them does not count as the agent speaking.
 */
export function splitReasoning(text: string): Segment[] {
  if (!text.includes(OPEN)) {
    return text ? [{ kind: "prose", text }] : [];
  }

  const out: Segment[] = [];
  const push = (seg: Segment) => {
    const last = out[out.length - 1];
    if (seg.kind === "reasoning" && last?.kind === "reasoning") {
      // One thought, streamed in pieces. Join with a space rather than
      // nothing: the split usually lands mid-sentence, and "13,tsx 8"
      // is worse than the extra gap.
      last.text = `${last.text} ${seg.text}`.replace(/\s+/g, " ").trim();
      last.open = seg.open;
      return;
    }
    if (seg.kind === "prose" && !seg.text.trim()) return;
    out.push(seg);
  };

  let i = 0;
  while (i < text.length) {
    const start = text.indexOf(OPEN, i);
    if (start === -1) {
      push({ kind: "prose", text: text.slice(i) });
      break;
    }
    if (start > i) push({ kind: "prose", text: text.slice(i, start) });

    const from = start + OPEN.length;
    const end = text.indexOf(CLOSE, from);
    if (end === -1) {
      // Still streaming: everything after the opening tag is the
      // thought so far, and there is nothing after it yet.
      push({ kind: "reasoning", text: text.slice(from).trim(), open: true });
      break;
    }
    push({ kind: "reasoning", text: text.slice(from, end).trim(), open: false });
    i = end + CLOSE.length;
  }

  return out.filter((seg) => seg.kind !== "prose" || seg.text.trim());
}

/**
 * Whether a turn has any thinking in it at all.
 *
 * Cheaper than splitting, for the caller that only wants to know
 * whether to bother.
 */
export function hasReasoning(text: string): boolean {
  return text.includes(OPEN);
}

/**
 * The first line of a thought, for the shut row to show.
 *
 * A collapsed block that says only "Thought" makes somebody open every
 * one to find the interesting one. The opening clause is usually what
 * the thought was about, which is exactly what they are scanning for.
 */
export function gist(text: string, limit = 90): string {
  const flat = text.replace(/\s+/g, " ").trim();
  if (flat.length <= limit) return flat;
  // Cut at a word, not mid-word, and never leave a dangling space.
  const cut = flat.slice(0, limit);
  const space = cut.lastIndexOf(" ");
  return `${(space > limit * 0.6 ? cut.slice(0, space) : cut).trimEnd()}…`;
}
