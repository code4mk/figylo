import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from "react";
import type { PDFDocumentProxy } from "pdfjs-dist";
import type { TextItem } from "pdfjs-dist/types/src/display/api";
import workerUrl from "pdfjs-dist/build/pdf.worker.min.mjs?url";
import {
  BookOpen,
  ChevronDown,
  ChevronLeft,
  ChevronRight,
  ChevronUp,
  CircleAlert,
  FileText,
  List,
  Search,
  SquareArrowOutUpRight,
  X,
  ZoomIn,
  ZoomOut,
} from "lucide-react";
import type { BufferBytes } from "../../stores/editorStore";
import { basename, formatBytes } from "../../services/editor-fs";
import { startPaneDrag } from "../../services/pane-drag";
import {
  countLabel,
  matchSpans,
  Span,
  step as stepMatch,
} from "../../services/markdown-find";
import { openExternal } from "../../services/external-url";
import { clampZoom, formatZoom, nextZoom, Size } from "../../services/editor-image";
import {
  bookFit,
  Box,
  boxFromRect,
  contentsWidth,
  flattenOutline,
  Heading,
  Hotspot,
  Found,
  isLifting,
  joinPieces,
  Layout,
  layoutFor,
  MAX_CONTENTS,
  MIN_CONTENTS,
  pageLabel,
  pdfBytes,
  PageText,
  piecesIn,
  positionOfPage,
  positions,
  sliceBox,
  spreadAt,
  Swing,
  swingsFor,
  Turn,
  turnBetween,
  TURN_MS,
} from "../../services/editor-pdf";

/**
 * A PDF, read as a book.
 *
 * Pages are bound in pairs and moving between them turns a leaf: the sheet
 * showing the right-hand page swings about the spine, its other side arrives
 * as the new left-hand page, and the pages that were underneath it all along
 * are simply uncovered. That is the whole illusion, and it is why the sheet
 * is one element with two faces rather than two pages being cross-faded —
 * paper does not dissolve.
 *
 * Which pages those are is `editor-pdf.ts`, tested there. What is left here is
 * pdf.js, four canvases and a transform.
 */

/** Bigger than this and a retina canvas costs more than it shows. */
const MAX_DPR = 2;

interface PdfViewProps {
  path: string;
  file: BufferBytes;
  onReveal: () => void;
}

