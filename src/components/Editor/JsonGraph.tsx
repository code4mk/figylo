import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Crosshair, Minus, Plus } from "lucide-react";
import type { GraphBox, JsonGraph as Graph } from "../../services/editor-json";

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
 * So what is left here is a viewport — pan, zoom, fit — and the drawing
 * itself. That is a deliberate shape rather than a thin one: when the picture
 * is wrong, the question is which side is wrong, and the answer is never
 * "both".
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
  /** Highlighted because the tree or a search put it there. */
  activePath: string | null;
}

interface View {
  scale: number;
  x: number;
  y: number;
}

export function JsonGraph({
  graph,
  fitKey,
  onGoToLine,
  onFocus,
  onToggle,
  activePath,
}: JsonGraphProps) {
  const frame = useRef<HTMLDivElement>(null);
  const [view, setView] = useState<View>({ scale: 1, x: 0, y: 0 });
  /** The box under the pointer, so its edges can be picked out of the rest. */
  const [hover, setHover] = useState<number | null>(null);
  /** Non-null while a drag is in flight: where it started, in screen space. */
  const dragging = useRef<{ x: number; y: number; view: View } | null>(null);

  /** Scale and offset that put the whole drawing in the frame. */
  const size = useRef({ width: graph.width, height: graph.height });
  size.current = { width: graph.width, height: graph.height };

  const fit = useCallback((): View => {
    const box = frame.current?.getBoundingClientRect();
    const { width, height } = size.current;
    if (!box || width <= 0 || height <= 0) return { scale: 1, x: 0, y: 0 };

    const scale = Math.min(
      1,
      Math.max(
        MIN_SCALE,
        Math.min((box.width - FIT_PAD * 2) / width, (box.height - FIT_PAD * 2) / height)
      )
    );
    return {
      scale,
      x: (box.width - width * scale) / 2,
      y: (box.height - height * scale) / 2,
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
      // Only the background drags. A pointer that went down on a box is on
      // its way to a click.
      if ((event.target as Element).closest("[data-box]")) return;
      dragging.current = { x: event.clientX, y: event.clientY, view };
      (event.currentTarget as Element).setPointerCapture(event.pointerId);
    },
    [view]
  );

  const onPointerMove = useCallback((event: React.PointerEvent) => {
    const start = dragging.current;
    if (!start) return;
    setView({
      scale: start.view.scale,
      x: start.view.x + (event.clientX - start.x),
      y: start.view.y + (event.clientY - start.y),
    });
  }, []);

  const endDrag = useCallback((event: React.PointerEvent) => {
    dragging.current = null;
    const element = event.currentTarget as Element;
    if (element.hasPointerCapture(event.pointerId)) {
      element.releasePointerCapture(event.pointerId);
    }
  }, []);

  const edges = useMemo(
    () =>
      graph.edges.map((edge) => {
        // A cubic with horizontal handles: the curve leaves the parent going
        // right and arrives at the child going right, so it reads as a flow
        // rather than as a wire that happens to connect two points.
        const bend = Math.max(18, (edge.x2 - edge.x1) / 2);
        return {
          key: `${edge.from}-${edge.to}`,
          hot: hover !== null && (edge.from === hover || edge.to === hover),
          d: `M ${edge.x1} ${edge.y1} C ${edge.x1 + bend} ${edge.y1}, ${
            edge.x2 - bend
          } ${edge.y2}, ${edge.x2} ${edge.y2}`,
        };
      }),
    [graph.edges, hover]
  );

  return (
    <div className="editor-json-graph relative flex-1 min-h-0">
      <div
        ref={frame}
        className="absolute inset-0 overflow-hidden"
        onWheel={onWheel}
        onPointerDown={onPointerDown}
        onPointerMove={onPointerMove}
        onPointerUp={endDrag}
        onPointerCancel={endDrag}
      >
        <svg width="100%" height="100%" role="presentation">
          <g transform={`translate(${view.x} ${view.y}) scale(${view.scale})`}>
            <g className="editor-json-edges">
              {edges.map((edge) => (
                <path key={edge.key} className={edge.hot ? "hot" : ""} d={edge.d} />
              ))}
            </g>
            {graph.boxes.map((item) => (
              <Box
                key={item.id}
                box={item}
                active={item.path === activePath}
                hovered={item.id === hover}
                onHover={setHover}
                onGoToLine={onGoToLine}
                onFocus={onFocus}
                onToggle={onToggle}
              />
            ))}
          </g>
        </svg>
      </div>

      <div className="editor-json-zoom absolute bottom-2 right-2 flex items-center gap-1">
        <button onClick={() => zoomBy(1 / 1.2)} title="Zoom out" aria-label="Zoom out">
          <Minus size={11} />
        </button>
        <span className="tabular-nums">{Math.round(view.scale * 100)}%</span>
        <button onClick={() => zoomBy(1.2)} title="Zoom in" aria-label="Zoom in">
          <Plus size={11} />
        </button>
        <button onClick={() => setView(fit())} title="Fit to the pane" aria-label="Fit">
          <Crosshair size={11} />
        </button>
      </div>

      {graph.omitted > 0 && (
        <div className="editor-json-omitted absolute top-2 left-2">
          Too large to draw whole — {graph.omitted} more below this, and more beyond
          those. Fold a box, or double-click one to draw it on its own.
        </div>
      )}
    </div>
  );
}

/** One box, with its rows. */
function Box({
  box,
  active,
  hovered,
  onHover,
  onGoToLine,
  onFocus,
  onToggle,
}: {
  box: GraphBox;
  active: boolean;
  hovered: boolean;
  onHover: (id: number | null) => void;
  onGoToLine: (line: number) => void;
  onFocus: (path: string) => void;
  onToggle: (path: string) => void;
}) {
  const brackets = box.kind === "array" ? "[ ]" : "{ }";
  /** Room for the label, minus the bracket pill and the chevron. */
  const room = Math.max(4, Math.floor((box.w - 16 - 26 - (box.boxes > 0 ? 18 : 0)) / CHAR_W));

  return (
    <g
      data-box
      transform={`translate(${box.x} ${box.y})`}
      className={`editor-json-box ${box.kind}${active ? " active" : ""}${
        hovered ? " hovered" : ""
      }${box.collapsed ? " folded" : ""}`}
      onPointerEnter={() => onHover(box.id)}
      onPointerLeave={() => onHover(null)}
      onClick={() => onGoToLine(box.line)}
      onDoubleClick={() => onFocus(box.path)}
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
    </g>
  );
}

function clip(text: string, room: number): string {
  if (text.length <= room) return text;
  if (room <= 1) return "…";
  return `${text.slice(0, room - 1)}…`;
}
