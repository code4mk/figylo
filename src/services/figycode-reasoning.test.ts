import test from "node:test";
import assert from "node:assert/strict";

import { splitReasoning, hasReasoning, gist } from "./figycode-reasoning";

/* ─── Splitting ───────────────────────────────────────────────────────────── */

test("a turn with no thinking in it is left exactly as it was", () => {
  // The common case by a wide margin: 110 of 115 conversations in the
  // ledger have no reasoning tags at all. It must cost them nothing
  // and change nothing.
  const said = "Fixed it — the gate was reading a stale setting.";
  assert.deepEqual(splitReasoning(said), [{ kind: "prose", text: said }]);
});

test("an empty turn is no segments rather than one empty one", () => {
  assert.deepEqual(splitReasoning(""), []);
});

test("thinking is separated from the answer", () => {
  const segs = splitReasoning("<reasoning>Check the README first.</reasoning>It is a Next.js app.");

  assert.deepEqual(segs, [
    { kind: "reasoning", text: "Check the README first.", open: false },
    { kind: "prose", text: "It is a Next.js app." },
  ]);
});

test("four tags in a row are one thought, not four", () => {
  /*
    Taken from the real transcript that prompted this. The model does
    not emit one block per thought — it emits one per chunk, and the
    splits land mid-sentence:

      <reasoning>...Languages: markdown 13,</reasoning>
      <reasoning> tsx 8. So perhaps...</reasoning>

    Four collapsed asides where there was one thought is the same
    noise the raw tags were, in a tidier font.
  */
  const streamed =
    "<reasoning>We need to explain the project. Languages: markdown 13,</reasoning>" +
    "<reasoning> tsx 8, json 5. Layout:</reasoning>" +
    "<reasoning> docs/fde 6, public 5. So perhaps there is a folder?</reasoning>" +
    "<reasoning> We should run ls? Let's inspect.</reasoning>";

  const segs = splitReasoning(streamed);

  assert.equal(segs.length, 1, "one thought");
  assert.equal(segs[0].kind, "reasoning");
  assert.match(segs[0].text, /^We need to explain the project\./);
  assert.match(segs[0].text, /Let's inspect\.$/);
  // Joined at the seams rather than concatenated: "13,tsx" would be
  // worse than the gap it replaces.
  assert.match(segs[0].text, /markdown 13, tsx 8/);
});

test("a thought still being streamed does not leak its opening tag", () => {
  // Every streaming turn passes through this state, between the tag
  // that opens the thought and the one that closes it. Rendering raw
  // `<reasoning>` for those milliseconds is the bug, briefly.
  const segs = splitReasoning("Looking now.\n<reasoning>The gate reads settings");

  assert.deepEqual(segs, [
    { kind: "prose", text: "Looking now.\n" },
    { kind: "reasoning", text: "The gate reads settings", open: true },
  ]);
  assert.ok(!segs.some((s) => s.text.includes("<reasoning")));
});

test("the blank line between two thoughts is not the agent speaking", () => {
  const segs = splitReasoning("<reasoning>One.</reasoning>\n\n<reasoning>Two.</reasoning>");

  assert.equal(segs.length, 1);
  assert.equal(segs[0].text, "One. Two.");
});

test("thinking between two answers keeps both answers in order", () => {
  const segs = splitReasoning("Before. <reasoning>Hmm.</reasoning> After.");

  assert.deepEqual(
    segs.map((s) => s.kind),
    ["prose", "reasoning", "prose"]
  );
  assert.equal(segs[2].text, " After.");
});

test("non-Latin thinking survives the split", () => {
  // Bengali, because that is what gets typed here. A split that
  // indexed by anything but characters would cut a grapheme in half.
  const segs = splitReasoning("<reasoning>প্রকল্পটি দেখা দরকার</reasoning>ঠিক আছে।");

  assert.equal(segs[0].text, "প্রকল্পটি দেখা দরকার");
  assert.equal(segs[1].text, "ঠিক আছে।");
});

/* ─── The shut row ────────────────────────────────────────────────────────── */

test("a short thought is its own summary", () => {
  assert.equal(gist("Check the README first."), "Check the README first.");
});

test("a long thought is cut at a word and marked as cut", () => {
  const long = "We need to explain the project structure, which is a Next.js app with an app directory and several routes";
  const short = gist(long);

  assert.ok(short.length <= 91, short);
  assert.ok(short.endsWith("…"));
  assert.ok(!short.endsWith(" …"), "no dangling space before the ellipsis");
  // Cut at a word: the last chunk before the ellipsis is a whole one.
  assert.ok(long.startsWith(short.slice(0, -1)));
});

test("a thought is flattened before it is shown on one line", () => {
  assert.equal(gist("One.\n\n  Two.\tThree."), "One. Two. Three.");
});

/* ─── The cheap question ──────────────────────────────────────────────────── */

test("asking whether there is thinking does not require splitting it", () => {
  assert.equal(hasReasoning("plain prose"), false);
  assert.equal(hasReasoning("<reasoning>x</reasoning>"), true);
});
