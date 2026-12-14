/**
 * The bench: which projects the harness has open at once.
 *
 * What a bug here costs is a conversation. A slot handed out twice puts
 * two projects on one event stream; a slot reused after a close gives a
 * new conversation the backend session the old one left behind; an
 * active slot that is not on the bench draws a window with nothing in
 * it. All of that is arithmetic over a list, which is why it is here
 * rather than in the component.
 */

import assert from "node:assert/strict";
import {
  canOpen,
  closeAt,
  EMPTY_BENCH,
  laneOf,
  MAX_LANES,
  openOn,
  show,
  slotOf,
  type Bench,
} from "./figycode-lanes";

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

console.log("figycode-lanes");

/** A bench with these folders open, as if they had been opened in order. */
const bench = (...roots: string[]): Bench =>
  roots.reduce((made, root) => openOn(made, root), EMPTY_BENCH);

test("opening a folder puts it on the bench and shows it", () => {
  const one = openOn(EMPTY_BENCH, "/code/fig");
  assert.deepEqual(one.lanes, [{ slot: 1, root: "/code/fig" }]);
  assert.equal(one.active, 1);
});

test("a folder opened twice is one project, brought forward", () => {
  const two = bench("/code/fig", "/work/api");
  const again = openOn(two, "/code/fig");
  assert.equal(again.lanes.length, 2, "nothing was added");
  assert.equal(again.active, 1, "and it is the one on screen");
});

test("a trailing slash is the same folder", () => {
  const again = openOn(bench("/code/fig"), "/code/fig/");
  assert.equal(again.lanes.length, 1);
  assert.equal(again.active, 1);
});

test("two projects get two slots, and so two event streams", () => {
  const two = bench("/code/fig", "/work/api");
  assert.deepEqual(two.lanes.map((lane) => lane.slot), [1, 2]);
  assert.notEqual(laneOf(1), laneOf(2));
  assert.equal(laneOf(2), "window/2");
});

test("a closed slot is never handed out again", () => {
  // The backend still has that conversation filed under `window/2`, so a
  // second project opened into the slot would inherit its history.
  const left = closeAt(bench("/code/fig", "/work/api"), 2);
  assert.equal(openOn(left, "/work/api").active, 3);
});

test("and not after a restart either", () => {
  const left = closeAt(bench("/a", "/b", "/c"), 3);
  // What `loadBench` reads back is this object; the counter is in it.
  const reloaded: Bench = JSON.parse(JSON.stringify(left));
  assert.equal(openOn(reloaded, "/c").active, 4);
});

test("the bench has a ceiling, and says so rather than dropping one", () => {
  let full = EMPTY_BENCH;
  for (let i = 0; i < MAX_LANES; i++) full = openOn(full, `/code/p${i}`);
  assert.equal(canOpen(full, "/code/one-more"), false);
  assert.equal(openOn(full, "/code/one-more").lanes.length, MAX_LANES, "nothing was quietly closed");
  assert.equal(canOpen(full, "/code/p0"), true, "something already open is always reachable");
});

test("closing the project you are in leaves you next to where you were", () => {
  const three = show(bench("/a", "/b", "/c"), 2);
  assert.equal(closeAt(three, 2).active, 3, "the one after it");
  assert.equal(closeAt(show(three, 3), 3).active, 2, "or the one before, at the end");
  assert.equal(closeAt(bench("/a"), 1).active, null, "and nowhere when it was the last");
});

test("closing one you are not in leaves you where you are", () => {
  const three = show(bench("/a", "/b", "/c"), 3);
  assert.equal(closeAt(three, 1).active, 3);
});

test("where a folder is open, for the picker's tick", () => {
  const two = bench("/code/fig", "/work/api");
  assert.equal(slotOf(two, "/work/api"), 2);
  assert.equal(slotOf(two, "/work/other"), null);
});

if (failures > 0) process.exit(1);
