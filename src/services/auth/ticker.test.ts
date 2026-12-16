/**
 * When the window asks for codes again.
 *
 * All of it is arithmetic about time, which is the part that goes wrong at a
 * boundary nobody is watching: the moment a code rolls over, a laptop coming
 * back from sleep, a clock set backwards by an hour.
 */

import assert from "node:assert/strict";
import {
  MAX_WAIT_MS,
  ROLLOVER_GRACE_MS,
  URGENT_MS,
  fraction,
  nextRollover,
  remaining,
  revealed,
  urgent,
  waitFor,
} from "./ticker";
import type { AuthCode } from "../../types/auth";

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

function code(expiresAt: number | null): AuthCode {
  return { id: "a", code: "123456", next: "654321", expiresAt };
}

console.log("auth/ticker");

test("the next rollover is the soonest card's, not the first", () => {
  assert.equal(nextRollover([code(90_000), code(60_000), code(120_000)]), 60_000);
});

test("counter-based entries are skipped: no clock moves them", () => {
  assert.equal(nextRollover([code(null), code(60_000)]), 60_000);
  assert.equal(nextRollover([code(null)]), null);
  assert.equal(nextRollover([]), null);
});

test("the wait runs to just past the boundary", () => {
  assert.equal(waitFor([code(60_000)], 45_000), 15_000 + ROLLOVER_GRACE_MS);
  assert.equal(
    waitFor([code(90_000), code(60_000)], 40_000),
    20_000 + ROLLOVER_GRACE_MS
  );
});

/*
  The bug the floor exists to stop. An expiry already in the past gives a
  negative delay; `setTimeout` treats that as zero, and the window asks for
  codes as fast as the IPC will carry it for as long as it stays behind —
  which is every time a laptop wakes up.
*/
test("a code already expired does not start a request storm", () => {
  assert.equal(waitFor([code(60_000)], 60_000), ROLLOVER_GRACE_MS);
  assert.equal(waitFor([code(60_000)], 120_000), ROLLOVER_GRACE_MS);
  assert.equal(waitFor([code(1_000)], Date.now()), ROLLOVER_GRACE_MS);
});

test("nothing waits longer than the ceiling", () => {
  assert.equal(waitFor([code(9_999_999)], 0), MAX_WAIT_MS);
  assert.equal(waitFor([], 0), MAX_WAIT_MS);
  assert.equal(waitFor([code(null)], 0), MAX_WAIT_MS);
});

test("the ring counts down within its period", () => {
  assert.equal(remaining(code(60_000), 30, 48_000), 12_000);
  assert.equal(fraction(code(60_000), 30, 45_000), 0.5);
});

/* A clock jump must empty the ring or fill it, never run it off its track. */
test("the ring is clamped at both ends", () => {
  assert.equal(remaining(code(60_000), 30, 61_000), 0);
  assert.equal(remaining(code(60_000), 30, 0), 30_000);
  assert.equal(fraction(code(60_000), 30, 60_000), 0);
});

test("an entry with no clock behind it has no ring", () => {
  assert.equal(remaining(code(null), 30, 1_000), 0);
  assert.equal(remaining(undefined, 30, 1_000), 0);
  assert.equal(urgent(code(null), 30, 0), false);
});

test("a period of zero does not divide by itself", () => {
  assert.equal(fraction(code(60_000), 0, 0), 0);
});

test("the last few seconds are urgent, and the rest are not", () => {
  assert.equal(urgent(code(60_000), 30, 60_000 - URGENT_MS + 1), true);
  assert.equal(urgent(code(60_000), 30, 50_000), false);
});

test("a reveal hides itself once its seconds are up", () => {
  const at = 1_000_000;
  assert.equal(revealed(at, at, 10), true);
  assert.equal(revealed(at, at + 9_999, 10), true);
  assert.equal(revealed(at, at + 10_000, 10), false, "exactly up is up");
  assert.equal(revealed(at, at + 60_000, 10), false);
});

test("nothing was revealed, so nothing is showing", () => {
  assert.equal(revealed(undefined, 1_000_000, 10), false);
});

test("zero seconds means the auto-hide is off, not that it hides at once", () => {
  const at = 1_000_000;
  assert.equal(revealed(at, at, 0), true);
  assert.equal(revealed(at, at + 86_400_000, 0), true);
});

test("a clock set backwards mid-reveal hides rather than sticks", () => {
  // Otherwise the code stays on screen until the clock catches up — which
  // after a timezone fix is an hour of a secret nobody is watching.
  const at = 1_000_000;
  assert.equal(revealed(at, at - 3_600_000, 10), false);
});

if (failures > 0) {
  console.error(`${failures} failed`);
  process.exit(1);
}
