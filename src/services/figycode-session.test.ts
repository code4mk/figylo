/**
 * The transcript, as a function of the events that produced it.
 *
 * Worth testing because every case here is one that only happens against a
 * real model, at speed, once: text arriving in forty pieces, a tool row
 * created before its arguments exist, a refusal that must not look like a
 * crash, an interruption that must not look like an error. None of those
 * are reproducible by clicking.
 */

import assert from "node:assert/strict";
import type { TurnEvent } from "./figycode-agent";
import type { Block, ToolRow } from "./figycode-blocks";
import {
  changedFile,
  closedPlan,
  shouldOpen,
  groupTurns,
  modeAfterPlan,
  openSteps,
  planStrip,
  turnEnd,
  turnSummary,
  PLAN_GO_AHEAD,
  PLAN_GO_AHEAD_NO_ASKING,
  PLAN_NOT_YET,
} from "./figycode-blocks";
import {
  answerOf,
  applyEvent,
  ASKING_TOOLS,
  consentFor,
  messageHitRate,
  NEVER_REMEMBERED,
  type ConsentType,
  enterMeans,
  escapeMeans,
  groupRuns,
  emptySession,
  NONE_OF_THESE,
  promptFor,
  questionFrom,
  pushUser,
  resumeSession,
  subjectOf,
  TOOL_CLASS,
  TOOL_NAME,
  viewOf,
  type LivePrompt,
  type SessionState,
} from "./figycode-session";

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

console.log("figycode-session");

/** Feeds a list of events to a fresh session. */
function play(...events: TurnEvent[]): SessionState {
  return events.reduce((state, event) => applyEvent(state, event), emptySession());
}

/* ─── Text ─────────────────────────────────────────────────────────────────── */

test("streamed text becomes one paragraph, not forty blocks", () => {
  const state = play(
    { kind: "text", text: "I'll add " },
    { kind: "text", text: "the field " },
    { kind: "text", text: "and a test." }
  );
  assert.equal(state.blocks.length, 1);
  assert.equal(state.blocks[0].kind, "assistant");
  assert.equal(
    state.blocks[0].kind === "assistant" ? state.blocks[0].text : "",
    "I'll add the field and a test."
  );
});

test("text after a tool call starts a new paragraph", () => {
  // Otherwise the second half of the turn is glued onto the first.
  const state = play(
    { kind: "text", text: "Looking." },
    { kind: "toolStarted", id: "c1", name: "read" },
    { kind: "toolFinished", id: "c1", name: "read", text: "ok", detail: null, tokens: 1 },
    { kind: "text", text: "Found it." }
  );
  const assistants = state.blocks.filter((b) => b.kind === "assistant");
  assert.equal(assistants.length, 2);
});

/* ─── Tool rows ────────────────────────────────────────────────────────────── */

test("a tool row appears when the call starts, before its arguments exist", () => {
  const state = play({ kind: "toolStarted", id: "c1", name: "grep" });
  const block = state.blocks[0];
  assert.equal(block.kind, "tool");
  if (block.kind !== "tool") return;
  assert.equal(block.tool.running, true);
  assert.equal(block.tool.name, "Grep");
  assert.equal(block.tool.target, "");
  // No status: the row above says `Grep` with a spinner on it, and
  // the running line shows a verb instead of repeating the word.
  assert.equal(state.status, "");
});

test("the row is filled in when the call ends, not duplicated", () => {
  const state = play(
    { kind: "toolStarted", id: "c1", name: "edit" },
    {
      kind: "toolFinished",
      id: "c1",
      name: "edit",
      text: "Edited src/main.rs: 1 replacement at line 2, +1 -1",
      detail: { path: "src/main.rs", added: 1, removed: 1 },
      tokens: 12,
    }
  );
  assert.equal(state.blocks.length, 1);
  const block = state.blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.running, false);
  assert.equal(block.tool.target, "src/main.rs");
  assert.equal(block.tool.added, 1);
  assert.match(block.tool.meta ?? "", /Edited src\/main.rs/);
});

test("only the first line of a result reaches the row", () => {
  // The whole result is already in the conversation and paid for there.
  const state = play(
    { kind: "toolStarted", id: "c1", name: "bash" },
    {
      kind: "toolFinished",
      id: "c1",
      name: "bash",
      text: "$ npm test\nexit 0 in 1800ms\n… forty more lines …",
      detail: { cmd: "npm test" },
      tokens: 400,
    }
  );
  const block = state.blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.meta, "$ npm test");
  assert.equal(block.tool.target, "npm test");
});

test("a failure and a refusal are told apart", () => {
  // A refusal is the mode working. Rendering it like a crash would teach
  // people that plan mode is broken.
  const failed = play(
    { kind: "toolStarted", id: "c1", name: "edit" },
    { kind: "toolFailed", id: "c1", name: "edit", error: "edit: no such file" }
  ).blocks[0];
  const refused = play(
    { kind: "toolStarted", id: "c2", name: "edit" },
    { kind: "toolRefused", id: "c2", name: "edit", reason: "Plan mode: nothing is changed." }
  ).blocks[0];

  if (failed.kind !== "tool" || refused.kind !== "tool") throw new Error("expected tool rows");
  assert.equal(failed.tool.failed, true);
  assert.equal(refused.tool.failed, undefined);
  assert.equal(refused.tool.refused, true);
});

test("an event for a call that was never started is ignored", () => {
  // Out-of-order events must not invent a row with no verb on it.
  const state = play({
    kind: "toolFinished",
    id: "ghost",
    name: "read",
    text: "x",
    detail: null,
    tokens: 1,
  });
  assert.equal(state.blocks.length, 0);
});

test("two calls in one turn are kept apart by id", () => {
  const state = play(
    { kind: "toolStarted", id: "c1", name: "read" },
    { kind: "toolStarted", id: "c2", name: "grep" },
    { kind: "toolFinished", id: "c2", name: "grep", text: "7 matches", detail: null, tokens: 3 }
  );
  const [first, second] = state.blocks;
  if (first.kind !== "tool" || second.kind !== "tool") throw new Error("expected tool rows");
  assert.equal(first.tool.running, true, "the unfinished one is still running");
  assert.equal(second.tool.running, false);
});

test("the token meter moves while the text is still arriving", () => {
  // The provider's count arrives at the end of the turn; a meter wired
  // only to that reads zero for the whole time anybody is watching.
  const state = play({ kind: "text", text: "a".repeat(400) });
  assert.equal(state.streamed, 400);
  assert.equal(pushUser(state, "next").streamed, 0, "it resets per message");
});

/* ─── The live meter ───────────────────────────────────────────────────────── */

/*
  The number beside the spinner. It read the last step's output, frozen
  at whatever the first round trip happened to produce.
*/
test("the meter counts tool arguments, not only prose", () => {
  // A step that rewrites a file streams the whole new file as a JSON
  // string and not one character of prose. Counting only `text` left
  // the meter dead through exactly the steps that cost the most.
  const state = play(
    { kind: "toolStarted", id: "c1", name: "write" },
    { kind: "toolArguments", id: "c1", delta: "x".repeat(400) }
  );
  assert.equal(state.liveTokens, 100, "400 characters of argument is 100 tokens");
});

test("the meter never goes backwards inside a message", () => {
  // It counts work already done, and work already done does not become
  // undone. A measurement that lands lower than the estimate it
  // replaces is still the same text, so the honest move is to keep the
  // larger figure rather than take a visible step back.
  const events: TurnEvent[] = [
    { kind: "text", text: "a".repeat(4000) },
    {
      kind: "turn", input: 1000, cached: 0, output: 10, costUsd: 0.001,
      message: { input: 1000, cached: 0, output: 10, costUsd: 0.001 },
      spent: 0.001, hitRate: 0, estimated: false, contextPercent: 1,
    },
    { kind: "toolStarted", id: "c1", name: "read" },
    { kind: "toolFinished", id: "c1", name: "read", text: "ok", detail: null, tokens: 900 },
    { kind: "text", text: "b".repeat(800) },
  ];

  let state = pushUser(emptySession(), "go");
  let highest = 0;
  for (const event of events) {
    state = applyEvent(state, event);
    assert.ok(
      state.liveTokens >= highest,
      `the meter fell from ${highest} to ${state.liveTokens} on ${event.kind}`
    );
    highest = state.liveTokens;
  }
});

test("a measurement replaces the estimate of the same text rather than adding to it", () => {
  // `streamed` goes back to zero when a real count lands. Keeping it
  // would add the guess to the measurement and bill the same words
  // twice on screen.
  const state = play(
    { kind: "text", text: "a".repeat(4000) },
    {
      kind: "turn", input: 1000, cached: 0, output: 2000, costUsd: 0.001,
      message: { input: 1000, cached: 0, output: 2000, costUsd: 0.001 },
      spent: 0.001, hitRate: 0, estimated: false, contextPercent: 1,
    }
  );
  assert.equal(state.streamed, 0);
  assert.equal(state.liveTokens, 2000, "the measured figure, not 2000 + 1000");
});

test("the meter keeps the message's figure while a tool runs", () => {
  // The pause where somebody most wants to know something is still
  // happening. The count holds rather than resetting — nothing is
  // streaming, and a meter that fell to zero would read as a crash.
  const state = play(
    {
      kind: "turn", input: 1000, cached: 0, output: 1500, costUsd: 0.001,
      message: { input: 1000, cached: 0, output: 1500, costUsd: 0.001 },
      spent: 0.001, hitRate: 0, estimated: false, contextPercent: 1,
    },
    { kind: "toolStarted", id: "c1", name: "bash" }
  );
  assert.equal(state.liveTokens, 1500);
});

test("a new message starts the meter over", () => {
  const first = play({
    kind: "turn", input: 1000, cached: 0, output: 1500, costUsd: 0.001,
    message: { input: 1000, cached: 0, output: 1500, costUsd: 0.001 },
    spent: 0.001, hitRate: 0, estimated: false, contextPercent: 1,
  });
  assert.equal(pushUser(first, "next").liveTokens, 0);
});

test("a tool result carries what it put into the conversation", () => {
  // The backend has always worked this out — it is what the cap on
  // tool output is enforced against — and then dropped it. A result is
  // paid for again on every turn that follows it, which makes it the
  // most useful number on the row.
  const state = play(
    { kind: "toolStarted", id: "c1", name: "read" },
    { kind: "toolFinished", id: "c1", name: "read", text: "contents", detail: null, tokens: 18_400 }
  );
  const row = state.blocks.find((block) => block.kind === "tool");
  assert.equal(row?.kind === "tool" ? row.tool.tokens : undefined, 18_400);
});

/*
  A sub-agent is a whole conversation inside one tool call, and it used
  to run with the meter frozen: its events went to a channel that was
  dropped, so its spending was thrown out along with its messages.
*/
test("a sub-agent's rounds move the parent's meter while it runs", () => {
  let state = play(
    {
      kind: "turn", input: 1000, cached: 0, output: 200, costUsd: 0.001,
      message: { input: 1000, cached: 0, output: 200, costUsd: 0.001 },
      spent: 0.001, hitRate: 0, estimated: false, contextPercent: 1,
    },
    { kind: "toolStarted", id: "t1", name: "task" }
  );
  assert.equal(state.liveTokens, 200, "the parent's own, before the sub-agent writes");

  const seen: number[] = [];
  for (const [steps, output] of [[1, 90], [2, 240], [3, 410]]) {
    state = applyEvent(state, {
      kind: "delegated", id: "t1", steps, output, costUsd: output / 10_000,
    });
    seen.push(state.liveTokens);
  }
  assert.deepEqual(seen, [290, 440, 610], "the parent's 200, plus the latest total each time");
});

test("a sub-agent's figures are running totals, not increments to add up", () => {
  // They come from a conversation the window cannot see, so the latest
  // is the whole of it. Adding them would count every round trip again
  // — 90 + 240 + 410 rather than 410.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "task" },
    { kind: "delegated", id: "t1", steps: 1, output: 90, costUsd: 0.01 },
    { kind: "delegated", id: "t1", steps: 2, output: 240, costUsd: 0.02 },
    { kind: "delegated", id: "t1", steps: 3, output: 410, costUsd: 0.03 }
  );
  assert.equal(state.liveTokens, 410);
});

test("a sub-agent's progress lands on its own row", () => {
  const state = play(
    { kind: "toolStarted", id: "t1", name: "task" },
    { kind: "delegated", id: "t1", steps: 3, output: 410, costUsd: 0.03 }
  );
  const row = state.blocks.find((block) => block.kind === "tool");
  assert.equal(row?.kind === "tool" ? row.tool.rounds : undefined, 3);
  assert.equal(row?.kind === "tool" ? row.tool.wrote : undefined, 410);
  assert.equal(
    row?.kind === "tool" ? row.tool.tokens : "unset",
    undefined,
    "and not on `tokens`, which is what the finished result costs from here on"
  );
});

test("the meter holds the sub-agent's work after its own text resumes", () => {
  // The parent carries on writing once the task returns. What the
  // sub-agent wrote was still written, and still paid for.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "task" },
    { kind: "delegated", id: "t1", steps: 2, output: 400, costUsd: 0.02 },
    { kind: "toolFinished", id: "t1", name: "task", text: "the answer", detail: null, tokens: 60 },
    { kind: "text", text: "c".repeat(400) }
  );
  assert.equal(state.liveTokens, 500, "400 from the sub-agent, 100 just streamed");
});

