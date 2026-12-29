/**
 * The arithmetic behind the editor's PDF reader.
 *
 * The reader is a book: pages are bound in pairs, and moving between them
 * turns a sheet that carries one page on each side. Everything about *which*
 * pages those are is here, pure, because it is the part that is easy to get
 * subtly wrong — a sheet whose back shows the wrong page looks like a
 * rendering bug and is an arithmetic one.
 *
 * The drawing, the canvases and pdf.js itself live in `PdfViewer`.
 */

import { Size } from "./editor-image";
import { Span } from "./markdown-find";

/** How long a sheet takes to turn. The stylesheet's transition matches it. */
export const TURN_MS = 620;

export function isPdfPath(path: string): boolean {
  const name = path.split(/[\\/]/).pop() ?? "";
  const dot = name.lastIndexOf(".");
  // `> 0`, so a file called `.pdf` is a dotfile, not a document.
  return dot > 0 && name.slice(dot + 1).toLowerCase() === "pdf";
}

/**
 * Two pages at a time, or one.
 *
 * Not a preference: a spread in a pane too narrow for it is two columns of
 * text nobody can read, so the layout follows the shape of the pane.
 */
export type Layout = "spread" | "single";

/** What the open book shows: a page on each side, or nothing on that side. */
export interface Spread {
  left: number | null;
  right: number | null;
}

/**
 * How a book opens: page one alone, then pairs.
 *
 * This is the binding every physical book has — the first page is the right
 * half of the first spread, with the cover's inside facing it — and it is why
 * position zero has nothing on its left.
 */
export function spreadAt(layout: Layout, index: number, pages: number): Spread {
  const held = (page: number) => (page >= 1 && page <= pages ? page : null);
  if (layout === "single") return { left: null, right: held(index + 1) };
  if (index <= 0) return { left: null, right: held(1) };
  return { left: held(index * 2), right: held(index * 2 + 1) };
}

/** How many resting positions the book has. */
export function positions(layout: Layout, pages: number): number {
  if (pages <= 0) return 0;
  return layout === "single" ? pages : Math.floor(pages / 2) + 1;
}

/** Where a page is, so that changing layout keeps the reader's place. */
export function positionOfPage(layout: Layout, page: number): number {
  if (layout === "single") return Math.max(0, page - 1);
  return page <= 1 ? 0 : Math.floor(page / 2);
}

/**
 * The sheet that turns between two positions, and which way it goes.
 *
 * A sheet is one leaf of paper: `front` faces the reader while the book is at
 * the lower of the two positions, `back` is what is printed on its other side,
 * and `under` is what stays put while it swings. Going back is the same sheet
 * played in reverse — the leaf between two positions does not depend on the
 * direction it is crossed in — which is why one description serves both and
 * the only difference is `forward`.
 *
 * Null when the two are not neighbours: a jump to page 400 has no sheet to
 * turn, and pretending otherwise would animate one page onto an unrelated one.
 */
export interface Turn {
  front: number | null;
  back: number | null;
  under: Spread;
  forward: boolean;
}

export function turnBetween(
  layout: Layout,
  from: number,
  to: number,
  pages: number
): Turn | null {
  if (Math.abs(to - from) !== 1) return null;

  const first = Math.min(from, to);
  const leaving = spreadAt(layout, first, pages);
  const arriving = spreadAt(layout, first + 1, pages);

  // In a spread the sheet's back becomes the new left page; in single-page
  // reading the whole page turns over and its back is simply the next page.
  const front = leaving.right;
  const back = layout === "spread" ? arriving.left : arriving.right;
  if (front === null && back === null) return null;

  return {
    front,
    back,
    under: { left: leaving.left, right: arriving.right },
    forward: to > from,
  };
}

/**
 * One half of a turn: a leaf lying over half the book, swinging about the
 * spine, with one face showing.
 *
 * A turn is described as two of these rather than as a single sheet with a
 * page on each side, because a face that is never seen from behind cannot be
 * seen mirrored — and whether a browser draws the far side of a rotated
 * element correctly depends on its 3D rendering holding up through every
 * stacking context above it. Paper does the same thing: the half of the
 * travel before vertical is the right-hand page lifting, the half after is
 * the next page falling onto the left.
 */
export interface Swing {
  face: "front" | "back";
  /** Which half of the book the leaf lies over. */
  side: "left" | "right";
  /** Degrees about the spine, where zero is flat on the paper. */
  from: number;
  to: number;
}

