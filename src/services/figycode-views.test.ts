/**
 * The content both surfaces show.
 *
 * This file exists because the FigyCode window and the editor panel
 * drifted. Each screen was written twice, reasonably, and the two
 * disagreed about things nobody would notice in a screenshot: which
 * number the context screen led with, how many parts there were and in
 * what order, whether the spend table had a total, whether a
 * conversation had "4 turns" or "4 messages".
 *
 * The components render from `figycode-views` now, so the facts cannot
 * differ. What a test can still add is the layer under that: that the
 * numbers are *right*, and that the handful of invariants the screens
 * depend on hold — the wire order, the estimate-against-measured
 * split, the spend total actually being the sum.
 */

import assert from "node:assert/strict";
import type {
  CacheCheck,
  CompactPreview,
  ContextBreakdown,
  Conversation,
  ToolInfo,
  Totals,
} from "./figycode-agent";
import { COMMANDS } from "./figycode-blocks";
import {
  COMMAND_SCREEN,
  COMPACT_TITLE,
  compactView,
  CONTEXT_PARTS,
  CONTEXT_TITLE,
  cacheWord,
  contextView,
  conversationRow,
  schemaTokens,
  toolsView,
  screenFor,
  cacheCheckSays,
  usageView,
  USAGE_TITLE,
  cacheBand,
  when,
} from "./figycode-views";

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

console.log("figycode-views");

/* ─── Every command the composer offers does something ───────────────────── */

test("every command in the popup opens something", () => {
  /*
    `/project` was in this list and handled on only one surface, so
    typing it in the editor panel completed from the popup and then
    answered "No command /project". A command list and a command
    handler written in two places drift the moment one gains an entry.
  */
  for (const command of COMMANDS) {
    assert.ok(
      screenFor(command.name) !== null,
      `${command.name} is offered in the composer and opens nothing`
    );
  }
});

test("the aliases nobody lists still work", () => {
  // Unlisted on purpose, and accepted because people try them.
  assert.equal(screenFor("/settings"), "settings");
  assert.equal(screenFor("/folder"), "project");
  assert.equal(screenFor("/folders"), "project");
});

test("something that is not a command is not a screen", () => {
  assert.equal(screenFor("/nope"), null);
});

test("clear is an action rather than a screen", () => {
  // The one entry that is not a thing to look at, which is why both
  // surfaces have to special-case it.
  assert.equal(COMMAND_SCREEN["/clear"], "clear");
});

/* ─── Fixtures ────────────────────────────────────────────────────────────── */

function breakdown(over: Partial<ContextBreakdown> = {}): ContextBreakdown {
  return {
    model: "gpt-5.4-nano",
    window: 128_000,
    measured: 12_400,
    system: 1_000,
    tools: 2_000,
    user: 500,
    assistant: 800,
    toolResults: 6_000,
    messages: 9,
    turns: 4,
    images: 0,
    imageTokens: 0,
    toolsOffered: 24,
    toolsTotal: 24,
    picker: null,
    heaviest: [],
    cacheVerdict: null,
    cacheCheckedAt: null,
    ...over,
  };
}

function totals(over: Partial<Totals> = {}): Totals {
  return {
    turns: 6,
    input: 40_000,
    cached: 32_000,
    output: 2_000,
    costUsd: 0.12,
    toolCostUsd: 0.03,
    hitRate: 80,
    estimatedTurns: 0,
    asides: [],
    largestToolResult: 3_100,
    cacheWrite: 0,
    prefixRewrites: 0,
    ...over,
  };
}

function tool(name: string, cls: ToolInfo["class"], pad: number): ToolInfo {
  return {
    name,
    description: `What ${name} does.`,
    class: cls,
    schema: { name, filler: "x".repeat(pad) },
  };
}

/* ─── The order is the content ────────────────────────────────────────────── */

