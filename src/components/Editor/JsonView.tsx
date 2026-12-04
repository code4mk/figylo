import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowDown,
  ArrowUp,
  ChevronDown,
  ChevronRight,
  Copy,
  FoldVertical,
  Maximize2,
  Minimize2,
  Network,
  Search,
  UnfoldVertical,
  X,
} from "lucide-react";
import {
  ancestorsOf,
  count,
  flatten,
  jsonClose,
  jsonGraph,
  jsonOpen,
  jsonRows,
  jsonSearch,
  jsonText,
  indexOfPath,
  marks,
  parentPath,
  JsonFound,
  JsonGraph as Graph,
  JsonOpened,
  JsonRow,
  PAGE,
  ROW_HEIGHT,
  sliceFor,
  VisibleRow,
} from "../../services/editor-json";
import { JsonGraph } from "./JsonGraph";
import { snap, type Nudge } from "../../services/editor-graph";
import { formatBytes } from "../../services/editor-fs";

/**
 * The JSON buffer, as a tree and as a graph.
 *
 * It renders whatever CodeMirror currently holds rather than what is on disk,
 * which is the same bargain the Markdown preview makes and for the same
 * reason: a view beside the editor that lags the save is a view of the wrong
 * file. The modal debounces the text it passes in.
 *
 * **The document is not here.** `source` goes to Rust on every change and what
 * comes back is a root row; everything after that is a window — the children
 * of one path, the rows on screen, one subtree's layout. On a 40MB file this
 * component holds a few hundred rows, exactly as it does on a 4KB one.
 *
 * ## What is kept across a re-parse, and what is not
 *
 * Expansion is kept, because it is keyed by path and a path is a fact about
 * the document rather than about one parse of it. Fetched rows are dropped,
 * because the same path may now hold something else. So a re-parse re-asks for
 * the expanded paths — a handful of calls, each answering with at most a page.
 *
 * ## While the file is invalid
 *
 * Which is most of the time somebody is typing. The last good tree stays on
 * screen, dimmed, under a banner that says where the parse stopped, and
 * nothing in it can be expanded — because the document behind it is gone and
 * expanding would ask about a file that no longer exists. Emptying the pane on
 * every keystroke that lands mid-edit would make it unusable.
 */

interface JsonViewProps {
  /** The buffer's id: what the document is filed under in Rust. */
  docId: string;
  /** The buffer's text, debounced by the modal. */
  source: string;
  name: string;
  wide: boolean;
  onToggleWide: () => void;
  /** Puts the editor's cursor on a line. */
  onGoToLine: (line: number) => void;
  onClose: () => void;
}

const SEARCH_MS = 160;
const MAX_HITS = 200;

