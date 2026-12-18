/**
 * The edit a reload from disk turns into.
 *
 * The property that matters is dull to state and easy to break: applying the
 * edit to the old text must give exactly the new text, whatever the two are.
 * Everything else here — how little of the document it touches — is what keeps
 * the reader where they were, and is only worth having if the first part holds.
 */

import assert from "node:assert/strict";
import { reloadEdit } from "./editorReload";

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

console.log("editorReload");

/** Applies what `reloadEdit` answered, the way CodeMirror would. */
function apply(current: string, edit: ReturnType<typeof reloadEdit>): string {
  if (!edit) return current;
  return current.slice(0, edit.from) + edit.insert + current.slice(edit.to);
}

function roundTrip(name: string, current: string, next: string) {
  test(name, () => {
    assert.equal(apply(current, reloadEdit(current, next)), next);
  });
}

test("identical text is no edit at all", () => {
  assert.equal(reloadEdit("same\ntext\n", "same\ntext\n"), null);
});

test("only the line that changed is touched", () => {
  const before = "one\ntwo\nthree\nfour\n";
  const after = "one\nTWO\nthree\nfour\n";
  const edit = reloadEdit(before, after);
  assert.ok(edit);
  assert.equal(before.slice(edit.from, edit.to), "two");
  assert.equal(edit.insert, "TWO");
});

test("an insertion replaces nothing", () => {
  const edit = reloadEdit("a\nc\n", "a\nb\nc\n");
  assert.ok(edit);
  assert.equal(edit.from, edit.to);
  assert.equal(edit.insert, "b\n");
});

test("a deletion inserts nothing", () => {
  const edit = reloadEdit("a\nb\nc\n", "a\nc\n");
  assert.ok(edit);
  assert.equal(edit.insert, "");
  assert.equal(edit.to - edit.from, 2);
});

test("a file rewritten from its first byte is one whole replacement", () => {
  const edit = reloadEdit("abc", "xyz");
  assert.ok(edit);
  assert.equal(edit.from, 0);
  assert.equal(edit.to, 3);
  assert.equal(edit.insert, "xyz");
});

test("an edit never starts inside a surrogate pair", () => {
  // Two different emoji: their leading halves match, so a naive prefix would
  // cut between them and replace one half of a character.
  const edit = reloadEdit("x 😀 y", "x 😁 y");
  assert.ok(edit);
  assert.equal(edit.from, 2);
  assert.equal(edit.insert, "😁");
});

roundTrip("appending to the end", "head\n", "head\nmore\n");
roundTrip("prepending to the start", "tail\n", "new\ntail\n");
roundTrip("emptying the file", "something\n", "");
roundTrip("filling an empty file", "", "something\n");
roundTrip("repeated text, where prefix and suffix meet", "aaaa", "aa");
roundTrip("repeated text, grown", "aa", "aaaa");
roundTrip("a change at both ends", "start middle end", "START middle END");
roundTrip("windows line endings", "a\r\nb\r\n", "a\r\nB\r\n");

process.exit(failures === 0 ? 0 : 1);
