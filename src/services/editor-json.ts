/**
 * The JSON viewer, as the window sees it.
 *
 * Everything here is a wrapper over `src-tauri/src/json/`. The parse, the
 * windows and the graph's layout are Rust; this file is the six commands that
 * reach them, the shapes that come back, and the arithmetic that decides which
 * rows are on screen.
 *
 * **There is no tree on this side.** That is the whole design and it is easy to
 * undo by accident: a cache of "the rows I have fetched" is useful and a copy
 * of the document is not, and the difference between them is whether anything
 * ever holds the children of a node nobody has expanded. `json/mod.rs` has the
 * argument in full — the short version is that a 40MB file and a 4KB file are
 * meant to put the same traffic on the wire and cost the webview the same
 * memory, and they only do while this file stays a client.
 */

import { invoke } from "@tauri-apps/api/core";

export type JsonKind = "object" | "array" | "string" | "number" | "boolean" | "null";

/** One line of the tree. Mirrors `Row` in `json/mod.rs`. */
export interface JsonRow {
  /** The arena index. Quote it back to ask about this node. */
  id: number;
  /** `$.scripts["test:unit"]` — the identity that survives a re-parse. */
  path: string;
  /** `null` inside an array, where the position names it. */
  key: string | null;
  kind: JsonKind;
  /** The value, for a scalar; the size, for a container. */
  preview: string;
  line: number;
  children: number;
  truncated: boolean;
}

export interface JsonFailure {
  message: string;
  line: number;
  column: number;
}

export interface JsonOpened {
  ok: boolean;
  error: JsonFailure | null;
  nodes: number;
  bytes: number;
  root: JsonRow | null;
  lines: number;
}

export interface JsonWindow {
  rows: JsonRow[];
  total: number;
  /** The path no longer names anything — ordinary after an edit. */
  gone: boolean;
}

export interface JsonHit {
  id: number;
  path: string;
  line: number;
  preview: string;
  inKey: boolean;
}

export interface JsonFound {
  hits: JsonHit[];
  total: number;
}

export interface GraphRow {
  key: string | null;
  kind: JsonKind;
  preview: string;
  /** Offset from the box's top. */
  y: number;
  /** The id of the box this row's value is drawn as, when it is one. */
  child: number | null;
}

export interface GraphBox {
  id: number;
  path: string;
  label: string;
  kind: JsonKind;
  x: number;
  y: number;
  w: number;
  h: number;
  rows: GraphRow[];
  /** Children the box had no room to draw as rows. */
  hidden: number;
  /** Child boxes somebody put away by hand, and so the number to offer back. */
  hiddenBoxes: number;
  line: number;
  /** Folded shut: its own rows are drawn, nothing under it is. */
  collapsed: boolean;
  /** Container children, which is what folding would hide. Zero means there
      is nothing to fold and no chevron to draw. */
  boxes: number;
  /** Which column this is in; the root is 0. */
  depth: number;
  /** The box this one hangs off, by id. `null` for the root. */
  parent: number | null;
}

export interface GraphEdge {
  from: number;
  to: number;
  x1: number;
  y1: number;
  x2: number;
  y2: number;
}

export interface JsonGraph {
  boxes: GraphBox[];
  edges: GraphEdge[];
  width: number;
  height: number;
  omitted: number;
}

/* ─── The commands ───────────────────────────────────────────────────────── */

/**
 * Parses `text` and keeps it under `id`, replacing anything already there.
 *
 * A file that will not parse is a resolved answer with `ok: false`, not a
 * rejection: a document being typed into is invalid for most of the time
 * somebody is editing it, and a thrown error per keystroke is not a way to
 * say so.
 */
export function jsonOpen(id: string, text: string): Promise<JsonOpened> {
  return invoke<JsonOpened>("json_open", { id, text });
}

export function jsonRows(
  id: string,
  path: string,
  offset: number,
  limit: number
): Promise<JsonWindow> {
  return invoke<JsonWindow>("json_rows", { id, path, offset, limit });
}

export function jsonSearch(id: string, query: string, limit: number): Promise<JsonFound> {
  return invoke<JsonFound>("json_search", { id, query, limit });
}

