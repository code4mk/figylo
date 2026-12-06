/**
 * Turning a path in a tool's result into somewhere the editor can go.
 *
 * The transcript is full of places — a grep hit, a diagnostic, a
 * definition, a file git says changed — and every one of them was a
 * string you read and then typed into quick open. This is the half of
 * fixing that which can be tested: what the path *means*.
 *
 * ## Relative, because the tools are
 *
 * Every tool prints `ctx.display(&path)`, which is relative to the
 * project root — `src/main.rs`, not `/Users/…/project/src/main.rs`.
 * That is right for the model, which should never see a home
 * directory, and it is unusable by the editor, which opens absolute
 * paths. The root is the missing half and only the surface knows it:
 * the window has `activeRoot`, the panel has the editor's own `root`.
 *
 * ## Why this is not an `onClick` on a span
 *
 * The two surfaces reach an editor by different routes. The panel is
 * *inside* one and calls `openPath` directly. The FigyCode window may
 * have no editor open at all, so it emits `editor://open-path`, which
 * the shell hears, opens the editor with, and hands the request to —
 * the same channel a clicked path in terminal output already uses.
 * The views know neither; they are given a callback and call it.
 */

import { PATH_SEP, isSeparator } from "./paths";

/** Splits `src/app.ts:42:7` into its path, line and column. */
export function parsePathTarget(candidate: string): {
  path: string;
  line?: number;
  column?: number;
} {
  const match = /^(.*?):(\d+)(?::(\d+))?$/.exec(candidate);
  if (!match) return { path: candidate };
  return {
    path: match[1] ?? candidate,
    line: Number(match[2]),
    column: match[3] ? Number(match[3]) : undefined,
  };
}

/**
 * A path that needs no root to be understood.
 *
 * `~` counts: the backend expands it, and a path that starts there is
 * certainly not relative to a project.
 */
export function isAbsolutePath(path: string): boolean {
  return /^([A-Za-z]:[\\/]|[\\/]|~)/.test(path);
}

/**
 * A tool's path, as somewhere on disk.
 *
 * `null` when there is nothing to open — no path at all, or a relative
 * one with no root to read it against, which is a project nobody has
 * chosen yet. The caller draws a plain span for `null` rather than a
 * link that would do nothing: a control that cannot work should not
 * look like one that can.
 *
 * `./src/a.ts` and `src/a.ts` are the same place. The leading `./` is
 * how a few tools write a path in the project's own directory, and
 * joining it unchanged gives `root/./src/a.ts` — which resolves, but
 * is what a person sees in an error message when it does not.
 */
export function absolutePath(root: string | null, path: string): string | null {
  const trimmed = path.trim();
  if (trimmed === "") return null;
  if (isAbsolutePath(trimmed)) return trimmed;
  if (!root) return null;

  const relative = trimmed.replace(/^\.[\\/]/, "");
  const base = isSeparator(root[root.length - 1] ?? "") ? root.slice(0, -1) : root;
  return `${base}${PATH_SEP}${relative}`;
}

/** Where a click should take the editor, or `null` if nowhere. */
export interface OpenTarget {
  path: string;
  line?: number;
  column?: number;
  /**
   * The folder the path came from.
   *
   * The editor confines itself to the folder it has open, so a file
   * from another project is refused unless it is told where that
   * project is — then it offers to adopt that root instead. Without
   * this, clicking a path in a conversation about one project while
   * the editor sits in another produced "…is outside the folders open
   * in the editor" and nothing else.
   */
  root?: string;
}

/**
 * Everything the editor needs, from what a view has.
 *
 * A line of `0` is "no line", not line zero: a `files` view knows
 * which file changed and nothing about where in it, and the tools
 * number from 1.
 */
export function openTarget(
  root: string | null,
  path: string,
  line?: number,
  column?: number
): OpenTarget | null {
  const absolute = absolutePath(root, path);
  if (!absolute) return null;
  return {
    path: absolute,
    line: line && line > 0 ? line : undefined,
    column: column && column > 0 ? column : undefined,
    root: root ?? undefined,
  };
}
