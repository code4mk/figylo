/**
 * Preferences read back from somewhere that can hold anything.
 *
 * `localStorage` survives upgrades, hand edits in a devtools console and
 * builds that stored a different shape. What matters is that none of those
 * produce a timer that never fires or one that fires immediately, forever.
 */

import assert from "node:assert/strict";
import { DEFAULTS, MAX_SECONDS, seconds } from "./preferences";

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

console.log("auth/preferences");

test("nothing stored means the default", () => {
  assert.equal(seconds(null, DEFAULTS.revealSeconds), 10);
  assert.equal(seconds(null, DEFAULTS.clipboardSeconds), 20);
});

test("a stored number comes back", () => {
  assert.equal(seconds("45", 20), 45);
  assert.equal(seconds("0", 20), 0, "zero is a choice: never clear it");
});

test("junk falls back rather than becoming NaN", () => {
  // A NaN delay is a `setTimeout` that fires at once — a window that clears
  // the clipboard the instant anything is copied, forever.
  for (const junk of ["", "soon", "20s", "null", "undefined", "{}"]) {
    assert.equal(seconds(junk, 20), 20, `for ${JSON.stringify(junk)}`);
  }
});

test("a negative timeout is clamped to zero, not left negative", () => {
  assert.equal(seconds("-5", 20), 0);
  assert.equal(seconds("-999999", 20), 0);
});

test("an absurd timeout is capped", () => {
  assert.equal(seconds("99999", 20), MAX_SECONDS);
  assert.equal(seconds("Infinity", 20), 20, "not finite, so not a number at all");
});

test("a fraction is rounded: timers are given whole milliseconds", () => {
  assert.equal(seconds("10.4", 20), 10);
  assert.equal(seconds("10.6", 20), 11);
});

test("the defaults are the ones the window was designed around", () => {
  assert.equal(DEFAULTS.alwaysReveal, false, "codes start covered");
  assert.equal(DEFAULTS.driftAllowed, false, "nothing calls out uninvited");
  assert.equal(DEFAULTS.backupWaved, false);
});

if (failures > 0) {
  console.error(`${failures} failed`);
  process.exit(1);
}
