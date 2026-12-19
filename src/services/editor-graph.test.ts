/**
 * The arithmetic behind a dragged graph.
 *
 * Everything here is about one question: after somebody has moved a box by
 * hand, where is everything? It is easy to get a version of this working for
 * the box you are looking at and wrong for the edges that touch it, which is
 * exactly the kind of bug that is invisible until the one drawing where it
 * matters.
 */

import assert from "node:assert/strict";
import { branch, level, place, snap, worthFolding, GRID, Nudge } from "./editor-graph";
import type { GraphBox, GraphEdge, JsonGraph } from "./editor-json";

let failures = 0;
function test(name: string, run: () => void) {
  try {
    run();
    console.log(`  ok  ${name}`);
  } catch (error) {
    failures++;
    console.log(`  FAIL  ${name}`);
    console.log(`        ${(error as Error).message.split("\n").join("\n        ")}`);
  }
}

console.log("editor-graph");

function box(
  id: number,
  path: string,
  parent: number | null,
  depth: number,
  x = 0,
  y = 0,
  boxes = 0
): GraphBox {
  return {
    id,
    path,
    label: path,
    kind: "object",
    x,
    y,
    w: 100,
    h: 40,
    rows: [],
    hidden: 0,
    hiddenBoxes: 0,
    line: 1,
    collapsed: false,
    boxes,
    depth,
    parent,
  };
}

function edge(from: number, to: number, x1: number, y1: number, x2: number, y2: number): GraphEdge {
  return { from, to, x1, y1, x2, y2 };
}

/**
 * Root, two children, one grandchild:
 *
 *     $ ── $.a ── $.a.x
 *       └─ $.b
 */
function graph(): JsonGraph {
  return {
    boxes: [
      box(0, "$", null, 0, 0, 0, 2),
      box(1, "$.a", 0, 1, 180, 0, 1),
      box(2, "$.b", 0, 1, 180, 80),
      box(3, "$.a.x", 1, 2, 360, 0),
    ],
    edges: [
      edge(0, 1, 100, 20, 180, 10),
      edge(0, 2, 100, 30, 180, 90),
      edge(1, 3, 280, 20, 360, 10),
    ],
    width: 460,
    height: 120,
    omitted: 0,
  };
}

const still = new Map<string, Nudge>();

test("a drawing nobody has touched comes back as it went in", () => {
  // Identity rather than a copy: this runs on every render of the graph.
  const original = graph();
  const placed = place(original, still);
  assert.equal(placed.boxes, original.boxes);
  assert.equal(placed.edges, original.edges);
  assert.deepEqual(placed.bounds, { x: 0, y: 0, width: 460, height: 120 });
});

test("a dragged box moves and its neighbours do not", () => {
  const placed = place(graph(), new Map([["$.a", { dx: 40, dy: -25 }]]));
  const moved = placed.boxes.find((item) => item.path === "$.a")!;
  const other = placed.boxes.find((item) => item.path === "$.b")!;
  assert.deepEqual([moved.x, moved.y], [220, -25]);
  assert.deepEqual([other.x, other.y], [180, 80]);
});

test("an edge follows the end whose box moved, and only that end", () => {
  // `$.a` is the child of one edge and the parent of another, so one of each
  // is checked by moving a single box.
  const placed = place(graph(), new Map([["$.a", { dx: 40, dy: -25 }]]));
  const incoming = placed.edges.find((item) => item.to === 1)!;
  const outgoing = placed.edges.find((item) => item.from === 1)!;

  assert.deepEqual(
    [incoming.x1, incoming.y1],
    [100, 20],
    "it still leaves the root where it did"
  );
  assert.deepEqual([incoming.x2, incoming.y2], [220, -15], "and arrives at the box's new place");

  assert.deepEqual([outgoing.x1, outgoing.y1], [320, -5], "it leaves from the new place");
  assert.deepEqual([outgoing.x2, outgoing.y2], [360, 10], "and the grandchild has not moved");
});

test("an edge between two boxes that both moved moves at both ends", () => {
  const placed = place(
    graph(),
    new Map([
      ["$.a", { dx: 10, dy: 10 }],
      ["$.a.x", { dx: 5, dy: 5 }],
    ])
  );
  const between = placed.edges.find((item) => item.from === 1 && item.to === 3)!;
  assert.deepEqual([between.x1, between.y1, between.x2, between.y2], [290, 30, 365, 15]);
});

test("the bounds grow to hold a box dragged past the edge of the drawing", () => {
  // What "fit to the pane" is measured against: a box dragged off to the
  // right that the fit did not know about is a box the fit leaves off screen.
  const placed = place(graph(), new Map([["$.b", { dx: 300, dy: 200 }]]));
  assert.equal(placed.bounds.width, 580, "the far edge of `$.b` is now 580");
  assert.equal(placed.bounds.height, 320);
});

test("the bounds grow the other way too, keeping the origin inside them", () => {
  const placed = place(graph(), new Map([["$", { dx: -60, dy: -40 }]]));
  assert.deepEqual([placed.bounds.x, placed.bounds.y], [-60, -40]);
  assert.equal(placed.bounds.width, 520, "from -60 to the right edge at 460");
});

test("a nudge naming a box that is not drawn is ignored rather than fatal", () => {
  // Routine: fold a branch and the boxes under it stop being drawn, while
  // where somebody had dragged them is kept for when they come back.
  const placed = place(graph(), new Map([["$.gone", { dx: 10, dy: 10 }]]));
  assert.equal(placed.boxes.length, 4);
  assert.deepEqual(placed.bounds, { x: 0, y: 0, width: 460, height: 120 });
});

test("a branch is the box and everything under it", () => {
  assert.deepEqual(branch(graph(), "$.a"), ["$.a", "$.a.x"]);
});

test("a branch stops at the siblings", () => {
  assert.ok(!branch(graph(), "$.a").includes("$.b"));
});

test("the root's branch is the whole drawing", () => {
  assert.deepEqual(branch(graph(), "$").sort(), ["$", "$.a", "$.a.x", "$.b"]);
});

test("a leaf's branch is itself", () => {
  assert.deepEqual(branch(graph(), "$.b"), ["$.b"]);
});

test("a path that is not drawn has no branch", () => {
  assert.deepEqual(branch(graph(), "$.nowhere"), []);
});

test("a level is a column", () => {
  assert.deepEqual(level(graph(), 1), ["$.a", "$.b"]);
  assert.deepEqual(level(graph(), 0), ["$"]);
  assert.deepEqual(level(graph(), 9), []);
});

test("only boxes with something under them are worth folding", () => {
  // `$.b` and `$.a.x` have no boxes beneath them, so folding them would hide
  // nothing while making the pane claim something was hidden.
  assert.deepEqual(worthFolding(graph(), ["$", "$.a", "$.b", "$.a.x"]), ["$", "$.a"]);
});

test("a dropped box lands on the grid", () => {
  assert.equal(snap(0), 0);
  assert.equal(snap(GRID / 2 + 0.1), GRID);
  assert.equal(snap(-GRID / 2 - 0.1), -GRID);
  assert.equal(snap(101) % GRID, 0);
});

if (failures > 0) {
  console.log(`  ${failures} failing`);
  process.exit(1);
}
console.log("  all passing");