/**
 * The subtree at `path`, laid out, with `collapsed` folded and `hidden` gone.
 *
 * Both sets go over on every call rather than being remembered in Rust: what
 * somebody has folded or put away is something they did to a pane, and the
 * pane is this side's. It has to be *known* over there, though, because a
 * folded or hidden subtree takes no room and the boxes beside it move up —
 * doing either in the webview would leave the gaps where they used to be.
 */
export function jsonGraph(
  id: string,
  path: string,
  collapsed: string[],
  hidden: string[]
): Promise<JsonGraph | null> {
  return invoke<JsonGraph | null>("json_graph", { id, path, collapsed, hidden });
}

/** The raw text of one value, for copying it out whole. */
export function jsonText(id: string, path: string): Promise<string | null> {
  return invoke<string | null>("json_text", { id, path });
}

export function jsonClose(id: string): Promise<void> {
  return invoke("json_close", { id });
}

/* ─── What is on screen ──────────────────────────────────────────────────── */

/**
 * One row's height, in pixels.
 *
 * A constant rather than a measurement, and every row is this tall whatever is
 * in it. That is what makes the list virtual: the row at a given scroll offset
 * is a division, and the height of ten thousand rows is a multiplication. A
 * list with rows of differing heights has to measure them all to know how tall
 * it is, which means rendering them all, which is the thing being avoided.
 *
 * It is in `styles.css` as well, and the two have to agree. A test asserts the
 * number appears there.
 */
export const ROW_HEIGHT = 22;

/** How many rows one expansion asks for. */
export const PAGE = 200;

/**
 * The most rows the flattener will produce before it stops.
 *
 * Reached by expanding a handful of large arrays, not by any one of them. Past
 * this the list is not a thing anybody is reading and the cost of flattening it
 * on every scroll is real, so it stops and the pane says it stopped.
 */
export const MAX_VISIBLE = 20_000;

/**
 * A line of the list: a value, or the end of a page of them.
 *
 * The second one is why this is a union. A container reports how many
 * children it has, and a window brings back at most a page of them — so an
 * array of fifty thousand expands to two hundred rows and *something that
 * says so*. Without it the tree silently showed the first page and looked
 * complete, which is the worst of the three possible behaviours.
 */
export type VisibleRow =
  | {
      kind: "value";
      row: JsonRow;
      depth: number;
      /** Whether this container is open. False for every scalar. */
      open: boolean;
    }
  | {
      kind: "more";
      /** The container these belong to. */
      path: string;
      depth: number;
      shown: number;
      total: number;
    };

/**
 * The rows to draw, given what is expanded and what has been fetched.
 *
 * Depth-first, because that is the order a tree reads in. A container that is
 * expanded but whose children have not arrived contributes itself and nothing
 * else — the fetch is in flight and the row below will appear when it lands,
 * which is better than a spinner that pushes everything down and then pulls it
 * back up.
 */
export function flatten(
  root: JsonRow,
  loaded: Map<string, JsonRow[]>,
  expanded: ReadonlySet<string>
): { rows: VisibleRow[]; capped: boolean } {
  const rows: VisibleRow[] = [];
  let capped = false;

  const walk = (row: JsonRow, depth: number) => {
    if (rows.length >= MAX_VISIBLE) {
      capped = true;
      return;
    }
    const isContainer = row.kind === "object" || row.kind === "array";
    const open = isContainer && expanded.has(row.path);
    const children = open ? loaded.get(row.path) : undefined;
    rows.push({ kind: "value", row, depth, open });
    if (!open || !children) return;
    for (const child of children) walk(child, depth + 1);
    if (children.length < row.children) {
      rows.push({
        kind: "more",
        path: row.path,
        depth: depth + 1,
        shown: children.length,
        total: row.children,
      });
    }
  };

  walk(root, 0);
  return { rows, capped };
}

export interface Slice {
  /** First row to render. */
  start: number;
  /** One past the last. */
  end: number;
  /** Blank space standing in for the rows above `start`. */
  padTop: number;
  padBottom: number;
}

/**
 * Which rows a scrolled viewport actually needs.
 *
 * `overscan` is rows drawn beyond the edges so that a fast scroll does not
 * show a band of nothing before React catches up. Three is enough at this row
 * height and is cheap; thirty would be most of a screen.
 *
 * `rowHeight` is a parameter because the CSV pane is the same long list of
 * fixed-height rows at a height of its own.
 */
