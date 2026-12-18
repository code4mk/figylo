/**
 * The small pure things the Figy Code window is built from.
 *
 * Mostly this file is here for `typedNumber`, which looks like it does
 * not need a test and is the reason every price in the settings dialog
 * was impossible to enter: a field that parses what you typed on every
 * keystroke eats the decimal point, and nothing about reading the code
 * says so. Typing `0.10` one character at a time is the test.
 */

import assert from "node:assert/strict";
import {
  diffSize,
  rowScale,
  formatCost,
  formatTokens,
  mentionAt,
  partialString,
  toLatinDigits,
  planStrip,
  todosFromText,
  typedNumber,
  withOpenPlan,
  type Block,
  type TodoItem,
} from "./figycode-blocks";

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

console.log("figycode-blocks");

/* ─── Typing a number ──────────────────────────────────────────────────────── */

/** Types a string one character at a time, as a person does. */
function type(characters: string): { text: string; value: number | undefined } {
  let text = "";
  let value: number | undefined;
  for (const character of characters) {
    const next = typedNumber(text + character);
    if (!next) continue; // refused: the box does not change
    text = next.text;
    value = next.value;
  }
  return { text, value };
}

test("a fractional price can be typed one character at a time", () => {
  // The bug: `0.` parsed to `0`, re-rendered as "0", and ate the point.
  // Every price anybody would actually enter is a fraction.
  assert.deepEqual(type("0.10"), { text: "0.10", value: 0.1 });
  assert.deepEqual(type("3"), { text: "3", value: 3 });
  assert.deepEqual(type("0.075"), { text: "0.075", value: 0.075 });
  assert.deepEqual(type("15.5"), { text: "15.5", value: 15.5 });
});

test("a number half typed keeps its text, whatever it parses to", () => {
  // `0.` really is zero for one keystroke, and that was never the bug.
  // The bug was the box being redrawn from the number instead of from
  // what was typed, which is what lost the point.
  assert.deepEqual(typedNumber("0."), { text: "0.", value: 0 });
  assert.deepEqual(typedNumber("."), { text: ".", value: undefined });
  assert.deepEqual(typedNumber(""), { text: "", value: undefined });
});

test("clearing the box means unset rather than zero", () => {
  // A context window of 0 and a context window nobody has set are
  // different things: one divides by zero, the other says so.
  // Asserted rather than reached through `?.`: a null here would make
  // the first check pass for the wrong reason, because `null?.value`
  // is also undefined.
  const empty = typedNumber("");
  assert.ok(empty, "an empty box is a number still being typed, not a refusal");
  assert.equal(empty.value, undefined);

  const zero = typedNumber("0");
  assert.ok(zero);
  assert.equal(zero.value, 0);
});

test("a keystroke that cannot be part of a number is refused", () => {
  // Rather than `Number("3x") || 0`, which turned a typo into a price
  // of nothing and said so nowhere.
  assert.equal(typedNumber("3x"), null);
  assert.equal(typedNumber("-1"), null);
  assert.equal(typedNumber("1.2.3"), null);
  assert.deepEqual(type("3x5"), { text: "35", value: 35 }, "the letter changes nothing");
});

test("a comma is a decimal point, because half the world types one", () => {
  assert.deepEqual(typedNumber("0,6"), { text: "0,6", value: 0.6 });
});

test("Bengali digits are numbers", () => {
  // The number row of a Bangla InScript layout produces these, and
  // `Number("০.৬")` is NaN — so the price would silently unset itself.
  assert.equal(toLatinDigits("০.৬"), "0.6");
  assert.deepEqual(typedNumber("০.৬"), { text: "0.6", value: 0.6 });
  const bangla = typedNumber("২০০০০০");
  assert.ok(bangla, "Bangla digits are digits");
  assert.equal(bangla.value, 200000);
});

/* ─── Reading JSON that is not finished ───────────────────────────────────── */

test("a string comes out of JSON that is still arriving", () => {
  // Which is the only kind there is while a file is being written:
  // `write` is instant and the content takes half a minute to say.
  assert.equal(
    partialString('{"path":"a.tsx","content":"export default fun', "content"),
    "export default fun"
  );
  assert.equal(partialString('{"path":"a.tsx","content":"done"}', "content"), "done");
});

test("escapes are unescaped, including a half-arrived one", () => {
  // What this feeds is a code box, so `\n` has to be a newline and
  // not two characters.
  assert.equal(partialString('{"content":"one\\ntwo', "content"), "one\ntwo");
  assert.equal(partialString('{"content":"say \\"hi\\" now', "content"), 'say "hi" now');
  // A backslash with nothing after it yet: stop, do not guess.
  assert.equal(partialString('{"content":"one\\', "content"), "one");
});

test("a key that has not arrived is null, not empty", () => {
  // Different things: one should leave a box alone and the other
  // should blank it.
  assert.equal(partialString('{"path":"a.tsx"', "content"), null);
  assert.equal(partialString('{"path":"a.tsx","content":"', "content"), "");
  assert.equal(partialString("", "content"), null);
});

