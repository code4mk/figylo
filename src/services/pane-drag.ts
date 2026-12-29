/**
 * Dragging the divider beside a fixed-width pane.
 *
 * Shared because the editor has several of these — the explorer, the preview
 * column, the PDF reader's contents — and they are the same gesture with
 * different numbers. The part that is easy to get wrong is the sign: a pane
 * to the *right* of its divider grows as the pointer moves left, one to the
 * left grows as it moves right.
 */

export interface Pane {
  width: number;
  min: number;
  max: number;
  /** Which side of the divider the pane is on. */
  side: "left" | "right";
  /** The width while the pointer is down; null when it is released. */
  onDrag: (width: number | null) => void;
  onCommit: (width: number) => void;
}

/**
 * Follows the pointer until it is released.
 *
 * The live width goes to `onDrag` and only the final one to `onCommit`:
 * widths that are kept are persisted to `localStorage`, and writing that on
 * every pointer move would put a synchronous storage write in the middle of
 * a drag.
 */
export function startPaneDrag(event: { button: number; clientX: number }, pane: Pane): void {
  if (event.button !== 0) return;
  const startX = event.clientX;
  let latest = pane.width;

  const onMove = (moved: PointerEvent) => {
    const travelled = moved.clientX - startX;
    const next = pane.side === "right" ? pane.width - travelled : pane.width + travelled;
    latest = Math.min(pane.max, Math.max(pane.min, next));
    pane.onDrag(latest);
  };
  const onUp = () => {
    pane.onDrag(null);
    pane.onCommit(latest);
    window.removeEventListener("pointermove", onMove);
    window.removeEventListener("pointerup", onUp);
  };
  window.addEventListener("pointermove", onMove);
  window.addEventListener("pointerup", onUp);
}
