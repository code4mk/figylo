import { Maximize2, Minimize2, X } from "lucide-react";
import { MakePrimary } from "../AppShell/PrimaryChrome";
import type { ServiceId } from "../../services/catalog";

/**
 * The buttons at the right of every service's header, in one order and one
 * style.
 *
 * Six windows had written their own cluster, each with its own class
 * (`figy-iconbtn`, `claude-iconbtn`, `drawing-iconbtn`, `browser-btn`,
 * `editor-btn`, `tab-nav-btn`), its own icon sizes and its own order. They
 * were doing the same three things.
 *
 * The per-service classes stay where they belong — inside each service, on
 * its own controls, which is what they were written for. This is only the
 * window's chrome, which is the app's rather than the service's and has no
 * reason to vary.
 *
 * Nothing here is drawn on the primary. Maximize and close are both answers
 * to "put this away" and the primary is what is left when everything is put
 * away; "set as primary" is what it already is. A docked service renders this
 * and gets nothing, which is simpler than each window remembering not to call
 * it.
 */
export function WindowControls({
  id,
  docked,
  fullscreen,
  onToggleFullscreen,
  onClose,
  closeTitle = "Close",
}: {
  id: ServiceId;
  docked: boolean;
  fullscreen: boolean;
  onToggleFullscreen: () => void;
  onClose: () => void;
  /** What closing costs, when it costs anything worth saying. */
  closeTitle?: string;
}) {
  if (docked) return null;

  return (
    <span className="flex shrink-0 items-center gap-0.5">
      <MakePrimary id={id} />

      <button
        type="button"
        onPointerDown={(e) => e.stopPropagation()}
        onClick={onToggleFullscreen}
        title={fullscreen ? "Restore" : "Maximize"}
        aria-label={fullscreen ? "Restore" : "Maximize"}
        aria-pressed={fullscreen}
        className="flex h-6 w-6 shrink-0 items-center justify-center rounded text-ft-text-muted transition-colors hover:bg-ft-elevated hover:text-ft-text"
      >
        {fullscreen ? <Minimize2 size={13} /> : <Maximize2 size={13} />}
      </button>

      <button
        type="button"
        onPointerDown={(e) => e.stopPropagation()}
        onClick={onClose}
        title={closeTitle}
        aria-label="Close"
        className="flex h-6 w-6 shrink-0 items-center justify-center rounded text-ft-text-muted transition-colors hover:bg-red-500/20 hover:text-red-400"
      >
        <X size={13} />
      </button>
    </span>
  );
}