test("a quote inside the string does not end it", () => {
  assert.equal(
    partialString('{"content":"className=\\"row\\"","path":"x"}', "content"),
    'className="row"'
  );
});

/* ─── Formatting ───────────────────────────────────────────────────────────── */

test("a cost under a cent keeps the digits that say something", () => {
  // Early in a session the interesting number is tenths of a cent, and
  // `$0.00` says nothing at all.
  assert.equal(formatCost(0), "$0");
  assert.equal(formatCost(0.0042), "$0.0042");
  assert.equal(formatCost(1.374), "$1.37");
});

test("tokens read as tokens", () => {
  assert.equal(formatTokens(940), "940");
  assert.equal(formatTokens(2100), "2.1k");
  assert.equal(formatTokens(31000), "31k");
});

test("a window too big for thousands is not written in thousands", () => {
  // A context window of 100,000,000 used to read `100000k`, which is a
  // number nobody can take in at a glance — and the figure it labels is
  // one somebody is comparing two models by.
  assert.equal(formatTokens(1_000_000), "1.0M");
  assert.equal(formatTokens(2_400_000), "2.4M");
  assert.equal(formatTokens(100_000_000), "100M");
  assert.equal(formatTokens(4_000_000_000), "4.0B");

  // The boundary rounds up a tier rather than spilling over the one below.
  assert.equal(formatTokens(999_999), "1.0M");
  assert.equal(formatTokens(999_499), "999k");

  // And nothing below a million moved.
  assert.equal(formatTokens(200_000), "200k");
});

/* ─── Mentions ─────────────────────────────────────────────────────────────── */

test("an @ only opens a mention at the start of a word", () => {
  assert.deepEqual(mentionAt("look at @src/ma", 15), { query: "src/ma", start: 8 });
  assert.equal(mentionAt("mail@example.com", 16), null);
  assert.equal(mentionAt("@file and then", 14), null, "a mention ends at whitespace");
});

/* ─── The plan, read back out of its own text ──────────────────────────────── */

test("a todo list survives the round trip through the model's copy", () => {
  // `detail` is not stored, so a resumed conversation recovers the plan
  // from the text the model reads. The glyphs are the contract.
  assert.deepEqual(todosFromText("1 of 2 done\n✓ find it\n▸ fix it"), [
    { text: "find it", status: "done" },
    { text: "fix it", status: "running" },
  ]);
  assert.deepEqual(todosFromText("nothing here"), []);
});

/* ─── What a diff weighs ──────────────────────────────────────────────────── */

/** A diff row, for the tests below. */
const d = (sign: "+" | "-" | " ", text = "x") => ({ no: null, sign, text });

test("a file that was created says what was added, not what changed", () => {
  /*
    `write`'s diff is a whole new file. "7 changed" about a file that
    did not exist a moment ago is a small lie, and small lies in a row
    are what stop the rows that matter being believed.
  */
  assert.equal(diffSize([d("+"), d("+"), d("+")]), "+3");
});

test("a file that was emptied says the same thing the other way", () => {
  assert.equal(diffSize([d("-"), d("-")]), "-2");
});

test("a real edit keeps the count it always had", () => {
  assert.equal(diffSize([d("+"), d("-"), d(" "), d("+")]), "3 changed");
});

test("context and gaps are not changes", () => {
  // The `…` rows between hunks and the unchanged lines around them
  // are there to be read, not counted.
  assert.equal(diffSize([d(" "), d(" ")]), "0 changed");
});

/* ─── The number on the right of a row ────────────────────────────────────── */

test("a row that already shows +n -m does not also count the change", () => {
  /*
    A screenshot read `… +12 -12 14 changed`: three counts, two of
    them disagreeing, because `+12 -12` comes from the tool's own
    detail and `14 changed` from counting the rendered rows.
  */
  assert.equal(
    rowScale({ meta: "x.md — 1 replacement", added: 12, removed: 12, diff: [d("+"), d("-")] }),
    ""
  );
});

test("the headline no longer vetoes the count, because it is not on the row", () => {
  /*
    It used to: `dummy-data.md — 12 lines` on the left and `12 lines`
    on the right is one fact twice. The headline moved into the body
    when the row was given over to the model's reason, so suppressing
    the count now hides it on account of something you cannot see
    until you have opened the row — which is the decision the count
    exists to help you make.
  */
  assert.equal(rowScale({ meta: "dummy-data.md — 12 lines", scale: "12 lines" }), "12 lines");
  assert.equal(rowScale({ meta: "`x` — 12 matches in 3 files", scale: "12 matches" }), "12 matches");
  assert.equal(rowScale({ meta: "src/main.rs — lines 1–200 of 500", scale: "200 lines" }), "200 lines");
});

test("with no headline yet there is nothing to repeat", () => {
  assert.equal(rowScale({ scale: "3 problems" }), "3 problems");
});