test("the parts are in the order they go on the wire", () => {
  /*
    Not sorted by size and not grouped by what you can do about it —
    both of which a surface invented for itself at some point. The
    order decides what a cache keeps: a part is invalidated by anything
    before it changing, so a list in any other order cannot be reasoned
    about.
  */
  assert.deepEqual(
    CONTEXT_PARTS.map((part) => part.key),
    ["tools", "system", "user", "assistant", "toolResults", "imageTokens"]
  );
  assert.deepEqual(
    contextView(breakdown()).parts.map((part) => part.key),
    ["tools", "system", "user", "assistant", "toolResults", "imageTokens"]
  );
});

test("every part has a label and a note, because both screens show both", () => {
  for (const part of contextView(breakdown()).parts) {
    assert.ok(part.label.length > 0, `${part.key} has no label`);
    assert.ok(part.note.length > 0, `${part.key} has no note`);
  }
});

/* ─── Estimated against measured ──────────────────────────────────────────── */

test("the estimate is the sum of the parts, and measured is kept apart", () => {
  // The panel led with `measured` and the window with the estimate, so
  // the same conversation had two different headline numbers.
  const view = contextView(breakdown());
  assert.equal(view.estimated, 1_000 + 2_000 + 500 + 800 + 6_000 + 0);
  assert.equal(view.measured, 12_400);
  assert.notEqual(view.estimated, view.measured, "they are different numbers on purpose");
});

test("the percentage is of the window, and absent without one", () => {
  assert.equal(contextView(breakdown({ window: 10_300 })).percent, 100);
  assert.equal(contextView(breakdown({ window: 20_600 })).percent, 50);
  assert.equal(contextView(breakdown({ window: null })).percent, null);
});

test("the window is reported in the two groups that behave differently", () => {
  // The headline could not tell a compaction that freed most of the
  // history from one that did nothing — both leave a number a few
  // hundred tokens apart when the fixed part is most of it, and
  // somebody went looking for a bug in compaction that was not there.
  const view = contextView(breakdown());
  assert.equal(view.fixed, 1_000 + 2_000, "tools and the system prompt, which nothing moves");
  assert.equal(view.conversation, 500 + 800 + 6_000, "and the part compacting reaches");
  assert.equal(view.fixed + view.conversation, view.estimated, "between them, all of it");
});

test("a window the preamble alone overfills says so, and says why compacting will not help", () => {
  // The screen that prompted this read "8.6k of 5.0k · 100% full" on a
  // conversation that had just been compacted down to 1.4k. Everything
  // else on it was right; the part nobody could work out from it was
  // that 7.2k of the 8.6k was tools plus system prompt, which no
  // amount of summarising reaches.
  const view = contextView(breakdown({ window: 2_500, tools: 2_000, system: 1_000 }));
  assert.ok(view.floor?.includes("3.0k"), "the floor is named");
  assert.ok(view.floor?.includes("2.5k"), "and so is the window it does not fit in");
  assert.ok(view.floor?.includes("compacting cannot reach"), view.floor ?? "no line at all");
});

test("a preamble worth half the window is worth a line; a small one is not", () => {
  const half = contextView(breakdown({ window: 6_000, tools: 2_000, system: 1_000 }));
  assert.ok(half.floor?.includes("stays whatever you do"), "said, but not as a dead end");
  assert.equal(
    contextView(breakdown({ window: 128_000 })).floor,
    null,
    "3k of a 128k window is background, and a line about it is noise on every screen"
  );
  assert.equal(
    contextView(breakdown({ window: null })).floor,
    null,
    "with no window there is no share to be half of"
  );
});

test("the free slice is on the same scale as the parts", () => {
  // Both surfaces used to compute this at the call site, slightly
  // differently, and agreed only because `free` is zero whenever the
  // window is unknown.
  const view = contextView(breakdown({ window: 20_600 }));
  assert.equal(view.freeShare, view.free / 20_600);
  assert.equal(contextView(breakdown({ window: null })).freeShare, 0);
});

test("free is what is left, and never negative", () => {
  assert.equal(contextView(breakdown({ window: 20_000 })).free, 9_700);
  // A window smaller than what is in it is a misconfigured price row,
  // not a negative bar.
  assert.equal(contextView(breakdown({ window: 1_000 })).free, 0);
});

