/**
 * The permission rules, at the seams a type cannot hold.
 *
 * Two of them. The tool list is written out in Rust *and* in TypeScript, and
 * a name in one that is missing from the other is a rule that matches
 * nothing — the form accepts it, the list shows it, and the agent carries on
 * exactly as before. So the lists are read out of both files and compared.
 *
 * The other is the pattern check, which exists only to disable a button
 * before a round trip. It is allowed to be more permissive than the backend
 * and must never be stricter: a pattern this rejects can never be written,
 * however willing `globset` would have been.
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  RULE_TOOLS,
  isPathTool,
  patternHint,
  patternProblem,
  ruleInWords,
  type Rule,
} from "./figycode-permissions";

let failures = 0;
function test(name: string, body: () => void) {
  try {
    body();
    console.log(`  ok  ${name}`);
  } catch (error) {
    failures += 1;
    console.log(`  not ok  ${name}`);
    console.log(`    ${error instanceof Error ? error.message : String(error)}`);
  }
}

console.log("permission rules");

function rule(over: Partial<Rule> = {}): Rule {
  return { id: 1, tool: "read", pattern: "src/**", effect: "deny", ...over };
}

test("the tool list is the same list the backend matches against", () => {
  // Relative to the working directory, like the other tests that read a
  // source file: the runner transpiles into a temp directory, so anything
  // resolved against this module's own URL lands nowhere.
  const source = readFileSync("src-tauri/src/agent/permissions.rs", "utf8");
  const block = source.split("pub const RULE_TOOLS: &[&str] = &[")[1];
  assert.ok(block, "RULE_TOOLS is no longer declared the way this reads it");

  const rust = [...block.split("];")[0]!.matchAll(/"([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(
    rust,
    [...RULE_TOOLS],
    "the two tool lists have drifted — a name in one and not the other is a " +
      "rule the form accepts and the agent never applies",
  );
});

test("a path tool and a command tool are told apart", () => {
  // Only decides the hint, but the hint is where somebody learns that `*`
  // stops at a slash in a path and does not in a command.
  assert.ok(isPathTool("read"));
  assert.ok(isPathTool("grep"));
  assert.ok(!isPathTool("bash"));
  assert.ok(!isPathTool("*"), "every tool is not specifically a path tool");

  assert.equal(patternHint("bash"), "npm run *");
  assert.match(patternHint("read"), /src/);
});

test("a rule reads as a decision rather than as three fields", () => {
  assert.match(ruleInWords(rule({ effect: "deny" })).what, /^Never/);
  assert.match(ruleInWords(rule({ effect: "ask" })).what, /^Always ask/);
  assert.match(ruleInWords(rule({ effect: "allow" })).what, /^Don't ask/);
  assert.match(ruleInWords(rule()).covers, /src\/\*\*/);
  assert.match(ruleInWords(rule({ tool: "*" })).what, /anything/);
});

test("an empty pattern is refused, because it is not the same as `*`", () => {
  // `*` means everything on purpose; an empty box means somebody has not
  // finished, and storing it would make a rule that matches nothing.
  assert.ok(patternProblem(""));
  assert.ok(patternProblem("   "));
  assert.equal(patternProblem("*"), null);
});

test("the bracket check catches both ways round and nothing else", () => {
  assert.ok(patternProblem("src/["));
  assert.ok(patternProblem("src/]"));
  assert.equal(patternProblem("src/[abc].ts"), null);
  assert.equal(patternProblem("**/*.pem"), null);
  assert.equal(patternProblem("npm run *"), null);
  // Never stricter than the backend: these are all patterns globset takes.
  for (const ok of ["*", "**", "a/**/b", "?.ts", "{a,b}.ts", ".env*"]) {
    assert.equal(patternProblem(ok), null, `${ok} was refused before it was tried`);
  }
});

process.exit(failures ? 1 : 0);