/* ─── Cost ─────────────────────────────────────────────────────────────────── */

test("the running totals are taken from the backend, not added up here", () => {
  // The session already does this arithmetic to check its budget. A
  // second accumulator on this side is one that is wrong for the rest
  // of the session the first time an event goes missing.
  const state = play(
    {
      kind: "turn", input: 1000, cached: 800, output: 20, costUsd: 0.001,
      message: { input: 1000, cached: 800, output: 20, costUsd: 0.001 },
      spent: 0.001, hitRate: 80, estimated: false, contextPercent: 1,
    },
    {
      kind: "turn", input: 2000, cached: 1800, output: 30, costUsd: 0.002,
      message: { input: 3000, cached: 2600, output: 50, costUsd: 0.003 },
      spent: 0.003, hitRate: 90, estimated: false, contextPercent: 2,
    }
  );
  assert.ok(Math.abs(state.spent - 0.003) < 1e-9);
  assert.equal(state.usage?.message.output, 50, "the message, not its last step");
  assert.equal(state.liveTokens, 50);
});

test("the cache chip reads the message's rate, not the last step's", () => {
  // One step is a sample of one: the first round trip of a message has
  // little to hit and reads low, every one after it reads high, and a
  // chip flickering between them said nothing about either.
  const state = play({
    kind: "turn", input: 2000, cached: 1800, output: 30, costUsd: 0.002,
    message: { input: 3000, cached: 2600, output: 50, costUsd: 0.003 },
    spent: 0.003, hitRate: 90, estimated: false, contextPercent: 2,
  });
  assert.equal(messageHitRate(state), 87, "2600 of 3000, not the step's 90");
});

test("a message nothing reported a cache for has no rate rather than a zero", () => {
  const state = play({
    kind: "turn", input: 2000, cached: null, output: 30, costUsd: 0.002,
    message: { input: 3000, cached: null, output: 50, costUsd: 0.003 },
    spent: 0.003, hitRate: null, estimated: false, contextPercent: 2,
  });
  assert.equal(messageHitRate(state), null);
});

/*
  `null` is not `0`, and the difference is the whole point of the field.

  `cache 0%` says the prefix is being invalidated every turn — go and
  find what is rewriting it. An endpoint reporting its cache under a
  name the parser does not read would make that claim falsely, and the
  search is an afternoon for a fault that is not there.
*/
test("a cache count nobody could read stays unknown rather than becoming zero", () => {
  const state = play({
    kind: "turn",
    input: 40500,
    cached: null,
    output: 20,
    costUsd: 0.12,
    message: { input: 40500, cached: null, output: 20, costUsd: 0.12 },
    spent: 0.12,
    hitRate: null,
    estimated: false,
    contextPercent: 20,
  });
  assert.equal(state.usage?.hitRate, null);
  assert.equal(state.usage?.cached, null);
  assert.notEqual(state.usage?.hitRate, 0, "which the status bar must not draw as 0%");
});

test("a turn the endpoint reported nothing for is marked, not shown as free", () => {
  const state = play({
    kind: "turn",
    input: 8000,
    cached: null,
    output: 300,
    costUsd: 0.028,
    message: { input: 8000, cached: null, output: 300, costUsd: 0.028 },
    spent: 0.028,
    hitRate: null,
    estimated: true,
    contextPercent: 4,
  });
  assert.equal(state.usage?.estimated, true);
  assert.ok(state.spent > 0, "the tokens were charged even though nobody counted them");
});

/* ─── Ending ───────────────────────────────────────────────────────────────── */

test("finishing stops the spinner and clears any question", () => {
  let state = pushUser(emptySession(), "do it");
  state = applyEvent(state, {
    kind: "needsApproval",
    id: "c1",
    name: "edit",
    arguments: { path: "a.rs", old: "x", new: "y" },
    target: "a.rs",
  });
  assert.ok(state.live);
  state = applyEvent(state, { kind: "finished", reason: "stop" });
  assert.equal(state.running, false);
  assert.equal(state.live, null);
});

test("a step limit ends the turn without a notice, because sessions no longer have one", () => {
  /*
    `Stopped after 40 steps — say what to do next` fired on the long
    real task more often than on a runaway, and handed back a
    half-finished job having charged for the forty steps. The ceiling
    is `delegate.rs`'s alone now, where the answer goes back to the
    model that asked rather than onto somebody's screen.

    The reason stays on the wire, so an older backend that still
    stops this way ends the turn cleanly rather than stopping
    unexplained.
  */
  const state = play({ kind: "finished", reason: "step_limit" });
  assert.deepEqual(state.blocks, []);
  assert.equal(state.running, false);
});

test("an interruption is quieter than a failure", () => {
  const stopped = play({ kind: "failed", error: "Interrupted" }).blocks[0];
  const broke = play({ kind: "failed", error: "Rate limited (429)" }).blocks[0];
  if (stopped.kind !== "notice" || broke.kind !== "notice") throw new Error("expected notices");
  assert.equal(stopped.notice.tone, "stop");
  assert.equal(broke.notice.tone, "error");
  assert.match(broke.notice.body, /429/);
});

test("a retry is a wait, not a notice per attempt", () => {
  const state = play(
    { kind: "text", text: "thinking" },
    {
      kind: "retrying",
      attempt: 2,
      total: 4,
      seconds: 8,
      reason: "Rate limited by the provider (429): slow down",
    }
  );
  assert.match(state.status, /trying again in 8s \(2 of 4\)/);
  assert.match(state.status, /Rate limited/);
  // Four attempts must not be four notices for one hiccup.
  assert.equal(state.blocks.filter((b) => b.kind === "notice").length, 0);
});

test("an interruption offers to be picked back up", () => {
  const stopped = play({ kind: "failed", error: "Interrupted" }).blocks[0];
  if (stopped.kind !== "notice") throw new Error("expected a notice");
  assert.deepEqual(
    stopped.notice.actions?.map((a) => a.label),
    ["Carry on"]
  );
});

test("compacting says what the pause is, and leaves the summary behind", () => {
  // A conversation quietly losing its middle is the sort of thing
  // somebody should be able to see happened — and read.
  let state = play({ kind: "compacting" });
  assert.match(state.status, /Summarising/);
  /*
    The flag, not `running`: a compaction asked for from the modal is
    not a turn. Without it the button closed the modal and the window
    sat there looking finished — the status line is drawn only for
    something in flight, and nothing said this was.
  */
  assert.equal(state.compacting, true);
  assert.equal(state.running, false, "and it is still not a turn");

  state = applyEvent(state, {
    kind: "compacted",
    messages: 6,
    reclaimed: 142_000,
    summary: "## Asked\nA fix for the resume list.\n\n## Outstanding\nThe panel's copy.",
  });
  const block = state.blocks[0];
  if (block.kind !== "summary") throw new Error("expected a summary block");

  /*
    The summary itself, not a sentence saying there was one. It is
    what the model reads for the rest of the session, and the only
    evidence of whether the decision made an hour ago survived.
  */
  assert.match(block.text, /Outstanding/);
  assert.equal(block.reclaimed, 142_000);
  assert.equal(block.messages, 6);
  assert.equal(state.compacting, false, "and the line comes down with it");
  assert.equal(state.status, "");
});

test("a compaction leaves one block, not a notice as well", () => {
  // Two marks for one event is one more than happened.
  const state = applyEvent(play({ kind: "compacting" }), {
    kind: "compacted",
    messages: 4,
    reclaimed: 300,
    summary: "notes",
  });
  assert.equal(state.blocks.length, 1);
});

test("how full the window is rides along with the cost", () => {
  const state = play({
    kind: "turn",
    input: 1000,
    cached: 0,
    output: 50,
    costUsd: 0.01,
    message: { input: 1000, cached: 0, output: 50, costUsd: 0.01 },
    spent: 0.01,
    hitRate: 0,
    estimated: false,
    contextPercent: 42,
  });
  assert.equal(state.usage?.contextPercent, 42);
});

test("every block gets its own id", () => {
  const state = play(
    { kind: "text", text: "a" },
    { kind: "toolStarted", id: "c1", name: "read" },
    { kind: "failed", error: "Interrupted" }
  );
  const ids = state.blocks.map((b) => b.id);
  assert.equal(new Set(ids).size, ids.length);
});

/* ─── Permission cards ─────────────────────────────────────────────────────── */

test("the proposal and the decision are separate things", () => {
  // They were one card. The diff and the controls for approving it became
  // one block of text, and a four-line edit produced something nobody
  // could take in at a glance.
  const live = promptFor("c1", "edit", { path: "Dockerfile", old: "a", new: "b" });
  assert.equal(live.prompt.title, "Edit Dockerfile", "the proposal's heading");
  assert.equal(live.prompt.question, "Make this edit to Dockerfile?", "the decision");
  assert.ok(live.prompt.diff, "the proposal carries what changes");
});

test("the question names the thing, not the tool", () => {
  assert.equal(
    promptFor("c", "delete", { path: "src/old.ts" }).prompt.question,
    "Move old.ts to the trash?"
  );
  assert.equal(promptFor("c", "bash", { cmd: "npm test" }).prompt.question, "Run this command?");
  assert.equal(
    promptFor("c", "bash", { cmd: "npm run dev", background: true }).prompt.question,
    "Start this in the background?"
  );
  assert.equal(
    promptFor("c", "search_web", { query: "tokio" }).prompt.question,
    "Search the web for “tokio”?"
  );
});

test("a command gets its command line and a two-word thing to remember", () => {
  const live = promptFor("c1", "bash", { cmd: "npm test -- --watch" });
  assert.equal(live.prompt.variant, "bash");
  assert.equal(live.prompt.command, "npm test -- --watch");
  assert.equal(live.rememberKey, "bash:npm test");
  assert.match(live.prompt.options[1].label, /npm test/);
});

test("an edit shows what is being replaced", () => {
  const live = promptFor("c1", "edit", {
    path: "src/main.rs",
    old: "let a = 1;",
    new: "let a = 2;",
  });
  assert.equal(live.prompt.variant, "edit");
  assert.deepEqual(
    live.prompt.diff?.map((line) => `${line.sign}${line.text}`),
    ["-let a = 1;", "+let a = 2;"]
  );
  // There is nothing specific to remember about one edit.
  assert.equal(live.rememberKey, null);
});

test("anything else is a plain question naming its subject", () => {
  const live = promptFor("c1", "fetch_url", { url: "https://example.com" });
  assert.equal(live.prompt.variant, "question");
  // Keyed on the host now. `fetch_url` as a key is "may reach the
  // whole internet", which is not what approving one request means.
  assert.equal(live.rememberKey, "fetch_url:example.com");
});

test("saying no is saying no, whichever card it is", () => {
  const live = promptFor("c1", "bash", { cmd: "rm -rf build" });
  const answer = answerOf(live, live.prompt.denyIndex);
  assert.equal(answer.allow, false);
  assert.equal(answer.remember, undefined);
});

test("the middle option is the only one that writes anything down", () => {
  const bash = promptFor("c1", "bash", { cmd: "npm test" });
  assert.equal(answerOf(bash, 0).remember, undefined, "yes-once remembers nothing");
  assert.equal(answerOf(bash, 1).remember, "bash:npm test");
});

test("allowing all edits is a mode change, not a memory", () => {
  // There is no useful key for "this edit"; what the option means is
  // acceptEdits, and that is what it does.
  const edit = promptFor("c1", "edit", { path: "a.rs", old: "x", new: "y" });
  const answer = answerOf(edit, 1);
  assert.equal(answer.acceptEdits, true);
  assert.equal(answer.remember, undefined);
});

test("a turn that ends stops every spinner it left behind", () => {
  // A row that spins for ever is a window claiming work is still
  // happening after it has stopped, which is worse than a row with no
  // result.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "bash" },
    { kind: "failed", error: "Interrupted" }
  );
  const row = state.blocks.find((block) => block.kind === "tool");
  assert.ok(row && row.kind === "tool");
  assert.equal(row.tool.running, false);
  assert.equal(state.running, false);
});

/* ─── A question of the model's own ────────────────────────────────────────── */

test("a question the model asked is drawn as the card a permission uses", () => {
  const state = play({
    kind: "askingUser",
    id: "ask_1",
    question: "The field is used in two places. Rename both?",
    options: ["Rename both", "Leave the old one"],
    // Not a question about a plan, so there are no steps to show.
    steps: [],
  });
  const live = state.live;
  assert.ok(live);
  assert.equal(live.kind, "question", "it goes back by a different route to an approval");
  assert.equal(live.prompt.question, "The field is used in two places. Rename both?");
  assert.equal(live.rememberKey, null, "the next question is a different question");
});

test("a question always offers the answer the model did not think of", () => {
  // Otherwise the card is a trap: three options and no way to say none
  // of them, with Escape meaning nothing.
  const state = play({
    kind: "askingUser",
    id: "ask_1",
    question: "Which?",
    options: ["this", "that"],
    steps: [],
  });
  const prompt = state.live!.prompt;
  assert.equal(prompt.options.length, 3);
  assert.equal(prompt.options[2].label, NONE_OF_THESE);
  assert.equal(prompt.denyIndex, 2, "so Escape picks it");
});

test("an empty option is dropped rather than drawn as a blank row", () => {
  const state = play({
    kind: "askingUser",
    id: "ask_1",
    question: "Which?",
    options: ["this", "   ", "that"],
    steps: [],
  });
  assert.deepEqual(
    state.live!.prompt.options.map((option) => option.label),
    ["this", "that", NONE_OF_THESE]
  );
});