test("the shares are of the window when there is one and of the parts when there is not", () => {
  // A bar with no scale is a bar that says nothing.
  const sized = contextView(breakdown({ window: 20_600 }));
  assert.equal(sized.parts.find((p) => p.key === "toolResults")?.share, 6_000 / 20_600);

  const unsized = contextView(breakdown({ window: null }));
  assert.equal(unsized.parts.find((p) => p.key === "toolResults")?.share, 6_000 / 10_300);
});

/* ─── The three lines of fact ─────────────────────────────────────────────── */

/** The value filed under a label, or `undefined` if there is no such fact. */
function fact(view: { facts: { label: string; value: string }[] }, label: string) {
  return view.facts.find((one) => one.label === label)?.value;
}

test("the facts say the message count, the tools offered and which number is exact", () => {
  /*
    Labelled figures rather than a sentence of middle dots. They read
    "9 messages · 4 from you · gpt-5.4-nano" once, which is a paragraph
    pretending to be a readout: nothing lined up with anything, and
    finding one of the four meant reading the other three.
  */
  const view = contextView(breakdown());
  assert.equal(fact(view, "Messages"), "9 · 4 from you");
  assert.equal(fact(view, "Tools offered"), "24 of 24");
  assert.equal(fact(view, "Model"), "gpt-5.4-nano");
  // `formatTokens` drops the decimal above 10k — see its own tests.
  assert.equal(fact(view, "Last request"), "12k");
});

test("a picker that narrowed says so, here and nowhere else", () => {
  /*
    A router that cannot be reached offers everything and says nothing
    during the turn, which is right and makes "narrowed", "switched
    off" and "not running" identical from the transcript.
  */
  const view = contextView(breakdown({ toolsOffered: 5, picker: "jev-latest" }));
  assert.equal(fact(view, "Tools offered"), "5 of 24 · jev-latest");
});

test("an endpoint nobody has measured says so, rather than saying nothing", () => {
  /*
    The commonest state and the one worth naming. Automatic caching is
    a discount applied silently, so an endpoint applying none behaves
    exactly like one applying a great deal — and a blank row would read
    as "fine" for the case that costs the most.
  */
  assert.equal(fact(contextView(breakdown()), "Endpoint cache"), "not measured");
});

test("a measured endpoint is reported in its own words, with when it was asked", () => {
  const hour = 60 * 60 * 1000;
  const view = contextView(
    breakdown({ cacheVerdict: "caching", cacheCheckedAt: Date.now() - 3 * hour })
  );
  assert.equal(fact(view, "Endpoint cache"), "caching · checked 3h ago");

  const cold = contextView(breakdown({ cacheVerdict: "cold", cacheCheckedAt: Date.now() }));
  assert.equal(fact(cold, "Endpoint cache"), "not caching · checked just now");

  /*
    The third answer, which is not the second. An endpoint that reports
    no cache count may be caching perfectly; "not caching" would send
    somebody hunting a prefix that is not broken.
  */
  const quiet = contextView(breakdown({ cacheVerdict: "unreported", cacheCheckedAt: Date.now() }));
  assert.match(fact(quiet, "Endpoint cache") ?? "", /does not report/);
});

test("a verdict older than a month is what it said then, not what the endpoint does now", () => {
  // Providers turn caching on and move models between hardware, and
  // none of it announces itself.
  const old = Date.now() - 40 * 24 * 60 * 60 * 1000;
  const view = contextView(breakdown({ cacheVerdict: "caching", cacheCheckedAt: old }));
  const said = fact(view, "Endpoint cache") ?? "";
  assert.match(said, /^last said caching/);
  assert.ok(!said.includes("checked"), "it is not a current reading any more");
});

test("pictures are counted in the facts only when there are some", () => {
  // A row reading "Pictures 0" is a row somebody reads and learns
  // nothing from, so the fact is absent rather than zero.
  assert.equal(fact(contextView(breakdown()), "Pictures"), undefined);
  assert.equal(fact(contextView(breakdown({ images: 2, imageTokens: 2200 })), "Pictures"), "2");
  assert.equal(fact(contextView(breakdown({ images: 1, imageTokens: 1100 })), "Picture"), "1");
});

