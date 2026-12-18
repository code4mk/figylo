/**
 * The arithmetic behind the JSON viewer.
 *
 * Only the pure half is here: the flattener, the virtual window and the path
 * grammar. The commands are Rust and are tested there, and the drawing is
 * markup. What is left is the part that is easy to get subtly wrong and
 * impossible to notice — a list that is off by one row only looks wrong when
 * you scroll to exactly the right place.
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  ancestorsOf,
  count,
  flatten,
  indexOfPath,
  marks,
  JsonRow,
  MAX_VISIBLE,
  parentPath,
  ROW_HEIGHT,
  sliceFor,
  VisibleRow,
} from "./editor-json";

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

console.log("editor-json");

/** The value rows' paths, which is what most of these assert on. */
function paths(rows: VisibleRow[]): string[] {
  return rows.flatMap((entry) => (entry.kind === "value" ? [entry.row.path] : []));
}

function row(path: string, kind: JsonRow["kind"], children = 0): JsonRow {
  return {
    id: 0,
    path,
    key: path.split(".").pop() ?? null,
    kind,
    preview: "",
    line: 1,
    children,
    truncated: false,
  };
}

/* ─── Flattening ─────────────────────────────────────────────────────────── */

test("a collapsed tree is one row", () => {
  const root = row("$", "object", 3);
  const { rows } = flatten(root, new Map(), new Set());
  assert.equal(rows.length, 1);
  assert.equal(rows[0].kind, "value", "a collapsed root is a row, not a 'more' marker");
  assert.equal(rows[0].kind === "value" ? rows[0].open : null, false);
});

test("an expanded container contributes its loaded children", () => {
  const root = row("$", "object", 2);
  const loaded = new Map([["$", [row("$.a", "string"), row("$.b", "number")]]]);
  const { rows } = flatten(root, loaded, new Set(["$"]));
  assert.deepEqual(paths(rows), ["$", "$.a", "$.b"]);
  assert.deepEqual(
    rows.map((visible) => visible.depth),
    [0, 1, 1]
  );
});

test("depth first, because that is the order a tree reads in", () => {
  const loaded = new Map([
    ["$", [row("$.a", "object", 1), row("$.b", "string")]],
    ["$.a", [row("$.a.deep", "string")]],
  ]);
  const { rows } = flatten(row("$", "object", 2), loaded, new Set(["$", "$.a"]));
  assert.deepEqual(paths(rows), ["$", "$.a", "$.a.deep", "$.b"]);
});

test("an expanded container whose children have not arrived is just itself", () => {
  // The fetch is in flight. A placeholder row here would push everything down
  // and then pull it back up when the real rows land.
  const { rows } = flatten(row("$", "object", 40), new Map(), new Set(["$"]));
  assert.equal(rows.length, 1);
  assert.equal(rows[0].kind === "value" && rows[0].open, true);
});

test("a partly fetched container ends with a row saying so", () => {
  // Without it the tree shows the first page and looks complete, which is
  // the worst of the three things it could do.
  const loaded = new Map([["$", [row("$.a", "string"), row("$.b", "string")]]]);
  const { rows } = flatten(row("$", "object", 500), loaded, new Set(["$"]));
  assert.equal(rows.length, 4);
  const last = rows[3];
  assert.equal(last.kind, "more");
  assert.deepEqual(
    last.kind === "more" ? [last.path, last.shown, last.total] : null,
    ["$", 2, 500]
  );
});

test("a fully fetched container has no such row", () => {
  const loaded = new Map([["$", [row("$.a", "string"), row("$.b", "string")]]]);
  const { rows } = flatten(row("$", "object", 2), loaded, new Set(["$"]));
  assert.equal(rows.length, 3);
  assert.ok(rows.every((entry) => entry.kind === "value"));
});

test("the paging row sits at the depth of the children it follows", () => {
  const loaded = new Map([
    ["$", [row("$.a", "object", 9)]],
    ["$.a", [row("$.a.x", "string")]],
  ]);
  const { rows } = flatten(row("$", "object", 1), loaded, new Set(["$", "$.a"]));
  const more = rows.find((entry) => entry.kind === "more");
  assert.equal(more?.depth, 2, "indented under `a`, like its siblings");
});

test("a scalar is never open, whatever the expansion set says", () => {
  const loaded = new Map([["$", [row("$.a", "string")]]]);
  const { rows } = flatten(row("$", "object", 1), loaded, new Set(["$", "$.a"]));
  assert.equal(rows[1].kind === "value" && rows[1].open, false);
});

test("flattening stops at the cap and says that it did", () => {
  const children = Array.from({ length: MAX_VISIBLE + 100 }, (_, i) =>
    row(`$[${i}]`, "string")
  );
  const { rows, capped } = flatten(
    row("$", "array", children.length),
    new Map([["$", children]]),
    new Set(["$"])
  );
  assert.equal(rows.length, MAX_VISIBLE);
  assert.equal(capped, true);
});

/* ─── The virtual window ─────────────────────────────────────────────────── */

test("an unscrolled viewport starts at the first row", () => {
  const slice = sliceFor(1000, 0, 440);
  assert.equal(slice.start, 0);
  assert.equal(slice.padTop, 0);
  assert.ok(slice.end >= 20, `drew ${slice.end} rows for 440px`);
});

