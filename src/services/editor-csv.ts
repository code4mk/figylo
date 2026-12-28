/**
 * The arithmetic behind the editor's CSV preview.
 *
 * Everything here is pure — the parse, which delimiter a file uses, how wide a
 * column has to be, which rows a scrolled viewport needs — so `CsvView` is left
 * with markup and a scroll handler, and the parts that are easy to get wrong
 * are testable without a DOM.
 *
 * The virtual window is `sliceFor`, borrowed from the JSON viewer: both panes
 * are a long list of fixed-height rows over a buffer, and two copies of that
 * division would drift apart.
 */

import { sliceFor } from "./editor-json";

/** Matches `--editor-csv-row` in `styles.css`; the list is virtual. */
export const ROW_HEIGHT = 24;

/**
 * Where the parser stops.
 *
 * Past this nobody is reading the table, and the parse runs again on every
 * debounced keystroke while the file is being edited. The pane says it stopped.
 */
export const MAX_ROWS = 20_000;

export interface CsvRow {
  /** The source line the record starts on, so a click can go to it. */
  line: number;
  /**
   * Which data row this is, counting from one; the header is zero.
   *
   * Carried rather than derived, because a filtered table still numbers its
   * rows by where they are in the file — and a record may span several lines,
   * so the line is no guide to it.
   */
  index: number;
  cells: string[];
}

export interface CsvTable {
  /** The first record, read as column names. Null when the file is empty. */
  header: CsvRow | null;
  /** Every record after the header. */
  rows: CsvRow[];
  /** The widest record, header included. */
  columns: number;
  delimiter: string;
  /** Stopped at `MAX_ROWS` with more left. */
  truncated: boolean;
  /** The first record whose width disagrees with the header, if any. */
  ragged: CsvRow | null;
}

const EXTENSIONS: Record<string, string> = {
  csv: ",",
  tsv: "\t",
  tab: "\t",
};

/** The candidates a `.csv` is sniffed against; exports from Europe use `;`. */
const SNIFFED = [",", ";", "\t", "|"];

const LABELS: Record<string, string> = {
  ",": "comma",
  ";": "semicolon",
  "\t": "tab",
  "|": "pipe",
};

function extensionOf(name: string): string {
  const dot = name.lastIndexOf(".");
  return dot <= 0 ? "" : name.slice(dot + 1).toLowerCase();
}

export function isCsvName(name: string): boolean {
  return extensionOf(name) in EXTENSIONS;
}

export function delimiterLabel(delimiter: string): string {
  return LABELS[delimiter] ?? delimiter;
}

/**
 * Which character separates this file's fields.
 *
 * A `.tsv` is tab-separated by name. A `.csv` is sniffed, because the extension
 * is a claim about commas that semicolon-separated exports make all the time:
 * whichever candidate appears most often outside quotes in the opening lines
 * wins, with a comma to fall back on.
 */
export function delimiterFor(name: string, source: string): string {
  const named = EXTENSIONS[extensionOf(name)];
  if (named && named !== ",") return named;

  const counts = new Map(SNIFFED.map((candidate) => [candidate, 0]));
  let quoted = false;
  let lines = 0;
  for (let at = 0; at < source.length && lines < 5; at += 1) {
    const char = source[at];
    if (char === '"') {
      quoted = !quoted;
      continue;
    }
    if (quoted) continue;
    if (char === "\n") {
      lines += 1;
      continue;
    }
    const seen = counts.get(char);
    if (seen !== undefined) counts.set(char, seen + 1);
  }

  let best = ",";
  for (const [candidate, seen] of counts) {
    if (seen > (counts.get(best) ?? 0)) best = candidate;
  }
  return best;
}

/**
 * RFC 4180, leniently.
 *
 * A quoted field may hold the delimiter, a newline, and `""` for a literal
 * quote. Anything the rule doesn't cover — a stray quote mid-field, a record
 * narrower than the header — is kept rather than rejected: this is a preview of
 * a file somebody is looking at because they suspect something is wrong with
 * it, and a parse error in place of the table would hide the evidence.
 */
export function parseCsv(source: string, delimiter: string): CsvTable {
  const records: CsvRow[] = [];
  let cells: string[] = [];
  let field = "";
  let quoted = false;
  let line = 1;
  /** The line the record being read began on. */
  let start = 1;
  let truncated = false;

  const endRecord = () => {
    cells.push(field);
    records.push({ line: start, index: records.length, cells });
    cells = [];
    field = "";
  };

  for (let at = 0; at < source.length; at += 1) {
    const char = source[at];

    if (quoted) {
      if (char === '"') {
        if (source[at + 1] === '"') {
          field += '"';
          at += 1;
        } else {
          quoted = false;
        }
      } else {
        if (char === "\n") line += 1;
        field += char;
      }
      continue;
    }

    if (char === '"' && field === "") {
      quoted = true;
    } else if (char === delimiter) {
      cells.push(field);
      field = "";
    } else if (char === "\n" || char === "\r") {
      // `\r\n` is one break, not two.
      if (char === "\r" && source[at + 1] === "\n") at += 1;
      endRecord();
      line += 1;
      start = line;
      if (records.length >= MAX_ROWS + 1) {
        // One past the header: the cap counts data rows.
        truncated = at + 1 < source.length;
        break;
      }
    } else {
      field += char;
    }
  }

  // A file that doesn't end in a newline still ends in a record.
  if (field !== "" || cells.length > 0) endRecord();

  const [header = null, ...rows] = records;
  const columns = records.reduce((widest, record) => Math.max(widest, record.cells.length), 0);
  const ragged = header
    ? (rows.find((row) => row.cells.length !== header.cells.length) ?? null)
    : null;

  return { header, rows, columns, delimiter, truncated, ragged };
}

