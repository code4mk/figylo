/**
 * A path in a tool's result, turned into somewhere the editor can go.
 *
 * Worth testing because every case here is one where getting it wrong
 * is silent: a link that opens the wrong file, or a link that opens
 * nothing and looks exactly like one that would.
 */

import assert from "node:assert/strict";
import { absolutePath, isAbsolutePath, openTarget, parsePathTarget } from "./figycode-open";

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

console.log("figycode-open");

const ROOT = "/Users/me/project";

/* ─── Reading a path ──────────────────────────────────────────────────────── */

test("a path with a line and a column is split into three", () => {
  assert.deepEqual(parsePathTarget("src/app.ts:42:7"), {
    path: "src/app.ts",
    line: 42,
    column: 7,
  });
});

test("a path with only a line keeps only a line", () => {
  assert.deepEqual(parsePathTarget("src/app.ts:42"), {
    path: "src/app.ts",
    line: 42,
    column: undefined,
  });
});

test("a path with no position is a path", () => {
  assert.deepEqual(parsePathTarget("src/app.ts"), { path: "src/app.ts" });
});

test("a Windows drive letter is not a line number", () => {
  // `C:` is the one colon in a path that means nothing of the sort,
  // and the pattern is non-greedy from the left for exactly this.
  const target = parsePathTarget("C:\\code\\app.ts:42");
  assert.equal(target.line, 42);
  assert.equal(target.path, "C:\\code\\app.ts");
});

test("what counts as absolute", () => {
  assert.equal(isAbsolutePath("/etc/hosts"), true);
  assert.equal(isAbsolutePath("C:\\Users\\me"), true);
  assert.equal(isAbsolutePath("C:/Users/me"), true);
  // The backend expands it, and a path that starts there is certainly
  // not relative to a project.
  assert.equal(isAbsolutePath("~/notes.md"), true);
  assert.equal(isAbsolutePath("src/app.ts"), false);
  assert.equal(isAbsolutePath("./src/app.ts"), false);
});

/* ─── Against a root ──────────────────────────────────────────────────────── */

test("a tool's relative path is read against the project", () => {
  // Every tool prints `ctx.display(&path)`, which is relative — right
  // for the model, unusable by the editor.
  assert.equal(absolutePath(ROOT, "src/main.rs"), `${ROOT}/src/main.rs`);
});

test("a leading ./ goes, because root/./src is what an error message shows", () => {
  assert.equal(absolutePath(ROOT, "./src/main.rs"), `${ROOT}/src/main.rs`);
});

test("a root with a trailing slash does not double it", () => {
  assert.equal(absolutePath("/Users/me/project/", "src/main.rs"), `${ROOT}/src/main.rs`);
});

test("an absolute path is already an answer, root or no root", () => {
  assert.equal(absolutePath(ROOT, "/etc/hosts"), "/etc/hosts");
  assert.equal(absolutePath(null, "/etc/hosts"), "/etc/hosts");
  assert.equal(absolutePath(null, "~/notes.md"), "~/notes.md");
});

test("a relative path with no project is nowhere", () => {
  // The caller draws plain text for this: a control that cannot work
  // should not look like one that can.
  assert.equal(absolutePath(null, "src/main.rs"), null);
});

test("an empty path is nowhere, whitespace included", () => {
  assert.equal(absolutePath(ROOT, ""), null);
  assert.equal(absolutePath(ROOT, "   "), null);
});

/* ─── The whole request ───────────────────────────────────────────────────── */

test("a target carries the place and the folder it came from", () => {
  // The editor confines itself to the folder it has open, and offers
  // to adopt this one when the file is outside it.
  assert.deepEqual(openTarget(ROOT, "src/main.rs", 42, 7), {
    path: `${ROOT}/src/main.rs`,
    line: 42,
    column: 7,
    root: ROOT,
  });
});

test("no line is no line, and zero is not line zero", () => {
  // A `files` view knows which file changed and nothing about where
  // in it, and the tools number from 1.
  const target = openTarget(ROOT, "src/main.rs");
  assert.equal(target?.line, undefined);
  assert.equal(openTarget(ROOT, "src/main.rs", 0)?.line, undefined);
  assert.equal(openTarget(ROOT, "src/main.rs", 42, 0)?.column, undefined);
});

test("nowhere to go is null, not a request that quietly fails", () => {
  assert.equal(openTarget(null, "src/main.rs", 42), null);
  assert.equal(openTarget(ROOT, "", 42), null);
});

process.exit(failures ? 1 : 0);
