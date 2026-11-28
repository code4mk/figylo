import { useCallback, useEffect, useRef, useState } from "react";
import { GripVertical } from "lucide-react";
import { service, type ServiceId } from "../../services/catalog";
import { OverlayPortal } from "../Overlay/OverlayPortal";
import { OVERLAY_Z_MAX } from "../../services/overlay-stack";

/**
 * Where a minimized window goes, and the proof it is still running.
 *
 * Minimizing used to put a window in a row inside the app's status bar. That
 * bar is gone — the native Menu carried everything else in it — and a minimize
 * with nowhere to land is a close that lies about it, so the button went with
 * it. This is the landing place, which is what lets the button come back.
 *
 * It floats rather than sitting in a bar of its own, because a permanent strip
 * for a row that is empty almost all the time is a strip that is wrong almost
 * all the time. Nothing is minimized, nothing is drawn.
 *
 * Above the windows, so it is reachable from under whichever one is in front —
 * the one thing it must never be is behind the window you are trying to get
 * out of.
 *
 * And draggable, for the same reason. Being on top of everything means it is
 * on top of *something*, and at the bottom of the window that something is
 * whatever the primary keeps down there: a status bar, a composer, the last
 * line of a terminal. Rather than guess at a corner that is always free, it
 * starts centred along the bottom and moves wherever it is put.
 */

interface MinimizedDockProps {
  /** In the order they were put away, so the row does not reshuffle itself. */
  windows: ServiceId[];
  onRestore: (id: ServiceId) => void;
}

/** Clear of the window's edges, wherever it is dropped. */
const MARGIN = 8;

export function MinimizedDock({ windows, onRestore }: MinimizedDockProps) {
  /** Null until it is moved, which is what keeps the default a layout rather
   * than a measured guess at where the bottom centre is. */
  const [pos, setPos] = useState<{ x: number; y: number } | null>(null);
  const ref = useRef<HTMLDivElement>(null);
  /** The grab point within the pill, so it does not jump to the cursor. */
  const grab = useRef<{ dx: number; dy: number } | null>(null);

  const clamp = useCallback((x: number, y: number) => {
    const rect = ref.current?.getBoundingClientRect();
    const w = rect?.width ?? 0;
    const h = rect?.height ?? 0;
    return {
      x: Math.min(Math.max(x, MARGIN), Math.max(MARGIN, window.innerWidth - w - MARGIN)),
      y: Math.min(Math.max(y, MARGIN), Math.max(MARGIN, window.innerHeight - h - MARGIN)),
    };
  }, []);

  const onPointerDown = useCallback((event: React.PointerEvent) => {
    if (event.button !== 0) return;
    const rect = ref.current?.getBoundingClientRect();
    if (!rect) return;
    grab.current = { dx: event.clientX - rect.left, dy: event.clientY - rect.top };
    // Captured, so a fast drag that outruns the pill keeps feeding it moves
    // instead of dropping it the moment the pointer leaves.
    event.currentTarget.setPointerCapture(event.pointerId);
  }, []);

  const onPointerMove = useCallback(
    (event: React.PointerEvent) => {
      const held = grab.current;
      if (!held) return;
      setPos(clamp(event.clientX - held.dx, event.clientY - held.dy));
    },
    [clamp]
  );

  const endDrag = useCallback((event: React.PointerEvent) => {
    grab.current = null;
    event.currentTarget.releasePointerCapture?.(event.pointerId);
  }, []);

  /*
    A window that shrinks under a dock parked at its edge would leave it
    half-off, or entirely off. Re-clamped on resize, and only once it has been
    moved — before that the layout is doing the work and has no such problem.
  */
  useEffect(() => {
    if (!pos) return;
    const follow = () => setPos((at) => (at ? clamp(at.x, at.y) : at));
    window.addEventListener("resize", follow);
    return () => window.removeEventListener("resize", follow);
  }, [pos, clamp]);

  if (windows.length === 0) return null;

  return (
    <OverlayPortal>
      <div
        ref={ref}
        className={`fixed flex items-center gap-0.5 rounded-full border border-ft-border bg-ft-surface/95 p-1 shadow-2xl backdrop-blur-md ${
          pos ? "" : "bottom-5 left-1/2 -translate-x-1/2"
        }`}
        style={
          pos
            ? { left: pos.x, top: pos.y, zIndex: OVERLAY_Z_MAX + 1 }
            : { zIndex: OVERLAY_Z_MAX + 1 }
        }
        role="group"
        aria-label="Minimized windows"
      >
        {/*
          The handle. The pill is a row of buttons, so dragging it by its
          background would be dragging it by the gaps — this gives the gesture
          something to aim at, and says the row can be moved at all.
        */}
        <span
          onPointerDown={onPointerDown}
          onPointerMove={onPointerMove}
          onPointerUp={endDrag}
          onPointerCancel={endDrag}
          title="Drag to move"
          aria-hidden
          className="flex h-6 w-4 shrink-0 cursor-grab items-center justify-center text-ft-text-muted active:cursor-grabbing"
        >
          <GripVertical size={12} />
        </span>

        {windows.map((id) => {
          const def = service(id);
          const Icon = def.icon;

          return (
            <button
              key={id}
              type="button"
              onClick={() => onRestore(id)}
              title={`${def.name} — still running. Click to bring it back.`}
              aria-label={`Restore ${def.name}`}
              className="group flex items-center gap-2 rounded-full py-1 pl-1 pr-3 text-[11.5px] text-ft-text-secondary transition-colors hover:bg-ft-elevated hover:text-ft-text"
            >
              {/*
                The catalogue's icon in the service's accent, which is the
                treatment the services screen uses — not the app mark, which
                is full-colour and would fight the tint around it.

                And the name beside it: a dock of unlabelled shapes is
                something people hover one at a time. There is room at this
                size, and the row is short by construction.
              */}
              <span
                className="flex h-6 w-6 shrink-0 items-center justify-center rounded-full"
                style={{ backgroundColor: `${def.accent}1f`, color: def.accent }}
              >
                {def.image ? (
                  <img src={def.image} alt="" className="h-3.5 w-3.5" />
                ) : (
                  <Icon size={13} />
                )}
              </span>
              <span className="whitespace-nowrap">{def.short}</span>
            </button>
          );
        })}
      </div>
    </OverlayPortal>
  );
}