test("before the first turn the estimate is named as an estimate", () => {
  const early = contextView(breakdown({ measured: 0 }));
  assert.match(early.caveat, /until the first turn is measured/);
  assert.equal(fact(early, "Last request"), "not yet measured");
});

test("once there is a measurement, the caveat says the two will not agree", () => {
  /*
    The parts are characters over four and `measured` is the provider's
    own count for one request. Scaling the parts until they summed to
    it would make the total honest and every part a lie, so the screen
    admits it instead — in one place, as a caveat, rather than as the
    third of three sentences run together in a footer.
  */
  const caveat = contextView(breakdown()).caveat;
  assert.match(caveat, /estimate at four characters a token/);
  assert.match(caveat, /will not add up/);
});

test("the context screen is named for the thing, not for the command", () => {
  // "Context" alone is a word with three meanings in this window and
  // none of them a noun anybody would go looking for.
  assert.equal(CONTEXT_TITLE, "Context window");
});

/* ─── Spend ───────────────────────────────────────────────────────────────── */

test("the total is the model plus the tools, and is the last row", () => {
  // The window's table had a total and the panel's did not, so the two
  // screens about one session added up differently.
  const view = usageView(totals());
  assert.equal(view.total, 0.15);
  assert.deepEqual(
    view.spend.map((one) => one.key),
    ["model", "tools", "total"]
  );
  assert.equal(view.spend[2].cost, view.spend[0].cost + view.spend[1].cost);
  assert.ok(view.spend[2].total, "the total row says it is the total");
});

/*
  Summarising is the most expensive single request the harness makes —
  it fires at 85% of the window, so it carries nearly the whole
  conversation — and it was folded into "the model", where it could not
  be told apart from the turns it was paying for.
*/
test("a summary is its own line, and comes out of the turns' cost rather than adding to it", () => {
  const view = usageView(
    totals({
      costUsd: 0.12,
      asides: [{ kind: "summarise", label: "Summarising", requests: 1, costUsd: 0.05 }],
    })
  );
  assert.deepEqual(
    view.spend.map((one) => one.key),
    ["model", "summarise", "tools", "total"]
  );
  assert.equal(view.spend[0].label, "Turns");
  assert.ok(
    Math.abs(view.spend[0].cost - 0.07) < 1e-9,
    "the turns alone, with the summary taken out"
  );
  assert.equal(view.spend[1].cost, 0.05);
  assert.equal(view.spend[1].note, "one request");
  assert.ok(
    Math.abs(view.spend[3].cost - 0.15) < 1e-9,
    "and the total is unchanged — this splits the money, it does not add any"
  );
});

test("a session that was never summarised says nothing about summarising", () => {
  // Rather than a reassuring row of $0.00 for something that did not
  // happen.
  const view = usageView(totals());
  assert.deepEqual(
    view.spend.map((one) => one.key),
    ["model", "tools", "total"]
  );
});

test("the tools' cost is kept apart from the model's", () => {
  // Folding them together makes a search-heavy session read as an
  // expensive model, which sends somebody to change the wrong setting.
  const view = usageView(totals({ costUsd: 0.02, toolCostUsd: 0.4 }));
  assert.equal(view.spend[0].cost, 0.02);
  assert.equal(view.spend[1].cost, 0.4);
  assert.match(view.spend[1].note ?? "", /Exa/);
});

/* ─── The cache check ─────────────────────────────────────────────────────── */

function checked(over: Partial<CacheCheck> = {}): CacheCheck {
  return {
    caching: false,
    unreported: false,
    prefixTokens: 3_600,
    input: 4_000,
    cached: 0,
    hitRate: 0,
    costUsd: 0.02,
    error: null,
    ...over,
  };
}

test("a prefix charged at the cache rate the second time reads as working", () => {
  const said = cacheCheckSays(checked({ caching: true, cached: 3_900, hitRate: 98 }));
  assert.equal(said.tone, "ok");
  assert.match(said.text, /^Caching\./);
  assert.match(said.text, /98%/);
  assert.match(said.text, /for the two requests/, "and says what asking cost");
});