test("a plan is drawn as a proposal with its steps above the decision", () => {
  const state = play({
    kind: "askingUser",
    id: "ask_1",
    question: "Go ahead with this plan?",
    options: [PLAN_GO_AHEAD, PLAN_GO_AHEAD_NO_ASKING, PLAN_NOT_YET],
    steps: ["add the field to Config", "read it in agent_send"],
  });
  const prompt = state.live!.prompt;
  assert.equal(prompt.variant, "plan");
  assert.deepEqual(prompt.steps, ["add the field to Config", "read it in agent_send"]);
  // A plan already has its own "no" — a second one would be two kinds
  // of no, and the tool can only act on the one it wrote.
  assert.equal(prompt.options.length, 3);
  assert.equal(prompt.denyIndex, 2);
  assert.equal(prompt.options[2].label, PLAN_NOT_YET);
});

test("approving a plan is what lifts plan mode, and only approving it", () => {
  // The strings are the contract with `agent/tools/plan.rs`: it compares
  // the answer against the labels it offered.
  assert.equal(modeAfterPlan(PLAN_GO_AHEAD), "ask");
  assert.equal(modeAfterPlan(PLAN_GO_AHEAD_NO_ASKING), "acceptEdits");
  assert.equal(modeAfterPlan(PLAN_NOT_YET), null);
  assert.equal(modeAfterPlan(NONE_OF_THESE), null);
});

test("the row names the call while the card asks about it", () => {
  // The row used to be deleted for the duration, because it would
  // have read `Bash` with nothing beside it: the command arrives on
  // `toolRunning`, which only fires after a yes. The card had to
  // carry the command itself, and once the card moved into the
  // transcript that made it a second copy of a row.
  //
  // `needsApproval` carries the subject now, so the two divide the
  // work: the row says what is being proposed, the card says only
  // what the row cannot.
  let state = play(
    { kind: "toolStarted", id: "t1", name: "bash" },
    {
      kind: "needsApproval",
      id: "t1",
      name: "bash",
      arguments: { cmd: "tree -a" },
      target: "tree -a",
    }
  );
  const asked = state.blocks.find((block) => block.kind === "tool");
  assert.ok(asked && asked.kind === "tool", "the row stays");
  assert.equal(asked.tool.target, "tree -a", "and it names the call before it is allowed");

  // Not a spinner. Nothing is happening: a turn waiting on a person
  // is not a turn doing work, and a row that span would be the window
  // claiming it had started something it had not been allowed to.
  assert.equal(asked.tool.running, false);
  assert.equal(asked.tool.waiting, true);

  assert.ok(state.live);
  assert.equal(state.live?.id, "t1", "and the card is about that row");

  state = applyEvent(state, {
    kind: "toolRunning",
    id: "t1",
    name: "bash",
    target: "tree -a",
    why: "listing the tree",
  });
  const row = state.blocks.find((block) => block.kind === "tool");
  assert.ok(row && row.kind === "tool");
  assert.equal(
    state.blocks.filter((block) => block.kind === "tool").length,
    1,
    "one row throughout — saying yes does not add a second"
  );
  assert.equal(row.tool.target, "tree -a");
  assert.equal(row.tool.running, true, "and it starts the moment it is allowed");
  assert.ok(!row.tool.waiting);
});

/* ─── A tool that takes two minutes ────────────────────────────────────────── */

test("every tool carries a reason, not only the slow ones", () => {
  // A transcript of Read, Grep, Read, Bash says what happened and
  // nothing about what any of it was for.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "read" },
    { kind: "toolRunning", id: "t1", name: "read", target: "src/net/api.rs", why: "checking the retry path" }
  );
  const row = state.blocks[0];
  assert.ok(row.kind === "tool");
  // Both: the path is what it acted on, the reason is what for.
  assert.equal(row.tool.target, "src/net/api.rs");
  assert.equal(row.tool.why, "checking the retry path");
});

test("a call with no reason still runs and still reads", () => {
  // `why` is optional on every schema. A model that leaves it out
  // gets the row it would have had before any of this existed.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "ls" },
    { kind: "toolRunning", id: "t1", name: "ls", target: ".", why: "" }
  );
  const row = state.blocks[0];
  assert.ok(row.kind === "tool");
  assert.equal(row.tool.target, ".");
  assert.equal(row.tool.why, undefined);
});

test("a row fills in when the arguments land, not when the tool is named", () => {
  // `toolStarted` comes off the stream the moment the model says
  // "bash", before it has said what to run — so the row is a verb and
  // nothing else until this.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "bash" },
    { kind: "toolRunning", id: "t1", name: "bash", target: "npm run build", why: "checking it compiles" }
  );
  const row = state.blocks[0];
  assert.ok(row.kind === "tool");
  assert.equal(row.tool.target, "npm run build");
  assert.equal(row.tool.why, "checking it compiles");
  assert.equal(row.tool.running, true);
});

test("output from a running command shows the tail, not the whole log", () => {
  // What somebody watching a build wants is the line it is on. The
  // forty before it are scrollback they can read when it finishes.
  const lines = Array.from({ length: 30 }, (_, i) => `step ${i}`);
  const state = play(
    { kind: "toolStarted", id: "t1", name: "bash" },
    ...lines.map((line) => ({ kind: "toolProgress" as const, id: "t1", line }))
  );
  const row = state.blocks[0];
  assert.ok(row.kind === "tool");
  assert.ok(row.tool.live);
  assert.ok(row.tool.live.length <= 10, `kept ${row.tool.live.length}`);
  assert.equal(row.tool.live.at(-1), "step 29", "the newest line survives");
});

test("the command is in the body, not said three times on the way there", () => {
  // It was the row's target, the result's first line *and* the first
  // line of the body — one `docker build` printed three times, with
  // the row spending its width on a string already read.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "bash" },
    { kind: "toolRunning", id: "t1", name: "bash", target: "docker build -t app .", why: "building the image" },
    {
      kind: "toolFinished",
      id: "t1",
      name: "bash",
      text: "exit 0 in 27.0s\n$ docker build -t app .\n#0 building with colima",
      detail: { cmd: "docker build -t app .", status: 0 },
      tokens: 20,
    }
  );
  const row = state.blocks[0];
  assert.ok(row.kind === "tool");
  // The outcome is what the row says, because it is what you look
  // for after waiting twenty-seven seconds.
  assert.equal(row.tool.meta, "exit 0 in 27.0s");
  assert.equal(row.tool.why, "building the image");
  // And the command is under the triangle, once.
  assert.deepEqual(row.tool.output, ["$ docker build -t app .", "#0 building with colima"]);
});

test("the finished output supersedes what was streaming", () => {
  // Two copies of a build log in one row is one too many, and the
  // finished one is trimmed and complete.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "bash" },
    { kind: "toolProgress", id: "t1", line: "compiling…" },
    {
      kind: "toolFinished",
      id: "t1",
      name: "bash",
      text: "exit 0 in 94.0s\n$ npm run build\nbuilt in 94s",
      detail: { cmd: "npm run build", why: "checking it compiles", status: 0 },
      tokens: 20,
    }
  );
  const row = state.blocks[0];
  assert.ok(row.kind === "tool");
  assert.equal(row.tool.live, undefined);
  assert.equal(row.tool.running, false);
  // The first line is the row's own summary; the rest is the body.
  assert.deepEqual(row.tool.output, ["$ npm run build", "built in 94s"]);
  assert.equal(row.tool.meta, "exit 0 in 94.0s");
  assert.equal(row.tool.why, "checking it compiles", "the reason outlives the run");
});

test("a file appears as it is written, not when it lands on disk", () => {
  // `write` is instant and its content takes half a minute to say,
  // so the arguments are the only part of creating a file anybody
  // can watch — and they are not valid JSON until the last
  // character of them.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "write" },
    { kind: "toolArguments", id: "t1", delta: '{"path":"app/page.tsx",' },
    { kind: "toolArguments", id: "t1", delta: '"content":"export default' },
    { kind: "toolArguments", id: "t1", delta: ' function Page() {' }
  );
  const row = state.blocks[0];
  assert.ok(row.kind === "tool");
  assert.equal(row.tool.writing, "export default function Page() {");
});

test("a running row knows when it started", () => {
  // The turn's clock answers a different question: four calls into
  // a long task, "the turn has been going two minutes" says nothing
  // about whether *this* one is stuck.
  const before = Date.now();
  const state = play({ kind: "toolStarted", id: "t1", name: "write" });
  const row = state.blocks[0];
  assert.ok(row.kind === "tool");
  assert.ok(row.tool.startedAt !== undefined);
  assert.ok(row.tool.startedAt >= before);
});

test("what was streaming is dropped when the real result lands", () => {
  const state = play(
    { kind: "toolStarted", id: "t1", name: "write" },
    { kind: "toolArguments", id: "t1", delta: '{"content":"half a file' },
    {
      kind: "toolFinished",
      id: "t1",
      name: "write",
      text: "Wrote app/page.tsx · 40 lines",
      detail: { path: "app/page.tsx", content: "the whole file" },
      tokens: 20,
    }
  );
  const row = state.blocks[0];
  assert.ok(row.kind === "tool");
  assert.equal(row.tool.writing, undefined, "two copies of a file is one too many");
  assert.equal(row.tool.args, undefined);
});

/* ─── The plan ─────────────────────────────────────────────────────────────── */

/** A `todo_write` round trip, as the backend emits it. */
function wrote(id: string, items: [string, string][]): TurnEvent[] {
  return [
    { kind: "toolStarted", id, name: "todo_write" },
    {
      kind: "toolFinished",
      id,
      name: "todo_write",
      text: "x",
      detail: { items: items.map(([text, status]) => ({ text, status })), done: 0 },
      tokens: 20,
    },
  ];
}

test("the plan is a block of its own, not a tool row", () => {
  const state = play(...wrote("t1", [["read the handler", "running"]]));
  assert.equal(state.blocks.length, 1);
  assert.equal(state.blocks[0].kind, "todos");
  assert.deepEqual(
    state.blocks[0].kind === "todos" ? state.blocks[0].items : [],
    [{ text: "read the handler", status: "running" }]
  );
});

test("a second plan replaces the first rather than stacking up", () => {
  // Ten copies of a list down the scroll bury the work between them, and
  // the question it answers is only ever about the latest.
  const state = play(
    ...wrote("t1", [["one", "running"], ["two", "pending"]]),
    { kind: "text", text: "Done with the first." },
    ...wrote("t2", [["one", "done"], ["two", "running"]])
  );
  const todos = state.blocks.filter((block) => block.kind === "todos");
  assert.equal(todos.length, 1);
  assert.equal(todos[0].kind === "todos" ? todos[0].items[0].status : "", "done");
  /*
    And it stays where the plan was *first* written, rather than being
    re-appended. It used to land at the end on every update, which put
    it wherever the work had got to — so it drifted up the scroll and
    was off screen exactly when it was wanted, and the transcript lost
    the one thing it should record: when the planning happened.

    The pinned strip is what follows the work now.
  */
  assert.equal(state.blocks[0]?.kind, "todos", "the plan stays where it was written");
  assert.equal(state.blocks[state.blocks.length - 1]?.kind, "assistant");
});

test("ten updates leave one plan, still where it was first written", () => {
  const events: TurnEvent[] = [];
  let state = play(
    ...wrote("t0", [["one", "pending"], ["two", "pending"]]),
    { kind: "text", text: "Starting." }
  );
  for (let i = 1; i <= 10; i++) {
    state = [
      ...wrote(`t${i}`, [["one", "done"], ["two", i === 10 ? "done" : "running"]]),
      ...events,
    ].reduce((s, e) => applyEvent(s, e), state);
  }

  const todos = state.blocks.filter((block) => block.kind === "todos");
  assert.equal(todos.length, 1, "ten writes are one plan");
  assert.equal(state.blocks[0]?.kind, "todos", "and it has not moved");
  assert.deepEqual(
    todos[0]?.kind === "todos" ? todos[0].items.map((i) => i.status) : [],
    ["done", "done"]
  );
});

test("the freshness counter counts tool calls and resets when the plan is written", () => {
  // The window cannot know a step was finished. It can say how much
  // has happened since the model last said anything about the list.
  let state = play(...wrote("t1", [["one", "running"]]));
  assert.equal(state.planAge, 0, "the plan is the last thing written");

  state = [
    { kind: "toolStarted", id: "a", name: "read" },
    { kind: "toolStarted", id: "b", name: "grep" },
    { kind: "toolStarted", id: "c", name: "bash" },
  ].reduce((s, e) => applyEvent(s, e as TurnEvent), state);
  assert.equal(state.planAge, 3);

  // And the model saying something about the plan sets it back.
  state = wrote("t2", [["one", "done"]]).reduce((s, e) => applyEvent(s, e), state);
  assert.equal(state.planAge, 0);
});

test("a plan that could not be written keeps its row, in red", () => {
  // The only way an error here is visible at all: there is no list to
  // draw, so a silent no-op would be a tool that did nothing and said
  // nothing.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "todo_write" },
    {
      kind: "toolFailed",
      id: "t1",
      name: "todo_write",
      error: "todo_write: only one item can be `running`.",
    }
  );
  assert.equal(state.blocks.length, 1);
  const block = state.blocks[0];
  assert.equal(block.kind, "tool");
  assert.equal(block.kind === "tool" ? block.tool.failed : false, true);
});

