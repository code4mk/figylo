/**
 * The arithmetic behind the CSV preview.
 *
 * The parser is the half worth testing: quoting, line endings and ragged
 * records are where a table quietly shows the wrong thing — a row shifted one
 * column over reads as data, not as a bug.
 */

import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import {
  columnWidths,
  delimiterFor,
  draggedWidth,
  isCsvName,
  matchingRows,
  MAX_COLUMN,
  MAX_ROWS,
  MIN_COLUMN,
  numericColumns,
  parseCsv,
  revealRow,
  ROW_HEIGHT,
  rowSlice,
} from "./editor-csv";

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

console.log("editor-csv");

test("a .csv and a .tsv are tables, a .json is not", () => {
  assert.equal(isCsvName("totals.csv"), true);
  assert.equal(isCsvName("TOTALS.CSV"), true);
  assert.equal(isCsvName("export.tsv"), true);
  assert.equal(isCsvName("package.json"), false);
  // A dotfile is a dotfile, not a table with an empty name.
  assert.equal(isCsvName(".csv"), false);
});

test("a .tsv is tab-separated by name", () => {
  assert.equal(delimiterFor("export.tsv", "a,b,c\n1,2,3\n"), "\t");
});

test("a semicolon export is sniffed rather than taken for commas", () => {
  assert.equal(delimiterFor("euro.csv", "name;amount\nBrot;1,20\n"), ";");
  assert.equal(delimiterFor("plain.csv", "name,amount\nBread,1.20\n"), ",");
});

test("delimiters inside quotes don't vote", () => {
  assert.equal(delimiterFor("notes.csv", '"a;b;c;d;e",second\n"f;g",third\n'), ",");
});

test("a file with no delimiter at all is one column of commas", () => {
  assert.equal(delimiterFor("list.csv", "alpha\nbeta\n"), ",");
});

test("header and rows come apart, and rows know their line", () => {
  const table = parseCsv("name,qty\napples,3\npears,4\n", ",");
  assert.deepEqual(table.header?.cells, ["name", "qty"]);
  assert.equal(table.rows.length, 2);
  assert.deepEqual(table.rows[0], { line: 2, index: 1, cells: ["apples", "3"] });
  assert.deepEqual(table.rows[1], { line: 3, index: 2, cells: ["pears", "4"] });
  assert.equal(table.columns, 2);
  assert.equal(table.ragged, null);
  assert.equal(table.truncated, false);
});

test("a quoted field keeps its delimiter, and \"\" is one quote", () => {
  const table = parseCsv('a,b\n"Doe, John","say ""hi"""\n', ",");
  assert.deepEqual(table.rows[0].cells, ["Doe, John", 'say "hi"']);
});

test("a newline inside quotes stays in the field and still counts as a line", () => {
  const table = parseCsv('a,b\n"two\nlines",x\nlast,y\n', ",");
  assert.deepEqual(table.rows[0].cells, ["two\nlines", "x"]);
  // The record after the embedded break starts on line 4, not line 3.
  assert.equal(table.rows[1].line, 4);
});

test("CRLF is one break", () => {
  const table = parseCsv("a,b\r\n1,2\r\n3,4\r\n", ",");
  assert.equal(table.rows.length, 2);
  assert.deepEqual(table.rows[0].cells, ["1", "2"]);
  assert.equal(table.rows[1].line, 3);
});

test("a file that doesn't end in a newline keeps its last row", () => {
  const table = parseCsv("a,b\n1,2", ",");
  assert.equal(table.rows.length, 1);
  assert.deepEqual(table.rows[0].cells, ["1", "2"]);
});

test("empty fields survive, including a trailing one", () => {
  const table = parseCsv("a,b,c\n1,,\n", ",");
  assert.deepEqual(table.rows[0].cells, ["1", "", ""]);
});

test("an empty file is a table with nothing in it", () => {
  const table = parseCsv("", ",");
  assert.equal(table.header, null);
  assert.deepEqual(table.rows, []);
  assert.equal(table.columns, 0);
});

