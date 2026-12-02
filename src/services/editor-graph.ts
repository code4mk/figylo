/**
 * Where the boxes actually are, once somebody has moved them.
 *
 * `json/graph.rs` decides the layout and this does not second-guess it. What
 * lives here is the one thing the layout cannot know: that a person dragged
 * `$.data.items` down and to the left because they wanted to see it beside
 * something else. That is an opinion about one drawing, held in the pane,
 * applied on top of the arrangement Rust sent.
 *
 * It is a separate file from the component for the usual reason — arithmetic
 * that decides where a thing is drawn is worth a test, and a test of it inside
 * a component is a test of React.
 *
 * ## Why offsets rather than positions
 *
 * A dragged box keeps a *delta*, not a coordinate. The drawing underneath is
 * re-laid-out constantly — folding a box moves everything beside it, editing
 * the file rebuilds it entirely — and a box pinned to an absolute point would
 * drift away from the subtree it belongs to the first time anything changed.
 * A delta of zero is a box that still trusts the layout, which is every box
 * until it is touched.
 */

import type { GraphBox, GraphEdge, JsonGraph } from "./editor-json";

/** How far one box has been dragged from where the layout put it. */
export interface Nudge {
  dx: number;
  dy: number;
}

export interface Bounds {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface Placed {
  boxes: GraphBox[];
  edges: GraphEdge[];
  /** What a "fit to the pane" has to cover, dragged boxes included. */
  bounds: Bounds;
}

/**
 * The grid a dropped box lands on.
 *
 * Small enough that it never feels like the box is being taken out of your
 * hands, large enough that two boxes dropped by eye end up actually aligned
 * rather than four pixels out — which is the difference between a diagram
 * somebody arranged and one somebody disturbed.
 */
export const GRID = 8;

export function snap(value: number): number {
  return Math.round(value / GRID) * GRID;
}

/**
 * The drawing with the drags applied: boxes moved, and the edges that touch
 * them moved by the same amount at that end only.
 *
 * An edge has two ends and they belong to different boxes, so dragging a
 * parent must move the ends that leave it and leave the ends that arrive at
 * its children where they are. Moving a whole edge with its parent is the bug
 * this function exists to not have: the curves would detach from the boxes
 * they point at, and only at the far end, which looks like a rendering fault
 * rather than like arithmetic.
 */
export function place(graph: JsonGraph, moved: ReadonlyMap<string, Nudge>): Placed {
  const bounds = { x: 0, y: 0, width: graph.width, height: graph.height };
  if (moved.size === 0) {
    // The overwhelmingly common case, and worth not copying two arrays for.
    return { boxes: graph.boxes, edges: graph.edges, bounds };
  }

  const nudges = new Map<number, Nudge>();
  const boxes = graph.boxes.map((box) => {
    const nudge = moved.get(box.path);
    if (!nudge) return box;
    nudges.set(box.id, nudge);
    return { ...box, x: box.x + nudge.dx, y: box.y + nudge.dy };
  });

  const edges = graph.edges.map((edge) => {
    const from = nudges.get(edge.from);
    const to = nudges.get(edge.to);
    if (!from && !to) return edge;
    return {
      ...edge,
      x1: edge.x1 + (from?.dx ?? 0),
      y1: edge.y1 + (from?.dy ?? 0),
      x2: edge.x2 + (to?.dx ?? 0),
      y2: edge.y2 + (to?.dy ?? 0),
    };
  });

  return { boxes, edges, bounds: around(boxes) };
}

/**
 * A rectangle holding every box.
 *
 * Starts at the origin rather than at the leftmost box, so a drawing nobody
 * has touched keeps the coordinate space Rust laid it out in. Only a box
 * dragged above or left of the origin pushes the rectangle out, and then the
 * fit has to account for it or half the diagram would be off-screen.
 */
function around(boxes: GraphBox[]): Bounds {
  let left = 0;
  let top = 0;
  let right = 0;
  let bottom = 0;
  for (const box of boxes) {
    left = Math.min(left, box.x);
    top = Math.min(top, box.y);
    right = Math.max(right, box.x + box.w);
    bottom = Math.max(bottom, box.y + box.h);
  }
  return { x: left, y: top, width: right - left, height: bottom - top };
}

/**
 * A box and everything drawn under it, by path.
 *
 * What "fold this branch" and "drag this subtree" both need. Walked over
 * `parent` rather than over the paths, because a path is a fact about the
 * document and this is a question about the *drawing* — a box that the cap
 * left out has no descendants here, however many the document gives it.
 */
export function branch(graph: JsonGraph, path: string): string[] {
  const start = graph.boxes.find((box) => box.path === path);
  if (!start) return [];

  const under = new Map<number, GraphBox[]>();
  for (const box of graph.boxes) {
    if (box.parent === null) continue;
    const kin = under.get(box.parent);
    if (kin) kin.push(box);
    else under.set(box.parent, [box]);
  }

  const out: string[] = [];
  const queue: GraphBox[] = [start];
  while (queue.length > 0) {
    const box = queue.shift()!;
    out.push(box.path);
    for (const child of under.get(box.id) ?? []) queue.push(child);
  }
  return out;
}

/** Every box in one column, which is what "all of these" usually means. */
export function level(graph: JsonGraph, depth: number): string[] {
  return graph.boxes.filter((box) => box.depth === depth).map((box) => box.path);
}

/**
 * Of some paths, the ones worth folding: the boxes that have boxes under them.
 *
 * Folding a box with nothing under it changes nothing and un-folding it is
 * then the only way to make the count go back down, so a "fold all" that
 * included them would leave the pane claiming things are folded that are not
 * hiding anything.
 */
export function worthFolding(graph: JsonGraph, paths: readonly string[]): string[] {
  const wanted = new Set(paths);
  return graph.boxes
    .filter((box) => wanted.has(box.path) && box.boxes > 0)
    .map((box) => box.path);
}