/**
 * The swings a turn is made of, in the order they are played.
 *
 * Two for a spread; one when a single page is on screen, where the leaf lifts
 * to vertical and there is no left half for it to land on.
 */
export function swingsFor(layout: Layout, turn: Turn): Swing[] {
  const lifting: Swing = { face: "front", side: "right", from: 0, to: -90 };
  const landing: Swing = { face: "back", side: "left", from: 90, to: 0 };

  if (layout === "single") {
    // The same leaf either way: forward it lifts away, back it falls into
    // place. Its other side is off the edge of the pane in both cases.
    return [turn.forward ? lifting : { ...lifting, from: -90, to: 0 }];
  }

  return turn.forward
    ? [lifting, landing]
    : [
        { ...landing, from: 0, to: 90 },
        { ...lifting, from: -90, to: 0 },
      ];
}

/** Whether a swing is rotating away from the paper or settling onto it. */
export function isLifting(swing: Swing): boolean {
  return Math.abs(swing.to) > Math.abs(swing.from);
}

/**
 * The narrowest a page may be drawn and still be a page worth reading.
 *
 * Roughly a paperback held at arm's length. Above it a spread is simply a
 * smaller book; below it the two pages are a diagram of a book.
 */
export const MIN_READABLE = 240;

/**
 * Whether the pane can hold an open book.
 *
 * A book is two pages, so that is what the reader shows: a pane too narrow to
 * give them full height gets a smaller book, not half of one. Only when a
 * spread would draw each page narrower than anybody could read does it fall
 * back to a single page — which on the panes this editor runs in means a
 * sliver beside a terminal, and not much else.
 */
export function layoutFor(page: Size, frame: Size): Layout {
  if (page.width <= 0 || page.height <= 0) return "single";
  if (frame.width <= 0 || frame.height <= 0) return "single";
  return page.width * bookFit(page, frame, "spread") >= MIN_READABLE ? "spread" : "single";
}

/** Room left around the book, so it never touches the edges of the pane. */
const MARGIN = 0.94;

/**
 * The scale at which the book fills the pane.
 *
 * Unlike an image's fit this may enlarge: a PDF page is a measurement in
 * points, not a picture at a natural size, and a reader that showed an A5
 * booklet at a third of the window would be obeying a rule that is about
 * photographs.
 */
export function bookFit(page: Size, frame: Size, layout: Layout): number {
  if (page.width <= 0 || page.height <= 0) return 1;
  if (frame.width <= 0 || frame.height <= 0) return 1;
  const columns = layout === "spread" ? 2 : 1;
  return Math.min(
    (frame.width * MARGIN) / (page.width * columns),
    (frame.height * MARGIN) / page.height
  );
}

/**
 * One line of the document's own contents.
 *
 * Flat, with the nesting kept as a number: the panel draws a list, and a tree
 * of components to render something that is only ever indented text is a tree
 * to keep in step with for no reading of it.
 */
export interface Heading {
  title: string;
  /** Where it goes, or null for an entry whose destination is broken. */
  page: number | null;
  depth: number;
}

/** What pdf.js hands back: a title, children, and a destination we resolve. */
export interface OutlineNode<T> {
  title: string;
  items?: OutlineNode<T>[];
  dest?: T;
}

/**
 * The outline as a list, deepest nesting last, in reading order.
 *
 * `pageOf` is passed in rather than resolved here because resolving a
 * destination is a question for the document — this is the part that can be
 * read and tested without one.
 */
export function flattenOutline<T>(
  nodes: OutlineNode<T>[],
  pageOf: (node: OutlineNode<T>) => number | null,
  depth = 0
): Heading[] {
  const out: Heading[] = [];
  for (const node of nodes) {
    const title = node.title.trim();
    // An untitled entry is a line nobody can click on with any expectation,
    // but its children may be perfectly good ones.
    if (title) out.push({ title, page: pageOf(node), depth });
    if (node.items?.length) {
      out.push(...flattenOutline(node.items, pageOf, title ? depth + 1 : depth));
    }
  }
  return out;
}

/** A rectangle on a drawn page, in the pixels it is drawn at. */
export interface Box {
  left: number;
  top: number;
  width: number;
  height: number;
}

/** Where a link sits on the page, and what it does. */
export interface Hotspot extends Box {
  /** A page in this document, or an address outside it. */
  page: number | null;
  url: string | null;
}