export function PdfView({ path, file, onReveal }: PdfViewProps) {
  const frameRef = useRef<HTMLDivElement>(null);
  const [doc, setDoc] = useState<PDFDocumentProxy | null>(null);
  const [pages, setPages] = useState(0);
  /** Page one's size in points, which every page is assumed to share. */
  const [pageSize, setPageSize] = useState<Size | null>(null);
  /** The document's own contents, empty for one that carries none. */
  const [contents, setContents] = useState<Heading[]>([]);
  const [listing, setListing] = useState(false);
  const [contentsSize, setContentsSize] = useState(232);
  const [dragging, setDragging] = useState<number | null>(null);
  const [finding, setFinding] = useState(false);
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<Found[]>([]);
  const [searching, setSearching] = useState(false);
  const [atMatch, setAtMatch] = useState(-1);
  const [failed, setFailed] = useState<string | null>(null);
  const [frame, setFrame] = useState<Size>({ width: 0, height: 0 });
  const [at, setAt] = useState(0);
  /** Null means the fit scale, which changes as the pane is resized. */
  const [zoom, setZoom] = useState<number | null>(null);
  /** Null means "whatever the pane can hold". */
  const [wanted, setWanted] = useState<Layout | null>(null);
  /** The leaf in the air: which turn, where it lands, and how far along. */
  const [turn, setTurn] = useState<{
    sheet: Turn;
    swings: Swing[];
    to: number;
    phase: number;
    running: boolean;
  } | null>(null);
  const turnTimers = useRef<ReturnType<typeof setTimeout>[]>([]);
  const cache = useRef<PageCache>(new Map());
  const text = useRef<TextCache>(new Map());
  const goToPageRef = useRef<((page: number) => void) | null>(null);
  const findRef = useRef<HTMLInputElement>(null);

  /*
    The document, parsed once per tab.

    pdf.js arrives by dynamic import so the editor's chunk doesn't carry a
    renderer nobody has asked for yet, and the bytes are handed over as an
    array rather than a URL: they are already in the webview, and a blob URL
    would be a second copy of a file that may be sixty megabytes.
  */
  useEffect(() => {
    let dropped = false;
    let opened: PDFDocumentProxy | null = null;

    void (async () => {
      try {
        const pdfjs = await import("pdfjs-dist");
        pdfjs.GlobalWorkerOptions.workerSrc = workerUrl;
        const task = pdfjs.getDocument({
          data: pdfBytes(file.data),
          /* Vendored into `public/` by `scripts/copy-pdfjs-assets.mjs`. A PDF
             may name Helvetica or a CJK character map without carrying it,
             and pdf.js draws that text in a fallback — or not at all — unless
             it is told where the data is. */
          standardFontDataUrl: "/pdfjs/standard_fonts/",
          cMapUrl: "/pdfjs/cmaps/",
          cMapPacked: true,
        });
        opened = await task.promise;
        if (dropped) {
          void opened.destroy();
          return;
        }
        const first = await opened.getPage(1);
        const viewport = first.getViewport({ scale: 1 });
        setDoc(opened);
        setPages(opened.numPages);
        setPageSize({ width: viewport.width, height: viewport.height });
        setContents(await readOutline(opened));
      } catch (error) {
        if (!dropped) setFailed(String(error));
      }
    })();

    return () => {
      dropped = true;
      setDoc(null);
      setPages(0);
      setPageSize(null);
      setContents([]);
      cache.current.clear();
      text.current.clear();
      void opened?.destroy();
    };
  }, [file.data]);

  // Measured rather than assumed: the explorer, the agent panel and the
  // terminal all change the pane's size without the window changing at all.
  useEffect(() => {
    const element = frameRef.current;
    if (!element) return;
    const measure = () =>
      setFrame({ width: element.clientWidth, height: element.clientHeight });
    measure();
    const observer = new ResizeObserver(measure);
    observer.observe(element);
    return () => observer.disconnect();
  }, []);

  useEffect(() => () => {
    for (const timer of turnTimers.current) clearTimeout(timer);
  }, []);

  // Two pages unless the pane is too narrow for them to be readable — and
  // whatever was asked for, if it was asked for: somebody who presses the
  // button has seen the pane and means it.
  const roomFor = pageSize ? layoutFor(pageSize, frame) : "single";
  const layout: Layout = wanted ?? roomFor;
  const count = positions(layout, pages);
  const fit = pageSize ? bookFit(pageSize, frame, layout) : 1;
  const scale = zoom ?? fit;
  const page: Size = pageSize
    ? {
        width: Math.max(1, Math.round(pageSize.width * scale)),
        height: Math.max(1, Math.round(pageSize.height * scale)),
      }
    : { width: 0, height: 0 };

  /* The layout can change under the reader — the pane is resized, or the
     button is pressed — and a position in one binding means another page in
     the other. The page being read is what is kept, not the index. */
  const place = useRef({ layout, page: 1 });
  useEffect(() => {
    const was = place.current;
    if (was.layout !== layout) {
      setAt(positionOfPage(layout, was.page));
      place.current = { layout, page: was.page };
      return;
    }
    const spread = spreadAt(layout, at, pages);
    place.current = { layout, page: spread.left ?? spread.right ?? 1 };
  }, [layout, at, pages]);

  const fitRef = useRef(fit);
  fitRef.current = fit;

  /*
    Every match in the document, found a page at a time.

    Page by page with the results going up as they arrive, rather than one
    answer at the end: reading the text of a long document takes a moment,
    and a reader who has typed a word wants the first match now, not the
    count when the last page has been read. Abandoned the moment the query
    changes, so typing does not queue up a search for every prefix.
  */
  useEffect(() => {
    if (!doc || !query.trim()) {
      setFound([]);
      setAtMatch(-1);
      setSearching(false);
      return;
    }

    let dropped = false;
    setSearching(true);
    setFound([]);
    setAtMatch(-1);

    void (async () => {
      const hits: Found[] = [];
      for (let page = 1; page <= pages; page += 1) {
        if (dropped) return;
        const read = await readText(doc, page, text.current);
        const spans = matchSpans(read.text, query);
        if (spans.length === 0) continue;
        hits.push(...spans.map((span) => ({ page, span })));
        if (!dropped) setFound([...hits]);
      }
      if (!dropped) setSearching(false);
    })();

    return () => {
      dropped = true;
    };
  }, [doc, pages, query]);

  /*
    The pages either side of this one, drawn before they are asked for.

    A turn starts the moment a key is pressed, and a page that has to be
    rendered first would arrive somewhere in the middle of it. Serial rather
    than at once: these are the pages nobody is looking at yet, and they
    should queue behind the ones somebody is.
  */
  useEffect(() => {
    if (!doc || !pageSize) return;
    const width = Math.round(page.width);
    const wanted = [at - 1, at + 1]
      .filter((index) => index >= 0 && index < count)
      .flatMap((index) => {
        const spread = spreadAt(layout, index, pages);
        return [spread.left, spread.right];
      })
      .filter((number): number is number => number !== null);

    let dropped = false;
    void (async () => {
      for (const number of wanted) {
        if (dropped) return;
        await drawPage(doc, number, width, cache.current).catch(() => null);
      }
    })();
    return () => {
      dropped = true;
    };
  }, [doc, pageSize, at, layout, pages, count, page.width]);

  /* The arrow keys are how a book is read, and a reader that ignored them
     until it had been clicked on would be a reader with a secret. Taken once
     the document is there, which is also when this pane replaced the editor. */
  useEffect(() => {
    if (doc) frameRef.current?.focus({ preventScroll: true });
  }, [doc]);

  const step = useCallback((direction: 1 | -1) => {
    setZoom((current) => nextZoom(current ?? fitRef.current, direction));
  }, []);

  /**
   * Turns to another position, playing the leaf between them if there is one.
   *
   * Each swing is mounted at its starting angle and must be *painted* there
   * before the ending angle is set, or the browser coalesces the two into one
   * style and the leaf arrives already turned, with no animation at all. That
   * is what the two frames are for, and why a phase change waits for them
   * rather than setting both at once.
   */
  const goTo = useCallback(
    (to: number) => {
      /* Where the book is, or where the leaf already in the air is taking it:
         a second click while one is turning should read like a second page
         turned, not like the first one starting over. */
      const from = turn ? turn.to : at;
      if (to < 0 || to >= count || to === from) return;
      for (const timer of turnTimers.current) clearTimeout(timer);
      turnTimers.current = [];
      if (turn) setAt(turn.to);

      const sheet = turnBetween(layout, from, to, pages);
      if (!sheet) {
        setTurn(null);
        setAt(to);
        return;
      }

      const swings = swingsFor(layout, sheet);
      const each = TURN_MS / swings.length;
      const start = (phase: number) => {
        setTurn((was) => (was && was.to === to ? { ...was, phase, running: false } : was));
        requestAnimationFrame(() =>
          requestAnimationFrame(() =>
            setTurn((was) =>
              was && was.to === to && was.phase === phase ? { ...was, running: true } : was
            )
          )
        );
      };

      setTurn({ sheet, swings, to, phase: 0, running: false });
      requestAnimationFrame(() =>
        requestAnimationFrame(() =>
          setTurn((was) => (was && was.to === to ? { ...was, running: true } : was))
        )
      );
      for (let phase = 1; phase < swings.length; phase += 1) {
        const next = phase;
        turnTimers.current.push(setTimeout(() => start(next), each * next));
      }
      turnTimers.current.push(
        setTimeout(() => {
          setAt(to);
          setTurn(null);
        }, TURN_MS)
      );
    },
    [at, turn, count, layout, pages]
  );

  /** The panel's width, which during a drag is wherever the pointer is. */
  const wantedContents = dragging ?? contentsSize;
  const shownContents = contentsWidth(wantedContents, wantedContents + (frame?.width ?? 0));

  /** What the pages need to draw of the search, or nothing when it is shut. */
  const find = useMemo(
    () =>
      finding && query.trim()
        ? { query, cache: text.current, current: found[atMatch] ?? null }
        : undefined,
    [finding, query, found, atMatch]
  );

  /** Walks the matches, taking the book to the page each one is on. */
  const goToMatch = useCallback(
    (by: 1 | -1) => {
      const next = stepMatch(atMatch, found.length, by);
      if (next < 0) return;
      setAtMatch(next);
      goToPageRef.current?.(found[next].page);
      findRef.current?.focus();
    },
    [atMatch, found]
  );

  const closeFind = useCallback(() => {
    setFinding(false);
    setQuery("");
    frameRef.current?.focus({ preventScroll: true });
  }, []);

  /**
   * A link on the page: a place in this document, or an address outside it.
   *
   * Outside goes through `openExternal`, which is the one place in this app
   * that decides what a URL from a file is allowed to do — a PDF is somebody
   * else's document, and the links in it are somebody else's links.
   */
  const follow = useCallback((spot: Hotspot) => {
    if (spot.page !== null) {
      goToPageRef.current?.(spot.page);
      return;
    }
    if (spot.url) openExternal(spot.url);
  }, []);

  /** Opens the book at a page, which is what every link and heading wants. */
  const goToPage = useCallback(
    (page: number) => {
      goTo(positionOfPage(layout, Math.min(Math.max(page, 1), pages)));
      /* Clicking a heading or a link moves focus to the thing clicked, and
         the arrow keys belong to the book: somebody who has just asked to be
         taken to page 40 is reading, not browsing a list. */
      frameRef.current?.focus({ preventScroll: true });
    },
    [goTo, layout, pages]
  );
  /* `follow` is declared above `goToPage` so that the leaves can be given it
     without the two being rebuilt around each other on every turn. */
  goToPageRef.current = goToPage;

  // ⌘/Ctrl + wheel zooms, as it does in the image viewer. Bound natively
  // because React's wheel listener is passive and cannot stop the scroll.
  useEffect(() => {
    const element = frameRef.current;
    if (!element) return;
    const onWheel = (event: WheelEvent) => {
      if (!event.ctrlKey && !event.metaKey) return;
      event.preventDefault();
      setZoom((current) =>
        clampZoom((current ?? fitRef.current) * (event.deltaY > 0 ? 0.9 : 1.1))
      );
    };
    element.addEventListener("wheel", onWheel, { passive: false });
    return () => element.removeEventListener("wheel", onWheel);
  }, []);

  /* Where the next instruction counts from: a leaf in the air has already
     taken the book to where it is going, so a quick second press turns a
     second page rather than being swallowed as a repeat of the first. */
  const here = turn ? turn.to : at;
  const resting = spreadAt(layout, at, pages);
  /** Whether a page is one of the two the book is open at. */
  const showing = (page: number) => resting.left === page || resting.right === page;
  const shown = turn ? turn.sheet.under : resting;
  const label = useMemo(
    () => pageLabel(spreadAt(layout, turn?.to ?? at, pages), pages),
    [layout, turn, at, pages]
  );

  if (failed) {
    return (
      <div className="editor-placeholder h-full w-full flex flex-col items-center justify-center gap-3 px-6 text-center">
        <CircleAlert size={22} className="editor-placeholder-icon" />
        <div className="editor-placeholder-title text-[12px]">
          This PDF could not be opened
        </div>
        <div className="editor-placeholder-text text-[11px]">
          {basename(path)} · {formatBytes(file.bytes)} · the file may be damaged,
          or encrypted with a password
        </div>
        <div className="flex items-center gap-2 mt-1">
          <button className="editor-btn-text px-2 py-1 rounded text-[11px]" onClick={onReveal}>
            <span className="flex items-center gap-1.5">
              <SquareArrowOutUpRight size={12} />
              Show in file manager
            </span>
          </button>
        </div>
      </div>
    );
  }

  return (
    <div className="editor-pdf h-full w-full flex flex-col min-h-0">
      {finding && (
        <div className="editor-pdf-find flex items-center gap-2 px-3 shrink-0">
          <Search size={11} className="shrink-0" />
          <input
            ref={findRef}
            className="editor-pdf-find-input flex-1 min-w-0"
            value={query}
            onChange={(event) => setQuery(event.target.value)}
            onKeyDown={(event) => {
              if (event.key === "Escape") {
                event.preventDefault();
                closeFind();
              } else if (event.key === "Enter") {
                event.preventDefault();
                goToMatch(event.shiftKey ? -1 : 1);
              }
            }}
            placeholder="Find in document…"
            autoFocus
            spellCheck={false}
          />
          {/* Still counting is worth saying: a document whose text has not
              been read yet looks exactly like one with nothing in it. */}
          <span className="editor-pdf-find-count shrink-0">
            {!query.trim()
              ? ""
              : searching
                ? `${found.length} so far…`
                : countLabel(atMatch, found.length)}
          </span>
          <button
            className="editor-icon-btn p-0.5 rounded shrink-0"
            onClick={() => goToMatch(-1)}
            disabled={found.length === 0}
            title="Previous match"
            aria-label="Previous match"
          >
            <ChevronUp size={12} />
          </button>
          <button
            className="editor-icon-btn p-0.5 rounded shrink-0"
            onClick={() => goToMatch(1)}
            disabled={found.length === 0}
            title="Next match (Enter)"
            aria-label="Next match"
          >
            <ChevronDown size={12} />
          </button>
          <button
            className="editor-icon-btn p-0.5 rounded shrink-0"
            onClick={closeFind}
            title="Close find (Esc)"
            aria-label="Close find"
          >
            <X size={12} />
          </button>
        </div>
      )}

      <div className="flex-1 min-h-0 flex">
        {/* Outside the measured frame, so opening it makes the book smaller
            rather than leaving it half behind a panel. */}
        {listing && contents.length > 0 && (
          <div
            className="editor-pdf-contents shrink-0 flex flex-col min-h-0"
            style={{ width: shownContents }}
          >
            <div className="editor-pdf-contents-head flex items-center px-3 h-[26px] shrink-0">
              <span className="text-[10px] font-semibold uppercase tracking-wide">
                Contents
              </span>
            </div>
            <div className="flex-1 min-h-0 overflow-auto py-1">
              {contents.map((heading, index) => (
                <button
                  key={index}
                  className={`editor-pdf-heading${
                    heading.page !== null && showing(heading.page) ? " current" : ""
                  }`}
                  style={{ paddingLeft: 10 + heading.depth * 12 }}
                  disabled={heading.page === null}
                  onClick={() => heading.page !== null && goToPage(heading.page)}
                  title={heading.title}
                >
                  <span className="title truncate">{heading.title}</span>
                  <span className="page tabular-nums">{heading.page ?? ""}</span>
                </button>
              ))}
            </div>
          </div>
        )}
        {listing && contents.length > 0 && (
          <div
            className="editor-divider shrink-0"
            role="separator"
            aria-orientation="vertical"
            aria-label="Resize the contents"
            onPointerDown={(event) => {
              event.preventDefault();
              startPaneDrag(event, {
                width: shownContents,
                min: MIN_CONTENTS,
                /* Measured against the book's own width, so the limit is
                   whatever is actually beside the panel right now. */
                max: contentsWidth(MAX_CONTENTS, shownContents + (frame?.width ?? 0)),
                side: "left",
                onDrag: setDragging,
                onCommit: setContentsSize,
              });
            }}
          />
        )}

        <div
          ref={frameRef}
          className="editor-pdf-frame flex-1 min-h-0 overflow-auto"
          tabIndex={0}
          role="document"
          aria-label={`${basename(path)}, ${label}`}
          onKeyDown={(event) => {
            if (event.key === "f" && (event.metaKey || event.ctrlKey)) {
              event.preventDefault();
              setFinding(true);
              findRef.current?.focus();
              findRef.current?.select();
              return;
            }
            const keys: Record<string, number> = {
              ArrowRight: here + 1,
              PageDown: here + 1,
              ArrowLeft: here - 1,
              PageUp: here - 1,
              Home: 0,
              End: count - 1,
            };
            const to = keys[event.key];
            if (to === undefined) return;
            event.preventDefault();
            goTo(to);
          }}
        >
          <div className="min-w-full min-h-full flex items-center justify-center p-5">
            {doc && pageSize ? (
              <div
                className={`editor-pdf-book ${layout}`}
                style={{
                  width: layout === "spread" ? page.width * 2 : page.width,
                  height: page.height,
                }}
                /* The half that was clicked is the direction, which is how a
                   book is read with one hand: the left page goes back, the
                   right page goes on. */
                onClick={(event) => {
                  const box = event.currentTarget.getBoundingClientRect();
                  goTo(event.clientX < box.left + box.width / 2 ? here - 1 : here + 1);
                }}
              >
                {/* The halves that stay put. In a spread the left one is paper
                    even when it holds no page: the inside of the cover. */}
                {layout === "spread" && (
                  <Leaf
                    doc={doc}
                    page={shown.left}
                    size={page}
                    side="left"
                    cache={cache.current}
                    onFollow={follow}
                    find={find}
                  />
                )}
                <Leaf
                  doc={doc}
                  page={shown.right}
                  size={page}
                  side="right"
                  cache={cache.current}
                  onFollow={follow}
                  find={find}
                />

                {/* The gutter: the shadow two bound pages cast into each
                    other. Over the paper and under anything turning, because a
                    leaf swinging past the spine passes in front of it. */}
                {layout === "spread" && <span className="editor-pdf-spine" />}

                {turn &&
                  (() => {
                    const swing = turn.swings[turn.phase];
                    if (!swing) return null;
                    const lifting = isLifting(swing);
                    const showing = swing.face === "front" ? turn.sheet.front : turn.sheet.back;
                    return (
                      <div
                        className={`editor-pdf-sheet ${swing.side} ${lifting ? "lift" : "land"}`}
                        style={{
                          width: page.width,
                          height: page.height,
                          transitionDuration: `${TURN_MS / turn.swings.length}ms`,
                          transform: `rotateY(${turn.running ? swing.to : swing.from}deg)`,
                        }}
                      >
                        <div className="face">
                          <Leaf
                            doc={doc}
                            page={showing}
                            size={page}
                            side={swing.side}
                            cache={cache.current}
                          />
                        </div>
                      </div>
                    );
                  })()}
              </div>
            ) : (
              <div className="editor-pdf-loading flex items-center gap-2 text-[11px]">
                <FileText size={14} />
                Opening {basename(path)}…
              </div>
            )}
          </div>
        </div>
      </div>

      <div className="editor-pdf-bar flex items-center gap-2 px-3 py-1.5 text-[11px] shrink-0">
        <span className="editor-pdf-name truncate" title={path}>
          {basename(path)}
        </span>
        <span className="editor-pdf-meta truncate tabular-nums">
          {formatBytes(file.bytes)}
        </span>

        <span className="flex-1" />

        <button
          className="editor-btn-text px-1.5 py-1 rounded"
          onClick={() => goTo(here - 1)}
          disabled={here <= 0}
          title="Previous page (←)"
          aria-label="Previous page"
        >
          <ChevronLeft size={12} />
        </button>
        <span className="editor-pdf-page tabular-nums">{pages > 0 ? label : "—"}</span>
        <button
          className="editor-btn-text px-1.5 py-1 rounded"
          onClick={() => goTo(here + 1)}
          disabled={here >= count - 1}
          title="Next page (→)"
          aria-label="Next page"
        >
          <ChevronRight size={12} />
        </button>

        <span className="editor-pdf-divider" />

        <button
          className={`editor-btn-text px-1.5 py-1 rounded ${finding ? "on" : ""}`}
          onClick={() => {
            if (finding) {
              closeFind();
              return;
            }
            setFinding(true);
            findRef.current?.focus();
          }}
          title="Find in document (⌘F)"
          aria-pressed={finding}
        >
          <Search size={12} />
        </button>

        {contents.length > 0 && (
          <button
            className={`editor-btn-text px-1.5 py-1 rounded ${listing ? "on" : ""}`}
            onClick={() => setListing((was) => !was)}
            title={listing ? "Hide the contents" : "Show the contents"}
            aria-pressed={listing}
          >
            <List size={12} />
          </button>
        )}

        <button
          className={`editor-btn-text px-1.5 py-1 rounded ${layout === "spread" ? "on" : ""}`}
          onClick={() => setWanted(layout === "spread" ? "single" : "spread")}
          title={layout === "spread" ? "Read one page at a time" : "Read two pages at a time"}
          aria-pressed={layout === "spread"}
        >
          <BookOpen size={12} />
        </button>

        <button
          className="editor-btn-text px-1.5 py-1 rounded"
          title="Zoom out"
          onClick={() => step(-1)}
        >
          <ZoomOut size={12} />
        </button>
        {/* The percentage is the button back to fit: it's where the eye
            already is when the zoom is wrong. */}
        <button
          className="editor-btn-text px-1.5 py-1 rounded tabular-nums min-w-[48px]"
          title="Fit to window"
          onClick={() => setZoom(null)}
        >
          {formatZoom(scale)}
        </button>
        <button
          className="editor-btn-text px-1.5 py-1 rounded"
          title="Zoom in"
          onClick={() => step(1)}
        >
          <ZoomIn size={12} />
        </button>

        <span className="editor-pdf-divider" />

        <button className="editor-btn-text px-2 py-1 rounded" onClick={onReveal}>
          <span className="flex items-center gap-1.5">
            <SquareArrowOutUpRight size={12} />
            Show in file manager
          </span>
        </button>
      </div>
    </div>
  );
}

