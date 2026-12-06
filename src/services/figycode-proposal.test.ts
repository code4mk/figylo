/**
 * What fits on the consent card.
 *
 * The cases here are the ones that made the old card tall: a diff
 * nobody could take in, and a heredoc that is one string and thirty
 * lines. Both are the same bug — the card grew to fit its evidence,
 * and the question moved every time the evidence changed.
 */

import assert from "node:assert/strict";
import type { DiffLine, Prompt } from "./figycode-blocks";
import {
  CARD_LINES,
  fitProposal,
  footerFor,
  hasDetails,
  proposalLines,
  proposalSummary,
} from "./figycode-proposal";

let failures = 0;
function test(name: string, run: () => void) {
  try {
    run();
    console.log(`  ok  ${name}`);
  } catch (error) {
    failures++;
    console.error(`  FAIL  ${name}`);
    console.error(`        ${(error as Error).message.split("\n").join("\n        ")}`);
  }
}

console.log("figycode-proposal");

/** A card, with only the fields a case is about. */
function prompt(over: Partial<Prompt> = {}): Prompt {
  return {
    variant: "bash",
    title: "Bash command",
    question: "Run this?",
    options: [{ label: "Yes" }, { label: "No" }],
    footer: "↑↓ select · ↵ answer",
    denyIndex: 1,
    ...over,
  };
}

/** A diff of `n` added lines. */
function diff(n: number, sign: DiffLine["sign"] = "+"): DiffLine[] {
  return Array.from({ length: n }, (_, i) => ({ no: i + 1, sign, text: `line ${i + 1}` }));
}

/* ─── Counting ─────────────────────────────────────────────────────────────── */

test("a proposal is counted in rendered lines, across all of its fields", () => {
  assert.equal(proposalLines(prompt()), 0);
  assert.equal(proposalLines(prompt({ command: "npm test" })), 1);
  assert.equal(proposalLines(prompt({ command: "npm test", facts: "in the project folder" })), 2);
  assert.equal(proposalLines(prompt({ steps: ["one", "two", "three", "four"] })), 4);
});

test("a heredoc is one string and many lines, and is counted as many", () => {
  // The case that made the card tall without anything looking long.
  const command = ["cat <<'EOF' > notes.md", ...Array(28).fill("some prose"), "EOF"].join("\n");
  assert.equal(proposalLines(prompt({ command })), 30);
});

/* ─── Fitting ──────────────────────────────────────────────────────────────── */

test("a short proposal is shown whole", () => {
  assert.deepEqual(fitProposal(prompt({ command: "npm test" })), { kind: "whole" });
  assert.deepEqual(fitProposal(prompt({ command: "npm test", facts: "in the project folder" })), {
    kind: "whole",
  });
});

test("a proposal of exactly the cap still fits, because the cap is a cap", () => {
  const steps = Array.from({ length: CARD_LINES }, (_, i) => `step ${i}`);
  assert.equal(proposalLines(prompt({ steps })), CARD_LINES);
  assert.deepEqual(fitProposal(prompt({ steps })), { kind: "whole" });
});

test("a new file's contents are on the card, not behind a key", () => {
  /*
    The case the three-line cap got wrong. `write` arrives as a diff
    of nothing against the whole file, so an 84-line file collapsed
    to `+84 over 84 lines` — and being asked to approve writing a
    file whose contents are not on the screen is a formality rather
    than consent. The pane scrolls; the card's height does not change.
  */
  const card = prompt({ variant: "edit", title: "Write src/new.ts", diff: diff(84) });
  assert.deepEqual(fitProposal(card), { kind: "whole" });
  assert.equal(hasDetails(card), false, "and no ⌘D, because there is nothing it would add");
});

test("a card with nothing to propose is whole, not collapsed", () => {
  // A question of the model's own has no proposal at all, and must not
  // grow a `details` affordance that opens an empty dialog.
  const question = prompt({ variant: "question", question: "Which database?" });
  assert.deepEqual(fitProposal(question), { kind: "whole" });
  assert.equal(hasDetails(question), false);
});