test("a turn that stops with steps open marks the plan rather than adding to it", () => {
  /*
    The to-do bug, from the window's side. A notice underneath would be
    a second place to read the same fact, and one of the two would go
    stale — so it is marked on the list, which is the thing that is
    wrong about it and is already on screen.
  */
  const state = play(
    ...wrote("t1", [["read the handler", "done"], ["add the timeout", "running"]]),
    { kind: "text", text: "Done — the timeout is in." },
    { kind: "planOpen", open: 1, first: "add the timeout" },
    { kind: "finished", reason: "stop" }
  );

  const todos = state.blocks.filter((block) => block.kind === "todos");
  assert.equal(todos.length, 1, "the mark rides on the plan; it is not a block of its own");
  assert.equal(todos[0].kind === "todos" ? todos[0].openAtEnd : undefined, 1);
  // And nothing was marked done or undone: the window knows the work
  // stopped, not what the model finished.
  assert.deepEqual(todos[0].kind === "todos" ? todos[0].items : [], [
    { text: "read the handler", status: "done" },
    { text: "add the timeout", status: "running" },
  ]);
});

test("writing the plan again clears the mark the last turn left on it", () => {
  const state = play(
    ...wrote("t1", [["one", "running"], ["two", "pending"]]),
    { kind: "planOpen", open: 2, first: "one" },
    { kind: "finished", reason: "stop" },
    ...wrote("t2", [["one", "done"], ["two", "running"]])
  );
  const plan = state.blocks.find((block) => block.kind === "todos");
  assert.equal(plan?.kind === "todos" ? plan.openAtEnd : 1, undefined);
});

test("looks done leaves every step done and nothing left to say about it", () => {
  const state = play(
    ...wrote("t1", [["one", "done"], ["two", "running"], ["three", "pending"]]),
    { kind: "planOpen", open: 2, first: "two" }
  );

  const after = closedPlan(state.blocks);
  const plan = after.find((block) => block.kind === "todos");
  assert.ok(plan?.kind === "todos");
  assert.deepEqual(
    plan.items.map((item) => item.status),
    ["done", "done", "done"]
  );
  assert.equal(plan.openAtEnd, undefined, "a finished plan has nothing open to report");
  assert.deepEqual(openSteps(after), [], "and nothing to remind the model of");
});

test("interrupting a turn stops the plan claiming a step is in flight", () => {
  const state = play(
    ...wrote("t1", [["read the handler", "done"], ["add the timeout", "running"], ["test it", "pending"]]),
    { kind: "failed", error: "Interrupted" }
  );

  const plan = state.blocks.find((block) => block.kind === "todos");
  assert.ok(plan?.kind === "todos");
  assert.deepEqual(plan.items, [
    { text: "read the handler", status: "done" },
    { text: "add the timeout", status: "paused" },
    { text: "test it", status: "pending" },
  ]);
  // Nothing was marked done or undone — the window knows the work
  // stopped, not how far into the step it got.
  assert.equal(
    plan.items.filter((item) => item.status === "running").length,
    0,
    "a stopped turn has nothing in flight"
  );
});

test("a paused step is not resurrected by anything but the model writing the list again", () => {
  const stopped = play(
    ...wrote("t1", [["add the timeout", "running"], ["test it", "pending"]]),
    { kind: "failed", error: "Interrupted" }
  );

  // Carrying on is an ordinary message, and the turn that follows it
  // says nothing about the plan until the model does.
  const later = [
    { kind: "text", text: "Picking that back up." } as TurnEvent,
    { kind: "finished", reason: "stop" } as TurnEvent,
  ].reduce((state, event) => applyEvent(state, event), stopped);
  const still = later.blocks.find((block) => block.kind === "todos");
  assert.equal(still?.kind === "todos" ? still.items[0]?.status : "", "paused");

  // The model saying so is the one thing that moves it.
  const written = wrote("t2", [["add the timeout", "running"], ["test it", "pending"]]).reduce(
    // Wrapped, as `applyEvent`'s own doc comment asks: `reduce` passes
    // the index into its third parameter.
    (state, event) => applyEvent(state, event),
    later
  );
  const plan = written.blocks.find((block) => block.kind === "todos");
  assert.equal(plan?.kind === "todos" ? plan.items[0]?.status : "", "running");
});

test("a turn that fails on its own leaves the plan alone", () => {
  // Only an interruption is known to have stopped the work. A provider
  // that dropped mid-step may well be retried, and `paused` would be
  // the window inventing a fact about it.
  const state = play(
    ...wrote("t1", [["add the timeout", "running"]]),
    { kind: "failed", error: "the provider hung up" }
  );
  const plan = state.blocks.find((block) => block.kind === "todos");
  assert.equal(plan?.kind === "todos" ? plan.items[0]?.status : "", "running");
});

test("a plan is read back out of a resumed conversation's own text", () => {
  // `detail` is not stored, but this tool writes its list into the text
  // the model reads — so the list survives in the one copy that is kept.
  const state = resumeSession(
    [
      { role: "user", content: "fix the timeout", calls: [], answers: null },
      {
        role: "assistant",
        content: "",
        calls: [{ id: "a", name: "todo_write", arguments: {} }],
        answers: null,
      },
      { role: "tool", content: "0 of 2 done\n▸ find it\n○ fix it", calls: [], answers: "a" },
      {
        role: "assistant",
        content: "",
        calls: [{ id: "b", name: "todo_write", arguments: {} }],
        answers: null,
      },
      { role: "tool", content: "1 of 2 done\n✓ find it\n▸ fix it", calls: [], answers: "b" },
    ],
    0
  );

  const todos = state.blocks.filter((block) => block.kind === "todos");
  assert.equal(todos.length, 1, "the superseded copy is dropped, not drawn empty");
  assert.deepEqual(todos[0].kind === "todos" ? todos[0].items : [], [
    { text: "find it", status: "done" },
    { text: "fix it", status: "running" },
  ]);

  // The strip survives a resume, because it is a view of that block.
  const strip = planStrip(state.blocks, state.planAge);
  assert.equal(strip?.total, 2);
  assert.equal(strip?.current, "fix it");
});

test("a resumed plan sits where it was first written, as a live one does", () => {
  /*
    The last list at the first list's place: which copy survives is
    the tool's own rule and is unchanged, but where it sits has to
    agree with the live reducer or a conversation would move its own
    plan merely by being picked back up.
  */
  const state = resumeSession(
    [
      { role: "user", content: "fix the timeout", calls: [], answers: null },
      {
        role: "assistant",
        content: "",
        calls: [{ id: "a", name: "todo_write", arguments: {} }],
        answers: null,
      },
      { role: "tool", content: "0 of 2 done\n▸ find it\n○ fix it", calls: [], answers: "a" },
      {
        role: "assistant",
        content: "",
        calls: [{ id: "r", name: "read", arguments: {} }],
        answers: null,
      },
      { role: "tool", content: "src/x.ts — 12 lines", calls: [], answers: "r" },
      {
        role: "assistant",
        content: "",
        calls: [{ id: "b", name: "todo_write", arguments: {} }],
        answers: null,
      },
      { role: "tool", content: "1 of 2 done\n✓ find it\n▸ fix it", calls: [], answers: "b" },
    ],
    0
  );

  // Right after the message that prompted the planning, not down at
  // the end where the work has got to.
  assert.equal(state.blocks[1]?.kind, "todos");
  assert.deepEqual(
    state.blocks[1]?.kind === "todos" ? state.blocks[1].items.map((i) => i.status) : [],
    ["done", "running"],
    "the items are the last ones the model wrote"
  );
  // And the counter is recovered rather than reset: a resume is not
  // news about how stale the list is.
  assert.equal(state.planAge, 0, "the plan was the last thing written before closing");
});

/* ─── A conversation picked back up ────────────────────────────────────────── */

test("a resumed conversation redraws its tool rows with their results", () => {
  const state = resumeSession(
    [
      { role: "system", content: "You are a coding agent.", calls: [], answers: null },
      { role: "user", content: "what does main do?", calls: [], answers: null },
      {
        role: "assistant",
        content: "",
        calls: [{ id: "call_1", name: "read", arguments: { path: "src/main.rs" } }],
        answers: null,
      },
      {
        role: "tool",
        content: "src/main.rs · 1 line\nfn main() {}",
        calls: [],
        answers: "call_1",
      },
      { role: "assistant", content: "Nothing yet.", calls: [], answers: null },
    ],
    0.42
  );

  // The system prompt is not a block: it is not something anybody said.
  assert.equal(state.blocks.length, 3);
  assert.equal(state.blocks[0].kind, "turn");
  const tool = state.blocks[1];
  assert.equal(tool.kind, "tool");
  if (tool.kind === "tool") {
    assert.equal(tool.tool.name, "Read");
    assert.equal(tool.tool.target, "src/main.rs", "the path, from the stored arguments");
    assert.equal(tool.tool.meta, "src/main.rs · 1 line", "the result found its row");
    assert.deepEqual(tool.tool.output, ["fn main() {}"]);
    assert.equal(tool.tool.running, undefined, "nothing is running in a conversation from disk");
  }
  assert.equal(state.blocks[2].kind, "assistant");
  assert.equal(state.running, false);
  assert.equal(state.spent, 0.42, "the spend comes back, so a budget is per conversation");
});

test("a resumed transcript keeps its block ids unique", () => {
  // They are React keys. Two blocks sharing one is a row that updates the
  // wrong neighbour, which is the kind of bug nobody finds by reading.
  const state = resumeSession(
    [
      { role: "user", content: "one", calls: [], answers: null },
      {
        role: "assistant",
        content: "Looking.",
        calls: [
          { id: "a", name: "read", arguments: { path: "a.rs" } },
          { id: "b", name: "grep", arguments: { pattern: "fn main" } },
        ],
        answers: null,
      },
    ],
    0
  );
  const ids = state.blocks.map((block) => block.id);
  assert.equal(new Set(ids).size, ids.length);
  assert.ok(state.nextId > Math.max(...ids), "the next event cannot reuse one");
});

test("a resumed conversation shows its summary as a summary, not as prose", () => {
  // The compacted history stores the summary as an assistant message
  // behind a marker. Drawn as an ordinary reply it reads as the agent
  // announcing "[Earlier turns, summarised]" to nobody, and the thing
  // standing in for an hour of work is indistinguishable from the work.
  const state = resumeSession(
    [
      { role: "user", content: "one", calls: [], answers: null },
      {
        role: "assistant",
        content: "[Earlier turns, summarised]\n## Where this is\nMidway.",
        calls: [],
        answers: null,
      },
    ],
    0
  );
  const summary = state.blocks[1];
  assert.equal(summary.kind, "summary");
  assert.ok(summary.kind === "summary" && summary.text.startsWith("## Where this is"));
  assert.ok(
    summary.kind === "summary" && summary.reclaimed === undefined,
    "the figures were never stored, so the row says what it knows"
  );
});

test("a result with no row to land on is dropped rather than throwing", () => {
  // A history cut mid-turn, or a call whose row was never written. The
  // transcript is missing a line; the window is not missing.
  const state = resumeSession(
    [
      { role: "user", content: "one", calls: [], answers: null },
      { role: "tool", content: "orphan", calls: [], answers: "nobody" },
    ],
    0
  );
  assert.equal(state.blocks.length, 1);
});

/* ─── Row subjects ─────────────────────────────────────────────────────────── */

test("the row shows the argument anybody is scanning for", () => {
  assert.equal(subjectOf("read", { path: "src/main.rs" }), "src/main.rs");
  assert.equal(subjectOf("grep", { pattern: "claimFront", glob: "*.ts" }), "claimFront");
  assert.equal(subjectOf("bash", { cmd: "npm test" }), "npm test");
  assert.equal(subjectOf("move", { from: "a.rs", to: "b.rs" }), "a.rs → b.rs");
});

test("a call with nothing worth showing shows nothing rather than guessing", () => {
  assert.equal(subjectOf("ls", {}), "");
});

test("what is about to leave the machine is named on the card", () => {
  // `net` tools are asked about every time, and the question is worthless
  // without the query or the address in it.
  assert.equal(subjectOf("search_web", { query: "tokio spawn_blocking" }), "tokio spawn_blocking");
  assert.equal(subjectOf("fetch_url", { url: "https://docs.rs/tokio" }), "https://docs.rs/tokio");
});

/* ─── The row's glyph, its name, and the line it used to eat ──────────────── */

/**
 * Every tool in the registry, and what it does to the world.
 *
 * The names are pinned on the other side too — `the_order_is_the
 * _declaration_order_and_not_sorted` in `agent/tools/mod.rs` — and that
 * test's comment says to update this file when a tool is added. The
 * classes are `Class` in the same file.
 */
const REGISTRY: [name: string, cls: "read" | "write" | "exec" | "net"][] = [
  ["read", "read"],
  ["grep", "read"],
  ["glob", "read"],
  ["edit", "write"],
  ["write", "write"],
  ["ls", "read"],
  ["move", "write"],
  ["delete", "write"],
  ["bash", "exec"],
  ["bash_output", "read"],
  ["bash_wait", "read"],
  ["bash_kill", "exec"],
  ["definition", "read"],
  ["references", "read"],
  ["diagnostics", "read"],
  ["atlas_symbol", "read"],
  ["atlas_search", "read"],
  ["search_web", "net"],
  ["fetch_url", "net"],
  ["git_status", "read"],
  ["git_diff", "read"],
  ["git_log", "read"],
  ["git_blame", "read"],
  ["git_show", "read"],
  ["git_commit", "write"],
  ["todo_write", "read"],
  ["ask_user", "read"],
  ["plan", "read"],
  ["task", "read"],
];