/** The cell at `column`, for a record that may be short. */
export function cellAt(row: CsvRow, column: number): string {
  return row.cells[column] ?? "";
}

const NUMERIC = /^-?[$€£]?\s?\d[\d,_ ]*(\.\d+)?%?$/;

/** How many rows a column is judged on. Reading all of them buys nothing. */
const SAMPLE = 100;

/**
 * Which columns hold numbers, and so are read right-aligned.
 *
 * A column counts as numeric only if every value it was shown is one — a
 * column of ids with a `n/a` in it is text, and aligning it by the digits
 * would make the odd one out look like the only correct row.
 */
export function numericColumns(table: CsvTable): boolean[] {
  const sample = table.rows.slice(0, SAMPLE);
  return Array.from({ length: table.columns }, (_, column) => {
    let seen = 0;
    for (const row of sample) {
      const value = cellAt(row, column).trim();
      if (value === "") continue;
      if (!NUMERIC.test(value)) return false;
      seen += 1;
    }
    return seen > 0;
  });
}

/** Room for one character, and the padding a cell carries. */
const CHAR_WIDTH = 6.6;
const CELL_PADDING = 18;

/** The narrowest a column is ever drawn, measured or dragged. */
export const MIN_COLUMN = 56;

/**
 * The widest measuring will make a column, and the widest a drag can.
 *
 * They differ because they answer different questions. Measuring is a guess
 * about every column at once and has to leave room for the others; a drag is
 * somebody saying they want to read this one.
 */
const MAX_MEASURED = 320;
export const MAX_COLUMN = 900;

/**
 * How wide to draw each column.
 *
 * From the longest value in a sample rather than the whole file, since the
 * widths are recomputed on every edit — and clamped at both ends, so one cell
 * holding a paragraph doesn't push every other column off the pane.
 */
export function columnWidths(table: CsvTable): number[] {
  const sample = table.rows.slice(0, SAMPLE);
  return Array.from({ length: table.columns }, (_, column) => {
    let longest = table.header ? cellAt(table.header, column).length : 0;
    for (const row of sample) longest = Math.max(longest, cellAt(row, column).length);
    const wanted = Math.round(longest * CHAR_WIDTH + CELL_PADDING);
    return Math.min(MAX_MEASURED, Math.max(MIN_COLUMN, wanted));
  });
}

/** Where a column's edge has been dragged to, kept within its bounds. */
export function draggedWidth(startWidth: number, dx: number): number {
  return Math.min(MAX_COLUMN, Math.max(MIN_COLUMN, Math.round(startWidth + dx)));
}

/**
 * The rows holding `query`, in any of their cells.
 *
 * A filter rather than a walk from match to match: the question a table is
 * searched with is "which rows are about this", and twenty matching rows
 * together answer it in a way that visiting them one at a time does not.
 */
export function matchingRows(rows: CsvRow[], query: string): CsvRow[] {
  // Whitespace is no query, and anything else is taken as typed — the same
  // bargain `matchSpans` makes, so the rows kept are the rows highlighted.
  if (!query.trim()) return rows;
  const needle = query.toLowerCase();
  return rows.filter((row) => row.cells.some((cell) => cell.toLowerCase().includes(needle)));
}

/**
 * Where row `index` starts inside the scrolled content.
 *
 * One row down, because the header is sticky rather than floating: it holds
 * its place in the flow and the rows begin under it. Both the window and the
 * scrolling go through here, so neither can forget it.
 */
function rowTop(index: number): number {
  return (index + 1) * ROW_HEIGHT;
}

/**
 * Where to scroll so that row `index` is in view, given where the pane is.
 *
 * Returns `scrollTop` unchanged when the row is already on screen: stepping
 * from one match to the next should not move a table somebody can already see
 * the answer in. A row's own height is kept clear at the top, because the
 * header is drawn over whatever is under it there.
 */
export function revealRow(index: number, scrollTop: number, viewport: number): number {
  const top = rowTop(index);
  if (top - scrollTop < ROW_HEIGHT) return Math.max(0, top - ROW_HEIGHT);
  if (top + ROW_HEIGHT - scrollTop > viewport) return top + ROW_HEIGHT - viewport;
  return scrollTop;
}

/** Which rows a scrolled viewport needs, at this pane's row height. */
export function rowSlice(count: number, scrollTop: number, viewport: number) {
  return sliceFor(count, scrollTop - ROW_HEIGHT, viewport, 3, ROW_HEIGHT);
}