export function JsonView({
  docId,
  source,
  name,
  wide,
  onToggleWide,
  onGoToLine,
  onClose,
}: JsonViewProps) {
  const [opened, setOpened] = useState<JsonOpened | null>(null);
  const [loaded, setLoaded] = useState<Map<string, JsonRow[]>>(new Map());
  const [expanded, setExpanded] = useState<Set<string>>(() => new Set(["$"]));
  const [mode, setMode] = useState<"tree" | "graph">("tree");
  const [graph, setGraph] = useState<Graph | null>(null);
  const [graphPath, setGraphPath] = useState("$");
  /**
   * Boxes folded shut in the graph, by path.
   *
   * Separate from `expanded`, which is the tree's. They look like the same
   * idea and are opposites: the tree starts shut and is opened, the graph
   * starts open and is folded. Sharing one set would mean opening a box in
   * the graph to see what collapsing it in the tree had done.
   */
  const [folded, setFolded] = useState<Set<string>>(() => new Set());
  /**
   * Where boxes have been dragged to, by path.
   *
   * Offsets from where `graph.rs` put them, not positions — so a box keeps
   * the place somebody chose for it while the layout underneath goes on
   * moving with every fold and every edit. Keyed by path for the same reason
   * expansion is: it is a fact about the document, not about one parse.
   */
  const [nudges, setNudges] = useState<Map<string, Nudge>>(() => new Map());
  /**
   * Boxes put away one at a time, by path.
   *
   * The third thing somebody can do to the drawing, and not the same as
   * folding: folding a box hides what is *under* it, hiding takes the box
   * itself out of the picture. Which is what you want for the one branch
   * that is in the way of reading the rest.
   */
  const [away, setAway] = useState<Set<string>>(() => new Set());
  /**
   * Whether the find bar is up.
   *
   * Shut by default. It is the editor's bargain, for the editor's reason: a
   * field that is always there is a line of the pane spent on a thing nobody
   * is doing most of the time, and in a pane this narrow that line is rows of
   * the tree.
   */
  const [finding, setFinding] = useState(false);
  const [query, setQuery] = useState("");
  const [found, setFound] = useState<JsonFound | null>(null);
  /** Which hit is the current one — the `3` in `3 of 17`. */
  const [at, setAt] = useState(0);
  const [active, setActive] = useState<string | null>(null);
  /**
   * A path to scroll to once it is in the list.
   *
   * State rather than a ref because setting it has to cause the pass that
   * looks for it, and the row usually is not there yet: revealing a hit
   * expands its ancestors and the rows under them are still in flight. It
   * stays set until the row appears, which may be a few renders later.
   */
  const [wanted, setWanted] = useState<string | null>(null);

  const field = useRef<HTMLInputElement>(null);
  const scroller = useRef<HTMLDivElement | null>(null);
  const [scrollTop, setScrollTop] = useState(0);
  const [viewport, setViewport] = useState(400);
  /** `scrollTop`, readable without being a dependency of anything. */
  const offset = useRef(0);

  /** The last tree that parsed, kept so a broken keystroke does not blank the pane. */
  const lastGood = useRef<JsonRow | null>(null);
  const broken = opened?.ok === false;
  const root = opened?.root ?? lastGood.current;

  /** The query and index last jumped to, so a re-parse does not re-jump. */
  const jumped = useRef<{ query: string; at: number } | null>(null);

  /** Paths with a page in flight, so a run of renders asks once. */
  const paging = useRef<Set<string>>(new Set());

  /** `loaded`, for the callbacks that must not depend on it. */
  const fetched = useRef(loaded);
  useEffect(() => {
    fetched.current = loaded;
  }, [loaded]);

  /* ─── Parsing ──────────────────────────────────────────────────────────── */

  const fetchInto = useCallback(
    async (paths: string[]) => {
      if (paths.length === 0) return;
      const windows = await Promise.all(
        paths.map(async (path) => [path, await jsonRows(docId, path, 0, PAGE)] as const)
      );
      setLoaded((current) => {
        const next = new Map(current);
        for (const [path, window] of windows) {
          if (!window.gone) next.set(path, window.rows);
        }
        return next;
      });
    },
    [docId]
  );

  /**
   * The next page of one container's children.
   *
   * A container reports how many children it has and a window brings back a
   * page, so an array of fifty thousand needs this two hundred and fifty
   * times. It is called by the list when the row that says "showing 200 of
   * 50,000" comes into view, which makes it an infinite scroll that costs a
   * page per screen rather than the whole array per expansion.
   *
   * The length check before appending is the interesting line: between the
   * ask and the answer the document may have been re-parsed and this path
   * re-fetched from zero, and appending page two to that would duplicate the
   * first two hundred rows.
   */
  const loadMore = useCallback(
    async (path: string) => {
      if (broken || paging.current.has(path)) return;
      const have = loaded.get(path);
      if (!have) return;
      paging.current.add(path);
      try {
        const window = await jsonRows(docId, path, have.length, PAGE);
        if (window.gone || window.rows.length === 0) return;
        setLoaded((current) => {
          const at = current.get(path);
          if (!at || at.length !== have.length) return current;
          const next = new Map(current);
          next.set(path, [...at, ...window.rows]);
          return next;
        });
      } finally {
        paging.current.delete(path);
      }
    },
    [broken, docId, loaded]
  );

  useEffect(() => {
    let cancelled = false;
    void (async () => {
      const result = await jsonOpen(docId, source);
      if (cancelled) return;
      setOpened(result);
      if (!result.ok) return;

      lastGood.current = result.root;
      // Everything fetched describes the previous parse. The expansion set
      // does not, so it stays and is asked for again.
      setLoaded(new Map());
      await fetchInto([...expanded]);
    })();
    return () => {
      cancelled = true;
    };
    // `expanded` is deliberately not a dependency: expanding fetches its own
    // rows, and re-parsing because something was opened would be a loop.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [docId, source, fetchInto]);

  // The document is per tab and the tab may outlive this pane being open.
  useEffect(() => () => void jsonClose(docId), [docId]);

  /* ─── Expansion ────────────────────────────────────────────────────────── */

  const toggle = useCallback(
    (row: JsonRow) => {
      if (broken) return;
      setExpanded((current) => {
        const next = new Set(current);
        if (next.has(row.path)) {
          next.delete(row.path);
          return next;
        }
        next.add(row.path);
        if (!loaded.has(row.path)) void fetchInto([row.path]);
        return next;
      });
    },
    [broken, loaded, fetchInto]
  );

  /**
   * Opens every ancestor of a path and scrolls to it.
   *
   * Deliberately free of `loaded` and so stable for the life of the document:
   * it is called from the effect that steps through matches, and a callback
   * that changed whenever a window landed would make that effect re-fire on
   * its own fetches. What it needs `loaded` for is only the question "is this
   * ancestor already here", which a ref answers a commit later and at worst
   * costs one window nobody needed.
   */
  const reveal = useCallback(
    async (path: string) => {
      const needed = ancestorsOf(path);
      setExpanded((current) => new Set([...current, ...needed]));
      setActive(path);
      setWanted(path);
      setMode("tree");
      await fetchInto(needed.filter((ancestor) => !fetched.current.has(ancestor)));
    },
    [fetchInto]
  );

  const collapseAll = useCallback(() => {
    setExpanded(new Set(["$"]));
    setActive(null);
  }, []);

  const toggleFold = useCallback((path: string) => {
    setFolded((current) => {
      const next = new Set(current);
      if (!next.delete(path)) next.add(path);
      return next;
    });
  }, []);

  /** Folds or opens a group of boxes — a branch, a column, a whole drawing. */
  const foldMany = useCallback((paths: string[], shut: boolean) => {
    setFolded((current) => {
      const next = new Set(current);
      for (const path of paths) {
        if (shut) next.add(path);
        else next.delete(path);
      }
      return next;
    });
  }, []);

  /* ─── Dragging ─────────────────────────────────────────────────────────── */

  const move = useCallback((paths: string[], dx: number, dy: number) => {
    if (dx === 0 && dy === 0) return;
    setNudges((current) => {
      const next = new Map(current);
      for (const path of paths) {
        const was = next.get(path) ?? { dx: 0, dy: 0 };
        next.set(path, { dx: snap(was.dx + dx), dy: snap(was.dy + dy) });
      }
      return next;
    });
  }, []);

  /* ─── Putting boxes away ───────────────────────────────────────────────── */

  const hide = useCallback((paths: string[]) => {
    setAway((current) => new Set([...current, ...paths]));
  }, []);

  const unhide = useCallback((paths: string[]) => {
    setAway((current) => {
      const next = new Set(current);
      for (const path of paths) next.delete(path);
      return next;
    });
  }, []);

  const putBack = useCallback((paths: string[]) => {
    setNudges((current) => {
      const next = new Map(current);
      for (const path of paths) next.delete(path);
      return next;
    });
  }, []);

  /**
   * Folds every box that is drawn and has something under it.
   *
   * The drawn ones, because those are the paths we know: asking Rust for
   * every container in the document would be the whole tree coming over the
   * wire, which is the thing this design exists to avoid. Folding what is on
   * screen is also what somebody means by it — the next layer down appears
   * folded too, because its parent is shut.
   */
  const foldAll = useCallback(() => {
    if (!graph) return;
    setFolded(
      new Set(graph.boxes.filter((box) => box.boxes > 0).map((box) => box.path))
    );
  }, [graph]);

  /**
   * Opens every box, which is not the same as forgetting what was folded.
   *
   * A box folded in a subtree nobody is looking at is still folded, and the
   * toolbar's "open everything" means the drawing in front of you — so this
   * clears the lot rather than only what is drawn. Folding is the other way
   * round and cannot be: see `foldAll`.
   */
  const openAll = useCallback(() => {
    setFolded(new Set());
    setAway(new Set());
  }, []);

  /* ─── Search ───────────────────────────────────────────────────────────── */

  useEffect(() => {
    if (!query.trim()) {
      setFound(null);
      jumped.current = null;
      return;
    }
    const timer = setTimeout(() => {
      void jsonSearch(docId, query, MAX_HITS).then((result) => {
        setFound(result);
        // Back to the first match, the way retyping a query in the editor
        // starts again from the top rather than from wherever the old
        // search had got to.
        setAt(0);
      });
    }, SEARCH_MS);
    return () => clearTimeout(timer);
  }, [docId, query, opened]);

  const hits = found?.hits ?? [];

  /** The paths with a match in them, for marking the rows as they are drawn. */
  const marked = useMemo(
    () => new Set(found?.hits.map((hit) => hit.path) ?? []),
    [found]
  );

  /**
   * The one match the arrows are on — `5` of `5 of 10`.
   *
   * Drawn differently from the other nine, which is the difference between a
   * list of matches and a search you are stepping through: without it, Enter
   * moves something you cannot see move.
   */
  const current = finding ? found?.hits[at]?.path ?? null : null;

  /**
   * Shows the current match: expands what it is under, selects it, scrolls
   * the tree to it and puts the editor's cursor on its line.
   *
   * One effect for both ways of getting here — a new query landing on its
   * first match, and the arrows stepping through them — because they are the
   * same thing: `at` moved, so go there. `reveal` is stable and `onGoToLine`
   * is the modal's `useCallback`, so nothing re-runs this but `found` and
   * `at`.
   */
  useEffect(() => {
    const hit = found?.hits[at];
    if (!hit) return;

    /*
      Only when the match being asked for has changed.

      The results are searched again on every re-parse, which is every
      debounced keystroke in the editor, and `found` is a new object each
      time. Without this the pane would drag the caret back to match one of
      an old query while somebody was typing somewhere else entirely — the
      pane moving the editor is right when you step, and never otherwise.
    */
    const been = jumped.current;
    if (been && been.query === query && been.at === at) return;
    jumped.current = { query, at };

    void reveal(hit.path);
    onGoToLine(hit.line);
  }, [found, at, query, reveal, onGoToLine]);

  /**
   * What the count beside the field says.
   *
   * `3 of 17`, as the editor's does. A search that found more than it kept
   * says `3 of 200+` and explains itself in the tooltip: the arrows can only
   * walk what came over, and claiming 1,482 while stepping through 200 would
   * be a lie about which number is which.
   */
  const label = useMemo(() => {
    if (!query.trim()) return { text: "", title: "" };
    if (!found) return { text: "…", title: "Searching" };
    if (found.total === 0) return { text: "No results", title: "" };
    if (found.hits.length < found.total) {
      return {
        text: `${at + 1} of ${count(found.hits.length)}+`,
        title: `${count(found.total)} matches — the first ${count(
          found.hits.length
        )} can be stepped through`,
      };
    }
    return { text: `${at + 1} of ${count(found.total)}`, title: "" };
  }, [query, found, at]);

  /**
   * Opens the find bar, or shuts it and forgets what was being searched.
   *
   * Clearing on the way out is the point of the close rather than a detail of
   * it: the matches are marked in the tree itself, so a bar that shut while
   * keeping its query would leave the rows lit up with nothing on screen
   * saying why.
   */
  const toggleFind = useCallback(() => {
    setFinding((open) => {
      if (open) setQuery("");
      return !open;
    });
  }, []);

  // Focused on opening, and the text selected, so a second search is typed
  // over the first rather than beside it.
  useEffect(() => {
    if (!finding) return;
    field.current?.focus();
    field.current?.select();
  }, [finding]);

  /** Walks the matches, wrapping at either end as the editor's find does. */
  const step = useCallback(
    (delta: number) => {
      const total = found?.hits.length ?? 0;
      if (total === 0) return;
      setAt((current) => (current + delta + total) % total);
    },
    [found]
  );

  /* ─── The graph ────────────────────────────────────────────────────────── */

  useEffect(() => {
    if (mode !== "graph" || broken) return;
    let cancelled = false;
    void jsonGraph(docId, graphPath, [...folded], [...away]).then((result) => {
      if (!cancelled) setGraph(result);
    });
    return () => {
      cancelled = true;
    };
  }, [mode, graphPath, docId, opened, broken, folded, away]);

  /* ─── The list ─────────────────────────────────────────────────────────── */

  const { rows, capped } = useMemo(
    () =>
      root
        ? flatten(root, loaded, expanded)
        : { rows: [] as VisibleRow[], capped: false },
    [root, loaded, expanded]
  );

  const watcher = useRef<ResizeObserver | null>(null);

  /**
   * Takes hold of the scrolling element, whenever there is a new one.
   *
   * There is a new one every time the tree comes back: the graph and the
   * search results stand where it does, so switching away unmounts it and
   * switching back mounts a *different* element, scrolled to the top. The
   * list's offset is state and survives that, which is the bug this ref
   * exists to fix — a tree left scrolled halfway down came back drawing its
   * padding above the rows while the element it was in sat at zero, so the
   * pane was a screen of blank space.
   *
   * A callback ref rather than an effect because an effect with no
   * dependencies does not re-run for the second element, and one that
   * depended on the mode would be a list of the places the tree can be
   * hidden behind, waiting to be out of date.
   */
  const hold = useCallback((element: HTMLDivElement | null) => {
    watcher.current?.disconnect();
    watcher.current = null;
    scroller.current = element;
    if (!element) return;

    element.scrollTop = offset.current;
    // The browser clamps that to the content, and a document edited while the
    // graph was up may be shorter than the one scrolled away from. Taking the
    // number back keeps the arithmetic on the same offset the element is at.
    if (element.scrollTop !== offset.current) {
      offset.current = element.scrollTop;
      setScrollTop(element.scrollTop);
    }
    setViewport(element.clientHeight);
    const watch = new ResizeObserver(([entry]) =>
      setViewport(entry.contentRect.height)
    );
    watch.observe(element);
    watcher.current = watch;
  }, []);

  const slice = sliceFor(rows.length, scrollTop, viewport);

  /*
    Pages in whatever the list is showing the end of.

    `loadMore` closes over `loaded`, so each page that lands makes a new one
    of it, which re-runs this, which asks for the next — a paging container
    keeps paging while its "and more" row is on screen and stops the moment it
    scrolls off. Nothing drives this but the rows that are actually drawn.
  */
  useEffect(() => {
    // Only what is being looked at: the slice is computed whatever is on
    // screen, and a "more" row inside it would otherwise page the file in
    // while somebody was reading the graph. The mode is a dependency so that
    // coming back to the tree resumes it without waiting for a scroll.
    if (mode !== "tree") return;
    for (const entry of rows.slice(slice.start, slice.end)) {
      if (entry.kind === "more") void loadMore(entry.path);
    }
  }, [rows, slice.start, slice.end, loadMore, mode]);

  /*
    Scrolls to a revealed path once it is in the list.

    It may take a few passes to get there: the ancestors' rows arrive one
    fetch at a time, and a hit far down a large array is not in the first page
    of its parent, so the parent is paged until the row turns up. That ends on
    its own — a page that brings nothing back leaves `loaded` alone, and the
    chase stops with the list where it was.
  */
  useEffect(() => {
    if (wanted === null) return;
    const index = indexOfPath(rows, wanted);
    if (index < 0) {
      const parent = parentPath(wanted);
      if (parent && !capped) void loadMore(parent);
      return;
    }
    const element = scroller.current;
    // Checked before the path is forgotten: the tree may not be the thing on
    // screen yet, and dropping it here would leave the row expanded but never
    // scrolled to.
    if (!element) return;
    setWanted(null);
    // A third of the way down rather than at the top: a row flush against the
    // edge reads as the start of the file rather than as the thing you asked
    // for.
    const top = Math.max(0, index * ROW_HEIGHT - element.clientHeight / 3);
    element.scrollTo({ top });
    offset.current = top;
    setScrollTop(top);
  }, [wanted, rows, capped, loadMore, mode]);

  const copy = useCallback(
    async (row: JsonRow) => {
      const text = await jsonText(docId, row.path);
      await navigator.clipboard.writeText(text ?? row.preview);
    },
    [docId]
  );

  /* ─── Drawing ──────────────────────────────────────────────────────────── */

  return (
    <div className="editor-json flex flex-col h-full min-h-0">
      <div className="editor-json-bar flex items-center gap-1.5 px-2 shrink-0">
        <span className="editor-json-name truncate" title={name}>
          {name}
        </span>

        <div className="editor-json-modes flex shrink-0">
          <button
            className={mode === "tree" ? "on" : ""}
            onClick={() => setMode("tree")}
            aria-pressed={mode === "tree"}
          >
            Tree
          </button>
          <button
            className={mode === "graph" ? "on" : ""}
            onClick={() => setMode("graph")}
            aria-pressed={mode === "graph"}
            title="Draw the structure"
          >
            <Network size={11} />
            Graph
          </button>
        </div>

        <div className="flex-1" />

        <button
          className={`editor-json-icon${finding ? " on" : ""}`}
          onClick={toggleFind}
          title={finding ? "Close the find bar" : "Find a key or a value"}
          aria-label="Find in this file"
          aria-pressed={finding}
        >
          <Search size={12} />
        </button>

        {mode === "tree" ? (
          <button
            className="editor-json-icon"
            onClick={collapseAll}
            title="Collapse everything"
            aria-label="Collapse everything"
          >
            <FoldVertical size={12} />
          </button>
        ) : (
          <>
            <button
              className="editor-json-icon"
              onClick={foldAll}
              title="Fold every node"
              aria-label="Fold every node"
            >
              <FoldVertical size={12} />
            </button>
            <button
              className="editor-json-icon"
              onClick={openAll}
              title="Open every node and bring back anything hidden"
              aria-label="Open every node"
              disabled={folded.size === 0 && away.size === 0}
            >
              <UnfoldVertical size={12} />
            </button>
          </>
        )}
        <button
          className="editor-json-icon"
          onClick={onToggleWide}
          title={wide ? "Show the editor too" : "Fill the editor"}
          aria-label={wide ? "Show the editor too" : "Fill the editor"}
        >
          {wide ? <Minimize2 size={12} /> : <Maximize2 size={12} />}
        </button>
        <button
          className="editor-json-icon"
          onClick={onClose}
          title="Close"
          aria-label="Close the JSON view"
        >
          <X size={12} />
        </button>
      </div>

      {/*
        The editor's find bar, over the tree instead of over the text. Same
        chrome and the same keys — a count that says which match you are on,
        arrows either side of it, Enter and ⇧Enter to step, Escape to give up
        — because somebody who has used ⌘F in the pane to the left already
        knows how this one works.
      */}
      {finding && (
        <div className="editor-json-find flex items-center gap-1 px-2 shrink-0">
          <div className="editor-find-field">
            <input
              ref={field}
              className="editor-find-input"
              value={query}
              onChange={(event) => setQuery(event.target.value)}
              onKeyDown={(event) => {
                // Kept off the modal, whose own Escape closes the editor.
                event.stopPropagation();
                if (event.key === "Escape") {
                  event.preventDefault();
                  toggleFind();
                } else if (event.key === "Enter") {
                  event.preventDefault();
                  step(event.shiftKey ? -1 : 1);
                }
              }}
              onKeyUp={(event) => event.stopPropagation()}
              placeholder="Find a key or a value"
              spellCheck={false}
              autoComplete="off"
              aria-label="Find in this file"
            />
          </div>

          <span className="editor-find-count tabular-nums" aria-live="polite" title={label.title}>
            {label.text}
          </span>

          <button
            className="editor-find-btn"
            onClick={() => step(-1)}
            disabled={hits.length === 0}
            title="Previous match (⇧↵)"
            aria-label="Previous match"
          >
            <ArrowUp size={12} />
          </button>
          <button
            className="editor-find-btn"
            onClick={() => step(1)}
            disabled={hits.length === 0}
            title="Next match (↵)"
            aria-label="Next match"
          >
            <ArrowDown size={12} />
          </button>
          <button
            className="editor-find-btn"
            onClick={toggleFind}
            title="Close (Esc)"
            aria-label="Close the find bar"
          >
            <X size={12} />
          </button>
        </div>
      )}

      {broken && opened?.error && (
        <button
          className="editor-json-broken shrink-0 text-left"
          onClick={() => onGoToLine(opened.error!.line)}
          title="Go to it"
        >
          <strong>Line {opened.error.line}</strong>
          {`, column ${opened.error.column} — ${opened.error.message}`}
          {lastGood.current && <em> Showing the last version that parsed.</em>}
        </button>
      )}

      {mode === "graph" ? (
        graph ? (
          <JsonGraph
            graph={graph}
            fitKey={`${docId}:${graphPath}`}
            activePath={active}
            onGoToLine={onGoToLine}
            onFocus={setGraphPath}
            onToggle={toggleFold}
            onFold={foldMany}
            hidden={away}
            onHide={hide}
            onShow={unhide}
            moved={nudges}
            onMove={move}
            onPutBack={putBack}
            onResetLayout={() => setNudges(new Map())}
          />
        ) : (
          <p className="editor-json-empty">
            {broken ? "Nothing to draw while the file does not parse." : "Drawing…"}
          </p>
        )
      ) : (
        <div
          ref={hold}
          className={`editor-json-tree flex-1 min-h-0 overflow-auto${
            broken ? " stale" : ""
          }`}
          onScroll={(event) => {
            offset.current = event.currentTarget.scrollTop;
            setScrollTop(offset.current);
          }}
        >
          {root === null ? (
            <p className="editor-json-empty">Reading…</p>
          ) : (
            <>
              <div style={{ height: slice.padTop }} />
              {rows.slice(slice.start, slice.end).map((visible) =>
                visible.kind === "value" ? (
                  <Row
                    key={visible.row.path}
                    row={visible.row}
                    depth={visible.depth}
                    open={visible.open}
                    active={visible.row.path === active}
                    hit={marked.has(visible.row.path)}
                    current={visible.row.path === current}
                    query={query}
                    onToggle={toggle}
                    onGoToLine={onGoToLine}
                    onCopy={copy}
                    onSelect={setActive}
                  />
                ) : (
                  <button
                    key={`more:${visible.path}`}
                    className="editor-json-more"
                    style={{ paddingLeft: 6 + visible.depth * 13 }}
                    onClick={() => void loadMore(visible.path)}
                  >
                    {`${count(visible.shown)} of ${count(visible.total)}`}
                    {broken ? " — waiting for the file to parse" : " — loading the rest…"}
                  </button>
                )
              )}
              <div style={{ height: slice.padBottom }} />
            </>
          )}
        </div>
      )}

      {graphPath !== "$" && mode === "graph" && (
        <button className="editor-json-crumb shrink-0" onClick={() => setGraphPath("$")}>
          Showing {graphPath} — draw the whole document
        </button>
      )}

      <div className="editor-json-foot flex items-center gap-2 px-2 shrink-0">
        {opened?.ok && (
          <>
            <span>{count(opened.nodes)} values</span>
            <span>{formatBytes(opened.bytes)}</span>
            <span>{count(opened.lines)} lines</span>
          </>
        )}
        {capped && <span className="warn">list truncated — collapse something</span>}
      </div>
    </div>
  );
}

/** One line of the tree. */
function Row({
  row,
  depth,
  open,
  active,
  hit,
  current,
  query,
  onToggle,
  onGoToLine,
  onCopy,
  onSelect,
}: {
  row: JsonRow;
  depth: number;
  open: boolean;
  active: boolean;
  /** Something in this row matched the search. */
  hit: boolean;
  /** And it is the match the find bar is standing on. */
  current: boolean;
  /** What matched, for painting it inside the key and the value. */
  query: string;
  onToggle: (row: JsonRow) => void;
  onGoToLine: (line: number) => void;
  onCopy: (row: JsonRow) => void;
  onSelect: (path: string) => void;
}) {
  const container = row.kind === "object" || row.kind === "array";

  return (
    <div
      className={`editor-json-row${active ? " active" : ""}${hit ? " hit" : ""}${
        current ? " current" : ""
      }`}
      style={{ paddingLeft: 6 + depth * 13 }}
      onClick={() => {
        onSelect(row.path);
        onGoToLine(row.line);
      }}
      title={row.path}
    >
      {container ? (
        <button
          className="twist"
          onClick={(event) => {
            // The twisty is about the tree; the row is about the file. A
            // click that did both would scroll the editor every time
            // somebody opened a folder.
            event.stopPropagation();
            onToggle(row);
          }}
          aria-label={open ? "Collapse" : "Expand"}
          aria-expanded={open}
        >
          {open ? <ChevronDown size={11} /> : <ChevronRight size={11} />}
        </button>
      ) : (
        <span className="twist" />
      )}

      {row.key !== null && (
        <span className="key">{hit ? <Marked text={row.key} query={query} /> : row.key}</span>
      )}
      {row.key !== null && <span className="sep">:</span>}
      <span className={`value ${row.kind}`}>
        {hit ? <Marked text={row.preview} query={query} /> : row.preview}
      </span>
      {row.truncated && <span className="cut">…</span>}

      <span className="flex-1" />
      <button
        className="copy"
        onClick={(event) => {
          event.stopPropagation();
          void onCopy(row);
        }}
        title="Copy this value"
        aria-label="Copy this value"
      >
        <Copy size={10} />
      </button>
      <span className="line tabular-nums">{row.line}</span>
    </div>
  );
}

/**
 * Text with the search painted into it.
 *
 * Only drawn for rows the search actually matched, so the common case — every
 * other row in the file — is still a plain string and costs nothing. Which
 * half of the row matched is not worth asking: marking both and finding
 * nothing in one of them is the same answer.
 */
function Marked({ text, query }: { text: string; query: string }) {
  const runs = marks(text, query);
  if (runs.length === 1 && !runs[0].hit) return <>{text}</>;
  return (
    <>
      {runs.map((run, index) =>
        run.hit ? (
          <mark key={index}>{run.text}</mark>
        ) : (
          <span key={index}>{run.text}</span>
        )
      )}
    </>
  );
}