test("every tool in the registry has a class and a written name", () => {
  // A tool added to the backend and not to these tables comes out
  // uncoloured and named by a regex, which is how the window came to
  // say "Fetch url".
  for (const [name] of REGISTRY) {
    assert.ok(TOOL_CLASS[name], `${name} has no class`);
    assert.ok(TOOL_NAME[name], `${name} has no written name`);
  }
  assert.equal(Object.keys(TOOL_CLASS).length, REGISTRY.length, "TOOL_CLASS has a stranger");
  assert.equal(Object.keys(TOOL_NAME).length, REGISTRY.length, "TOOL_NAME has a stranger");
});

test("the window's class table agrees with the backend's", () => {
  /*
    The row's one colour, and it used to be a five-value shape the
    window invented: eleven tools named and the other fifteen
    defaulted to the mark that means *this changed something* —
    wrong for twelve of twenty-six.

    It is the backend's `Class` now. A live turn is sent it with the
    call; this table is the fallback for a resumed conversation, and
    the two must say the same thing.
  */
  for (const [name, cls] of REGISTRY) {
    assert.equal(TOOL_CLASS[name], cls, `${name} is classed wrong in the window`);
  }
});

test("the row writes a tool's name rather than de-snake-casing it", () => {
  const state = play(
    { kind: "toolStarted", id: "c1", name: "fetch_url" },
    { kind: "toolStarted", id: "c2", name: "todo_write" },
    { kind: "toolStarted", id: "c3", name: "bash_wait" }
  );
  assert.deepEqual(
    state.blocks.map((b) => (b.kind === "tool" ? b.tool.cls : "")),
    ["net", "read", "read"],
    "and classes them without being told, for a backend that does not send one"
  );
  const names = state.blocks.map((block) => (block.kind === "tool" ? block.tool.name : ""));
  assert.deepEqual(names, ["Fetch", "To-dos", "Wait"]);
});

/* ─── The headline the tool declared ──────────────────────────────────────── */

test("the row shows the headline the tool wrote, and the body is what is under it", () => {
  /*
    The bug this is here for: ask `git_log` for ten commits, open the
    row, count nine. The window took line 1 for the row and started
    the body at line 2, which is right only while every tool opens
    with a summary.

    It does not guess any more. The tool says where its headline ends
    and the body is the remainder, so a result whose first line is
    content keeps it.
  */
  const commits = Array.from({ length: 10 }, (_, i) => `a1b2c3${i} 2026-11-2${i} · Mostafa · c${i}`);
  const headline = "10 commits, newest 2026-11-20";
  const block = play(
    { kind: "toolStarted", id: "c1", name: "git_log" },
    {
      kind: "toolFinished",
      id: "c1",
      name: "git_log",
      headline,
      text: `${headline}\n${commits.join("\n")}`,
      detail: { commits: 10 },
      tokens: 80,
    }
  ).blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.meta, headline);
  assert.equal(block.tool.output?.length, 10, "all ten commits are there to open");
  assert.equal(block.tool.output?.[0], commits[0], "the newest one is not missing");
});

test("a headline is never repeated inside the body", () => {
  const block = play(
    { kind: "toolStarted", id: "c1", name: "grep" },
    {
      kind: "toolFinished",
      id: "c1",
      name: "grep",
      headline: "12 matches for `x` in 2 files",
      text: "12 matches for `x` in 2 files\nsrc/a.ts\n  4: const x = 1",
      detail: { pattern: "x" },
      tokens: 20,
    }
  ).blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.meta, "12 matches for `x` in 2 files");
  assert.deepEqual(block.tool.output, ["src/a.ts", "  4: const x = 1"]);
});

test("a result with no body does not draw an empty one", () => {
  const block = play(
    { kind: "toolStarted", id: "c1", name: "write" },
    {
      kind: "toolFinished",
      id: "c1",
      name: "write",
      headline: "Created src/x.ts, 24 lines",
      text: "Created src/x.ts, 24 lines",
      detail: null,
      tokens: 8,
    }
  ).blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.meta, "Created src/x.ts, 24 lines");
  assert.equal(block.tool.output, undefined, "there is nothing to open");
});

test("a result from a backend that does not send a headline still renders", () => {
  /*
    The field is new. A window talking to an older backend — or
    replaying an event captured before it existed — gets no headline,
    and the old guess is the right fallback: it is what every row did
    until now, and it is better than a row with no summary at all.
  */
  const block = play(
    { kind: "toolStarted", id: "c1", name: "read" },
    {
      kind: "toolFinished",
      id: "c1",
      name: "read",
      text: "src/main.rs (3 lines)\nfn main() {}\n// and so on",
      detail: null,
      tokens: 12,
    }
  ).blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.meta, "src/main.rs (3 lines)");
  assert.deepEqual(block.tool.output, ["fn main() {}", "// and so on"]);
});

/** A stored conversation with one `git_log` in it. */
function storedLog(commits: string[], headline?: string) {
  return resumeSession(
    [
      { role: "user", content: "what has been happening?", calls: [], answers: null },
      {
        role: "assistant",
        content: "",
        calls: [{ id: "g", name: "git_log", arguments: { limit: 10 } }],
        answers: null,
      },
      {
        role: "tool",
        content: headline ? `${headline}\n${commits.join("\n")}` : commits.join("\n"),
        calls: [],
        answers: "g",
        headline,
      },
    ],
    0
  );
}

test("a resumed conversation draws its rows from the stored headline", () => {
  /*
    The headline is stored beside the result rather than derived from
    it, and it does not go to the provider. Without it a resumed
    transcript had to guess that line 1 was the summary — so the bug
    came back on every conversation anybody picked up again.
  */
  const commits = Array.from({ length: 10 }, (_, i) => `a1b2c3${i} · c${i}`);
  const block = storedLog(commits, "10 commits, newest 2026-11-20").blocks[1];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.name, "Git log");
  assert.equal(block.tool.meta, "10 commits, newest 2026-11-20");
  assert.equal(block.tool.output?.length, 10, "all ten survive the restart");
  assert.equal(block.tool.output?.[0], commits[0]);
});

test("a conversation stored before headlines existed still resumes", () => {
  /*
    No headline in the row, so the first line is the best guess there
    is — which is what the window did for everything until now. The
    point is that it still renders rather than that it renders well.
  */
  const commits = Array.from({ length: 10 }, (_, i) => `a1b2c3${i} · c${i}`);
  const block = storedLog(commits).blocks[1];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.meta, commits[0]);
  assert.deepEqual(block.tool.output, commits.slice(1));
});

test("the class comes off the wire, not out of the window's table", () => {
  // The table is the fallback. What the backend sends wins, because
  // `ToolSpec` is where a class is declared and the table is a copy.
  const block = play({
    kind: "toolStarted",
    id: "c1",
    name: "read",
    class: "exec",
  }).blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.cls, "exec");
});

test("a tool nobody has heard of is not given a colour", () => {
  // A model inventing a tool. The row says so rather than guessing,
  // which is what the old five-value default did — and it guessed
  // "this changed something".
  const block = play({ kind: "toolStarted", id: "c1", name: "summon" }).blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.cls, undefined);
  assert.equal(block.tool.name, "Summon", "it still gets a readable name");
});

test("the row's scale is the tool's own count, not a line count", () => {
  /*
    `18 lines` is a fact about the box. What decides whether to open a
    row is how much work is in it, and every one of these tools has
    been reporting that in `detail` all along.
  */
  const cases: [name: string, detail: unknown, scale: string][] = [
    ["grep", { matches: 12, files: 3 }, "12 matches"],
    ["grep", { matches: 1, files: 1 }, "1 match"],
    ["diagnostics", { count: 3, errors: 1 }, "3 problems"],
    ["references", { count: 7, files: 4 }, "7 references"],
    ["git_log", { commits: 10 }, "10 commits"],
    ["git_status", { changed: 4 }, "4 files"],
    ["git_show", { files: 1 }, "1 file"],
  ];
  for (const [name, detail, scale] of cases) {
    const block = play(
      { kind: "toolStarted", id: "c1", name },
      {
        kind: "toolFinished",
        id: "c1",
        name,
        headline: "a headline",
        text: "a headline\nand a body",
        detail,
        tokens: 10,
      }
    ).blocks[0];
    if (block.kind !== "tool") throw new Error("expected a tool row");
    assert.equal(block.tool.scale, scale, `${name} scaled wrong`);
  }
});

test("a tool that reports no count has no scale, and the row falls back", () => {
  const block = play(
    { kind: "toolStarted", id: "c1", name: "ask_user" },
    {
      kind: "toolFinished",
      id: "c1",
      name: "ask_user",
      headline: "“go on?” — answered “yes”",
      text: "“go on?” — answered “yes”\nAsked: go on?",
      detail: { question: "go on?", answer: "yes" },
      tokens: 10,
    }
  ).blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.scale, undefined);
});

/* ─── The structured half of a result ─────────────────────────────────────── */

test("a result with no view is drawn as text, exactly as before", () => {
  // The whole reason the views can ship one tool at a time.
  assert.equal(viewOf(null), null);
  assert.equal(viewOf({ path: "src/x.ts", lines: 4 }), null);
  assert.equal(viewOf({ view: "something-from-a-newer-backend" }), null);
});

test("grep's matches come back as matches", () => {
  const view = viewOf({
    view: "matches",
    more: 3,
    hits: [
      { path: "src/a.ts", line: 4, text: "const x = 1" },
      { path: "src/a.ts", line: 9, text: "return x" },
      { path: "src/b.ts", line: 2, text: "import { x }" },
    ],
  });
  assert.equal(view?.kind, "matches");
  if (view?.kind !== "matches") throw new Error("expected matches");
  assert.equal(view.hits.length, 3);
  assert.equal(view.more, 3);
  assert.deepEqual(view.hits[0], { path: "src/a.ts", line: 4, text: "const x = 1" });
});

test("diagnostics come back with a severity the window knows", () => {
  const view = viewOf({
    view: "problems",
    items: [
      { line: 12, severity: "error", message: "cannot find value" },
      { line: 40, severity: "warning", message: "unused import" },
      // A severity from a server nobody has seen: a hint, not a crash.
      { line: 51, severity: "catastrophe", message: "who knows" },
    ],
  });
  if (view?.kind !== "problems") throw new Error("expected problems");
  assert.deepEqual(
    view.items.map((one) => one.severity),
    ["error", "warning", "hint"]
  );
});

test("a command comes back with its exit code", () => {
  const view = viewOf({
    view: "terminal",
    cmd: "npm test",
    status: 1,
    lines: ["ok 1", "not ok 2"],
    more: 40,
  });
  if (view?.kind !== "terminal") throw new Error("expected terminal");
  assert.equal(view.cmd, "npm test");
  assert.equal(view.status, 1);
  assert.equal(view.more, 40);
});

test("a command still running has no exit code rather than a zero", () => {
  // `status: 0` and "not finished" must not be the same value: one is
  // a build that worked and the other is a build that has not.
  const view = viewOf({ view: "terminal", cmd: "bg_1", status: null, lines: [], more: 0 });
  if (view?.kind !== "terminal") throw new Error("expected terminal");
  assert.equal(view.status, null);
});

test("git_status comes back with its two-letter column", () => {
  const view = viewOf({
    view: "files",
    items: [
      { path: "src/a.ts", status: "M " },
      // Two spaces is git's "nothing here", and a blank badge beats
      // two blank cells.
      { path: "src/b.ts", status: "  " },
      { path: "src/c.ts", added: 12, removed: 3 },
    ],
  });
  if (view?.kind !== "files") throw new Error("expected files");
  assert.equal(view.items[0].status, "M");
  assert.equal(view.items[1].status, undefined);
  assert.equal(view.items[2].added, 12);
});

test("git_log comes back as commits, unpushed ones marked", () => {
  const view = viewOf({
    view: "commits",
    items: [
      { sha: "a1b2c3d", date: "2026-11-20", author: "Mostafa", subject: "Fix it", unpushed: true },
      { sha: "e4f5a6b", date: "2026-11-19", author: "Mostafa", subject: "Add it" },
    ],
  });
  if (view?.kind !== "commits") throw new Error("expected commits");
  assert.equal(view.items[0].unpushed, true);
  assert.equal(view.items[1].unpushed, false);
});

test("ls comes back as entries, folders knowing they are folders", () => {
  const view = viewOf({
    view: "tree",
    entries: [
      { name: "src", dir: true, size: "" },
      { name: "Cargo.toml", dir: false, size: "2K" },
    ],
  });
  if (view?.kind !== "tree") throw new Error("expected tree");
  assert.equal(view.entries[0].dir, true);
  assert.equal(view.entries[1].size, "2K");
});

test("a web search comes back as results", () => {
  const view = viewOf({
    view: "results",
    items: [{ title: "Tokio", url: "https://docs.rs/tokio", snippet: "…", published: "2026-01-02" }],
  });
  if (view?.kind !== "results") throw new Error("expected results");
  assert.equal(view.items[0].url, "https://docs.rs/tokio");
});

