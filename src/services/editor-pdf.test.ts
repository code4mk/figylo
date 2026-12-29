/**
 * The arithmetic behind the PDF reader.
 *
 * The binding is the part worth testing: which pages face each other, which
 * leaf lies between two positions and what is printed on its back. A sheet
 * that turns to reveal the wrong page looks like a rendering fault and is a
 * counting one.
 */

import assert from "node:assert/strict";
import {
  bookFit,
  boxFromRect,
  contentsWidth,
  flattenOutline,
  isLifting,
  isPdfPath,
  joinPieces,
  layoutFor,
  MAX_CONTENTS,
  MIN_CONTENTS,
  MIN_READABLE,
  pageLabel,
  pdfBytes,
  piecesIn,
  positionOfPage,
  positions,
  sliceBox,
  spreadAt,
  swingsFor,
  turnBetween,
} from "./editor-pdf";
import { matchSpans } from "./markdown-find";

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

console.log("editor-pdf");

test("a .pdf is a document; a dotfile named .pdf is not", () => {
  assert.equal(isPdfPath("/docs/report.pdf"), true);
  assert.equal(isPdfPath("/docs/REPORT.PDF"), true);
  assert.equal(isPdfPath("/docs/report.pdf.txt"), false);
  assert.equal(isPdfPath("/docs/.pdf"), false);
  // A folder called `notes.pdf` holding a README is not a document either.
  assert.equal(isPdfPath("/notes.pdf/README"), false);
});

test("the book opens on page one alone, then pairs", () => {
  const pages = 8;
  assert.deepEqual(spreadAt("spread", 0, pages), { left: null, right: 1 });
  assert.deepEqual(spreadAt("spread", 1, pages), { left: 2, right: 3 });
  assert.deepEqual(spreadAt("spread", 2, pages), { left: 4, right: 5 });
  assert.deepEqual(spreadAt("spread", 3, pages), { left: 6, right: 7 });
  // The last leaf of an eight-page book has nothing facing it.
  assert.deepEqual(spreadAt("spread", 4, pages), { left: 8, right: null });
});

test("reading one page at a time is one page per position", () => {
  assert.deepEqual(spreadAt("single", 0, 3), { left: null, right: 1 });
  assert.deepEqual(spreadAt("single", 2, 3), { left: null, right: 3 });
  assert.deepEqual(spreadAt("single", 3, 3), { left: null, right: null });
});

test("the number of positions matches the pages there are", () => {
  assert.equal(positions("spread", 0), 0);
  assert.equal(positions("spread", 1), 1);
  assert.equal(positions("spread", 2), 2);
  assert.equal(positions("spread", 3), 2);
  assert.equal(positions("spread", 4), 3);
  assert.equal(positions("single", 5), 5);
  assert.equal(positions("single", 0), 0);
});

test("every page has a position, and it is one that shows it", () => {
  const pages = 9;
  for (const layout of ["spread", "single"] as const) {
    for (let page = 1; page <= pages; page += 1) {
      const at = positionOfPage(layout, page);
      const spread = spreadAt(layout, at, pages);
      assert.ok(
        spread.left === page || spread.right === page,
        `${layout}: page ${page} is not in position ${at}`
      );
    }
  }
});

test("the turning sheet carries the right page on each side", () => {
  // Leaving 2–3 for 4–5: the sheet showing 3 turns over to become 4, while
  // 2 stays on the left and 5 arrives on the right.
  const turn = turnBetween("spread", 1, 2, 8);
  assert.deepEqual(turn, {
    front: 3,
    back: 4,
    under: { left: 2, right: 5 },
    forward: true,
  });
});

test("going back is the same leaf, played the other way", () => {
  const forward = turnBetween("spread", 1, 2, 8);
  const back = turnBetween("spread", 2, 1, 8);
  assert.ok(forward && back);
  assert.equal(back.front, forward.front);
  assert.equal(back.back, forward.back);
  assert.deepEqual(back.under, forward.under);
  assert.equal(back.forward, false);
});

