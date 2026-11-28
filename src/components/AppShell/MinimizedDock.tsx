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
 */

interface MinimizedDockProps {
  /** In the order they were put away, so the row does not reshuffle itself. */
  windows: ServiceId[];
  onRestore: (id: ServiceId) => void;
}

export function MinimizedDock({ windows, onRestore }: MinimizedDockProps) {
  if (windows.length === 0) return null;

  return (
    <OverlayPortal>
      <div
        className="fixed bottom-5 left-1/2 flex -translate-x-1/2 items-center gap-0.5 rounded-full border border-ft-border bg-ft-surface/95 p-1 shadow-2xl backdrop-blur-md"
        style={{ zIndex: OVERLAY_Z_MAX + 1 }}
        role="group"
        aria-label="Minimized windows"
      >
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