test("the same prefix charged twice over reads as not working", () => {
  const said = cacheCheckSays(checked());
  assert.equal(said.tone, "bad");
  assert.match(said.text, /^Not caching\./);
  assert.match(said.text, /charged in full twice over/);
});

/*
  The third answer, and the reason the check exists in this form.

  An endpoint that reports no cache count may be caching perfectly.
  Calling it a failure sends somebody to fix a configuration that is
  fine; calling it 0% sends them hunting for a prefix that is being
  invalidated. Neither colour is honest, so it gets neither.
*/
test("an endpoint that says nothing about a cache gets neither verdict", () => {
  const said = cacheCheckSays(checked({ unreported: true, cached: null, hitRate: null }));
  assert.equal(said.tone, "plain");
  assert.match(said.text, /may be caching perfectly/);
  assert.doesNotMatch(said.text, /Not caching/);
  assert.doesNotMatch(said.text, /0%/, "the figure it has no business inventing");
});

test("a request that failed says so rather than reading as a cold cache", () => {
  const said = cacheCheckSays(checked({ error: "401 unauthorized" }));
  assert.equal(said.tone, "bad");
  assert.match(said.text, /Could not ask: 401 unauthorized/);
  assert.doesNotMatch(said.text, /Not caching/);
});

test("the flow is cached, fresh and written, and fresh is the remainder", () => {
  const view = usageView(totals());
  assert.deepEqual(
    view.flow.map((one) => one.label),
    ["Read from cache", "Sent fresh", "Written back"]
  );
  assert.equal(view.flow[1].tokens, 8_000, "input minus cached");
  // Shares are of input *and* output together, which is what the bar
  // is drawn against.
  assert.equal(view.flow[2].share, 2_000 / 42_000);
});

test("a session that wrote a cache says so, and the write comes out of the fresh tokens", () => {
  const view = usageView(totals({ cacheWrite: 3_000 }));
  assert.deepEqual(
    view.flow.map((one) => one.label),
    ["Read from cache", "Written to cache", "Sent fresh", "Written back"]
  );
  assert.equal(view.tokens.cacheWrite, 3_000);
  assert.equal(
    view.flow[2].tokens,
    5_000,
    "input minus cached minus written: counted beside fresh it would add up to more than was sent"
  );
});

test("a session that wrote no cache has no row for it, rather than a zero", () => {
  // Nothing asks an endpoint to write one yet, so every screen would
  // carry the row — and a zero among figures reads as a measurement.
  const view = usageView(totals());
  assert.ok(!view.flow.some((one) => one.key === "cacheWrite"));
  assert.equal(view.tokens.cacheWrite, 0);
});

test("cached greater than input does not produce a negative slice", () => {
  // The provider has reported this. It is a rounding artefact and not
  // a reason to draw a bar backwards.
  assert.equal(usageView(totals({ input: 100, cached: 500 })).flow[1].tokens, 0);
});

test("the per-turn figure does not divide by zero", () => {
  assert.equal(usageView(totals({ turns: 0 })).perTurn, 0);
});

/*
  The headline, and the three places it used to be worked out by hand.

  Both screens computed their own token figures at the point of use —
  `formatTokens(totals.input)` on one and `input - cached` on the
  other — which is how the window came to call input "the tokens"
  while the panel called the same number something else. They come
  from the view now, so the test is on the view.
*/
test("the token total is everything that crossed the wire, both ways", () => {
  const view = usageView(totals());
  assert.equal(view.tokens.all, 42_000, "input and output together");
  assert.equal(view.tokens.input, 40_000);
  assert.equal(view.tokens.output, 2_000);
});

test("cached and fresh are the two halves of input, and fresh is the remainder", () => {
  const view = usageView(totals());
  assert.equal(view.tokens.cached, 32_000);
  assert.equal(view.tokens.fresh, 8_000);
  assert.equal(view.tokens.cached + view.tokens.fresh, view.tokens.input);
  // The same clamp the flow has: a backend that reports more cached
  // than input must not produce a negative headline.
  assert.equal(usageView(totals({ input: 100, cached: 500 })).tokens.fresh, 0);
});