test("a 200-line diff is shown, because 200 lines is a thing you read", () => {
  // It used to collapse, back when the pane did not scroll. Three
  // lines of a 200-line diff was never the plan; the plan was one
  // line and ⌘D, and the pane is better than both.
  const card = prompt({ variant: "edit", title: "Edit src/x.ts", diff: diff(200) });
  assert.deepEqual(fitProposal(card), { kind: "whole" });
  assert.equal(hasDetails(card), false);
});

test("a 30-line heredoc is shown whole", () => {
  const command = ["cat <<'EOF' > notes.md", ...Array(28).fill("some prose"), "EOF"].join("\n");
  assert.deepEqual(fitProposal(prompt({ command })), { kind: "whole" });
});

test("past the cap it still collapses, and says what it is made of", () => {
  /*
    The cap is about rendering now, not reading: past 400 rendered
    lines the pane is a thousand DOM rows nobody scrolls through, and
    `figycode-diff` has already given up diffing line by line.
  */
  const card = prompt({ variant: "edit", title: "Edit src/x.ts", diff: diff(500) });
  const fitted = fitProposal(card);
  assert.equal(fitted.kind, "collapsed");
  assert.equal(fitted.kind === "collapsed" ? fitted.lines : 0, 500);
  assert.equal(fitted.kind === "collapsed" ? fitted.summary : "", "+500 over 500 lines");
  assert.ok(hasDetails(card));
});

test("a long file list is counted as the steps it is drawn as", () => {
  const card = prompt({
    variant: "plan",
    steps: Array.from({ length: 420 }, (_, i) => `file ${i}`),
  });
  const fitted = fitProposal(card);
  assert.equal(fitted.kind, "collapsed");
  assert.equal(fitted.kind === "collapsed" ? fitted.summary : "", "420 steps");
});

/* ─── What the one line says ───────────────────────────────────────────────── */

test("a summary counts in the terms of what it is made of", () => {
  // `40 lines of shell` and `+12 −3 over 200 lines` are different
  // decisions; a count of "lines" alone would read as the same one.
  assert.equal(
    proposalSummary(prompt({ variant: "edit", diff: [...diff(12), ...diff(3, "-")] })),
    "15 changed over 15 lines"
  );
  assert.equal(proposalSummary(prompt({ diff: diff(4) })), "+4 over 4 lines");
});

test("a mixed proposal names every part it has", () => {
  const card = prompt({ diff: diff(40), command: "patch -p1 <<'EOF'\nx\ny\nEOF" });
  assert.equal(proposalSummary(card), "+40 over 40 lines · 4 lines of shell");
});

test("a summary never comes back empty", () => {
  // Everything reaching the summary was long enough to be cut, so
  // there is always something to count. The one field that cannot
  // cause a cut still gets to speak when it is all there is.
  const long = [prompt({ diff: diff(9) }), prompt({ steps: ["a", "b", "c", "d"] })];
  for (const card of long) assert.notEqual(proposalSummary(card), "");
  assert.equal(proposalSummary(prompt({ facts: "writes 3 files" })), "writes 3 files");
});

/* ─── The keyboard line ────────────────────────────────────────────────────── */

test("the footer offers ⌘D exactly when ⌘D does something", () => {
  const short = prompt({ command: "npm test" });
  assert.equal(footerFor(short), "↑↓ select · ↵ answer");

  // 40 lines is shown on the card now, so ⌘D would open a dialog
  // holding exactly what is already in front of you.
  assert.equal(footerFor(prompt({ diff: diff(40) })), "↑↓ select · ↵ answer");

  const long = prompt({ diff: diff(500) });
  assert.equal(footerFor(long), "↑↓ select · ↵ answer · ⌘D details");
});

process.exit(failures ? 1 : 0);
