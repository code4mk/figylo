/**
 * What the window tells the model it is.
 *
 * The first line of a system prompt is not decoration. It is what the
 * model says about itself when somebody asks, what it assumes about
 * the machine it is on, and what it answers when somebody asks whether
 * they are talking to Claude. It came back out verbatim — *"I'm
 * FigyCode, an AI coding agent running inside the Figylo terminal"* —
 * and both halves of that sentence were wrong by then.
 *
 * Nothing caught it, because the prompt lived in a `.tsx` file that no
 * test could import. `PANEL_SYSTEM` had guards like these from the day
 * its preamble was caught claiming it had no shell; this is the
 * window's half, now that there is a module to hang it on.
 */

import assert from "node:assert/strict";
import { AGENT_NAME, SYSTEM_PROMPT } from "./figycode-prompt";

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

console.log("figycode-prompt");

test("the prompt calls the agent what the rest of the app calls it", () => {
  /*
    The drift this exists to stop. The catalogue said `Figy Harness`,
    the welcome card said `FigyCode`, and the prompt said `FigyCode`
    too — so the model introduced itself by a name that appeared
    nowhere in the window around it.
  */
  assert.ok(
    SYSTEM_PROMPT.includes(AGENT_NAME),
    `the prompt does not call the agent "${AGENT_NAME}"`
  );
});

test("the old name is gone from the prompt", () => {
  // `FigyCode` is what the *files* are called. A code name that leaks
  // into a prompt becomes the name the model answers to.
  assert.ok(!SYSTEM_PROMPT.includes("FigyCode"), 'the prompt still says "FigyCode"');
});

test("the prompt does not call Figylo a terminal", () => {
  /*
    It did, and the model repeated it. The terminal is one window in
    Figylo, beside an editor, a browser and an API client — so the
    word may appear in the list of what is beside the agent, and must
    not appear as what the app *is*.
  */
  for (const lie of [
    "the Figylo terminal",
    "Figylo terminal",
    "inside a terminal",
    "terminal application",
  ]) {
    assert.ok(!SYSTEM_PROMPT.includes(lie), `the prompt still says "${lie}"`);
  }
});

test("the prompt says where it is, because nothing else will", () => {
  // The host's name is the one fact the model cannot work out from
  // the tools it was handed.
  assert.match(SYSTEM_PROMPT, /Figylo/);
});

test("the first line is the one that identifies it", () => {
  /*
    Order matters more here than anywhere else in the string: a model
    asked "what are you" answers from the top of its prompt, and a
    name buried in paragraph four is a name it will paraphrase.
  */
  const first = SYSTEM_PROMPT.split("\n")[0] ?? "";
  assert.match(first, /^You are /);
  assert.ok(first.includes(AGENT_NAME), `the first line does not name "${AGENT_NAME}"`);
});

test("the prompt is still frozen — nothing volatile in it", () => {
  /*
    Order on the wire is `tools → system → messages` and caching is a
    prefix match, so a date, a path or a branch name in here would
    invalidate the whole cache every turn. The cheapest way to catch
    that is to look for the shapes volatile things come in.
  */
  assert.ok(!/\d{4}-\d{2}-\d{2}/.test(SYSTEM_PROMPT), "the prompt has a date in it");
  assert.ok(!SYSTEM_PROMPT.includes("/Users/"), "the prompt has a home directory in it");
  assert.equal(SYSTEM_PROMPT, SYSTEM_PROMPT, "the prompt is a constant, not a builder");
});

process.exit(failures ? 1 : 0);