test("tokens a turn is whole, and does not divide by zero", () => {
  assert.equal(usageView(totals()).tokens.perTurn, 7_000);
  assert.equal(usageView(totals({ turns: 0 })).tokens.perTurn, 0);
  // Rounded, because "6,999.83 tokens a turn" is a figure nobody reads.
  assert.equal(usageView(totals({ turns: 4 })).tokens.perTurn, 10_500);
});

test("the usage screen is named for the figure it leads with", () => {
  // It was "Tokens and spend", which led with neither — the headline
  // was the dollar total, which reads as $0.00 against a local model.
  assert.equal(USAGE_TITLE, "Token usage");
});

/* ─── The cache verdict ───────────────────────────────────────────────────── */

test("the verdict waits until there is a session to judge", () => {
  /*
    Two turns in, a low rate means the first turn had nothing to hit —
    which is how caching works rather than a problem.
  */
  assert.equal(usageView(totals({ turns: 2, hitRate: 10 })).verdict, null);
  assert.ok(usageView(totals({ turns: 3, hitRate: 10 })).verdict);
});

test("seventy per cent is the line, and the words agree with it", () => {
  assert.equal(usageView(totals({ hitRate: 70 })).healthy, true);
  assert.equal(usageView(totals({ hitRate: 69 })).healthy, false);
  assert.equal(cacheWord(totals({ hitRate: 80 })), "healthy");
  assert.equal(cacheWord(totals({ hitRate: 55, turns: 9 })), "slipping");
  assert.equal(cacheWord(totals({ hitRate: 20, turns: 9 })), "barely hitting");
  assert.equal(cacheWord(totals({ hitRate: 20, turns: 1 })), "early days");
});

/*
  Three bands, because three is what the advice splits into.

  It was one line at 70%, so the screen gave the same sentence at 68%
  and at 4%. Those are not the same situation: a prefix that shifts now
  and again is a tool list or a clock in the system prompt, and a
  conversation being re-sent whole is the start of the request being
  rewritten — usually a model switch, where the new provider has never
  seen any of it.
*/
test("the cache has three bands, divided at seventy and forty", () => {
  assert.equal(cacheBand(100), "good");
  assert.equal(cacheBand(70), "good");
  assert.equal(cacheBand(69), "low");
  assert.equal(cacheBand(40), "low");
  assert.equal(cacheBand(39), "bad");
  assert.equal(cacheBand(0), "bad");
});

test("each band gets its own verdict, and they are all different", () => {
  const at = (hitRate: number) => usageView(totals({ hitRate, turns: 9 })).verdict;
  const good = at(85);
  const low = at(55);
  const bad = at(12);

  assert.equal(good?.band, "good");
  assert.equal(low?.band, "low");
  assert.equal(bad?.band, "bad");

  const texts = [good?.text, low?.text, bad?.text];
  assert.equal(new Set(texts).size, 3, "one explanation per band, not one shared");
  assert.equal(
    new Set([good?.headline, low?.headline, bad?.headline]).size,
    3,
    "and one headline each"
  );

  // Only the top band is tinted as fine. `healthy` is what two screens
  // colour by, and it has to keep meaning "nothing to do here".
  assert.equal(good?.healthy, true);
  assert.equal(low?.healthy, false);
  assert.equal(bad?.healthy, false);
});

test("a verdict does not say what the title beside it already said", () => {
  /*
    The card read "39% read from cache — too low" and then, two lines
    down, "read from cache. Below about 70%…". The body was written
    when the title was only the figure, and nothing caught it when the
    title grew.
  */
  for (const hitRate of [85, 55, 12]) {
    const verdict = usageView(totals({ hitRate, turns: 9 })).verdict;
    assert.doesNotMatch(
      verdict?.text ?? "",
      /^read from cache/i,
      `the ${verdict?.band} text opens by repeating its own title`
    );
    assert.doesNotMatch(verdict?.headline ?? "", /%/, "the headline is words, not the figure");
  }
});