/**
 * A rectangle in the shape CSS wants, from the one pdf.js gives.
 *
 * The corners arrive in whatever order the file wrote them — PDF measures up
 * from the bottom left, so "y1" is often the larger number — and a box
 * described by subtracting them in the wrong order is a link that is
 * somewhere else, or nowhere.
 */
export function boxFromRect(rect: number[]): Box {
  const [x1 = 0, y1 = 0, x2 = 0, y2 = 0] = rect;
  return {
    left: Math.min(x1, x2),
    top: Math.min(y1, y2),
    width: Math.abs(x2 - x1),
    height: Math.abs(y2 - y1),
  };
}

/**
 * A run of text on a page, with where it sits on it.
 *
 * pdf.js hands a page back as pieces like this rather than as a string: a
 * PDF has no sentences, only glyphs placed at coordinates, and what looks
 * like a line is however many runs the file happened to be written in.
 */
export interface TextPiece {
  str: string;
  /** Measured as the page measures itself: up from the bottom left. */
  x: number;
  y: number;
  width: number;
  height: number;
}

/** A page as one string, and where each piece started in it. */
export interface PageText {
  text: string;
  starts: number[];
  pieces: TextPiece[];
}

/**
 * The pieces of a page joined into something that can be searched.
 *
 * A line break becomes a space rather than nothing, so that a word ending
 * one line and a word starting the next are two words — otherwise searching
 * for "the end" finds nothing and searching for "endthe" finds something.
 */
export function joinPieces(pieces: { str: string; hasEOL?: boolean }[]): {
  text: string;
  starts: number[];
} {
  const starts: number[] = [];
  let text = "";
  for (const piece of pieces) {
    starts.push(text.length);
    text += piece.str;
    if (piece.hasEOL) text += " ";
  }
  return { text, starts };
}

/** Part of one piece, as character offsets into it. */
export interface PieceRange {
  index: number;
  from: number;
  to: number;
}

/**
 * The pieces a match falls in, and which part of each it covers.
 *
 * A match is a range in the joined text and the page knows nothing about it:
 * a phrase can begin in one run of glyphs and end in another, several lines
 * down, so highlighting it means one box per piece it crosses.
 */
export function piecesIn(page: PageText, span: Span): PieceRange[] {
  const ranges: PieceRange[] = [];
  page.pieces.forEach((piece, index) => {
    const start = page.starts[index];
    const end = start + piece.str.length;
    if (end <= span.start || start >= span.end) return;
    ranges.push({
      index,
      from: Math.max(span.start - start, 0),
      to: Math.min(span.end - start, piece.str.length),
    });
  });
  return ranges;
}

/**
 * The part of a piece's box that holds characters `from` to `to`.
 *
 * By proportion of the characters, because the width of each glyph is in the
 * font rather than in the text layer. It puts the highlight within a glyph or
 * two of the word, which is what a highlight has to do; it is not a claim
 * about where the glyphs are.
 */
export function sliceBox(box: Box, range: PieceRange, length: number): Box {
  if (length <= 0) return box;
  return {
    left: box.left + (box.width * range.from) / length,
    top: box.top,
    width: (box.width * (range.to - range.from)) / length,
    height: box.height,
  };
}

/** Where a match is, for stepping through the document in order. */
export interface Found {
  page: number;
  span: Span;
}

export const MIN_CONTENTS = 150;
export const MAX_CONTENTS = 460;

/**
 * How wide the contents may be dragged, given what is left for the book.
 *
 * The panel is a fixed width and the book takes the rest, so without the
 * second limit a wide drag squeezes the pages down to nothing — and a
 * contents panel is only useful next to something to read.
 */
export function contentsWidth(wanted: number, beside: number): number {
  const room = Math.max(MIN_CONTENTS, beside - MIN_READABLE);
  return Math.min(Math.max(wanted, MIN_CONTENTS), Math.min(MAX_CONTENTS, room));
}

/** What pdf.js wants: the file's bytes, from the base64 the backend sent. */
export function pdfBytes(base64: string): Uint8Array {
  const binary = atob(base64);
  const bytes = new Uint8Array(binary.length);
  for (let at = 0; at < binary.length; at += 1) bytes[at] = binary.charCodeAt(at);
  return bytes;
}

/** `Page 7 of 128`, or the pair a spread is showing. */
export function pageLabel(spread: Spread, pages: number): string {
  const { left, right } = spread;
  if (left !== null && right !== null) return `${left}–${right} of ${pages}`;
  const one = left ?? right;
  return one === null ? `${pages} pages` : `${one} of ${pages}`;
}
