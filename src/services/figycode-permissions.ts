/**
 * Standing rules about what the agent may touch, as the two screens see them.
 *
 * The backend's `agent/permissions.rs` is the authority: it owns the built-in
 * floor, the matching, and the order the three levels are consulted in. This
 * file is the wire and the words — the calls that read and write a rule, and
 * the sentence a list row shows instead of `read` / `src/**` / `deny`.
 *
 * Nothing here enforces anything, and nothing here should. A rule the window
 * believes in and the backend has never heard of is worse than no rule at
 * all, which is the mistake `workspace.rs` records about the extra folders:
 * the settings said the agent could reach them and every tool refused.
 */

import { invoke } from "@tauri-apps/api/core";
import type { Surface } from "./figycode-agent";

export type Effect = "allow" | "ask" | "deny";

export interface Rule {
  /** `0` for a rule being written. The backend mints the real one. */
  id: number;
  /** A tool's name, or `*` for every tool. */
  tool: string;
  /** A glob, matched against the path or the command line. */
  pattern: string;
  effect: Effect;
  note?: string | null;
}

/**
 * Which list a call is about.
 *
 * The two screens differ in exactly this and nothing else, which is why they
 * share a component: `/permissions` passes `false` and works on the folder it
 * has open, Settings passes `true` and works on the list that applies
 * everywhere.
 */
export type RuleScope = { global: boolean; surface: Surface };

export function listRules({ global, surface }: RuleScope): Promise<Rule[]> {
  return invoke<Rule[]>("agent_permissions", { global, surface });
}

/** Writes a rule, or changes the one already written for that pattern. */
export function addRule(scope: RuleScope, rule: Rule): Promise<Rule[]> {
  return invoke<Rule[]>("agent_permission_add", { ...scope, rule });
}

export function removeRule(scope: RuleScope, id: number): Promise<Rule[]> {
  return invoke<Rule[]>("agent_permission_remove", { ...scope, id });
}

/**
 * Every tool a rule may name, in the order the picker offers them.
 *
 * Mirrors `RULE_TOOLS` in `permissions.rs`. A name here that the backend does
 * not have is a rule that matches nothing, so the two lists are the same list
 * and `figycode-permissions.test.ts` says so.
 */
export const RULE_TOOLS = [
  "*",
  "read",
  "write",
  "edit",
  "delete",
  "move",
  "ls",
  "glob",
  "grep",
  "bash",
  "search_web",
  "fetch_url",
  "task",
] as const;

/**
 * Tools whose subject is a path. The rest take a command or a query.
 *
 * Only used to pick the placeholder and the hint under the pattern box — the
 * backend decides what it means. Worth getting right anyway: `*` stops at a
 * `/` in a path and does not in a command, and somebody who is not told that
 * writes one rule and believes another.
 */
const PATH_TOOLS = new Set(["read", "write", "edit", "delete", "move", "ls", "glob", "grep"]);

export function isPathTool(tool: string): boolean {
  return PATH_TOOLS.has(tool);
}

/** What the pattern box should show when it is empty. */
export function patternHint(tool: string): string {
  if (tool === "bash") return "npm run *";
  if (tool === "*") return "**/secrets/**";
  return isPathTool(tool) ? "src/**/*.ts" : "https://internal.example.com/*";
}

/**
 * The rule as a sentence, for the list.
 *
 * `read` / `src/**` / `deny` is the shape the lookup needs rather than an
 * answer to "what did I decide" — and a row nobody can read is a row nobody
 * corrects. The same argument `grantInWords` makes about the session's
 * grants, for the same list.
 */
export function ruleInWords(rule: Rule): { what: string; covers: string } {
  const tool = rule.tool === "*" ? "Every tool" : `\`${rule.tool}\``;
  const what =
    rule.effect === "deny"
      ? `Never: ${rule.tool === "*" ? "anything" : rule.tool}`
      : rule.effect === "ask"
        ? `Always ask: ${rule.tool === "*" ? "anything" : rule.tool}`
        : `Don't ask: ${rule.tool === "*" ? "anything" : rule.tool}`;

  const subject = isPathTool(rule.tool) || rule.tool === "*" ? "paths" : "calls";
  const covers = `${tool}, for ${subject} matching ${rule.pattern}`;
  return { what, covers };
}

/**
 * Why this pattern will not do, or `null` if it is fine.
 *
 * The backend refuses a bad pattern too, and this is not that check repeated
 * — it is the same answer given before the round trip, so the Add button can
 * be disabled rather than the form failing after it is pressed. The backend
 * stays the authority: anything this misses, it catches.
 */
export function patternProblem(pattern: string): string | null {
  const trimmed = pattern.trim();
  if (!trimmed) return "A rule needs a pattern — `*` if you mean everything.";

  // Unbalanced brackets are the one malformed glob people actually write,
  // and the one that makes `globset` refuse the whole pattern.
  let open = 0;
  for (const char of trimmed) {
    if (char === "[") open += 1;
    if (char === "]") open -= 1;
    if (open < 0) return "That has a `]` with no `[` before it.";
  }
  if (open > 0) return "That has a `[` that is never closed.";

  return null;
}