test("the largest result is reported only when there is one", () => {
  assert.equal(usageView(totals({ largestToolResult: 0 })).largest, null);
  assert.equal(usageView(totals()).largest?.tokens, 3_100);
});

/* ─── Tools ───────────────────────────────────────────────────────────────── */

const TOOLS = [
  tool("read", "read", 10),
  tool("edit", "write", 300),
  tool("bash", "exec", 100),
  tool("grep", "read", 50),
];

test("tools are sorted by what their definition weighs", () => {
  // Alphabetical answers "is grep there"; by weight it answers "what
  // am I paying for", which is the question somebody opens this to ask.
  assert.deepEqual(
    toolsView(TOOLS, null).rows.map((row) => row.name),
    ["edit", "bash", "grep", "read"]
  );
});

test("the total is the sum and the average divides by the count", () => {
  const view = toolsView(TOOLS, null);
  const sum = TOOLS.reduce((total, one) => total + schemaTokens(one.schema), 0);
  assert.equal(view.total, sum);
  assert.equal(view.count, 4);
  assert.equal(view.average, sum / 4);
});

test("an empty registry divides by nothing", () => {
  const view = toolsView([], null);
  assert.equal(view.average, 0);
  assert.equal(view.count, 0);
});

test("the classes are counted and ordered by how loudly they ask", () => {
  assert.deepEqual(toolsView(TOOLS, null).classes, [
    { cls: "read", n: 2 },
    { cls: "write", n: 1 },
    { cls: "exec", n: 1 },
  ]);
});

test("tool tokens are counted the same way the context estimate is", () => {
  // A tools total counted differently from the `tools` row in
  // /context would be two answers to one question.
  assert.equal(schemaTokens({ a: 1 }), JSON.stringify({ a: 1 }).length / 4);
});

test("the picker is reported only when it actually narrowed", () => {
  assert.equal(toolsView(TOOLS, null).offered, null, "no breakdown, nothing to say");
  assert.equal(
    toolsView(TOOLS, breakdown({ toolsOffered: 4, picker: "jev-latest" })).offered,
    null,
    "offering all four is not narrowing"
  );
  assert.deepEqual(toolsView(TOOLS, breakdown({ toolsOffered: 2, picker: "jev-latest" })).offered, {
    count: 2,
    by: "jev-latest",
  });
});

test("every row carries the description, because one screen shows it", () => {
  for (const row of toolsView(TOOLS, null).rows) {
    assert.ok(row.description.length > 0, `${row.name} lost its description`);
  }
});

/* ─── A conversation, as both lists show it ───────────────────────────────── */

function conversation(over: Partial<Conversation> = {}): Conversation {
  return {
    sessionId: "s1",
    title: "Why does the router panic",
    turns: 4,
    spentUsd: 0.0132,
    updatedAt: Date.now() - 5 * 60_000,
    ...over,
  } as Conversation;
}

test("a conversation's turns are called messages on both screens", () => {
  // The window said "4 messages" and the panel said "4 turns", about
  // the same number.
  const row = conversationRow(conversation());
  assert.match(row.meta, /^4 messages · /);
  assert.match(conversationRow(conversation({ turns: 1 })).meta, /^1 message · /);
});

test("the meta line carries the cost and the time, which the panel had no way to show", () => {
  // `when` was local to the window's dialog, so the panel's list had
  // no time on it at all.
  const row = conversationRow(conversation());
  // Two decimals above a cent, as `formatCost` has always done.
  assert.match(row.meta, /\$0\.01/);
  assert.match(row.meta, /5m ago/);
});

test("an untitled conversation is named rather than blank", () => {
  assert.equal(conversationRow(conversation({ title: "" })).title, "Untitled");
});

test("how long ago reads in the units somebody would say", () => {
  const now = Date.now();
  assert.equal(when(now), "just now");
  assert.equal(when(now - 30 * 60_000), "30m ago");
  assert.equal(when(now - 4 * 3600_000), "4h ago");
  assert.equal(when(now - 24 * 3600_000), "yesterday");
  // A clock that is ahead is not a negative duration.
  assert.equal(when(now + 60_000), "just now");
});