test("a record wider or narrower than the header is reported, not dropped", () => {
  const table = parseCsv("a,b\n1,2\n3,4,5\n", ",");
  assert.equal(table.rows.length, 2);
  assert.equal(table.ragged?.line, 3);
  // The widest record decides the column count, so nothing is hidden.
  assert.equal(table.columns, 3);
});

test("the parse stops at the cap and says so", () => {
  const source = `a,b\n${"1,2\n".repeat(MAX_ROWS + 50)}`;
  const table = parseCsv(source, ",");
  assert.equal(table.rows.length, MAX_ROWS);
  assert.equal(table.truncated, true);
});

test("a file exactly at the cap is not called truncated", () => {
  const source = `a,b\n${"1,2\n".repeat(MAX_ROWS)}`;
  const table = parseCsv(source, ",");
  assert.equal(table.rows.length, MAX_ROWS);
  assert.equal(table.truncated, false);
});

test("a column of numbers is numeric; one stray word makes it text", () => {
  const numbers = parseCsv("qty,note\n1,ok\n2,fine\n", ",");
  assert.deepEqual(numericColumns(numbers), [true, false]);

  const mixed = parseCsv("qty\n1\nn/a\n3\n", ",");
  assert.deepEqual(numericColumns(mixed), [false]);

  // Blanks are not evidence either way.
  const gappy = parseCsv("qty\n1\n\n3\n", ",");
  assert.deepEqual(numericColumns(gappy), [true]);

  // Money and percentages read as numbers, because that is how they align.
  const money = parseCsv('paid,share\n"$1,250.00",12%\n', ",");
  assert.deepEqual(numericColumns(money), [true, true]);
});

test("a header with no rows under it has no numeric columns", () => {
  const table = parseCsv("qty,note\n", ",");
  assert.deepEqual(numericColumns(table), [false, false]);
});

test("column widths are clamped at both ends", () => {
  const table = parseCsv(`a,b\nx,${"y".repeat(500)}\n`, ",");
  const widths = columnWidths(table);
  assert.equal(widths.length, 2);
  assert.ok(widths[0] >= 56, `narrow column was ${widths[0]}`);
  assert.ok(widths[1] <= 320, `wide column was ${widths[1]}`);
});

test("a row is numbered by its place in the file, which a filter doesn't change", () => {
  const table = parseCsv("name\nalpha\nbeta\ngamma\n", ",");
  assert.deepEqual(
    table.rows.map((row) => row.index),
    [1, 2, 3]
  );
  // The header is row zero, so the numbers in the gutter are the data rows.
  assert.equal(table.header?.index, 0);
  assert.deepEqual(
    matchingRows(table.rows, "gamma").map((row) => row.index),
    [3]
  );
});

test("the filter keeps whole rows, matching any cell, in any case", () => {
  const table = parseCsv("name,city\nAda,London\nGrace,Baltimore\nAlan,London\n", ",");
  assert.deepEqual(
    matchingRows(table.rows, "london").map((row) => row.cells[0]),
    ["Ada", "Alan"]
  );
  assert.deepEqual(
    matchingRows(table.rows, "GRACE").map((row) => row.cells[0]),
    ["Grace"]
  );
});

test("an empty query is no filter, and a miss is no rows", () => {
  const table = parseCsv("name\nAda\nGrace\n", ",");
  assert.equal(matchingRows(table.rows, "").length, 2);
  // Whitespace is not a search either, which is what `matchSpans` says too —
  // so the rows kept are always the rows highlighted.
  assert.equal(matchingRows(table.rows, "   ").length, 2);
  assert.equal(matchingRows(table.rows, "Hopper").length, 0);
});

test("stepping to a row already on screen leaves the pane where it is", () => {
  // Rows 10 to 29 of a 480px viewport scrolled to row 10.
  const scrollTop = 10 * ROW_HEIGHT;
  assert.equal(revealRow(15, scrollTop, 480), scrollTop);
});

