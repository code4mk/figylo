/**
 * Every class the Figy Code window uses has a rule behind it.
 *
 * This exists because of an afternoon it would have saved. A block
 * replacement in `styles.css`, meant to swap one list for a table,
 * matched two section markers with rather more between them than
 * intended — and took the model picker, the permission rows, the
 * footer's Settings button and the whole to-do renderer with it.
 *
 * Nothing complained. CSS has no compiler, a missing rule is not an
 * error, and the components went on rendering: a dropdown became a
 * column of run-together text that was still, technically, working.
 * It was found by reading a screenshot.
 *
 * So: a test. It is not a design review and it cannot tell whether a
 * rule is any good — it answers one question, which is whether the
 * rule is there at all, and that is the question that was open.
 *
 * It reads the two files rather than a DOM, because there is no DOM
 * in this runner and none is needed: both halves are text.
 */

import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { join } from "node:path";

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

console.log("styles");

/** Every `.tsx` under a directory, depth first. */
function components(dir: string): string[] {
  return readdirSync(dir).flatMap((entry) => {
    const path = join(dir, entry);
    if (statSync(path).isDirectory()) return components(path);
    return path.endsWith(".tsx") ? [path] : [];
  });
}

/**
 * Everywhere a `figy-` class can be written.
 *
 * The editor's agent panel is the second place: it is the same
 * transcript in a narrower column, so it uses the window's classes and
 * adds a few of its own — and it is outside `FigyCode/`, which is
 * exactly the kind of file a guard scoped to one folder stops covering
 * without saying so.
 *
 * The Claude Code window is the third, and it arrived the day its New
 * Project form stopped being a design of its own: the label rail, the
 * box and the hint under it are `figy-` figures now, drawn by the same
 * components the two settings screens draw. A guard that still looked
 * at two folders would have gone on passing while a third window's
 * form lost its rules.
 */
function everywhere(): string[] {
  return [
    ...components("src/components/FigyCode"),
    ...components("src/components/Editor"),
    ...components("src/components/Claude"),
  ];
}

/**
 * The `figy-` names out of every `className`.
 *
 * Both spellings: a plain string, and a template literal whose
 * expressions are dropped — `figy-todo ${item.status}` contributes
 * `figy-todo`, and the status it appends is a modifier the rule for
 * `figy-todo` carries.
 */
function classesUsed(source: string): Set<string> {
  const found = new Set<string>();
  for (const match of source.matchAll(/className=(?:"([^"]*)"|\{`([^`]*)`\})/g)) {
    const text = match[1] ?? match[2] ?? "";
    for (const word of text.split(/[\s{}$?:()[\].]+/)) {
      if (word.startsWith("figy-")) found.add(word);
    }
  }
  return found;
}

test("every figy- class the window uses has a rule in styles.css", () => {
  const css = readFileSync("src/styles.css", "utf8");
  const defined = new Set(
    [...css.matchAll(/\.(figy-[a-zA-Z0-9_-]+)/g)].map((match) => match[1])
  );

  const orphans: string[] = [];
  for (const file of everywhere()) {
    for (const name of classesUsed(readFileSync(file, "utf8"))) {
      if (!defined.has(name)) orphans.push(`${name} (${file})`);
    }
  }

  assert.deepEqual(
    orphans,
    [],
    `classes with no rule — a deleted block, or a typo:\n  ${orphans.join("\n  ")}`
  );
});

/**
 * And the other direction, as a warning rather than a failure.
 *
 * A rule nobody matches is the first thing to rot, but it is also how
 * a style that is about to be used looks on the way in — so this
 * counts them and says so, and fails only if the number runs away.
 */
test("styles.css is not mostly rules for things that no longer exist", () => {
  const css = readFileSync("src/styles.css", "utf8");
  const defined = new Set(
    [...css.matchAll(/\.(figy-[a-zA-Z0-9_-]+)/g)].map((match) => match[1])
  );
  const used = new Set<string>();
  for (const file of everywhere()) {
    for (const name of classesUsed(readFileSync(file, "utf8"))) used.add(name);
  }

  // Modifiers (`figy-todo.done`) and classes set outside a
  // `className` attribute are counted as unused here, so the bar is
  // generous. It is a smoke alarm, not an inventory.
  const unused = [...defined].filter((name) => !used.has(name));
  assert.ok(
    unused.length < 90,
    `${unused.length} rules match nothing in FigyCode:\n  ${unused.sort().join("\n  ")}`
  );
});

/**
 * One selector, declared once.
 *
 * The third bug of this exact shape is what bought this test. Two
 * views had both called a class `figy-view-file` — one for *a row* of
 * the changed-files list, which is a three-column grid, and one for
 * the *container* of the `read` view. The second declaration added
 * only `overflow-x`, so there was no property to conflict and nothing
 * to notice; what it did was hand the file view a grid, which laid
 * its lines out three to a row and overlapped them where they were
 * long. A whole view rendered as nonsense and the CSS looked fine.
 *
 * The other two were a contradiction rather than a collision:
 * `.figy-diff-text` asked for `overflow-x: auto` in one rule and then
 * reset it with the `overflow` shorthand in another forty lines down,
 * leaving two rules styling a scrollbar that could never appear.
 *
 * None of these is a conflict a linter would flag, and all three are
 * invisible while reading either rule on its own. The only reliable
 * signal is the second declaration itself — so: don't have one. A
 * split rule has a place to go, which is the rule that already
 * exists; a genuinely new thing needs a name of its own, which is the
 * check this is really making.
 *
 * Modifiers and descendants are untouched: `.figy-x.done`,
 * `.figy-x:hover` and `.figy-a .figy-b` are each their own selector
 * and may each appear once.
 */
test("no figy- selector is declared twice", () => {
  const css = readFileSync("src/styles.css", "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

  // Top-level rules only. A selector restated inside `@container` or
  // `@media` is the override those exist for, not a second
  // declaration of the same thing.
  const counts = new Map<string, number>();
  let depth = 0;
  let prelude = "";
  for (const char of css) {
    if (char === "{") {
      // Only a rule written for one selector alone. A shared base and
      // then a specialisation — `.figy-yes, .figy-no { … }` followed
      // by `.figy-yes { … }` — is the cascade being used, not a
      // second definition of the same thing.
      if (depth === 0 && !prelude.trim().startsWith("@") && !prelude.includes(",")) {
        const one = prelude.trim().replace(/\s+/g, " ");
        if (one.includes("figy-")) counts.set(one, (counts.get(one) ?? 0) + 1);
      }
      depth++;
      prelude = "";
    } else if (char === "}") {
      depth--;
      prelude = "";
    } else {
      prelude += char;
    }
  }

  const twice = [...counts].filter(([, n]) => n > 1).map(([sel, n]) => `${sel}  (${n}×)`);
  assert.deepEqual(
    twice,
    [],
    `declared more than once — merge them, or give the second one its own name:\n  ${twice.join("\n  ")}`
  );
});

process.exit(failures ? 1 : 0);