/**
 * The page a destination points at, counting from one.
 *
 * A destination is either a name to look up or an array whose first element
 * is the page — as a reference to resolve, or already as an index, depending
 * on how the file was written. Null for the ones that point nowhere, which
 * real documents do contain.
 */
async function pageOfDest(doc: PDFDocumentProxy, dest: unknown): Promise<number | null> {
  try {
    const explicit = typeof dest === "string" ? await doc.getDestination(dest) : dest;
    if (!Array.isArray(explicit) || explicit.length === 0) return null;
    const target = explicit[0];
    if (typeof target === "number") return target + 1;
    return (await doc.getPageIndex(target as never)) + 1;
  } catch {
    return null;
  }
}

/**
 * The document's contents, with every destination already resolved.
 *
 * Resolved once, here, rather than when a line is clicked: looking a
 * destination up is asynchronous, and a table of contents that cannot say
 * which page a chapter is on until you have clicked it is a worse table of
 * contents than none.
 */
async function readOutline(doc: PDFDocumentProxy): Promise<Heading[]> {
  try {
    const outline = await doc.getOutline();
    if (!outline?.length) return [];

    const pages = new Map<unknown, number | null>();
    const walk = async (nodes: { dest?: unknown; items?: unknown[] }[]) => {
      for (const node of nodes) {
        if (node.dest !== undefined && !pages.has(node.dest)) {
          pages.set(node.dest, await pageOfDest(doc, node.dest));
        }
        if (Array.isArray(node.items)) await walk(node.items as typeof nodes);
      }
    };
    await walk(outline);

    return flattenOutline(outline, (node) => pages.get(node.dest) ?? null);
  } catch {
    return [];
  }
}

