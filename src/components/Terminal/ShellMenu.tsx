import { useCallback, useEffect, useRef, useState } from "react";
import { ChevronDown } from "lucide-react";
import { SHORTCUTS, text, type Shortcut } from "../../services/shortcuts";
import { OverlayPortal } from "../Overlay/OverlayPortal";
import { OVERLAY_Z_MAX } from "../../services/overlay-stack";

/**
 * Everything the terminal can do to itself, in its own bar.
 *
 * The terminal is a service like the other six, and a service that cannot be
 * worked without the application menu is not isolated. New tab, split, close
 * pane, clear — these are the terminal's own verbs, not Figylo's, and until
 * now the only place they were written down was the native Menu, which had
 * them because the terminal used to *be* the window.
 *
 * So they live here, beside the name of the thing they act on. The native
 * Menu keeps its copies: a menu bar is where somebody looks for a command
 * they cannot find, and the chords are the same either way.
 */

interface Item {
  label: string;
  shortcut?: Shortcut;
  run: () => void;
  /** Draws a rule above this item. */
  divide?: boolean;
}

export interface ShellMenuProps {
  onNewTab: () => void;
  onNewTabSameDir: () => void;
  onSplitRight: () => void;
  onSplitDown: () => void;
  onClosePane: () => void;
  onClearTerminal: () => void;
  onCommandPalette: () => void;
}

/** Roughly the panel's size, for keeping it inside the window. */
const MENU_W = 250;
const MENU_H = 232;

export function ShellMenu(props: ShellMenuProps) {
  /*
    Where the panel goes, in viewport coordinates, or null when closed.

    It cannot simply hang below the button. The tab strip is `overflow-x-auto`
    so that many tabs can scroll, and any overflow other than `visible`
    establishes a clipping context — on both axes, because a non-visible value
    on one computes the other to `auto`. An absolutely positioned panel inside
    the strip was therefore clipped to a 40px-tall bar and never seen.

    So it is measured off the button and rendered in the overlay portal, which
    is a sibling of `#root` and clipped by nothing.
  */
  const [at, setAt] = useState<{ x: number; y: number } | null>(null);
  const open = at !== null;
  const menuRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);

  const place = useCallback(() => {
    const rect = buttonRef.current?.getBoundingClientRect();
    if (!rect) return;
    setAt({
      x: Math.min(rect.left, window.innerWidth - MENU_W - 8),
      y: Math.min(rect.bottom + 4, window.innerHeight - MENU_H - 8),
    });
  }, []);

  /*
    Dismissed by a click anywhere else, or by Escape.

    `pointerdown` on the capture phase rather than `click`: a menu that closes
    on click lets the same click through to whatever is beneath it, and what
    is beneath this one is a terminal, where a stray click moves the selection.
  */
  const close = useCallback(() => setAt(null), []);

  useEffect(() => {
    if (!open) return;

    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (menuRef.current?.contains(target)) return;
      if (buttonRef.current?.contains(target)) return;
      close();
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      close();
      buttonRef.current?.focus();
    };

    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("keydown", onKeyDown, true);
    // The panel is placed in viewport coordinates, so anything that moves the
    // button out from under it has to close it rather than leave it behind.
    window.addEventListener("resize", close);
    window.addEventListener("scroll", close, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("resize", close);
      window.removeEventListener("scroll", close, true);
    };
  }, [open, close]);

  const choose = useCallback(
    (run: () => void) => {
      setAt(null);
      run();
    },
    []
  );

  const items: Item[] = [
    { label: "New Tab", shortcut: SHORTCUTS.newTab, run: props.onNewTab },
    {
      label: "New Tab in Same Directory",
      shortcut: SHORTCUTS.newTabSameDir,
      run: props.onNewTabSameDir,
    },
    { label: "Split Right", shortcut: SHORTCUTS.splitRight, run: props.onSplitRight, divide: true },
    { label: "Split Down", shortcut: SHORTCUTS.splitDown, run: props.onSplitDown },
    { label: "Close Pane", shortcut: SHORTCUTS.closePane, run: props.onClosePane },
    {
      label: "Clear Terminal",
      shortcut: SHORTCUTS.clearTerminal,
      run: props.onClearTerminal,
      divide: true,
    },
    {
      label: "Command Palette",
      shortcut: SHORTCUTS.commandPalette,
      run: props.onCommandPalette,
    },
  ];

  return (
    <div className="relative flex items-center">
      <button
        ref={buttonRef}
        type="button"
        onPointerDown={(e) => e.stopPropagation()}
        onClick={() => (open ? close() : place())}
        aria-haspopup="menu"
        aria-expanded={open}
        className={`flex h-[22px] items-center gap-1 rounded px-1.5 text-[11px] transition-colors ${
          open
            ? "bg-ft-elevated text-ft-text"
            : "text-ft-text-secondary hover:bg-ft-elevated hover:text-ft-text"
        }`}
      >
        Shell
        <ChevronDown size={11} className="opacity-60" />
      </button>

      {at && (
        <OverlayPortal>
          <div
            ref={menuRef}
            role="menu"
            aria-label="Shell"
            /*
              Fixed in viewport coordinates, measured off the button, and in
              the overlay portal so the tab strip's `overflow-x-auto` cannot
              clip it. Above the windows for the reason every menu is: a menu
              that something can come between is not a menu.
            */
            className="fixed w-[250px] overflow-hidden rounded-lg border border-ft-border bg-ft-surface py-1 shadow-2xl"
            style={{ left: at.x, top: at.y, zIndex: OVERLAY_Z_MAX + 2 }}
            onPointerDown={(e) => e.stopPropagation()}
          >
            {items.map((item) => (
              <div key={item.label}>
                {item.divide && <div className="my-1 h-px bg-ft-border-subtle" />}
                <button
                  type="button"
                  role="menuitem"
                  onClick={() => choose(item.run)}
                  className="flex w-full items-center justify-between gap-6 px-2.5 py-1.5 text-left text-[11.5px] text-ft-text transition-colors hover:bg-ft-elevated"
                >
                  <span className="truncate">{item.label}</span>
                  {item.shortcut && (
                    <span className="shrink-0 font-sans text-[10px] text-ft-text-muted">
                      {text(item.shortcut)}
                    </span>
                  )}
                </button>
              </div>
            ))}
          </div>
        </OverlayPortal>
      )}
    </div>
  );
}
