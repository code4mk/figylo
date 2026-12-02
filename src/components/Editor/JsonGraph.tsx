import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ChevronsDownUp,
  ChevronsUpDown,
  Crosshair,
  Minus,
  MousePointer2,
  Plus,
  RotateCcw,
  Scan,
  Columns3,
  Eye,
  EyeOff,
} from "lucide-react";
import { parentPath, type GraphBox, type JsonGraph as Graph } from "../../services/editor-json";
import {
  branch,
  level,
  place,
  snap,
  worthFolding,
  type Nudge,
} from "../../services/editor-graph";
import { ContextMenu, ContextMenuItem, ContextMenuSeparator } from "./ContextMenu";

/**
 * The document as boxes and edges.
 *
 * **This component does no layout.** Every `x`, `y`, `w` and `h` arrives
 * decided from `json/graph.rs`, for the same reason the parse is over there:
 * what crosses the IPC boundary should be what gets drawn. Working out
 * positions here would mean the subtree crossing, and the subtree is the thing
 * being kept on the other side.
 *
 * Folding is the same argument from the other end. A folded subtree takes no
 * room and the boxes beside it move up, so the fold has to be known where the
 * packing happens — hiding boxes here would leave the gaps where they used to
 * be. What this component owns is the gesture; what Rust owns is the
 * consequence.
 *
 * The one position this side decides is the one the layout cannot know: where
 * somebody dragged a box to, because they wanted it beside something else.
 * That is an offset from the laid-out place rather than a coordinate — see
 * `editor-graph.ts`, which holds the arithmetic and the tests for it.
 *
 * So what is left here is a viewport, the gestures, and the drawing itself.
 * That is a deliberate shape rather than a thin one: when the picture is
 * wrong, the question is which side is wrong, and the answer is never "both".
 *
 * ## Why SVG and not canvas
 *
 * Four hundred boxes is the cap, so this is a few thousand elements — well
 * inside what SVG draws without complaint, and it brings text selection, crisp
 * scaling at any zoom and ordinary CSS theming with it. Canvas would be faster
 * at ten thousand boxes, which is a number the cap exists to prevent because
 * nobody can read it.
 */

/** Zoom bounds. Past these it is either unreadable or one box. */
const MIN_SCALE = 0.1;
const MAX_SCALE = 2.5;

/** Space left around the drawing when it is fitted. */
const FIT_PAD = 28;

/** Characters per pixel of box width, matching `CHAR_W` in `graph.rs`. */
const CHAR_W = 6.6;

/** Header height, matching `HEADER_H` in `graph.rs`. */
const HEADER_H = 24;
const ROW_H = 20;

/**
 * How far the pointer travels before a press becomes a drag.
 *
 * Without it every click on a box is a one-pixel drag, and a box you meant to
 * click walks away from where the layout put it. Four pixels is below what a
 * deliberate drag ever is and above what a click's jitter ever is.
 */
const SLOP = 4;

interface JsonGraphProps {
  graph: Graph;
  /**
   * Changes when the drawing is of something else — another document, or
   * another subtree. The view refits on it, and **not** on the graph itself:
   * folding a box redraws the graph, and a view that snapped back to fit on
   * every fold would throw away where you were looking.
   */
  fitKey: string;
  /** Puts the editor's cursor on a value's line. */
  onGoToLine: (line: number) => void;
  /** Draws this subtree on its own. */
  onFocus: (path: string) => void;
  /** Folds a box shut, or opens it. */
  onToggle: (path: string) => void;
  /** Folds or opens several at once — a branch, a column, everything. */
  onFold: (paths: string[], folded: boolean) => void;
  /** Boxes taken out of the drawing by hand, by path. */
  hidden: ReadonlySet<string>;
  /** Take these out of the drawing. */
  onHide: (paths: string[]) => void;
  /** Put them back. */
  onShow: (paths: string[]) => void;
  /** Highlighted because the tree or a search put it there. */
  activePath: string | null;
  /** Where boxes have been dragged to, by path. */
  moved: ReadonlyMap<string, Nudge>;
  /** A drag has finished: add this to the paths' offsets. */
  onMove: (paths: string[], dx: number, dy: number) => void;
  /** Forget where these were dragged to; back to the laid-out place. */
  onPutBack: (paths: string[]) => void;
  /** Put everything back where the layout had it. */
  onResetLayout: () => void;
}

