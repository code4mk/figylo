import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { ChevronDown, ChevronUp, Maximize2, Minimize2, Search, X } from "lucide-react";
import {
  CsvRow,
  cellAt,
  columnWidths,
  delimiterFor,
  delimiterLabel,
  draggedWidth,
  matchingRows,
  numericColumns,
  parseCsv,
  revealRow,
  rowSlice,
} from "../../services/editor-csv";
import { count } from "../../services/editor-json";
import { countLabel, matchSpans, step } from "../../services/markdown-find";

/**
 * The CSV buffer, as a table.
 *
 * It renders whatever CodeMirror currently holds rather than what is on disk —
 * the same bargain the Markdown preview makes, and for the same reason: a view
 * beside the editor that lags the save is a view of the wrong file. The modal
 * debounces the text it passes in.
 *
 * The list is virtual, so a file of twenty thousand rows draws a screenful.
 * Clicking a row puts the editor's cursor on the line it came from, which is
 * what the table is usually being read to find.
 */

/** The row-number column, which stays put while the table scrolls sideways. */
const GUTTER = 52;

interface CsvViewProps {
  /** The buffer's text, debounced by the modal. */
  source: string;
  /** The file name, both as a label and as what decides the delimiter. */
  name: string;
  wide: boolean;
  onToggleWide: () => void;
  /** Puts the editor's cursor on a line. */
  onGoToLine: (line: number) => void;
  onClose: () => void;
}

interface Drag {
  column: number;
  startX: number;
  startWidth: number;
}