test("one malformed row loses that row, not the view", () => {
  /*
    `detail` crosses an IPC boundary from a backend that may be a
    different version from this window. A field of the wrong type has
    to mean "skip it" — a reducer that throws takes the whole
    transcript with it, including the rows that were fine.
  */
  const view = viewOf({
    view: "matches",
    hits: [
      { path: "src/a.ts", line: 4, text: "good" },
      { path: "src/b.ts", line: "not a number", text: "bad" },
      null,
      "also not a row",
      { path: "src/c.ts", line: 7, text: "good too" },
    ],
  });
  if (view?.kind !== "matches") throw new Error("expected matches");
  assert.equal(view.hits.length, 2, "the two readable ones survive");
});

test("a view with nothing in it is no view at all", () => {
  // An empty list would draw an empty bordered box, which says less
  // than the headline above it already did.
  assert.equal(viewOf({ view: "matches", hits: [] }), null);
  assert.equal(viewOf({ view: "commits", items: [] }), null);
});

test("a diagnostic carries the file it is about, so it can be clicked", () => {
  // Every problem in one result is in one file — the tool is asked
  // about a file — so the path is on the view, not on each item. It
  // is there at all so a problem has somewhere to go: the row's own
  // target is not reachable from inside the view.
  const view = viewOf({
    view: "problems",
    path: "src/a.ts",
    items: [{ line: 7, severity: "error", message: "cannot find value" }],
  });
  if (view?.kind !== "problems") throw new Error("expected problems");
  assert.equal(view.path, "src/a.ts");
});

test("a diagnostic from a backend that sends no path still draws", () => {
  // Older backend, or a result about the whole project. The view is
  // worth having without the links.
  const view = viewOf({
    view: "problems",
    items: [{ line: 7, severity: "error", message: "nope" }],
  });
  if (view?.kind !== "problems") throw new Error("expected problems");
  assert.equal(view.path, "", "and an empty path draws plain text, not a dead link");
});

test("a file comes back as its lines and the number they start at", () => {
  const view = viewOf({
    view: "file",
    path: "src/main.rs",
    from: 100,
    to: 102,
    total: 500,
    more: 398,
    lines: ["line 100", "line 101", "line 102"],
  });
  if (view?.kind !== "file") throw new Error("expected file");
  assert.equal(view.path, "src/main.rs");
  assert.equal(view.from, 100, "the gutter counts from here, not from 1");
  assert.equal(view.to, 102);
  assert.equal(view.total, 500);
  assert.deepEqual(view.lines, ["line 100", "line 101", "line 102"]);
});

test("a file with no lines falls back to the blob rather than an empty gutter", () => {
  assert.equal(viewOf({ view: "file", path: "src/empty.rs", from: 1, lines: [] }), null);
  assert.equal(viewOf({ view: "file", from: 1, lines: ["x"] }), null, "and with no path");
  assert.equal(viewOf({ view: "file", path: "a.rs", lines: ["x"] }), null, "or no range");
});

test("a page keeps its title and its address apart from its prose", () => {
  const view = viewOf({
    view: "page",
    url: "https://docs.rs/tokio",
    title: "Tokio",
    body: ["First line.", "Second line."],
    total: 412,
    more: 410,
  });
  if (view?.kind !== "page") throw new Error("expected page");
  assert.equal(view.title, "Tokio");
  assert.equal(view.url, "https://docs.rs/tokio");
  assert.deepEqual(view.body, ["First line.", "Second line."]);
  assert.equal(view.more, 410);
});

test("a page with no title is still a page, because the address identifies it", () => {
  const view = viewOf({ view: "page", url: "https://x/docs", body: ["Only this."] });
  if (view?.kind !== "page") throw new Error("expected page");
  assert.equal(view.title, "");
  // The address is the one field it cannot do without.
  assert.equal(viewOf({ view: "page", title: "No URL", body: ["x"] }), null);
});

test("places come back as places, not as matches with no code in them", () => {
  const view = viewOf({
    view: "locations",
    count: 3,
    files: 2,
    more: 0,
    items: [
      { path: "src/a.ts", line: 4, column: 8 },
      { path: "src/a.ts", line: 9, column: 2 },
      { path: "src/b.ts", line: 2, column: 11 },
    ],
  });
  if (view?.kind !== "locations") throw new Error("expected locations");
  assert.equal(view.items.length, 3);
  assert.deepEqual(view.items[0], { path: "src/a.ts", line: 4, column: 8 });
});

test("a location with no column is still a location", () => {
  // A server that answers with a line and nothing finer is answering.
  const view = viewOf({ view: "locations", items: [{ path: "a.ts", line: 7 }] });
  if (view?.kind !== "locations") throw new Error("expected locations");
  assert.equal(view.items[0]?.column, 0);
  assert.equal(viewOf({ view: "locations", items: [] }), null, "but nowhere is no view");
});

test("the sub-agent's answer comes back as prose with its price", () => {
  const view = viewOf({
    view: "task",
    prompt: "Which module owns retries?",
    answer: "`src/net/api.rs:88` ignores the timeout.",
    lines: 1,
    costUsd: 0.0132,
  });
  if (view?.kind !== "task") throw new Error("expected task");
  assert.equal(view.answer, "`src/net/api.rs:88` ignores the timeout.");
  assert.equal(view.prompt, "Which module owns retries?");
  assert.equal(view.costUsd, 0.0132);
});

test("a sub-agent that answered nothing has no view to draw", () => {
  // Without the answer there is nothing here the blob does not have.
  assert.equal(viewOf({ view: "task", prompt: "x", costUsd: 0.01 }), null);
  assert.equal(viewOf({ view: "task", answer: "   ", costUsd: 0.01 }), null);
  // A cost nobody sent is zero, not a reason to lose the answer.
  const view = viewOf({ view: "task", answer: "It is fine." });
  if (view?.kind !== "task") throw new Error("expected task");
  assert.equal(view.costUsd, 0);
});

/* ─── Which rows open themselves ────────────────────────────────────── */

/** A finished row, with whatever the case under test needs on it. */
function finished(extra: Partial<ToolRow> = {}): ToolRow {
  return { tool: "read", name: "Read", target: "src/a.rs", ...extra };
}

test("a diff opens, as it always has", () => {
  assert.equal(shouldOpen(finished({ diff: [{ no: null, sign: "+", text: "x" }] })), true);
});

test("a failed row opens, because its output is the explanation", () => {
  // The row people look at longest, and the reason was one click away
  // in the one state where nobody should have to look for it.
  assert.equal(shouldOpen(finished({ failed: true, output: ["error[E0433]: …"] })), true);
});

test("a refusal stays shut, because its body is the sentence on the row", () => {
  assert.equal(shouldOpen(finished({ refused: true, output: ["Plan mode declined this."] })), false);
});

test("a row opens while it runs, where the thing worth watching is", () => {
  /*
    This used to be `false`, on the argument that a row opening when
    the result lands moves the page under the reader. True, and it
    hid the one thing worth watching: the build's output arriving,
    the file being written. Shut, a thirty-second command was a
    spinner.
  */
  assert.equal(shouldOpen(finished({ running: true })), true);
});

test("a finished call lands shut, whatever it found", () => {
  /*
    Six cases used to ask whether the result was small enough that a
    caret cost more than it saved. Each was right on its own and the
    screen disagreed: a turn of twelve calls came back as four rows
    and eight open boxes.
  */
  const one = { path: "src/a.ts", line: 4, text: "const x = 1" };
  assert.equal(shouldOpen(finished({ output: ["one line"] })), false);
  assert.equal(shouldOpen(finished({ view: { kind: "matches", hits: [one], more: 0 } })), false);
  assert.equal(
    shouldOpen(
      finished({
        view: { kind: "locations", items: [{ path: "a.ts", line: 7, column: 2 }], more: 0 },
      })
    ),
    false
  );
  assert.equal(
    shouldOpen(
      finished({
        view: { kind: "file", path: "a.rs", from: 1, to: 2, total: 2, lines: ["x", "y"] },
      })
    ),
    false,
    "even a whole two-line file"
  );
  assert.equal(
    shouldOpen(finished({ view: { kind: "terminal", cmd: "ls", status: 0, lines: ["a.rs"], more: 0 } })),
    false
  );
  assert.equal(
    shouldOpen(finished({ view: { kind: "page", url: "https://x", title: "X", body: ["a"], more: 0 } })),
    false
  );
  assert.equal(
    shouldOpen(finished({ view: { kind: "task", prompt: "why?", answer: "Because.", costUsd: 0 } })),
    false
  );
  assert.equal(shouldOpen(finished({})), false, "and nothing at all opens nothing");
});

test("an edit stays open after it lands, and a new file with it", () => {
  // The two exceptions to landing shut, and they are the same field:
  // `write` arrives as a diff of nothing against the whole file.
  assert.equal(shouldOpen(finished({ diff: [{ no: 1, sign: "+", text: "x" }] })), true);
  assert.equal(
    shouldOpen(finished({ running: false, diff: [{ no: 1, sign: "-", text: "old" }] })),
    true
  );
});

test("a tool result carries its view onto the row", () => {
  const block = play(
    { kind: "toolStarted", id: "c1", name: "grep" },
    {
      kind: "toolFinished",
      id: "c1",
      name: "grep",
      headline: "`x` — 1 match in 1 file",
      text: "`x` — 1 match in 1 file\nsrc/a.ts\n  4: const x = 1",
      detail: {
        view: "matches",
        matches: 1,
        hits: [{ path: "src/a.ts", line: 4, text: "const x = 1" }],
      },
      tokens: 20,
    }
  ).blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  assert.equal(block.tool.view?.kind, "matches");
  assert.equal(block.tool.output, undefined, "the blob is not drawn as well");
  assert.equal(block.tool.scale, "1 match");
});

test("a unified diff is tinted rather than printed", () => {
  const block = play(
    { kind: "toolStarted", id: "c1", name: "git_diff" },
    {
      kind: "toolFinished",
      id: "c1",
      name: "git_diff",
      headline: "1 file — +1 -1",
      text: "1 file — +1 -1\n…",
      detail: {
        view: "diff",
        diff: [
          "diff --git a/src/x.ts b/src/x.ts",
          "--- a/src/x.ts",
          "+++ b/src/x.ts",
          "@@ -4,3 +4,3 @@",
          " const a = 1;",
          "-const b = 2;",
          "+const b = 3;",
        ].join("\n"),
        files: 1,
      },
      tokens: 30,
    }
  ).blocks[0];
  if (block.kind !== "tool") throw new Error("expected a tool row");
  const diff = block.tool.diff ?? [];
  assert.ok(diff.some((line) => line.sign === "+" && line.text === "const b = 3;"));
  assert.ok(diff.some((line) => line.sign === "-" && line.text === "const b = 2;"));
  // The numbers come off the `@@` header and count the new side.
  assert.equal(diff.find((line) => line.sign === "+")?.no, 5);
});

/* ─── Runs ────────────────────────────────────────────────────────────────── */

/** A finished tool row, for the grouping tests. */
function row(id: number, tool: string, extra: Partial<ToolRow> = {}): Block {
  return {
    id,
    kind: "tool",
    callId: `c${id}`,
    tool: { tool, cls: "read", name: "Read", target: `src/${id}.ts`, ...extra },
  };
}

test("four of the same call in a row become one", () => {
  const grouped = groupRuns([row(1, "read"), row(2, "read"), row(3, "read"), row(4, "read")]);
  assert.equal(grouped.length, 1);
  assert.equal(grouped[0].kind, "run");
  if (grouped[0].kind !== "run") return;
  assert.equal(grouped[0].rows.length, 4);
  assert.equal(grouped[0].tool, "read");
});

test("nothing folds in the turn you are watching", () => {
  /*
    The case that bites: three `Read` rows on screen, the fourth
    lands, and all four become one line — three rows of height gone
    out of the middle of what somebody is reading, with everything
    below jumping up to meet it.

    The turn folds when it ends instead, at the moment the surface
    scrolls to the bottom anyway.
  */
  const four = [row(1, "read"), row(2, "read"), row(3, "read"), row(4, "read")];
  assert.equal(groupRuns(four, true).length, 4, "four rows while it runs");
  assert.ok(groupRuns(four, true).every((item) => item.kind === "block"));
  assert.equal(groupRuns(four).length, 1, "and one line once the turn has ended");
});

test("three are still three, because three is a list somebody can read", () => {
  const grouped = groupRuns([row(1, "read"), row(2, "read"), row(3, "read")]);
  assert.equal(grouped.length, 3);
  assert.ok(grouped.every((one) => one.kind === "block"));
});

test("a different tool breaks the run", () => {
  const grouped = groupRuns([
    row(1, "read"),
    row(2, "read"),
    row(3, "read"),
    row(4, "read"),
    row(5, "grep"),
  ]);
  assert.deepEqual(
    grouped.map((one) => one.kind),
    ["run", "block"]
  );
});

test("a failure is never folded into a run", () => {
  /*
    The whole risk of this feature. Burying the one red row in a run
    of eight greys is worse than the eight greys: it is the row
    somebody is looking for.
  */
  const grouped = groupRuns([
    row(1, "read"),
    row(2, "read"),
    row(3, "read", { failed: true, meta: "read: no such file" }),
    row(4, "read"),
    row(5, "read"),
  ]);
  assert.deepEqual(
    grouped.map((one) => one.kind),
    ["block", "block", "block", "block", "block"],
    "neither side reaches four on its own, and the failure stays visible"
  );
});