/**
 * The links on a page, in the coordinates it is drawn at.
 *
 * pdf.js converts the rectangle, because a page may be rotated or have an
 * origin somewhere other than zero and that arithmetic belongs to whoever
 * owns the page's geometry. What is left — corners in an unknown order — is
 * `boxFromRect`.
 */
async function readLinks(
  doc: PDFDocumentProxy,
  page: number,
  width: number
): Promise<Hotspot[]> {
  try {
    const loaded = await doc.getPage(page);
    const natural = loaded.getViewport({ scale: 1 });
    const viewport = loaded.getViewport({ scale: width / natural.width });
    const annotations = await loaded.getAnnotations({ intent: "display" });

    const spots: Hotspot[] = [];
    for (const annotation of annotations) {
      if (annotation.subtype !== "Link") continue;
      const url: string | null = annotation.url ?? null;
      const target =
        annotation.dest === undefined || annotation.dest === null
          ? null
          : await pageOfDest(doc, annotation.dest);
      if (target === null && url === null) continue;
      spots.push({
        ...boxFromRect(viewport.convertToViewportRectangle(annotation.rect)),
        page: target,
        url,
      });
    }
    return spots;
  } catch {
    return [];
  }
}

/** A page's text, read once and kept: a document does not rewrite itself. */
type TextCache = Map<number, PageText>;

