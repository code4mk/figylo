/**
 * When an open diff has to be read again.
 *
 * Both halves are worth pinning. A burst that should re-read and does not
 * leaves a stale diff on screen with nothing to say so; a burst that should
 * not and does spawns a git process per burst while an agent writes, which is
 * the cost this rule exists to avoid.
 */

import assert from "node:assert/strict";
import { diffMovedBy, type Burst } from "./editorDiffStale";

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

console.log("editorDiffStale");

const burst = (...paths: string[]): Burst => ({ paths, overflow: false });

const FILE = "/p/src/app.ts";

test("the file itself was written", () => {
  assert.equal(diffMovedBy(burst(FILE), FILE), true);
});

test("the file among others", () => {
  assert.equal(diffMovedBy(burst("/p/src/other.ts", FILE, "/p/README.md"), FILE), true);
});

test("somewhere else entirely is not this diff's business", () => {
  assert.equal(diffMovedBy(burst("/p/src/other.ts", "/p/README.md"), FILE), false);
});

test("an empty burst moves nothing", () => {
  assert.equal(diffMovedBy(burst(), FILE), false);
});

/* The diff is against HEAD, so these change it without touching the file. */

test("a commit or a checkout in the pane behind", () => {
  assert.equal(diffMovedBy(burst("/p/.git/HEAD"), FILE), true);
  assert.equal(diffMovedBy(burst("/p/.git/refs/heads/main"), FILE), true);
  assert.equal(diffMovedBy(burst("/p/.git/index"), FILE), true);
  assert.equal(diffMovedBy(burst("/p/.git/packed-refs"), FILE), true);
});

test("a file merely named like the repository's directory is not a signal", () => {
  assert.equal(diffMovedBy(burst("/p/src/.gitignore"), FILE), false);
  assert.equal(diffMovedBy(burst("/p/src/github.ts"), FILE), false);
});

test("a path ending at .git is not inside one", () => {
  assert.equal(diffMovedBy(burst("/p/.git"), FILE), false);
});

test("a burst too large to itemise could have moved anything", () => {
  assert.equal(diffMovedBy({ paths: [], overflow: true }, FILE), true);
});

test("a prefix of the path is not the path", () => {
  assert.equal(diffMovedBy(burst("/p/src/app.ts.bak", "/p/src/app.t"), FILE), false);
});

process.exit(failures === 0 ? 0 : 1);