interface View {
  scale: number;
  x: number;
  y: number;
}

/** The press in flight: the background being panned, or a box being dragged. */
type Gesture =
  | { kind: "pan"; x: number; y: number; view: View }
  | {
      kind: "box";
      x: number;
      y: number;
      paths: string[];
      moved: boolean;
      /** The latest delta, in drawing units. Kept here as well as in state
          because the press that ends the drag has to read it, and a ref is
          current whatever React has or has not flushed by then. */
      dx: number;
      dy: number;
    };

export function JsonGraph({
  graph,
  fitKey,
  onGoToLine,
  onFocus,
  onToggle,
  onFold,
  hidden,
  onHide,
  onShow,
  activePath,
  moved,
  onMove,
  onPutBack,
  onResetLayout,
}: JsonGraphProps) {
  const frame = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<View>({ scale: 1, x: 0, y: 0 });
  /** The box under the pointer, so its edges can be picked out of the rest. */
  const [hover, setHover] = useState<number | null>(null);
  /** The box somebody clicked. Its branch stays lit while the rest dims. */
  const [selected, setSelected] = useState<string | null>(null);
  const [menu, setMenu] = useState<{ box: GraphBox; x: number; y: number } | null>(null);
  /** The drag being drawn, before it is committed to `moved`. */
  const [drag, setDrag] = useState<{ paths: string[]; dx: number; dy: number } | null>(null);

  const gesture = useRef<Gesture | null>(null);
  /** Set by a drag, read by the click that follows it, cleared after. */
  const dragged = useRef(false);
  /** The zoom, readable from a pointer handler that must not depend on it. */
  const scale = useRef(view.scale);
  scale.current = view.scale;

  /*
    The drag in progress on top of the drags already made.

    Kept separate so that a gesture is one state update per frame here rather
    than one round trip through the pane's state per frame — and so that a
    drag abandoned halfway leaves nothing behind.
  */
  const nudges = useMemo(() => {
    if (!drag) return moved;
    const next = new Map(moved);
    for (const path of drag.paths) {
      const was = next.get(path) ?? { dx: 0, dy: 0 };
      next.set(path, { dx: was.dx + drag.dx, dy: was.dy + drag.dy });
    }
    return next;
  }, [moved, drag]);

  const placed = useMemo(() => place(graph, nudges), [graph, nudges]);

  /**
   * The hidden boxes, filed under the box they were hidden from.
   *
   * Rust says *how many* a box is missing, which is what gets drawn; this
   * says *which*, which is what the offer to bring them back needs. The two
   * can disagree after an edit renames a key, and then the count is the
   * honest one and this is the one that undoes something.
   */
  const tucked = useMemo(() => {
    const by = new Map<string, string[]>();
    for (const path of hidden) {
      const parent = parentPath(path);
      if (parent === null) continue;
      const kin = by.get(parent);
      if (kin) kin.push(path);
      else by.set(parent, [path]);
    }
    return by;
  }, [hidden]);

  /** What is lit when something is selected: the box, its line of descent. */
  const lit = useMemo(() => {
    if (selected === null) return null;
    const under = new Set(branch(graph, selected));
    if (under.size === 0) return null;
    // Its ancestors too, so a selection reads as a path from the root rather
    // than as a subtree floating in a dimmed diagram.
    let at = graph.boxes.find((box) => box.path === selected)?.parent ?? null;
    while (at !== null) {
      const parent = graph.boxes.find((box) => box.id === at);
      if (!parent) break;
      under.add(parent.path);
      at = parent.parent;
    }
    return under;
  }, [graph, selected]);

  const bounds = useRef(placed.bounds);
  bounds.current = placed.bounds;

  const fit = useCallback((): View => {
    const box = frame.current?.getBoundingClientRect();
    const area = bounds.current;
    if (!box || area.width <= 0 || area.height <= 0) return { scale: 1, x: 0, y: 0 };

    const scale = Math.min(
      1,
      Math.max(
        MIN_SCALE,
        Math.min(
          (box.width - FIT_PAD * 2) / area.width,
          (box.height - FIT_PAD * 2) / area.height
        )
      )
    );
    return {
      scale,
      // The drawing's own origin is not always zero once a box has been
      // dragged left of it, so the fit is against the rectangle rather than
      // against the size.
      x: (box.width - area.width * scale) / 2 - area.x * scale,
      y: (box.height - area.height * scale) / 2 - area.y * scale,
    };
  }, []);

  // A different drawing starts fitted; the same drawing folded does not.
  useEffect(() => {
    setView(fit());
  }, [fit, fitKey]);

  const zoomBy = useCallback((factor: number, originX?: number, originY?: number) => {
    setView((current) => {
      const next = Math.min(MAX_SCALE, Math.max(MIN_SCALE, current.scale * factor));
      const box = frame.current?.getBoundingClientRect();
      // Zoom towards the pointer when there is one, and towards the middle
      // otherwise: zooming towards a corner makes a large graph feel like it
      // is running away from you.
      const px = originX ?? (box ? box.width / 2 : 0);
      const py = originY ?? (box ? box.height / 2 : 0);
      const ratio = next / current.scale;
      return {
        scale: next,
        x: px - (px - current.x) * ratio,
        y: py - (py - current.y) * ratio,
      };
    });
  }, []);

  const onWheel = useCallback(
    (event: React.WheelEvent) => {
      const box = frame.current?.getBoundingClientRect();
      const x = event.clientX - (box?.left ?? 0);
      const y = event.clientY - (box?.top ?? 0);

      // A trackpad's two-finger scroll pans; pinch and ctrl-wheel zoom. That
      // is what every map and every canvas in this app does, and a graph that
      // zoomed on a plain scroll would be impossible to read past on a laptop.
      if (event.ctrlKey || event.metaKey) {
        zoomBy(event.deltaY < 0 ? 1.1 : 1 / 1.1, x, y);
        return;
      }
      setView((current) => ({
        ...current,
        x: current.x - event.deltaX,
        y: current.y - event.deltaY,
      }));
    },
    [zoomBy]
  );

  const onPointerDown = useCallback(
    (event: React.PointerEvent) => {
      if (event.button !== 0) return;
      // Cleared here as well as after the click, for the gesture that ends in
      // a cancel and so never produces one: a stale flag would swallow the
      // next real click on a box.
      dragged.current = false;
      const target = (event.target as Element).closest("[data-box]");
      const path = target?.getAttribute("data-path");

      gesture.current = path
        ? {
            kind: "box",
            x: event.clientX,
            y: event.clientY,
            // Shift takes the subtree along. A box dragged out of a branch on
            // its own is usually a mistake; a branch moved aside to make room
            // is the thing people are actually doing.
            paths: event.shiftKey || event.altKey ? branch(graph, path) : [path],
            moved: false,
            dx: 0,
            dy: 0,
          }
        : { kind: "pan", x: event.clientX, y: event.clientY, view };

      (event.currentTarget as Element).setPointerCapture(event.pointerId);
    },
    [graph, view]
  );

  const onPointerMove = useCallback((event: React.PointerEvent) => {
    const start = gesture.current;
    if (!start) return;

    const dx = event.clientX - start.x;
    const dy = event.clientY - start.y;

    if (start.kind === "pan") {
      setView({ scale: start.view.scale, x: start.view.x + dx, y: start.view.y + dy });
      return;
    }

    if (!start.moved && Math.abs(dx) < SLOP && Math.abs(dy) < SLOP) return;
    start.moved = true;
    dragged.current = true;
    // Divided by the scale so the box stays under the pointer: at half zoom,
    // a hundred pixels of pointer is two hundred pixels of drawing.
    start.dx = dx / scale.current;
    start.dy = dy / scale.current;
    setDrag({ paths: start.paths, dx: start.dx, dy: start.dy });
  }, []);

  const endGesture = useCallback(
    (event: React.PointerEvent) => {
      const start = gesture.current;
      gesture.current = null;
      const element = event.currentTarget as Element;
      if (element.hasPointerCapture(event.pointerId)) {
        element.releasePointerCapture(event.pointerId);
      }

      if (start?.kind === "box" && start.moved) {
        onMove(start.paths, snap(start.dx), snap(start.dy));
      }
      setDrag(null);
    },
    [onMove]
  );

  const edges = useMemo(
    () =>
      placed.edges.map((edge) => {
        /*
          A cubic with horizontal handles: the curve leaves the parent going
          right and arrives at the child going right, so it reads as a flow
          rather than as a wire that happens to connect two points. Every
          arrowhead therefore enters its box from the left, whatever the two
          positions are — which is the consistency worth having.

          The backwards case is only reachable now that boxes can be dragged:
          a child moved to the left of its parent. A wide swing rather than
          the same small bend, because at this distance the small one doubles
          the curve back over itself into a kink.
        */
        const span = edge.x2 - edge.x1;
        const bend = span > 0 ? Math.max(18, span / 2) : Math.max(48, -span / 3);
        return {
          key: `${edge.from}-${edge.to}`,
          hot: hover !== null && (edge.from === hover || edge.to === hover),
          d: `M ${edge.x1} ${edge.y1} C ${edge.x1 + bend} ${edge.y1}, ${
            edge.x2 - bend
          } ${edge.y2}, ${edge.x2} ${edge.y2}`,
        };
      }),
    [placed.edges, hover]
  );

  /**
   * A click on a box, once it is established that it was a click.
   *
   * The press that ends a drag still arrives here as a click on whatever the
   * pointer is over, and the frame clears the flag afterwards — so this runs
   * first and sees it. Without that, letting go of a box you have just moved
   * also scrolls the editor to it.
   */
  const activate = useCallback(
    (box: GraphBox) => {
      if (dragged.current) return;
      setSelected(box.path);
      onGoToLine(box.line);
    },
    [onGoToLine]
  );

  /** The menu's box, as it is now — it may have been folded under the menu. */
  const target = menu?.box;

  return (
    <div className="editor-json-graph relative flex-1 min-h-0">
      <div
        ref={frame}
        className={`absolute inset-0 overflow-hidden${drag ? " dragging" : ""}`}
        tabIndex={0}
        onWheel={onWheel}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endGesture}
        onPointerCancel={endGesture}
        onKeyDown={(event) => {
          if (event.key === "Escape") setSelected(null);
          else if (event.key === "0") setView(fit());
          else if (event.key === "+" || event.key === "=") zoomBy(1.2);
          else if (event.key === "-") zoomBy(1 / 1.2);
          else return;
          event.preventDefault();
          event.stopPropagation();
        }}
        onClick={(event) => {
          // A click that ended a drag is not a click on anything.
          if (dragged.current) {
            dragged.current = false;
            return;
          }
          if (!(event.target as Element).closest("[data-box]")) setSelected(null);
        }}
      >
        <svg width="100%" height="100%" role="presentation">
          <defs>
            {/* The surface. A dotted field is what says "this pans" before
                anybody has tried to pan it, and it gives a dragged box
                somewhere to land rather than a void to float in. */}
            <pattern
              id="editor-json-grid"
              x={view.x}
              y={view.y}
              width={24 * view.scale}
              height={24 * view.scale}
              patternUnits="userSpaceOnUse"
            >
              <circle cx={1} cy={1} r={1} />
            </pattern>
            {/*
              The arrowhead, twice: one for an ordinary edge and one for a
              highlighted one, identical but for the colour.

              `markerUnits` is the whole point of them being written out like
              this. Its default is `strokeWidth`, which scales the head with
              the line — so a highlighted edge, drawn thicker to stand out,
              arrived with a head half again as large as every other one, and
              the heads changed size as you moved the pointer around. In user
              space they are one size, and the only thing highlighting changes
              is what it says it changes.
            */}
            <marker
              id="editor-json-arrow"
              markerUnits="userSpaceOnUse"
              markerWidth={9}
              markerHeight={9}
              refX={8}
              refY={4.5}
              orient="auto"
            >
              <path d="M 1 1.5 L 8 4.5 L 1 7.5 z" />
            </marker>
            <marker
              id="editor-json-arrow-hot"
              markerUnits="userSpaceOnUse"
              markerWidth={9}
              markerHeight={9}
              refX={8}
              refY={4.5}
              orient="auto"
            >
              <path className="hot" d="M 1 1.5 L 8 4.5 L 1 7.5 z" />
            </marker>
          </defs>

          <rect
            className="editor-json-grid"
            width="100%"
            height="100%"
            fill="url(#editor-json-grid)"
          />

          <g transform={`translate(${view.x} ${view.y}) scale(${view.scale})`}>
            <g className="editor-json-edges">
              {edges.map((edge) => (
                <path
                  key={edge.key}
                  className={edge.hot ? "hot" : ""}
                  markerEnd={`url(#editor-json-arrow${edge.hot ? "-hot" : ""})`}
                  d={edge.d}
                />
              ))}
            </g>
            {placed.boxes.map((item) => (
              <Box
                key={item.id}
                box={item}
                active={item.path === activePath}
                hovered={item.id === hover}
                selected={item.path === selected}
                dim={lit !== null && !lit.has(item.path)}
                nudged={nudges.has(item.path)}
                onHover={setHover}
                onActivate={activate}
                onShow={() => onShow(tucked.get(item.path) ?? [])}
                onFocus={onFocus}
                onToggle={onToggle}
                onMenu={(box, x, y) => setMenu({ box, x, y })}
              />
            ))}
          </g>
        </svg>
      </div>

      <div className="editor-json-zoom absolute bottom-2 right-2 flex items-center gap-1">
        {moved.size > 0 && (
          <button
            onClick={onResetLayout}
            title="Put every box back where the layout had it"
            aria-label="Reset the layout"
          >
            <RotateCcw size={11} />
          </button>
        )}
        <button onClick={() => zoomBy(1 / 1.2)} title="Zoom out (−)" aria-label="Zoom out">
          <Minus size={11} />
        </button>
        <span className="tabular-nums">{Math.round(view.scale * 100)}%</span>
        <button onClick={() => zoomBy(1.2)} title="Zoom in (+)" aria-label="Zoom in">
          <Plus size={11} />
        </button>
        <button onClick={() => setView(fit())} title="Fit to the pane (0)" aria-label="Fit">
          <Crosshair size={11} />
        </button>
      </div>

      <div className="editor-json-hint absolute bottom-2 left-2 flex items-center gap-1">
        <MousePointer2 size={10} />
        <span className="truncate">Drag to move · ⇧drag takes the branch · right-click for more</span>
      </div>

      {graph.omitted > 0 && (
        <div className="editor-json-omitted absolute top-2 left-2">
          Too large to draw whole — {graph.omitted} more below this, and more beyond
          those. Fold a box, or double-click one to draw it on its own.
        </div>
      )}

      {menu && target && (
        <ContextMenu x={menu.x} y={menu.y} onDismiss={() => setMenu(null)}>
          <ContextMenuItem
            icon={<Scan size={12} />}
            label="Draw only this"
            hint="double-click"
            onClick={() => {
              onFocus(target.path);
              setMenu(null);
            }}
          />
          <ContextMenuItem
            icon={target.collapsed ? <ChevronsUpDown size={12} /> : <ChevronsDownUp size={12} />}
            label={target.collapsed ? "Open this box" : "Fold this box"}
            disabled={target.boxes === 0}
            onClick={() => {
              onToggle(target.path);
              setMenu(null);
            }}
          />
          <ContextMenuSeparator />
          <ContextMenuItem
            icon={<ChevronsDownUp size={12} />}
            label="Fold everything under it"
            disabled={target.boxes === 0}
            onClick={() => {
              onFold(worthFolding(graph, branch(graph, target.path)), true);
              setMenu(null);
            }}
          />
          <ContextMenuItem
            icon={<ChevronsUpDown size={12} />}
            label="Open everything under it"
            onClick={() => {
              onFold(branch(graph, target.path), false);
              setMenu(null);
            }}
          />
          <ContextMenuItem
            icon={<Columns3 size={12} />}
            label={`Fold this whole column (${
              worthFolding(graph, level(graph, target.depth)).length
            })`}
            disabled={worthFolding(graph, level(graph, target.depth)).length === 0}
            onClick={() => {
              onFold(worthFolding(graph, level(graph, target.depth)), true);
              setMenu(null);
            }}
          />
          <ContextMenuSeparator />
          <ContextMenuItem
            icon={<EyeOff size={12} />}
            label="Hide this box"
            hint="and its branch"
            disabled={target.parent === null}
            onClick={() => {
              onHide([target.path]);
              setMenu(null);
            }}
          />
          <ContextMenuItem
            icon={<Eye size={12} />}
            label={`Show what is hidden here (${target.hiddenBoxes})`}
            disabled={target.hiddenBoxes === 0}
            onClick={() => {
              onShow(tucked.get(target.path) ?? []);
              setMenu(null);
            }}
          />
          <ContextMenuSeparator />
          <ContextMenuItem
            icon={<RotateCcw size={12} />}
            label="Put this branch back"
            disabled={branch(graph, target.path).every((path) => !moved.has(path))}
            onClick={() => {
              onPutBack(branch(graph, target.path));
              setMenu(null);
            }}
          />
          <ContextMenuItem
            icon={<Crosshair size={12} />}
            label={`Go to line ${target.line}`}
            onClick={() => {
              onGoToLine(target.line);
              setMenu(null);
            }}
          />
        </ContextMenu>
      )}
    </div>
  );
}