/**
 * A page as text, with each run's place on it.
 *
 * Read from the text layer rather than from the picture, so a scanned page
 * with no text behind it finds nothing — which is the honest answer, and
 * the one every PDF reader gives.
 */
async function readText(
  doc: PDFDocumentProxy,
  page: number,
  cache: TextCache
): Promise<PageText> {
  const had = cache.get(page);
  if (had) return had;

  const empty: PageText = { text: "", starts: [], pieces: [] };
  try {
    const loaded = await doc.getPage(page);
    const content = await loaded.getTextContent();
    const items = content.items.filter(
      (item): item is TextItem => "str" in item && "transform" in item
    );
    const { text, starts } = joinPieces(items);
    const read: PageText = {
      text,
      starts,
      pieces: items.map((item) => ({
        str: item.str,
        x: item.transform[4],
        y: item.transform[5],
        width: item.width,
        height: item.height,
      })),
    };
    cache.set(page, read);
    return read;
  } catch {
    cache.set(page, empty);
    return empty;
  }
}

/**
 * Pages already drawn, by page number and the width they were drawn at.
 *
 * The reason a turn is smooth. Every leaf is a different element — the page
 * lying on the right and the same page lifting off it are not the same node —
 * so without this, starting a turn would mean re-rendering the page that is
 * already on screen, and the leaf would be blank for as long as that took.
 *
 * Bounded, because these are bitmaps: a page at a readable size on a retina
 * display is several megabytes, and a long document would otherwise be held
 * in memory a spread at a time until the tab was closed.
 */
