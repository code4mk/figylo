/**
 * Finding text in the rendered preview.
 *
 * The DOM half — walking text nodes, building ranges, handing them to
 * the highlight registry — is not testable here. What is, and what is
 * easy to get subtly wrong, is the arithmetic: overlapping matches, a
 * query of nothing, and the wrap at either end.
 */

import assert from "node:assert/strict";
import { countLabel, matchSpans, step } from "./markdown-find";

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

console.log("markdown-find");

test("it finds every occurrence", () => {
  assert.deepEqual(matchSpans("the cat sat on the mat", "the"), [
    { start: 0, end: 3 },
    { start: 15, end: 18 },
  ]);
});

test("case does not matter, in either direction", () => {
  assert.equal(matchSpans("The Cat", "cat").length, 1);
  assert.equal(matchSpans("the cat", "CAT").length, 1);
});

test("matches do not overlap", () => {
  // `aa` in `aaa` is one match and then the rest, which is what every
  // find box does and what pressing *next* expects.
  assert.deepEqual(matchSpans("aaa", "aa"), [{ start: 0, end: 2 }]);
  assert.equal(matchSpans("aaaa", "aa").length, 2);
});

test("an empty query lights nothing up", () => {
  assert.deepEqual(matchSpans("anything at all", ""), []);
  assert.deepEqual(matchSpans("anything at all", "   "), []);
});

test("a query that is not there is not there", () => {
  assert.deepEqual(matchSpans("the cat", "dog"), []);
});

test("next and previous wrap, because scrolling back by hand is not a feature", () => {
  assert.equal(step(0, 3, 1), 1);
  assert.equal(step(2, 3, 1), 0, "forwards off the end comes back to the first");
  assert.equal(step(0, 3, -1), 2, "backwards off the start goes to the last");
});

test("stepping with nothing found stays nowhere", () => {
  assert.equal(step(-1, 0, 1), -1);
  assert.equal(step(5, 0, -1), -1);
});

test("the first step lands on whichever end it came from", () => {
  assert.equal(step(-1, 4, 1), 0);
  assert.equal(step(-1, 4, -1), 3);
});

test("the count reads the way somebody would say it", () => {
  assert.equal(countLabel(0, 12), "1 of 12");
  assert.equal(countLabel(11, 12), "12 of 12");
  assert.equal(countLabel(-1, 0), "no matches");
});

process.exit(failures ? 1 : 0);