test("the padding either side always adds up to the rows not drawn", () => {
  // The invariant that keeps the scrollbar honest: if these drift, the bar
  // lies about the size of the document and the end of the list moves while
  // you scroll towards it.
  for (const scrollTop of [0, 50, 2_000, 21_978]) {
    const count = 1_000;
    const slice = sliceFor(count, scrollTop, 440);
    const drawn = slice.end - slice.start;
    assert.equal(
      slice.padTop + drawn * ROW_HEIGHT + slice.padBottom,
      count * ROW_HEIGHT,
      `at ${scrollTop}`
    );
  }
});

test("scrolling past the end does not ask for rows that are not there", () => {
  const slice = sliceFor(10, 99_999, 440);
  assert.equal(slice.end, 10);
  assert.ok(slice.start <= 10);
  assert.equal(slice.padBottom, 0);
});

test("an empty list is an empty slice rather than a negative one", () => {
  assert.deepEqual(sliceFor(0, 0, 440), { start: 0, end: 0, padTop: 0, padBottom: 0 });
});

test("overscan draws above the fold rather than below zero", () => {
  const slice = sliceFor(1000, 10 * ROW_HEIGHT, 440, 3);
  assert.equal(slice.start, 7);
  const atTop = sliceFor(1000, 0, 440, 3);
  assert.equal(atTop.start, 0, "never negative");
});

/* ─── The path grammar ───────────────────────────────────────────────────── */

test("a parent is the path without its last step", () => {
  assert.equal(parentPath("$.a.b"), "$.a");
  assert.equal(parentPath("$.a"), "$");
  assert.equal(parentPath("$"), null);
});

test("an index is a step like any other", () => {
  assert.equal(parentPath("$.list[3]"), "$.list");
  assert.equal(parentPath("$[0][1]"), "$[0]");
});

test("a bracketed key is one step even when it contains a dot or a bracket", () => {
  // The reason this is a parser and not a `lastIndexOf('.')`.
  assert.equal(parentPath(`$.scripts["test.unit"]`), "$.scripts");
  assert.equal(parentPath(`$["a[0]"]`), "$");
  assert.equal(parentPath(`$["a\\"b"].c`), `$["a\\"b"]`);
});

test("something that is not a path has no parent", () => {
  assert.equal(parentPath("nonsense"), null);
  assert.equal(parentPath(""), null);
});

test("ancestors come back outermost first, which is the order to expand them", () => {
  assert.deepEqual(ancestorsOf("$.a.b[2].c"), ["$", "$.a", "$.a.b", "$.a.b[2]"]);
  assert.deepEqual(ancestorsOf("$"), []);
});

/* ─── Small things ───────────────────────────────────────────────────────── */

test("a path can be found in the list, which is how a hit is scrolled to", () => {
  const loaded = new Map([["$", [row("$.a", "string"), row("$.b", "string")]]]);
  const { rows } = flatten(row("$", "object", 2), loaded, new Set(["$"]));
  assert.equal(indexOfPath(rows, "$.b"), 2);
  assert.equal(indexOfPath(rows, "$.nowhere"), -1);
});

test("a match splits the text into the part that matched and the parts that did not", () => {
  assert.deepEqual(marks("devDependencies", "depend"), [
    { text: "dev", hit: false },
    { text: "Depend", hit: true },
    { text: "encies", hit: false },
  ]);
});

test("every occurrence is marked, not just the first", () => {
  assert.deepEqual(
    marks("aXaXa", "x").filter((mark) => mark.hit).length,
    2
  );
});

test("the mark keeps the text's own case, since the search ignores it", () => {
  assert.deepEqual(marks("Figylo", "FIGY"), [
    { text: "Figy", hit: true },
    { text: "lo", hit: false },
  ]);
});

test("text with nothing in it to match comes back whole", () => {
  assert.deepEqual(marks("scripts", "zzz"), [{ text: "scripts", hit: false }]);
  assert.deepEqual(marks("scripts", "   "), [{ text: "scripts", hit: false }]);
});

test("a match at either end leaves no empty run beside it", () => {
  assert.deepEqual(marks("abc", "abc"), [{ text: "abc", hit: true }]);
  assert.ok(marks("abc", "a").every((mark) => mark.text.length > 0));
  assert.ok(marks("abc", "c").every((mark) => mark.text.length > 0));
});

test("text that changes length when lowercased is left alone rather than cut", () => {
  // `İ` lowercases to two characters, so an offset in the lowercased copy is
  // the wrong offset in the original — and slicing there would split a
  // character in half. The same guard is what keeps Bangla and every other
  // non-Latin script safe here.
  const text = "İstanbul";
  assert.deepEqual(marks(text, "stan"), [{ text, hit: false }]);
});

test("large counts are readable", () => {
  assert.equal(count(1482), "1,482");
  assert.equal(count(7), "7");
});

test("the row height here is the one in the stylesheet", () => {
  // The list is virtual, so a stylesheet that disagrees with this number puts
  // every row at the wrong offset — and it looks like a scrolling bug rather
  // than like a mismatched constant.
  const css = readFileSync("src/styles.css", "utf8");
  const rule = css.match(/--editor-json-row:\s*(\d+)px/);
  assert.ok(rule, "styles.css should declare --editor-json-row");
  assert.equal(Number(rule![1]), ROW_HEIGHT);
});

if (failures > 0) {
  console.error(`\n${failures} failing`);
  process.exit(1);
}
console.log("  all passing");