test("a result with nothing to measure says nothing", () => {
  assert.equal(rowScale({ meta: "the plan — approved" }), "");
});

/* ─── The line that reminds the model what is left ─────────────────────────── */

/** The request, which is also the turn's header. */
function asked(id: number, text: string): Block {
  return { id, kind: "turn", text, startedAt: 0, costUsd: 0, steps: 0, files: [] };
}

/** A transcript with one plan in it, which is the only shape there is. */
function withPlan(...items: [string, TodoItem["status"]][]): Block[] {
  return [
    asked(1, "fix the timeout"),
    { id: 2, kind: "todos", items: items.map(([text, status]) => ({ text, status })) },
  ];
}

test("a message carries one line naming what the plan still has open", () => {
  const prompt = withOpenPlan(
    "now do the docs",
    withPlan(["read the handler", "done"], ["run npm test", "running"], ["update the docs", "pending"])
  );
  assert.equal(
    prompt,
    "now do the docs\n\n(the plan still has 2 open: run npm test, update the docs)"
  );
});

test("a long plan names the first few and counts the rest, so it stays one line", () => {
  const prompt = withOpenPlan(
    "carry on",
    withPlan(["a", "running"], ["b", "pending"], ["c", "pending"], ["d", "pending"], ["e", "pending"])
  );
  assert.equal(prompt, "carry on\n\n(the plan still has 5 open: a, b, c, and 2 more)");
});

test("a finished plan adds nothing, which is the common case", () => {
  const blocks = withPlan(["one", "done"], ["two", "done"]);
  assert.equal(withOpenPlan("thanks", blocks), "thanks");
});

test("no plan at all adds nothing", () => {
  assert.equal(withOpenPlan("hello", [asked(1, "hello")]), "hello");
});

/* ─── The plan, pinned ─────────────────────────────────────────────────────── */

test("the strip names the step being worked on, not just the count", () => {
  // `Plan 3 of 5` on its own is a progress bar; the step is the answer
  // to "what is it doing".
  const strip = planStrip(
    withPlan(["read the handler", "done"], ["wiring the stash list", "running"], ["test it", "pending"])
  );
  assert.equal(strip?.done, 1);
  assert.equal(strip?.total, 3);
  assert.equal(strip?.current, "wiring the stash list");
});

test("with nothing running, the next step is the one named", () => {
  // A model that marks nothing `running` still has a next step, and
  // that is the one worth naming.
  const strip = planStrip(withPlan(["one", "done"], ["two", "pending"]));
  assert.equal(strip?.current, "two");
});

test("a finished plan names no step", () => {
  const strip = planStrip(withPlan(["one", "done"], ["two", "done"]));
  assert.equal(strip?.current, "");
  assert.equal(strip?.done, 2);
});

test("no plan is no strip", () => {
  assert.equal(planStrip([asked(1, "hello")]), null);
});

test("the strip carries the plan's own id, so one can be put away and the next cannot", () => {
  /*
    The ✕ on a finished strip remembers an id rather than a yes/no.
    `todo_write` lands a new block every time, so the id is what tells
    "this plan, which I have read" from "a plan, ever".
  */
  const first = planStrip(withPlan(["one", "done"]));
  assert.equal(first?.id, 2, "the todos block's id, not the strip's own invention");

  const later: Block[] = [
    asked(1, "fix the timeout"),
    { id: 2, kind: "todos", items: [{ text: "one", status: "done" }] },
    { id: 7, kind: "todos", items: [{ text: "two", status: "pending" }] },
  ];
  /*
    The reducer keeps one plan block, so in practice the old one is
    gone by the time the new one lands — this is the weaker promise
    that matters anyway: whichever block the strip is drawn from, it
    says which one that was.
  */
  assert.equal(planStrip(later)?.id, 2);
});

test("staleness is said only once it is worth saying", () => {
  const blocks = withPlan(["one", "running"]);
  // Fresh, and for the first few calls after: a plan touched two steps
  // ago is not a plan anybody is suspicious of.
  assert.equal(planStrip(blocks, 0)?.freshness, "");
  assert.equal(planStrip(blocks, 3)?.freshness, "");
  // Past that it is worth knowing how long the model has been quiet
  // about the list it is supposedly working down.
  assert.equal(planStrip(blocks, 12)?.freshness, "updated 12 steps ago");
});

test("the line is added once, not once per message", () => {
  // Sending twice while the same steps are open must not stack two
  // reminders on the second message: the suffix goes on the message
  // being sent, and each message is decorated from the plan, not from
  // the message before it.
  const blocks = withPlan(["run npm test", "running"]);
  const once = withOpenPlan("first", blocks);
  const twice = withOpenPlan("second", blocks);
  assert.equal(once.match(/the plan still has/g)?.length, 1);
  assert.equal(twice.match(/the plan still has/g)?.length, 1);
});

process.exit(failures ? 1 : 0);
