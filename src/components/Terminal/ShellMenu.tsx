import { useCallback, useEffect, useRef, useState } from "react";
import { ChevronDown } from "lucide-react";
import { SHORTCUTS, text, type Shortcut } from "../../services/shortcuts";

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

export function ShellMenu(props: ShellMenuProps) {
  const [open, setOpen] = useState(false);
  const menuRef = useRef<HTMLDivElement>(null);
  const buttonRef = useRef<HTMLButtonElement>(null);

  /*
    Dismissed by a click anywhere else, or by Escape.

    `pointerdown` on the capture phase rather than `click`: a menu that closes
    on click lets the same click through to whatever is beneath it, and what
    is beneath this one is a terminal, where a stray click moves the selection.
  */
  useEffect(() => {
    if (!open) return;

    const onPointerDown = (event: PointerEvent) => {
      const target = event.target as Node;
      if (menuRef.current?.contains(target)) return;
      if (buttonRef.current?.contains(target)) return;
      setOpen(false);
    };
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key !== "Escape") return;
      event.stopPropagation();
      setOpen(false);
      buttonRef.current?.focus();
    };

    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("keydown", onKeyDown, true);
    return () => {
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("keydown", onKeyDown, true);
    };
  }, [open]);

  const choose = useCallback((run: () => void) => {
    setOpen(false);
    run();
  }, []);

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
        onClick={() => setOpen((was) => !was)}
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

      {open && (
        <div
          ref={menuRef}
          role="menu"
          aria-label="Shell"
          /*
            Above the tab strip it hangs from, and above the panes below it.
            It is inside the terminal's own frame, so it needs no part of the
            overlay stack — nothing of another window can come between a menu
            and the bar it was opened from.
          */
          className="absolute left-0 top-full z-50 mt-1 w-[250px] overflow-hidden rounded-lg border border-ft-border bg-ft-surface py-1 shadow-2xl"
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
      )}
    </div>
  );
}
