/**
 * The spinner's vocabulary.
 *
 * Worth testing for one reason that is not taste: these sit in a
 * fixed-width line beside a clock, and the invariants below are what
 * keep the elapsed time from jumping sideways every three seconds.
 */

import assert from "node:assert/strict";
import { nextVerb, VERB_MS, WORKING_VERBS } from "./figycode-verbs";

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

console.log("figycode-verbs");

test("every verb is one capitalised word", () => {
  // A two-word verb moves the clock beside it every time it comes up.
  for (const verb of WORKING_VERBS) {
    assert.match(verb, /^[A-Z][a-z-]+$/, `${verb} is not one capitalised word`);
  }
});

test("every verb is a gerund, so the line reads the same way each time", () => {
  for (const verb of WORKING_VERBS) {
    assert.ok(verb.endsWith("ing"), `${verb} does not read as something in progress`);
  }
});

test("none of them claims progress", () => {
  /*
    A spinner cannot know how far along it is, and the one kind of
    lie nobody forgives is the one that says "almost".
  */
  for (const verb of WORKING_VERBS) {
    assert.doesNotMatch(verb, /almost|finish|complet|nearly/i, `${verb} promises an ending`);
  }
});

test("there are no duplicates", () => {
  assert.equal(new Set(WORKING_VERBS).size, WORKING_VERBS.length);
});

test("there are enough of them to not repeat inside a long turn", () => {
  // A two-minute turn is about forty verbs at this interval.
  assert.ok(WORKING_VERBS.length >= 40, `only ${WORKING_VERBS.length} verbs`);
});

test("the next verb is never the one already on screen", () => {
  // Two of the same in a row reads as a stuck label, which is the
  // impression the whole thing exists to avoid.
  for (const verb of WORKING_VERBS) {
    for (let i = 0; i < 50; i++) {
      assert.notEqual(nextVerb(verb), verb);
    }
  }
});

test("with nothing on screen yet it still picks one", () => {
  assert.ok(WORKING_VERBS.includes(nextVerb()));
});

test("a verb stays up long enough to read and not long enough to look stuck", () => {
  assert.ok(VERB_MS >= 2000, "under two seconds is a strobe");
  assert.ok(VERB_MS <= 4500, "much over four and it stops looking alive");
});

process.exit(failures ? 1 : 0);