test("stepping off either edge brings the row just inside it", () => {
  const scrollTop = 10 * ROW_HEIGHT;
  // Above: a row's height is left clear, because the header is drawn there.
  assert.equal(revealRow(4, scrollTop, 480), 4 * ROW_HEIGHT);
  // Below: the row's bottom comes to rest on the viewport's.
  assert.equal(revealRow(40, scrollTop, 480), 42 * ROW_HEIGHT - 480);
  // And the first rows do not scroll past the top of the list.
  assert.equal(revealRow(0, scrollTop, 480), 0);
});

test("a revealed row is whole: under the header, inside the bottom edge", () => {
  // The invariant the arithmetic exists for. It broke once because the
  // header holds a row's worth of the scrolled content, so row `i` starts at
  // `(i + 1) * ROW_HEIGHT` — a stepped-to row came to rest one row below the
  // fold, and pressing Enter scrolled without ever showing the match.
  const viewport = 480;
  for (const [index, from] of [
    [0, 0],
    [3, 500],
    [19, 0],
    [40, 10 * ROW_HEIGHT],
    [999, 0],
  ]) {
    const top = (index + 1) * ROW_HEIGHT;
    const offset = revealRow(index, from, viewport);
    assert.ok(top - offset >= ROW_HEIGHT, `row ${index} from ${from} hid under the header`);
    assert.ok(
      top + ROW_HEIGHT - offset <= viewport,
      `row ${index} from ${from} stayed below the fold`
    );
  }
});

test("the window counts from under the header too", () => {
  // At the top there is nothing above the first row to skip.
  const top = rowSlice(1000, 0, 480);
  assert.equal(top.start, 0);
  assert.equal(top.padTop, 0);

  // Scrolled ten rows down, the first row still partly on screen is the
  // ninth, and the window starts at or above it.
  const scrolled = rowSlice(1000, 10 * ROW_HEIGHT, 480);
  assert.ok(scrolled.start <= 9, `window started at ${scrolled.start}`);
  assert.equal(scrolled.padTop, scrolled.start * ROW_HEIGHT);
});

test("a dragged column stays within its bounds", () => {
  assert.equal(draggedWidth(120, 60), 180);
  assert.equal(draggedWidth(120, -400), MIN_COLUMN);
  assert.equal(draggedWidth(800, 400), MAX_COLUMN);
  // Wider than measuring would ever make it, which is the point of dragging.
  assert.ok(MAX_COLUMN > Math.max(...columnWidths(parseCsv("a\nb\n", ","))));
});

test("the window is measured in this pane's rows", () => {
  const slice = rowSlice(1000, 0, 480);
  assert.equal(slice.start, 0);
  assert.equal(slice.padTop, 0);
  // The viewport's rows, plus three drawn off each edge.
  assert.equal(slice.end, Math.ceil(480 / ROW_HEIGHT) + 6);

  // Thirty-nine rows of content have gone by rather than forty: the header
  // took the first row's worth of it. Three more are drawn as overscan.
  const scrolled = rowSlice(1000, 40 * ROW_HEIGHT, 480);
  assert.equal(scrolled.start, 36);
  assert.equal(scrolled.padTop, 36 * ROW_HEIGHT);
});

test("the row height here is the one in the stylesheet", () => {
  // The list is virtual: a stylesheet that disagrees with this number puts
  // every row at the wrong offset, which reads as a scrolling bug.
  const css = readFileSync("src/styles.css", "utf8");
  const rule = css.match(/--editor-csv-row:\s*(\d+)px/);
  assert.ok(rule, "styles.css should declare --editor-csv-row");
  assert.equal(Number(rule![1]), ROW_HEIGHT);
});

if (failures > 0) {
  console.error(`\n${failures} failing`);
  process.exit(1);
}
console.log("  all passing");