type PageCache = Map<string, HTMLCanvasElement>;

const MAX_CACHED = 6;

function cacheKey(page: number, width: number): string {
  return `${page}@${width}`;
}

/**
 * The page at this width, from the cache or freshly rendered into it.
 *
 * Rendered to a canvas of its own rather than to the one on screen, so the
 * result outlives the element that asked for it — and so a render that is no
 * longer wanted still lands somewhere useful instead of painting over a leaf
 * that has moved on.
 */
async function drawPage(
  doc: PDFDocumentProxy,
  page: number,
  width: number,
  cache: PageCache
): Promise<HTMLCanvasElement | null> {
  const key = cacheKey(page, width);
  const had = cache.get(key);
  if (had) {
    // Touched, so the least recently *used* is the one that goes.
    cache.delete(key);
    cache.set(key, had);
    return had;
  }

  const loaded = await doc.getPage(page);
  const dpr = Math.min(window.devicePixelRatio || 1, MAX_DPR);
  const natural = loaded.getViewport({ scale: 1 });
  const viewport = loaded.getViewport({ scale: (width / natural.width) * dpr });

  const canvas = document.createElement("canvas");
  canvas.width = Math.max(1, Math.round(viewport.width));
  canvas.height = Math.max(1, Math.round(viewport.height));
  const context = canvas.getContext("2d");
  if (!context) return null;

  await loaded.render({ canvas, canvasContext: context, viewport }).promise;

  cache.set(key, canvas);
  for (const oldest of cache.keys()) {
    if (cache.size <= MAX_CACHED) break;
    cache.delete(oldest);
  }
  return canvas;
}