/** One box, with its rows. */
function Box({
  box,
  active,
  hovered,
  selected,
  dim,
  nudged,
  onHover,
  onActivate,
  onShow,
  onFocus,
  onToggle,
  onMenu,
}: {
  box: GraphBox;
  active: boolean;
  hovered: boolean;
  selected: boolean;
  dim: boolean;
  /** Somebody has dragged this one, so it carries a mark saying so. */
  nudged: boolean;
  onHover: (id: number | null) => void;
  onActivate: (box: GraphBox) => void;
  /** Bring back whatever was hidden from this box. */
  onShow: () => void;
  onFocus: (path: string) => void;
  onToggle: (path: string) => void;
  onMenu: (box: GraphBox, x: number, y: number) => void;
}) {
  const brackets = box.kind === "array" ? "[ ]" : "{ }";
  /** Room for the label, minus the bracket pill and the chevron. */
  const room = Math.max(4, Math.floor((box.w - 16 - 26 - (box.boxes > 0 ? 18 : 0)) / CHAR_W));

  return (
    <g
      data-box
      data-path={box.path}
      transform={`translate(${box.x} ${box.y})`}
      className={`editor-json-box ${box.kind}${active ? " active" : ""}${
        hovered ? " hovered" : ""
      }${box.collapsed ? " folded" : ""}${selected ? " selected" : ""}${dim ? " dim" : ""}`}
      onPointerEnter={() => onHover(box.id)}
      onPointerLeave={() => onHover(null)}
      onClick={() => onActivate(box)}
      onDoubleClick={() => onFocus(box.path)}
      onContextMenu={(event) => {
        event.preventDefault();
        event.stopPropagation();
        onMenu(box, event.clientX, event.clientY);
      }}
    >
      <title>{box.path}</title>
      <rect width={box.w} height={box.h} rx={6} />
      <line className="editor-json-box-rule" x1={0} y1={HEADER_H} x2={box.w} y2={HEADER_H} />

      <text className="editor-json-box-kind" x={8} y={16}>
        {brackets}
      </text>
      <text className="editor-json-box-label" x={30} y={16}>
        {clip(box.label, room)}
      </text>

      {/*
        The fold.

        Drawn only where it would do something: a box whose children are all
        scalars has no boxes under it, and a chevron that does nothing is
        worse than no chevron. `stopPropagation` because the box itself goes
        to the line — folding something should not also scroll the editor.
      */}
      {box.boxes > 0 && (
        <g
          className="editor-json-fold"
          onClick={(event) => {
            event.stopPropagation();
            onToggle(box.path);
          }}
          onDoubleClick={(event) => event.stopPropagation()}
          onPointerDown={(event) => event.stopPropagation()}
          role="button"
          aria-label={box.collapsed ? "Open this node" : "Fold this node"}
        >
          <rect x={box.w - 22} y={5} width={16} height={14} rx={3} />
          <text className="chevron" x={box.w - 14} y={16}>
            {box.collapsed ? "+" : "−"}
          </text>
        </g>
      )}

      {box.rows.map((row, index) => {
        const key = row.key === null ? `[${index}]` : row.key;
        // The key gets first claim on the width and the value takes what is
        // left: a row that cut the key to fit a long value would be a row you
        // cannot tell apart from the one above it.
        const keyRoom = Math.min(key.length, Math.max(4, Math.floor(room * 0.6)));
        const shownKey = clip(key, keyRoom);
        const valueRoom = Math.max(0, room - shownKey.length - 2);
        return (
          <text key={index} className="editor-json-field" x={8} y={row.y + 14}>
            <tspan className="k">{shownKey}</tspan>
            <tspan className="sep">: </tspan>
            <tspan className={`v ${row.kind}`}>{clip(row.preview, valueRoom)}</tspan>
          </text>
        );
      })}

      {box.hidden > 0 && (
        <text
          className="editor-json-field more"
          x={8}
          y={HEADER_H + box.rows.length * ROW_H + 14}
        >
          +{box.hidden} more
        </text>
      )}

      {/* What folding it away took with it, so a folded box is not a dead end. */}
      {box.collapsed && (
        <text className="editor-json-folded-count" x={box.w - 26} y={box.h - 7}>
          +{box.boxes}
        </text>
      )}

      {/*
        What was hidden from here, and the way back.

        The whole reason hiding is safe: a box you put away leaves a mark on
        its parent saying so, and clicking the mark undoes it. Without one,
        hiding is a thing that silently loses part of the picture and the only
        way back is the toolbar's "open everything".

        It shares the bottom-right corner with the folded count, which never
        collides with it: a folded box reaches none of its children, so it
        never has any of them hidden.
      */}
      {box.hiddenBoxes > 0 && !box.collapsed && (
        <g
          className="editor-json-tucked"
          onClick={(event) => {
            event.stopPropagation();
            onShow();
          }}
          onDoubleClick={(event) => event.stopPropagation()}
          onPointerDown={(event) => event.stopPropagation()}
          role="button"
          aria-label={`Show ${box.hiddenBoxes} hidden here`}
        >
          <title>{`${box.hiddenBoxes} hidden — click to bring back`}</title>
          <rect x={box.w - 62} y={box.h - 16} width={56} height={13} rx={3} />
          <text x={box.w - 58} y={box.h - 6}>
            {box.hiddenBoxes} hidden
          </text>
        </g>
      )}

      {/* A box standing somewhere the layout did not put it says so, quietly:
          otherwise "reset the layout" looks like it would undo something you
          cannot see. */}
      {nudged && <circle className="editor-json-moved" cx={6} cy={box.h - 6} r={2.5} />}
    </g>
  );
}

function clip(text: string, room: number): string {
  if (text.length <= room) return text;
  if (room <= 1) return "…";
  return `${text.slice(0, room - 1)}…`;
}