test("opening the cover turns a sheet with nothing on its front's left", () => {
  const turn = turnBetween("spread", 0, 1, 8);
  assert.deepEqual(turn, {
    front: 1,
    back: 2,
    under: { left: null, right: 3 },
    forward: true,
  });
});

test("one page at a time turns over to the next", () => {
  assert.deepEqual(turnBetween("single", 0, 1, 4), {
    front: 1,
    back: 2,
    under: { left: null, right: 2 },
    forward: true,
  });
});

test("a jump has no sheet to turn", () => {
  assert.equal(turnBetween("spread", 0, 7, 40), null);
  assert.equal(turnBetween("spread", 3, 3, 40), null);
  // And neither has a turn past the end, where there is no paper.
  assert.equal(turnBetween("spread", 4, 5, 8), null);
});

test("a turn is the right page lifting, then the next falling on the left", () => {
  const turn = turnBetween("spread", 1, 2, 8);
  assert.ok(turn);
  assert.deepEqual(swingsFor("spread", turn), [
    { face: "front", side: "right", from: 0, to: -90 },
    { face: "back", side: "left", from: 90, to: 0 },
  ]);
});

test("going back plays the halves in the other order, each reversed", () => {
  const turn = turnBetween("spread", 2, 1, 8);
  assert.ok(turn);
  assert.deepEqual(swingsFor("spread", turn), [
    { face: "back", side: "left", from: 0, to: 90 },
    { face: "front", side: "right", from: -90, to: 0 },
  ]);
});

test("one page at a time is one half-swing: the other half is off the pane", () => {
  const forward = turnBetween("single", 0, 1, 4);
  const back = turnBetween("single", 1, 0, 4);
  assert.ok(forward && back);
  assert.deepEqual(swingsFor("single", forward), [
    { face: "front", side: "right", from: 0, to: -90 },
  ]);
  assert.deepEqual(swingsFor("single", back), [
    { face: "front", side: "right", from: -90, to: 0 },
  ]);
});

test("no half-swing ever turns a leaf past its own edge", () => {
  // The guarantee that replaced `backface-visibility`: a face that stays
  // within a quarter turn of flat is never seen from behind, so it can never
  // be drawn mirrored — which is what a flattened 3D context would do to it.
  for (const layout of ["spread", "single"] as const) {
    for (const [from, to] of [
      [0, 1],
      [1, 2],
      [2, 1],
      [1, 0],
    ]) {
      const turn = turnBetween(layout, from, to, 9);
      if (!turn) continue;
      for (const swing of swingsFor(layout, turn)) {
        assert.ok(Math.abs(swing.from) <= 90, `${layout} ${from}->${to}: ${swing.from}`);
        assert.ok(Math.abs(swing.to) <= 90, `${layout} ${from}->${to}: ${swing.to}`);
        // And every swing moves: a half-turn of nothing is a dropped frame.
        assert.notEqual(swing.from, swing.to);
      }
    }
  }
});

test("a leaf lifts away from the paper, or settles onto it, never neither", () => {
  assert.equal(isLifting({ face: "front", side: "right", from: 0, to: -90 }), true);
  assert.equal(isLifting({ face: "front", side: "right", from: -90, to: 0 }), false);
  assert.equal(isLifting({ face: "back", side: "left", from: 0, to: 90 }), true);
  assert.equal(isLifting({ face: "back", side: "left", from: 90, to: 0 }), false);
});

test("a narrow pane gets a smaller book, not half of one", () => {
  const a4 = { width: 595, height: 842 };
  assert.equal(layoutFor(a4, { width: 1200, height: 800 }), "spread");
  // Not enough height for two full-size pages, so they are drawn smaller —
  // still two.
  assert.equal(layoutFor(a4, { width: 700, height: 600 }), "spread");
  // A slide deck is wide, and two of them in the same pane are still a book.
  assert.equal(layoutFor({ width: 960, height: 540 }, { width: 900, height: 600 }), "spread");
});