/**
 * One page of paper, drawn or blank.
 *
 * Blank is a real state rather than an absence: the inside of a cover and the
 * back of a last page are both paper, and leaving a hole there would show the
 * pane's background through the book.
 */
function Leaf({
  doc,
  page,
  size,
  side,
  cache,
  onFollow,
  find,
}: {
  doc: PDFDocumentProxy;
  page: number | null;
  size: Size;
  side: "left" | "right";
  cache: PageCache;
  /** Given only to pages lying still: a leaf in mid-air is not clickable. */
  onFollow?: (spot: Hotspot) => void;
  find?: { query: string; cache: TextCache; current: Found | null };
}) {
  return (
    <div
      className={`editor-pdf-leaf ${side}`}
      style={{ width: size.width, height: size.height }}
    >
      {page !== null && <PageCanvas doc={doc} page={page} size={size} cache={cache} />}
      {page !== null && onFollow && (
        <LinkLayer doc={doc} page={page} size={size} onFollow={onFollow} />
      )}
      {page !== null && find && (
        <MarkLayer
          doc={doc}
          page={page}
          size={size}
          query={find.query}
          cache={find.cache}
          current={find.current?.page === page ? find.current : null}
        />
      )}
    </div>
  );
}

/**
 * What a page is showing of a search: every match on it, the current one
 * picked out.
 *
 * The boxes are worked out from the same text the search read, at the size
 * the page is drawn — so they follow the page as it is zoomed, and a page
 * that has not been searched draws nothing.
 */