test("a refusal and a call still running are not folded either", () => {
  for (const state of [{ refused: true }, { running: true }]) {
    const grouped = groupRuns([
      row(1, "read"),
      row(2, "read"),
      row(3, "read"),
      row(4, "read"),
      row(5, "read", state),
    ]);
    assert.deepEqual(
      grouped.map((one) => one.kind),
      ["run", "block"],
      `a ${Object.keys(state)[0]} row stays out of the run`
    );
  }
});

test("anything that is not a tool row breaks a run", () => {
  const grouped = groupRuns([
    row(1, "read"),
    row(2, "read"),
    { id: 3, kind: "assistant", text: "Found it." },
    row(4, "read"),
    row(5, "read"),
  ]);
  assert.deepEqual(
    grouped.map((one) => one.kind),
    ["block", "block", "block", "block", "block"]
  );
});

test("a run that is too short gives its rows back in order", () => {
  // The rows have to survive the round trip, not just the count.
  const grouped = groupRuns([row(7, "read"), row(8, "read")]);
  assert.deepEqual(
    grouped.map((one) => (one.kind === "block" ? one.block.id : 0)),
    [7, 8]
  );
});

/* ─── The card ────────────────────────────────────────────────────────────── */

test("every tool that can ask has a written question", () => {
  /*
    The fallback shows somebody a registry name — `Run git_commit on
    …?` — which is a leak rather than a sentence. A tool that can
    stop the run must not reach it.
  */
  for (const tool of ASKING_TOOLS) {
    const live = promptFor("c1", tool, { path: "src/x.ts", cmd: "npm test", id: "bg-1" });
    /*
      Two things, and neither is "contains an underscore" — a job id
      legitimately has one, and `edit` is an English word as well as a
      registry name.

      A snake_case registry name reaching the person is a leak, and
      so is the fallback's shape: `Run X on Y?` means nobody wrote a
      sentence for this tool.
    */
    for (const name of Object.keys(TOOL_CLASS).filter((one) => one.includes("_"))) {
      assert.ok(
        !live.prompt.question.includes(name),
        `${tool} asks with a registry name: ${live.prompt.question}`
      );
    }
    // The fallback's exact shape is `Run <written name>…`. "Run this
    // command?" is `bash`'s own sentence and has to survive.
    assert.ok(
      !live.prompt.question.startsWith(`Run ${TOOL_NAME[tool]}`),
      `${tool} fell through to the fallback: ${live.prompt.question}`
    );
    assert.ok(live.prompt.question.endsWith("?"), `${tool} does not ask a question`);
  }
});

test("stopping a job is not asked about as though it were running one", () => {
  // `bash_kill` wore `bash`'s card: a job id under "Bash command",
  // and "Run this command?" about stopping something.
  const live = promptFor("c1", "bash_kill", { id: "bg_1" });
  assert.equal(live.prompt.question, "Stop bg_1?");
  assert.ok(!/Run this command/.test(live.prompt.question));
});

test("an option says what it does rather than being read for it", () => {
  const edit = promptFor("c1", "edit", { path: "src/x.ts", old: "a", new: "b" });
  assert.equal(edit.prompt.options[1].effect, "acceptEdits");
  assert.equal(answerOf(edit, 1).acceptEdits, true);

  const bash = promptFor("c2", "bash", { cmd: "npm test" });
  assert.equal(bash.prompt.options[1].effect, "remember");
  assert.equal(answerOf(bash, 1).remember, "bash:npm test");
  // And yes-once remembers nothing and changes no mode.
  assert.deepEqual(answerOf(bash, 0), { allow: true, remember: undefined, acceptEdits: false });
});

test("rewording a button cannot silently change what it does", () => {
  /*
    The reason the effect is a field. `answerOf` used to run
    `/allow all edits/i` over the label and assume index 1 was the
    one that remembered — both true, and both one copy-edit from
    quietly not being.
  */
  const live = promptFor("c1", "edit", { path: "src/x.ts" });
  const reworded: LivePrompt = {
    ...live,
    prompt: {
      ...live.prompt,
      options: live.prompt.options.map((option, i) =>
        i === 1 ? { ...option, label: "Stop asking me about edits" } : option
      ),
    },
  };
  assert.equal(answerOf(reworded, 1).acceptEdits, true);
});

test("the card wears the icon of the tool it is about", () => {
  assert.equal(promptFor("c1", "edit", { path: "x" }).prompt.tool, "edit");
  assert.equal(promptFor("c2", "bash", { cmd: "ls" }).prompt.tool, "bash");
  assert.equal(promptFor("c3", "git_commit", {}).prompt.tool, "git_commit");
});

/* ─── What Enter means ────────────────────────────────────────────────────── */

/** The state the key is pressed in, with the boring parts filled in. */
function pressed(over: Partial<Parameters<typeof enterMeans>[0]> = {}) {
  return enterMeans({
    completing: false,
    live: null,
    text: "",
    choice: 0,
    ...over,
  });
}

test("Enter with nothing in the way sends", () => {
  assert.deepEqual(pressed({ text: "run the tests" }), { kind: "send" });
});

test("Enter confirms the option the arrows are on, with an empty box", () => {
  const live = promptFor("c1", "bash", { cmd: "npm test" });
  assert.deepEqual(pressed({ live, choice: 0 }), { kind: "confirm", option: 0 });
  assert.deepEqual(pressed({ live, choice: 1 }), { kind: "confirm", option: 1 });
});

test("typing an objection and pressing Enter says no, it does not say yes", () => {
  /*
    The bug this exists for. Both surfaces ran `answer(choice)` the
    moment a card was up, `choice` is 0, and option 0 is `Yes` on
    every approval card — so typing "no, use the staging config" and
    pressing Enter ran the command.
  */
  const live = promptFor("c1", "bash", { cmd: "rm -rf build" });
  assert.equal(live.prompt.options[0]?.label, "Yes", "option 0 is still the yes");
  assert.deepEqual(pressed({ live, text: "no — the staging one" }), {
    kind: "deny",
    option: live.prompt.denyIndex,
  });
});

test("whitespace is not an objection", () => {
  const live = promptFor("c1", "edit", { path: "src/x.ts" });
  assert.deepEqual(pressed({ live, text: "   \n " }), { kind: "confirm", option: 0 });
});

test("a question of the model's own denies to its own last option", () => {
  /*
    One rule for both kinds of card. A question has no "no", so its
    way out is the option the window adds — and a plan's is the "not
    yet" the tool wrote itself.
  */
  const question = questionFrom("c1", "Which database?", ["Postgres", "SQLite"]);
  assert.deepEqual(pressed({ live: question, text: "neither, use the one in docker" }), {
    kind: "deny",
    option: 2,
  });
  assert.equal(question.prompt.options[2]?.label, NONE_OF_THESE);

  const plan = questionFrom("c2", "Go ahead?", [PLAN_GO_AHEAD, PLAN_NOT_YET], ["one", "two"]);
  assert.deepEqual(pressed({ live: plan, text: "not like that" }), { kind: "deny", option: 1 });
});

/* ─── What Escape means ───────────────────────────────────────────────────── */

/** The window's ladder, with the boring parts filled in. */
function escaped(over: Partial<Parameters<typeof escapeMeans>[0]> = {}) {
  return escapeMeans({
    live: false,
    leavesShell: false,
    running: false,
    closes: true,
    ...over,
  });
}

test("the hint says interrupt for the two minutes that matters", () => {
  /*
    The whole reason this is a function rather than the word "close".
    Somebody watching a model edit files for two minutes needs to know
    this key stops it, and a line reading "esc close" while the agent
    is mid-edit says the opposite of the truth.
  */
  assert.equal(escaped({ running: true }), "interrupt");
  assert.equal(escaped(), "close");
});

test("Escape walks the same ladder the key does, closest rung first", () => {
  // A card outranks a running turn, because answering the card is
  // what the turn is waiting on. Both are true at once on every
  // approval, so the order is the whole of the behaviour.
  assert.equal(escaped({ live: true, running: true }), "say no");
  assert.equal(escaped({ leavesShell: true, running: true }), "leave shell");
});

test("a surface that does not own the bottom rung says nothing", () => {
  /*
    The editor column hands Escape up to the editor once there is
    nothing left to take back. A hint reading "esc close" there would
    be the panel taking credit for a key it only lets through.
  */
  assert.equal(escapeMeans({ live: false, leavesShell: false, running: false, closes: false }), null);
  // It still speaks for the rungs it does own.
  assert.equal(
    escapeMeans({ live: false, leavesShell: false, running: true, closes: false }),
    "interrupt"
  );
});

/* ─── The badge on a row a grant allowed ───────────────────────────────────── */

test("a row carries the grant that let it run, when one did", () => {
  // A call nobody was ever asked about and a call allowed by something
  // said twenty minutes ago looked identical — and the second is the
  // one worth knowing about.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "bash", class: "exec" },
    {
      kind: "toolRunning",
      id: "t1",
      name: "bash",
      target: "npm test",
      why: "",
      allowedBy: "bash:npm test",
    }
  );
  const row = state.blocks.find((block) => block.kind === "tool");
  assert.equal(row?.kind === "tool" ? row.tool.allowedBy : undefined, "bash:npm test");
});

test("a row nobody was asked about carries no badge", () => {
  // The common case, and the reason the badge is worth drawing at all:
  // it has to stay rare enough to notice.
  const state = play(
    { kind: "toolStarted", id: "t1", name: "read", class: "read" },
    { kind: "toolRunning", id: "t1", name: "read", target: "src/x.ts", why: "" }
  );
  const row = state.blocks.find((block) => block.kind === "tool");
  assert.equal(row?.kind === "tool" ? row.tool.allowedBy : "set", undefined);
});

test("the badge survives the row being rebuilt after an approval", () => {
  /*
    An approved call has its row taken away while the card stands in
    its place, and `toolRunning` is what re-makes it. A badge that
    only landed on the patch path would be missing from exactly the
    rows that have been through a permission card.
  */
  const state = play({
    kind: "toolRunning",
    id: "t9",
    name: "bash",
    target: "npm test",
    why: "",
    allowedBy: "bash:npm test",
  });
  const row = state.blocks.find((block) => block.kind === "tool");
  assert.equal(row?.kind === "tool" ? row.tool.allowedBy : undefined, "bash:npm test");
});

/* ─── The nine consent types ───────────────────────────────────────────────── */

/** One call of each type, so a test can walk the whole table. */
const ONE_OF_EACH: { type: ConsentType; tool: string; args: Record<string, unknown> }[] = [
  { type: "edit", tool: "edit", args: { path: "src/x.ts", old: "a", new: "b" } },
  { type: "edit", tool: "write", args: { path: "src/new.ts", new: "hello" } },
  { type: "destructive", tool: "delete", args: { path: "src/old.ts", count: 1 } },
  { type: "destructive", tool: "move", args: { from: "a.ts", to: "b.ts" } },
  { type: "command", tool: "bash", args: { cmd: "npm test" } },
  { type: "background", tool: "bash", args: { cmd: "npm run dev", background: true } },
  { type: "job", tool: "bash_kill", args: { id: "job-1" } },
  { type: "network", tool: "search_web", args: { query: "rust async" } },
  { type: "network", tool: "fetch_url", args: { url: "https://docs.rs/tokio" } },
  { type: "history", tool: "git_commit", args: { message: "fix the timeout", branch: "main" } },
  { type: "question", tool: "ask_user", args: { question: "Which database?" } },
  { type: "plan", tool: "plan", args: { steps: ["one", "two"] } },
];

test("every consent type is the one the table says it is", () => {
  for (const { type, tool, args } of ONE_OF_EACH) {
    assert.equal(consentFor(tool, args), type, `${tool} is ${type}`);
  }
  // The same tool, two types, decided by the call rather than the name.
  assert.equal(consentFor("bash", { cmd: "npm test" }), "command");
  assert.equal(consentFor("bash", { cmd: "npm run dev", background: true }), "background");
});

test("every type has a written sentence — none reaches the registry name", () => {
  /*
    `questionFor`'s fallback shows somebody a tool's registry name,
    which is the window leaking its own wiring into a question about
    their files. Every asking tool must have a sentence of its own.
  */
  for (const { tool, args } of ONE_OF_EACH) {
    const { prompt } = promptFor("c1", tool, args);
    assert.ok(prompt.question.length > 0, `${tool} has a question`);
    assert.ok(
      !prompt.question.includes("_"),
      `${tool} asks "${prompt.question}", which carries a registry name`
    );
    assert.ok(!/^Run \w+ on/.test(prompt.question), `${tool} reached the fallback`);
  }
  for (const tool of ASKING_TOOLS) {
    const { prompt } = promptFor("c1", tool, { path: "x.ts", cmd: "ls", url: "https://x.dev" });
    assert.ok(!prompt.question.includes("_"), `${tool} leaks its registry name`);
  }
});

test("nothing irreversible offers to stop asking", () => {
  // Deleting and committing are each one decision, every time. This
  // was `don't ask again for Git commit` — a session-long blanket
  // grant on the one write other people read.
  for (const { type, tool, args } of ONE_OF_EACH) {
    if (!NEVER_REMEMBERED.includes(type)) continue;
    const live = promptFor("c1", tool, args);
    assert.equal(live.rememberKey, null, `${tool} has nothing to remember`);
    assert.ok(
      !live.prompt.options.some((option) => option.effect === "remember"),
      `${tool} must not offer to stop asking`
    );
  }
});