test("a pane too narrow to read a spread in falls back to one page", () => {
  const a4 = { width: 595, height: 842 };
  // Each page would be about 130px across here: a diagram of a book.
  assert.equal(layoutFor(a4, { width: 280, height: 700 }), "single");

  // The boundary is where a page stops being readable, and it is the page's
  // drawn width that decides — so the rule holds for any page shape.
  const narrow = layoutFor(a4, { width: 620, height: 900 });
  assert.equal(narrow, "spread");
  assert.ok(a4.width * bookFit(a4, { width: 620, height: 900 }, "spread") >= MIN_READABLE);
});

test("before the first layout pass there is no frame, and no spread either", () => {
  assert.equal(layoutFor({ width: 595, height: 842 }, { width: 0, height: 0 }), "single");
  assert.equal(layoutFor({ width: 0, height: 0 }, { width: 900, height: 600 }), "single");
});

test("the book fills the pane, enlarging a small page if it has to", () => {
  const a5 = { width: 420, height: 595 };
  const scale = bookFit(a5, { width: 1200, height: 900 }, "single");
  assert.ok(scale > 1, `a small page should grow to fit, got ${scale}`);
  assert.ok(a5.height * scale <= 900, "and still fit inside the pane");

  // A spread is two pages wide, so it is the width that binds first here.
  const spread = bookFit(a5, { width: 1200, height: 900 }, "spread");
  assert.ok(spread < scale);
  assert.ok(a5.width * 2 * spread <= 1200);

  // No frame yet: a scale of 1 rather than a division by zero.
  assert.equal(bookFit(a5, { width: 0, height: 0 }, "single"), 1);
  assert.equal(bookFit({ width: 0, height: 0 }, { width: 10, height: 10 }, "single"), 1);
});

test("the label says what is on screen", () => {
  assert.equal(pageLabel({ left: 2, right: 3 }, 40), "2–3 of 40");
  assert.equal(pageLabel({ left: null, right: 1 }, 40), "1 of 40");
  assert.equal(pageLabel({ left: 40, right: null }, 40), "40 of 40");
  assert.equal(pageLabel({ left: null, right: null }, 40), "40 pages");
});

test("the contents flatten into indented lines, in reading order", () => {
  const outline = [
    { title: "Front matter", dest: 1 },
    {
      title: "Part one",
      dest: 5,
      items: [
        { title: "A chapter", dest: 6 },
        { title: "Another", dest: 20, items: [{ title: "A section", dest: 22 }] },
      ],
    },
  ];
  assert.deepEqual(
    flattenOutline(outline, (node) => node.dest ?? null),
    [
      { title: "Front matter", page: 1, depth: 0 },
      { title: "Part one", page: 5, depth: 0 },
      { title: "A chapter", page: 6, depth: 1 },
      { title: "Another", page: 20, depth: 1 },
      { title: "A section", page: 22, depth: 2 },
    ]
  );
});

test("an entry that goes nowhere is still a line; an unnamed one is not", () => {
  const outline = [
    { title: "  ", dest: 3, items: [{ title: "Kept", dest: 4 }] },
    { title: "Broken", items: [] },
  ];
  assert.deepEqual(
    flattenOutline(outline, (node) => node.dest ?? null),
    [
      // The blank entry's child does not lose a level for its parent's sake.
      { title: "Kept", page: 4, depth: 0 },
      { title: "Broken", page: null, depth: 0 },
    ]
  );
});