function MarkLayer({
  doc,
  page,
  size,
  query,
  cache,
  current,
}: {
  doc: PDFDocumentProxy;
  page: number;
  size: Size;
  query: string;
  cache: TextCache;
  /** The match the reader is on, when it is on this page. */
  current: Found | null;
}) {
  const [marks, setMarks] = useState<{ box: Box; span: Span }[]>([]);

  useEffect(() => {
    let dropped = false;
    if (!query.trim()) {
      setMarks([]);
      return;
    }

    void (async () => {
      const read = await readText(doc, page, cache);
      const spans = matchSpans(read.text, query);
      if (dropped || spans.length === 0) {
        if (!dropped) setMarks([]);
        return;
      }

      const loaded = await doc.getPage(page);
      const natural = loaded.getViewport({ scale: 1 });
      const viewport = loaded.getViewport({ scale: size.width / natural.width });
      if (dropped) return;

      const drawn: { box: Box; span: Span }[] = [];
      for (const span of spans) {
        for (const range of piecesIn(read, span)) {
          const piece = read.pieces[range.index];
          const box = boxFromRect(
            viewport.convertToViewportRectangle([
              piece.x,
              piece.y,
              piece.x + piece.width,
              piece.y + piece.height,
            ])
          );
          drawn.push({ box: sliceBox(box, range, piece.str.length), span });
        }
      }
      setMarks(drawn);
    })();

    return () => {
      dropped = true;
    };
    /* Which match is current is not in here: stepping from one match on a
       page to the next one on the same page moves an outline, and should not
       read the page's text and measure every box again. */
  }, [doc, page, size.width, query, cache]);

  return (
    <>
      {marks.map((mark, index) => (
        <span
          key={index}
          className={`editor-pdf-mark${
            current && mark.span.start === current.span.start ? " current" : ""
          }`}
          style={{
            left: mark.box.left,
            top: mark.box.top,
            width: mark.box.width,
            height: mark.box.height,
          }}
        />
      ))}
    </>
  );
}

/**
 * The clickable parts of a page.
 *
 * This is what makes a book's own index work: the entries on a contents page
 * are links, and following one is the same request the outline panel makes.
 * Transparent boxes over the canvas rather than pdf.js's annotation layer,
 * which brings forms, popups and a stylesheet along with it — none of which
 * belongs in something that only has to be read.
 */
function LinkLayer({
  doc,
  page,
  size,
  onFollow,
}: {
  doc: PDFDocumentProxy;
  page: number;
  size: Size;
  onFollow: (spot: Hotspot) => void;
}) {
  const [spots, setSpots] = useState<Hotspot[]>([]);

  useEffect(() => {
    let dropped = false;
    setSpots([]);
    void readLinks(doc, page, Math.round(size.width)).then((found) => {
      if (!dropped) setSpots(found);
    });
    return () => {
      dropped = true;
    };
  }, [doc, page, size.width]);

  return (
    <>
      {spots.map((spot, index) => (
        <button
          key={index}
          className="editor-pdf-link"
          style={{
            left: spot.left,
            top: spot.top,
            width: spot.width,
            height: spot.height,
          }}
          /* The book turns a page when it is clicked, and following a link is
             not that. */
          onClick={(event) => {
            event.stopPropagation();
            onFollow(spot);
          }}
          title={spot.page !== null ? `Go to page ${spot.page}` : (spot.url ?? "")}
        />
      ))}
    </>
  );
}

/**
 * A page, on screen at the size it is being shown.
 *
 * Painted from the cache rather than scaled with CSS: a PDF is vector art,
 * and a bitmap stretched to 150% is the one thing a reader must not look
 * like. A cached page is copied in a layout effect — before the browser
 * paints — so a leaf that mounts mid-turn is never seen empty.
 */
function PageCanvas({
  doc,
  page,
  size,
  cache,
}: {
  doc: PDFDocumentProxy;
  page: number;
  size: Size;
  cache: PageCache;
}) {
  const canvasRef = useRef<HTMLCanvasElement>(null);
  const [drawn, setDrawn] = useState(false);

  useLayoutEffect(() => {
    let dropped = false;
    const width = Math.round(size.width);

    const show = (source: HTMLCanvasElement) => {
      const canvas = canvasRef.current;
      if (!canvas) return;
      canvas.width = source.width;
      canvas.height = source.height;
      canvas.getContext("2d")?.drawImage(source, 0, 0);
      setDrawn(true);
    };

    const ready = cache.get(cacheKey(page, width));
    if (ready) {
      show(ready);
      return;
    }

    setDrawn(false);
    void drawPage(doc, page, width, cache)
      .then((made) => {
        if (!dropped && made) show(made);
      })
      .catch(() => {
        /* A page that will not draw: the paper stays blank, which is what
           the rest of the book already looks like. */
      });

    return () => {
      dropped = true;
    };
  }, [doc, page, size.width, cache]);

  return (
    <canvas
      ref={canvasRef}
      className="editor-pdf-canvas"
      style={{
        width: size.width,
        height: size.height,
        // Hidden until it has been painted: a canvas sized and empty is a
        // white flash in the middle of a page turn.
        visibility: drawn ? "visible" : "hidden",
      }}
    />
  );
}
