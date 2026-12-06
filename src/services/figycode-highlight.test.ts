/**
 * The part of syntax colour that can be tested without a browser.
 *
 * `highlightLines` itself cannot: it reaches a grammar through a
 * dynamic `import()` of a CodeMirror package, and the runner here is
 * esbuild and Node with no DOM. What it *is* made of — the language
 * lookup, the cut at every newline, the ceilings — is ordinary code
 * and is where the bugs would be.
 */

import assert from "node:assert/strict";
import { languageOf } from "./figycode-highlight";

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

console.log("figycode-highlight");

/* ─── Which grammar ────────────────────────────────────────────────────────── */

test("the transcript asks the editor what a file is, rather than keeping a list", () => {
  // The two must agree: the same file is open in the editor and
  // quoted in the transcript, and two tables drift.
  assert.equal(languageOf("src/a.ts"), "typescript");
  assert.equal(languageOf("src/a.tsx"), "tsx");
  assert.equal(languageOf("src/main.rs"), "rust");
  assert.equal(languageOf("Cargo.toml"), "toml");
});

test("a file with no grammar is plaintext, which draws as it always did", () => {
  assert.equal(languageOf("notes.whatever"), "plaintext");
  assert.equal(languageOf("LICENSE"), "plaintext");
});

test("a Bengali filename does not confuse the extension", () => {
  // The user types Bengali; a path is not Latin-only and the split
  // is on the last dot, not on anything about the alphabet.
  assert.equal(languageOf("নথি/পরীক্ষা.ts"), "typescript");
  assert.equal(languageOf("নথি/পরীক্ষা"), "plaintext");
});

process.exit(failures ? 1 : 0);