export function CsvView({
  source,
  name,
  wide,
  onToggleWide,
  onGoToLine,
  onClose,
}: CsvViewProps) {
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(400);
  /** Columns somebody has dragged, by index. The rest are measured. */
  const [sized, setSized] = useState<Map<number, number>>(() => new Map());
  const [finding, setFinding] = useState(false);
  const [query, setQuery] = useState("");
  /** Which matching row *next* and *previous* are standing on; -1 for none. */
  const [at, setAt] = useState(-1);
  const watcher = useRef<ResizeObserver | null>(null);
  const scroller = useRef<HTMLDivElement | null>(null);
  const drag = useRef<Drag | null>(null);
  const findRef = useRef<HTMLInputElement>(null);

  const table = useMemo(
    () => parseCsv(source, delimiterFor(name, source)),
    [source, name]
  );
  const measured = useMemo(() => columnWidths(table), [table]);
  const numeric = useMemo(() => numericColumns(table), [table]);
  const widths = useMemo(
    () => measured.map((width, column) => sized.get(column) ?? width),
    [measured, sized]
  );
  const totalWidth = useMemo(
    () => widths.reduce((sum, width) => sum + width, GUTTER),
    [widths]
  );
  const rows = useMemo(() => matchingRows(table.rows, query), [table.rows, query]);

  /* Dragged widths belong to the file they were dragged on: the pane stays
     mounted across a tab switch, and column three of the next table is not
     the one somebody widened. */
  useEffect(() => setSized((was) => (was.size === 0 ? was : new Map())), [name]);

  /* A filter is a new list, so it is read from the top, and *next* starts
     before the first row rather than wherever the last search left it. */
  useEffect(() => {
    if (scroller.current) scroller.current.scrollTop = 0;
    setScrollTop(0);
    setAt(-1);
  }, [query]);

  /* The buffer is edited while the pane is open, so the list under the
     marker changes shape; it never points past the end. */
  useEffect(() => {
    setAt((was) => (was >= rows.length ? rows.length - 1 : was));
  }, [rows.length]);

  const hold = useCallback((element: HTMLDivElement | null) => {
    watcher.current?.disconnect();
    watcher.current = null;
    scroller.current = element;
    if (!element) return;
    setViewport(element.clientHeight);
    const watch = new ResizeObserver(([entry]) => setViewport(entry.contentRect.height));
    watch.observe(element);
    watcher.current = watch;
  }, []);

  const openFind = useCallback(() => {
    setFinding(true);
    // Already open: select what is there, so a second ⌘F is a new search
    // rather than a no-op.
    window.setTimeout(() => findRef.current?.select(), 0);
  }, []);

  const closeFind = useCallback(() => {
    setFinding(false);
    setQuery("");
    setAt(-1);
  }, []);

  const slice = rowSlice(rows.length, scrollTop, viewport);
  const { header, ragged } = table;
  const filtered = rows.length !== table.rows.length;
  /* With nothing typed every row is "kept", but none of them is a match —
     so the arrows have nowhere to go and say so by being dead. */
  const matches = query.trim() ? rows.length : 0;

  /**
   * Walks the matches, wrapping at either end.
   *
   * The row it lands on is scrolled into view and taken to in the editor as
   * well, the way clicking one does — without focus, so the next Enter still
   * goes to the find box rather than into the document.
   */
  const go = (by: 1 | -1) => {
    const next = step(at, matches, by);
    setAt(next);
    if (next < 0) return;

    const offset = revealRow(next, scrollTop, viewport);
    if (offset !== scrollTop) {
      if (scroller.current) scroller.current.scrollTop = offset;
      setScrollTop(offset);
    }
    onGoToLine(rows[next].line);
  };

  /** A cell's text with the search's matches lit up. */
  const lit = (value: string) => {
    const spans = matchSpans(value, query);
    if (spans.length === 0) return value;

    const parts: React.ReactNode[] = [];
    let at = 0;
    spans.forEach((span, index) => {
      if (span.start > at) parts.push(value.slice(at, span.start));
      parts.push(<mark key={index}>{value.slice(span.start, span.end)}</mark>);
      at = span.end;
    });
    parts.push(value.slice(at));
    return parts;
  };

  const startDrag = (column: number) => (event: React.PointerEvent<HTMLSpanElement>) => {
    // The header row is clickable; a drag of its edge is not a click on it.
    event.stopPropagation();
    event.preventDefault();
    event.currentTarget.setPointerCapture(event.pointerId);
    drag.current = { column, startX: event.clientX, startWidth: widths[column] };
  };

  const onDrag = (event: React.PointerEvent<HTMLSpanElement>) => {
    const held = drag.current;
    if (!held) return;
    const width = draggedWidth(held.startWidth, event.clientX - held.startX);
    setSized((was) => new Map(was).set(held.column, width));
  };

  const endDrag = (event: React.PointerEvent<HTMLSpanElement>) => {
    if (!drag.current) return;
    event.currentTarget.releasePointerCapture(event.pointerId);
    drag.current = null;
  };

  /** Back to the measured width, which is what a double-click means here. */
  const resetColumn = (column: number) => (event: React.MouseEvent) => {
    event.stopPropagation();
    setSized((was) => {
      const next = new Map(was);
      next.delete(column);
      return next;
    });
  };

  const cells = (row: CsvRow) =>
    widths.map((width, column) => {
      const value = cellAt(row, column);
      return (
        <span
          key={column}
          className={`cell${numeric[column] ? " numeric" : ""}`}
          style={{ width }}
          // The column is clamped, so the long values are the ones somebody
          // most needs to read whole.
          title={value}
        >
          {lit(value)}
        </span>
      );
    });

  return (
    <div
      className="editor-csv flex flex-col h-full min-h-0"
      /* ⌘F belongs to whichever pane the pointer is in: the editor's own find
         searches the source, which here means matching rows nobody can see as
         rows. The same reason the Markdown preview takes it. */
      onKeyDown={(event) => {
        if ((event.metaKey || event.ctrlKey) && event.key.toLowerCase() === "f") {
          event.preventDefault();
          event.stopPropagation();
          openFind();
        }
      }}
    >
      <div className="editor-csv-head flex items-center gap-1.5 px-3 h-[26px] shrink-0">
        <span className="text-[10px] font-semibold uppercase tracking-wide">CSV</span>
        <span className="editor-csv-name text-[10px] truncate flex-1">{name}</span>
        <button
          className={`editor-icon-btn p-0.5 rounded shrink-0 ${finding ? "on" : ""}`}
          onClick={() => (finding ? closeFind() : openFind())}
          title={finding ? "Close the filter" : "Filter the rows"}
          aria-pressed={finding}
        >
          <Search size={12} />
        </button>
        <button
          className={`editor-icon-btn p-0.5 rounded shrink-0 ${wide ? "on" : ""}`}
          onClick={onToggleWide}
          title={wide ? "Show the editor again" : "Fill the window with the table"}
          aria-pressed={wide}
        >
          {wide ? <Minimize2 size={12} /> : <Maximize2 size={12} />}
        </button>
        <button
          className="editor-icon-btn p-0.5 rounded shrink-0"
          onClick={onClose}
          title="Close the table"
        >
          <X size={12} />
        </button>
      </div>

      {finding && (
        <div className="editor-csv-find flex items-center gap-2 px-3 shrink-0">
          <Search size={11} className="shrink-0" />
          <input
            ref={findRef}
            className="editor-csv-find-input flex-1 min-w-0"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                closeFind();
              } else if (event.key === "Enter") {
                event.preventDefault();
                go(event.shiftKey ? -1 : 1);
              }
            }}
            placeholder="Rows containing…"
            autoFocus
            spellCheck={false}
          />
          {/* The matches are rows, so the count is rows: `3 of 12` is the
              third matching row of twelve, and the arrows walk them. */}
          <span className="editor-csv-find-count shrink-0">
            {query.trim() ? countLabel(at, matches) : ""}
          </span>
          <button
            className="editor-icon-btn p-0.5 rounded shrink-0"
            onClick={() => go(-1)}
            disabled={matches === 0}
            title="Previous match"
            aria-label="Previous match"
          >
            <ChevronUp size={12} />
          </button>
          <button
            className="editor-icon-btn p-0.5 rounded shrink-0"
            onClick={() => go(1)}
            disabled={matches === 0}
            title="Next match (Enter)"
            aria-label="Next match"
          >
            <ChevronDown size={12} />
          </button>
          <button
            className="editor-icon-btn p-0.5 rounded shrink-0"
            onClick={closeFind}
            title="Close the filter"
            aria-label="Close the filter"
          >
            <X size={11} />
          </button>
        </div>
      )}

      {header === null ? (
        <div className="editor-csv-empty flex-1">There are no rows in this file yet.</div>
      ) : (
        <div
          ref={hold}
          className="editor-csv-body flex-1 min-h-0 overflow-auto"
          onScroll={(event) => setScrollTop(event.currentTarget.scrollTop)}
        >
          {/* `minWidth` so a narrow table still fills the pane: without it the
              header's background stops where the last column does. */}
          <div style={{ width: totalWidth, minWidth: "100%" }}>
            <div className="editor-csv-row head" onClick={() => onGoToLine(header.line)}>
              <span className="gutter" style={{ width: GUTTER }} />
              {widths.map((width, column) => (
                <span key={column} className="cell" style={{ width }}>
                  <span className="label">{cellAt(header, column)}</span>
                  <span
                    className="grip"
                    onPointerDown={startDrag(column)}
                    onPointerMove={onDrag}
                    onPointerUp={endDrag}
                    onPointerCancel={endDrag}
                    // The row underneath goes to a line when clicked, and
                    // letting go of a handle is not that.
                    onClick={(event) => event.stopPropagation()}
                    onDoubleClick={resetColumn(column)}
                    title="Drag to resize; double-click to fit"
                  />
                </span>
              ))}
            </div>

            {rows.length === 0 ? (
              <div className="editor-csv-empty">No row contains “{query}”.</div>
            ) : (
              <>
                <div style={{ height: slice.padTop }} />
                {rows.slice(slice.start, slice.end).map((row, offset) => (
                  <div
                    key={row.index}
                    className={`editor-csv-row${
                      slice.start + offset === at ? " current" : ""
                    }`}
                    onClick={() => onGoToLine(row.line)}
                    title={`Go to line ${row.line}`}
                  >
                    <span className="gutter" style={{ width: GUTTER }}>
                      {count(row.index)}
                    </span>
                    {cells(row)}
                  </div>
                ))}
                <div style={{ height: slice.padBottom }} />
              </>
            )}
          </div>
        </div>
      )}

      <div className="editor-csv-foot flex items-center px-3 shrink-0">
        <span>
          {filtered && `${count(rows.length)} of `}
          {count(table.rows.length)} {table.rows.length === 1 ? "row" : "rows"} ×{" "}
          {count(table.columns)} {table.columns === 1 ? "column" : "columns"}
        </span>
        <span>{delimiterLabel(table.delimiter)}-separated</span>
        {/* Both of these are about trusting the table: one says rows are
            missing from the bottom, the other that a row doesn't line up with
            the header and so may be reading a column over. */}
        {table.truncated && (
          <span className="warn">showing the first {count(table.rows.length)}</span>
        )}
        {ragged && header && (
          <button className="warn" onClick={() => onGoToLine(ragged.line)}>
            line {count(ragged.line)} has {count(ragged.cells.length)} fields, not{" "}
            {count(header.cells.length)}
          </button>
        )}
      </div>
    </div>
  );
}