/* ─── /compact ────────────────────────────────────────────────────────────── */

function preview(over: Partial<CompactPreview> = {}): CompactPreview {
  return {
    plan: {
      split: 20,
      summarised: 18,
      kept: 6,
      before: 170_000,
      after: 40_000,
      reclaim: 130_000,
      worthItAbove: 34_000,
      fixed: 12_000,
      blocked: null,
      ...over.plan,
    },
    model: "gpt-5.6",
    window: 200_000,
    summaryCostUsd: 0.528,
    rewriteCostUsd: 0.108,
    savingPerTurnUsd: 0.039,
    breakEvenTurns: 17,
    priced: true,
    ...over,
  };
}

test("the modal leads with the window rather than with the money", () => {
  /*
    At the moment somebody reaches for /compact the next message is
    about to not fit. A screen headed by a payback period invites them
    to decline a compaction they need in order to carry on.
  */
  const view = compactView(preview());
  assert.equal(view.title, COMPACT_TITLE);
  assert.equal(view.reclaim.tokens, "130k");
  assert.equal(view.reclaim.share, 0.65);
  assert.equal(view.reclaim.before, "170k");
  assert.equal(view.reclaim.after, "40k");
});

test("a plan that will not run says why, in a sentence, and offers nothing to press", () => {
  // A disabled button with no reason beside it sends somebody hunting
  // for a setting that does not exist.
  const view = compactView(
    preview({ plan: { blocked: "notWorthIt", summarised: 35, reclaim: 141 } as never })
  );
  assert.equal(view.runnable, false);
  assert.match(String(view.blocked), /35 messages/);
  assert.match(String(view.blocked), /141 tokens/, "the figure it refused on, not an adjective");

  const short = compactView(preview({ plan: { blocked: "tooShort" } as never }));
  assert.equal(short.runnable, false);
  assert.notEqual(short.blocked, view.blocked, "the two refusals are not the same advice");
});

test("a refusal about a small conversation behind a large preamble says which it is", () => {
  /*
    The screen that prompted this: "Almost all of the weight is in the
    most recent work" under a window reading 100% full, about a 2.1k
    conversation sitting behind 7.2k of tool schemas. Every word of it
    was wrong, and it was the screen somebody had come to in order to
    fix exactly that.
  */
  const view = compactView(
    preview({
      plan: { blocked: "notWorthIt", before: 9_200, after: 9_059, reclaim: 141, fixed: 7_100 },
    } as never)
  );
  assert.match(String(view.blocked), /2\.1k of what goes on the wire/);
  assert.match(String(view.blocked), /compacting cannot reach/);
  assert.doesNotMatch(
    String(view.blocked),
    /new conversation/,
    "starting over does not shrink the tool schemas either"
  );
});

test("a runnable plan has no refusal to explain", () => {
  const view = compactView(preview());
  assert.equal(view.blocked, null);
  assert.equal(view.runnable, true);
});

test("an unpriced model reads as unknown rather than as free", () => {
  /*
    Three rows of $0 under a dollar sign is a claim that compacting is
    free, which is a different statement from nobody having said what
    this model costs.
  */
  const view = compactView(
    preview({ priced: false, breakEvenTurns: null, model: "a local model" })
  );
  assert.equal(view.price.length, 1);
  assert.equal(view.price[0]?.value, "not known");
  assert.match(String(view.price[0]?.note), /a local model/);
});

test("the payback is said in messages, where there is one", () => {
  const view = compactView(preview());
  assert.match(String(view.price.at(-1)?.note), /17 more messages/);
  assert.match(
    String(compactView(preview({ breakEvenTurns: 1 })).price.at(-1)?.note),
    /1 more message\b/
  );
});

test("a window nobody configured leaves out the share rather than inventing one", () => {
  const view = compactView(preview({ window: null }));
  assert.equal(view.reclaim.share, null);
  // And the tokens are still worth saying: they are what is freed
  // whether or not anything knows how big the window is.
  assert.equal(view.reclaim.tokens, "130k");
});

process.exit(failures ? 1 : 0);