export function sliceFor(
  count: number,
  scrollTop: number,
  viewport: number,
  overscan = 3,
  rowHeight = ROW_HEIGHT
): Slice {
  if (count <= 0) return { start: 0, end: 0, padTop: 0, padBottom: 0 };

  /*
    Clamped to the list as well as to zero.

    A browser keeps `scrollTop` inside the content, so this looks unreachable
    — until the document is re-parsed into a shorter one while the pane is
    scrolled to the bottom. For the frame before the scroll position is
    corrected, `start` would be past `end`, and the padding above would claim
    more height than the whole list has.
  */
  const first = Math.min(
    Math.max(0, Math.floor(scrollTop / rowHeight) - overscan),
    Math.max(0, count - 1)
  );
  const visible = Math.ceil(viewport / rowHeight) + overscan * 2;
  const end = Math.min(count, first + visible);
  return {
    start: first,
    end,
    padTop: first * rowHeight,
    padBottom: Math.max(0, (count - end) * rowHeight),
  };
}

/**
 * The parent of a path, or `null` for the root.
 *
 * Written against the grammar `json/mod.rs` produces — `.key`, `["key"]`,
 * `[0]` — rather than by splitting on a character, because a key may contain
 * any of them.
 */
export function parentPath(path: string): string | null {
  if (path === "$" || !path.startsWith("$")) return null;

  let cut = -1;
  let at = 1;
  while (at < path.length) {
    const char = path[at];
    if (char === ".") {
      cut = at;
      at += 1;
      while (at < path.length && path[at] !== "." && path[at] !== "[") at += 1;
    } else if (char === "[") {
      cut = at;
      at += 1;
      if (path[at] === '"') {
        at += 1;
        while (at < path.length && path[at] !== '"') {
          at += path[at] === "\\" ? 2 : 1;
        }
        at += 1;
      }
      while (at < path.length && path[at] !== "]") at += 1;
      at += 1;
    } else {
      return null;
    }
  }
  return cut <= 0 ? "$" : path.slice(0, cut);
}

/**
 * Every ancestor of `path`, roots first — what has to be open for a search hit
 * to be visible in the tree.
 */
export function ancestorsOf(path: string): string[] {
  const out: string[] = [];
  let current = parentPath(path);
  while (current) {
    out.push(current);
    current = parentPath(current);
  }
  return out.reverse();
}

/**
 * Where a path sits in the visible list, or -1.
 *
 * What "scroll to the thing I just revealed" needs. It is a scan rather than
 * a map because the list is rebuilt on every expansion and a map would be
 * rebuilt with it, for a lookup that happens when somebody clicks.
 */
export function indexOfPath(rows: VisibleRow[], path: string): number {
  return rows.findIndex((entry) => entry.kind === "value" && entry.row.path === path);
}

/** A run of text, matched or not, for drawing the find highlight. */
export interface Mark {
  text: string;
  hit: boolean;
}

/**
 * Splits `text` into alternating plain and matched runs.
 *
 * Case-insensitive and trimmed, which is what `Document::search` in Rust
 * does — this is only ever painting what that already decided, so the two
 * have to agree about what counts as a match.
 *
 * Where lowercasing changes the *length* of the text this gives up and
 * returns the whole string unmarked. `"İ".toLowerCase()` is two characters,
 * and once the lowercased copy has drifted from the original, an offset found
 * in one is the wrong offset in the other — which would cut a string in the
 * middle of a character. Not finding a highlight is a disappointment; slicing
 * somebody's Bangla in half is a bug.
 */
export function marks(text: string, query: string): Mark[] {
  const whole: Mark[] = [{ text, hit: false }];
  const needle = query.trim().toLowerCase();
  const hay = text.toLowerCase();
  if (needle.length === 0 || hay.length !== text.length) return whole;

  const out: Mark[] = [];
  let at = 0;
  for (;;) {
    const found = hay.indexOf(needle, at);
    if (found < 0) break;
    if (found > at) out.push({ text: text.slice(at, found), hit: false });
    out.push({ text: text.slice(found, found + needle.length), hit: true });
    at = found + needle.length;
  }
  if (out.length === 0) return whole;
  if (at < text.length) out.push({ text: text.slice(at), hit: false });
  return out;
}

/** `1,482` — thousands separated, because these numbers get large. */
export function count(value: number): string {
  return value.toLocaleString("en-US");
}