test("a link's box survives corners given in any order", () => {
  // PDF measures up from the bottom left, so a converted rectangle often
  // arrives with its larger y first.
  assert.deepEqual(boxFromRect([72, 400, 300, 380]), {
    left: 72,
    top: 380,
    width: 228,
    height: 20,
  });
  assert.deepEqual(boxFromRect([300, 380, 72, 400]), {
    left: 72,
    top: 380,
    width: 228,
    height: 20,
  });
  // A degenerate rectangle is a box with no area, not a negative one.
  assert.deepEqual(boxFromRect([10, 10, 10, 10]), {
    left: 10,
    top: 10,
    width: 0,
    height: 0,
  });
});

test("a page joins into text a search can cross lines in", () => {
  const joined = joinPieces([
    { str: "The quick" },
    { str: " brown fox", hasEOL: true },
    { str: "jumps over" },
  ]);
  // The line break is a space: the fox jumps, it does not foxjump.
  assert.equal(joined.text, "The quick brown fox jumps over");
  assert.deepEqual(joined.starts, [0, 9, 20]);
  assert.deepEqual(matchSpans(joined.text, "fox jumps"), [{ start: 16, end: 25 }]);
});

test("a match that crosses pieces is one box per piece it crosses", () => {
  const page = {
    text: "The quick brown fox jumps over",
    starts: [0, 9, 20],
    pieces: [
      { str: "The quick", x: 0, y: 0, width: 90, height: 10 },
      { str: " brown fox", x: 0, y: 0, width: 100, height: 10 },
      { str: "jumps over", x: 0, y: 0, width: 100, height: 10 },
    ],
  };
  // "fox jumps": the last three characters of the second piece, then the
  // first five of the third.
  assert.deepEqual(piecesIn(page, { start: 16, end: 25 }), [
    { index: 1, from: 7, to: 10 },
    { index: 2, from: 0, to: 5 },
  ]);
  // A match inside one piece stays inside it.
  assert.deepEqual(piecesIn(page, { start: 4, end: 9 }), [{ index: 0, from: 4, to: 9 }]);
  // A piece the match merely touches the edge of is not part of it.
  assert.deepEqual(piecesIn(page, { start: 0, end: 9 }), [{ index: 0, from: 0, to: 9 }]);
});

test("a highlight covers the characters it matched, not the whole run", () => {
  const box = { left: 100, top: 50, width: 80, height: 12 };
  assert.deepEqual(sliceBox(box, { index: 0, from: 2, to: 6 }, 8), {
    left: 120,
    top: 50,
    width: 40,
    height: 12,
  });
  // The whole run when it is the whole run.
  assert.deepEqual(sliceBox(box, { index: 0, from: 0, to: 8 }, 8), box);
  // An empty piece has no proportions to take: the box is left alone rather
  // than divided by zero.
  assert.deepEqual(sliceBox(box, { index: 0, from: 0, to: 0 }, 0), box);
});

test("the contents can be dragged wider, but not over the book", () => {
  // Plenty of room: the drag is the width.
  assert.equal(contentsWidth(300, 1200), 300);
  // Narrower than a panel can usefully be, and wider than one should get.
  assert.equal(contentsWidth(40, 1200), MIN_CONTENTS);
  assert.equal(contentsWidth(900, 1200), MAX_CONTENTS);
  // A drag that would leave less than a readable page stops where it does.
  assert.equal(contentsWidth(400, 500), 500 - MIN_READABLE);
  // And in a pane with no room at all the panel keeps its minimum rather
  // than collapsing to a line.
  assert.equal(contentsWidth(400, 200), MIN_CONTENTS);
});

test("the bytes come back out of the base64 they were sent in", () => {
  // `%PDF-1.7`, which is how every PDF starts.
  const bytes = pdfBytes("JVBERi0xLjc=");
  assert.deepEqual(Array.from(bytes), [0x25, 0x50, 0x44, 0x46, 0x2d, 0x31, 0x2e, 0x37]);
});

if (failures > 0) {
  console.error(`\n${failures} failing`);
  process.exit(1);
}
console.log("  all passing");