test("a destructive call is not drawn as an edit", () => {
  // `delete` shared the `edit` card, so trashing a file looked exactly
  // like inserting three lines — down to the option offering to allow
  // every edit for the session.
  const { prompt } = promptFor("c1", "delete", { path: "src/old.ts", count: 1, bytes: 2048 });
  assert.ok(!prompt.options.some((o) => o.effect === "acceptEdits"));
  assert.equal(prompt.options.length, 2);
  assert.equal(prompt.facts, "1 file · 2 KB");
  assert.match(prompt.question, /trash/);
});

test("a command's remember key is shown exactly as it will be stored", () => {
  // The label promises a scope; the backend stores a key. If the two
  // disagree the person has granted something they were not shown.
  const live = promptFor("c1", "bash", { cmd: "npm run tauri build" });
  assert.equal(live.rememberKey, "bash:npm run tauri");
  const remember = live.prompt.options.find((o) => o.effect === "remember");
  assert.equal(remember?.label, "Yes, and don't ask again for npm run tauri");
});

test("a network call is remembered by host, not by tool", () => {
  // `fetch_url` as a key is "may reach the whole internet", which is
  // not what approving one request to one docs site means.
  const live = promptFor("c1", "fetch_url", { url: "https://docs.rs/tokio/latest" });
  assert.equal(live.rememberKey, "fetch_url:docs.rs");
  assert.match(
    live.prompt.options.find((o) => o.effect === "remember")?.label ?? "",
    /docs\.rs/
  );
});

test("a background command says it outlives the turn", () => {
  const { prompt } = promptFor("c1", "bash", { cmd: "npm run dev", background: true });
  assert.match(prompt.facts ?? "", /keeps running after the turn/);
  assert.match(prompt.question, /background/);
});

test("stopping a job names what it is stopping, not just its id", () => {
  const live = promptFor(
    "c1",
    "bash_kill",
    { id: "job-1" },
    { jobs: [{ id: "job-1", command: "npm run dev", ms: 95_000 }] }
  );
  assert.equal(live.prompt.command, "npm run dev");
  assert.match(live.prompt.facts ?? "", /running for/);
  assert.match(live.prompt.question, /npm run dev/);

  // And still works when the window has not heard of the job.
  const bare = promptFor("c1", "bash_kill", { id: "job-9" });
  assert.equal(bare.prompt.subtitle, "job-9");
});

/* ─── Flags ────────────────────────────────────────────────────────────────── */

test("a flagged call turns the card red and selects No", () => {
  const live = promptFor("c1", "bash", { cmd: "sudo rm -rf /" });
  assert.ok((live.prompt.flags?.length ?? 0) > 0);
  assert.equal(
    live.prompt.defaultOption,
    live.prompt.denyIndex,
    "the one card where a keystroke made without reading must not be consent"
  );
});

test("a flagged call never offers to stop asking", () => {
  // A grant is keyed on the command without its flags, so remembering
  // a flagged command would quietly cover the unflagged one.
  const live = promptFor("c1", "bash", { cmd: "rm -rf build" });
  assert.equal(live.rememberKey, null);
  assert.ok(!live.prompt.options.some((o) => o.effect === "remember"));
});

test("an ordinary call is not flagged and still starts on Yes", () => {
  const live = promptFor("c1", "bash", { cmd: "npm test" });
  assert.equal(live.prompt.flags, undefined);
  assert.equal(live.prompt.defaultOption, 0);
  assert.equal(live.rememberKey, "bash:npm test");
});

test("a completion list wins over everything, because it is the innermost thing", () => {
  const live = promptFor("c1", "bash", { cmd: "npm test" });
  assert.deepEqual(pressed({ completing: true, live, text: "@src/x" }), { kind: "complete" });
});

/* ─── A turn, and what it cost ──────────────────────────────────────── */

/** The turn being worked on: the last one, which is the only open one. */
function openTurn(state: SessionState): Extract<Block, { kind: "turn" }> {
  for (let i = state.blocks.length - 1; i >= 0; i--) {
    const block = state.blocks[i];
    if (block?.kind === "turn") return block;
  }
  throw new Error("no turn in this transcript");
}

/** A whole tool call, from the row appearing to the result landing. */
function call(id: string, name: string, target: string): TurnEvent[] {
  return [
    { kind: "toolStarted", id, name },
    { kind: "toolRunning", id, name, target, why: "" },
    { kind: "toolFinished", id, name, text: "done", detail: null, tokens: 0 },
  ];
}

test("every message starts a turn, shown or not", () => {
  let state = pushUser(emptySession(), "first");
  state = applyEvent(state, { kind: "text", text: "Working." });
  state = pushUser(state, "second");
  const turns = state.blocks.filter((block) => block.kind === "turn");
  assert.equal(turns.length, 2);

  // A `/command` sends a message the transcript does not quote. It is
  // still a turn: the work under it has to belong to something.
  const quiet = pushUser(state, "/compact", [], false);
  assert.equal(quiet.blocks.filter((block) => block.kind === "turn").length, 3);
  assert.equal(openTurn(quiet).text, "", "nothing of the person's to quote");
});

test("a turn shows what the whole message cost, not its last round trip", () => {
  // `TurnEvent::Turn` is sent once per call to the model, so a turn
  // with tool steps in it sends several. Taking the last would report
  // the final round trip as the price of the whole turn — and the
  // final round trip is usually the shortest, so the figure would go
  // *down* as the work went on.
  let state = pushUser(emptySession(), "do it");
  let running = 0;
  for (const costUsd of [0.001, 0.002, 0.004]) {
    running += costUsd;
    state = applyEvent(state, {
      kind: "turn",
      input: 1000,
      cached: 0,
      output: 20,
      costUsd,
      message: { input: 1000, cached: 0, output: 20, costUsd: running },
      spent: running,
      hitRate: 0,
      estimated: false,
      contextPercent: 1,
    });
  }
  assert.ok(Math.abs(openTurn(state).costUsd - 0.007) < 1e-9);
  assert.ok(Math.abs(state.spent - 0.007) < 1e-9, "and the session total still agrees");
});

test("a second message starts the cost over without losing the first turn's", () => {
  let state = pushUser(emptySession(), "one");
  state = applyEvent(state, {
    kind: "turn",
    input: 10,
    cached: 0,
    output: 1,
    costUsd: 0.005,
    message: { input: 10, cached: 0, output: 1, costUsd: 0.005 },
    spent: 0.005,
    hitRate: 0,
    estimated: false,
    contextPercent: 1,
  });
  state = pushUser(state, "two");
  const turns = state.blocks.filter((block) => block.kind === "turn");
  assert.equal(turns[0]?.kind === "turn" ? turns[0].costUsd : -1, 0.005);
  assert.equal(openTurn(state).costUsd, 0, "the new turn has spent nothing yet");
});

test("steps are counted and files are listed once each", () => {
  let state = pushUser(emptySession(), "fix it");
  const events = [
    ...call("c1", "read", "src/main.rs"),
    ...call("c2", "edit", "src/main.rs"),
    ...call("c3", "edit", "src/main.rs"),
    ...call("c4", "write", "src/new.rs"),
    ...call("c5", "bash", "cargo test"),
  ];
  state = events.reduce((now, event) => applyEvent(now, event), state);

  const turn = openTurn(state);
  assert.equal(turn.steps, 5, "every call is a step, reading included");
  assert.deepEqual(turn.files, ["src/main.rs", "src/new.rs"], "edited twice is one file");
});

test("a shell command is not counted as a file, and neither is a commit", () => {
  // `bash` can write anything and says nothing about what; `git_commit`
  // writes a great deal and none of it is a path anybody can open.
  assert.equal(changedFile("bash", "rm -rf build"), null);
  assert.equal(changedFile("git_commit", "Add the thing"), null);
  assert.equal(changedFile("edit", "src/main.rs"), "src/main.rs");
  assert.equal(changedFile("edit", "   "), null, "a row with no target names no file");
});

test("a failed edit changes no file and is not counted as one", () => {
  let state = pushUser(emptySession(), "fix it");
  state = [
    { kind: "toolStarted", id: "c1", name: "edit" } as TurnEvent,
    { kind: "toolRunning", id: "c1", name: "edit", target: "src/main.rs", why: "" } as TurnEvent,
    { kind: "toolFailed", id: "c1", error: "no such file" } as TurnEvent,
  ].reduce((now, event) => applyEvent(now, event), state);

  const turn = openTurn(state);
  assert.equal(turn.steps, 1, "it was still a step");
  assert.deepEqual(turn.files, [], "but nothing was changed");
});

test("the end line appears once, and only when the model stopped on its own", () => {
  const ended = (reason: string) => {
    let state = pushUser(emptySession(), "do it");
    state = [...call("c1", "edit", "src/a.rs")].reduce(
      (now, event) => applyEvent(now, event),
      state
    );
    return openTurn(applyEvent(state, { kind: "finished", reason }));
  };

  const done = ended("stop");
  assert.equal(done.ended, "stop");
  assert.ok(turnEnd(done)?.startsWith("done"));
  assert.match(turnEnd(done) ?? "", /1 file changed/);

  // Cut off rather than finished. Each of these already draws its own
  // notice, and `done` under it would be the window contradicting
  // itself one line later.
  assert.equal(turnEnd(ended("budget")), null);
  assert.equal(turnEnd(ended("step_limit")), null);
  assert.equal(turnEnd(ended("length")), null, "a reason nobody has invented yet");
});

test("an interrupted turn is closed but not called done", () => {
  let state = pushUser(emptySession(), "do it");
  state = applyEvent(state, { kind: "failed", error: "Interrupted" });
  const turn = openTurn(state);
  assert.equal(turn.ended, "other");
  assert.ok(turn.endedAt !== undefined, "it is over, and says when");
  assert.equal(turnEnd(turn), null);
});

test("a resumed turn says what was stored and nothing it cannot know", () => {
  const state = resumeSession(
    [
      { role: "user", content: "rename it", calls: [], answers: null },
      {
        role: "assistant",
        content: "",
        calls: [
          { id: "c1", name: "read", arguments: { path: "src/a.rs" } },
          { id: "c2", name: "edit", arguments: { path: "src/a.rs" } },
        ],
        answers: null,
      },
      { role: "assistant", content: "Renamed.", calls: [], answers: null },
    ],
    0.42
  );

  const turn = openTurn(state);
  assert.equal(turn.steps, 2);
  assert.deepEqual(turn.files, ["src/a.rs"]);
  assert.equal(turn.startedAt, 0, "the timing was never stored");
  assert.equal(turnEnd(turn), null, "and a turn with no stored ending claims none");
});

/* ─── Folding a turn away ─────────────────────────────────────────── */

test("a turn's group holds its own work and none of the next turn's", () => {
  let state = pushUser(emptySession(), "first");
  state = applyEvent(state, { kind: "text", text: "Reading." });
  state = [...call("c1", "read", "a.rs")].reduce((now, e) => applyEvent(now, e), state);
  state = applyEvent(state, { kind: "finished", reason: "stop" });

  state = pushUser(state, "second");
  state = [...call("c2", "edit", "b.rs")].reduce((now, e) => applyEvent(now, e), state);
  state = applyEvent(state, { kind: "text", text: "Done." });

  const groups = groupTurns(state.blocks);
  assert.equal(groups.length, 2);
  assert.equal(groups[0]?.head?.text, "first");
  assert.equal(groups[1]?.head?.text, "second");

  // Folding the first hides everything it did, and nothing after it.
  const first = groups[0]?.body ?? [];
  assert.deepEqual(first.map((block) => block.kind), ["assistant", "tool"]);
  assert.deepEqual(
    (groups[1]?.body ?? []).map((block) => block.kind),
    ["tool", "assistant"]
  );
  assert.equal(
    first.length + (groups[1]?.body.length ?? 0) + 2,
    state.blocks.length,
    "every block is in exactly one group"
  );
});

test("whatever came before the first message belongs to no turn", () => {
  // A notice about the model, a conversation that opens with the
  // agent: real transcripts put rows on screen before anybody has
  // asked anything. Attaching them to the first turn would fold them
  // out of sight along with it.
  let state = play({ kind: "text", text: "Picking up where we left off." });
  state = pushUser(state, "carry on");

  const groups = groupTurns(state.blocks);
  assert.equal(groups[0]?.head, null);
  assert.equal(groups[0]?.body.length, 1);
  assert.equal(groups[1]?.head?.text, "carry on");
});

test("an empty transcript has no groups at all", () => {
  assert.deepEqual(groupTurns([]), []);
});

test("a folded turn says how much it is hiding", () => {
  let state = pushUser(emptySession(), "fix it");
  state = [...call("c1", "edit", "a.rs"), ...call("c2", "edit", "b.rs")].reduce(
    (now, e) => applyEvent(now, e),
    state
  );
  state = applyEvent(state, {
    kind: "turn",
    input: 10,
    cached: 0,
    output: 1,
    costUsd: 0.02,
    message: { input: 10, cached: 0, output: 1, costUsd: 0.02 },
    spent: 0.02,
    hitRate: 0,
    estimated: false,
    contextPercent: 1,
  });

  const turn = openTurn(state);
  assert.equal(turnSummary(turn, false), "2 steps · 2 files · $0.02");
  // While it runs, the counts are still moving and only the steps are
  // worth printing.
  assert.equal(turnSummary(turn, true), "2 steps");
});

process.exit(failures ? 1 : 0);
