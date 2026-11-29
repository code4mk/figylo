import { useCallback, useEffect, useRef, useState } from "react";
import { Plus, SquareTerminal, X } from "lucide-react";

import { EditorTerminal } from "./EditorTerminal";

/**
 * The terminal drawer: tabs across the top, one shell below.
 *
 * Figylo is a terminal emulator, so the obvious question is why the
 * editor needs one of its own rather than a keystroke back to the
 * shell tabs. The answer is the folder and the loop. A terminal here
 * opens in the folder the editor has open, under the file being
 * edited, and the paths it prints are links into the buffer above —
 * run the test, click the failure, land on the line. A terminal a
 * window away is a terminal you have to tell where you are.
 *
 * Several, because one is a lie: the moment a dev server is running,
 * the next command needs somewhere else to go, and a drawer with one
 * shell makes people stop the server to run `git status`.
 */

/** Keyed by id, which is also the pty's session id. */
interface Term {
  id: string;
  /** The shell's own name once the pty reports it. */
  title: string;
  /** The child ended; the tab stays until somebody closes it. */
  dead: boolean;
}

export interface EditorTerminalsProps {
  /** The folder every shell opens in. */
  cwd: string;
  /** Height in pixels, owned by the editor so it can be persisted. */
  height: number;
  onResize: (height: number) => void;
  onClose: () => void;
}

/** Shorter and the prompt has nowhere to go; taller and the buffer has. */
export const MIN_HEIGHT = 120;
export const MAX_HEIGHT = 720;

export function EditorTerminals({ cwd, height, onResize, onClose }: EditorTerminalsProps) {
  const [terms, setTerms] = useState<Term[]>([]);
  const [active, setActive] = useState<string | null>(null);

  /*
    One shell on open, and never a drawer with nothing in it.

    An empty terminal panel with a `+` in the middle is a panel that
    asks a question nobody has an answer to other than "yes
    obviously".
  */
  const add = useCallback(() => {
    const id = `editor-term-${Date.now()}-${Math.random().toString(36).slice(2, 8)}`;
    setTerms((was) => [...was, { id, title: "shell", dead: false }]);
    setActive(id);
  }, []);

  useEffect(() => {
    if (terms.length === 0) add();
  }, [terms.length, add]);

  const close = useCallback(
    (id: string) => {
      setTerms((was) => {
        const left = was.filter((term) => term.id !== id);
        // Closing the one on screen moves to its neighbour, the way a
        // tab bar anywhere else does.
        setActive((at) => {
          if (at !== id) return at;
          const was_at = was.findIndex((term) => term.id === id);
          return left[Math.min(was_at, left.length - 1)]?.id ?? null;
        });
        return left;
      });
    },
    []
  );

  /* ─── Dragging the top edge ─────────────────────────────────────────────── */

  const drag = useRef<{ y: number; from: number } | null>(null);

  const onGrab = useCallback(
    (e: React.PointerEvent) => {
      e.preventDefault();
      drag.current = { y: e.clientY, from: height };
      const move = (ev: PointerEvent) => {
        if (!drag.current) return;
        // Up is taller: the drawer grows from its top edge.
        const next = drag.current.from + (drag.current.y - ev.clientY);
        onResize(Math.max(MIN_HEIGHT, Math.min(MAX_HEIGHT, next)));
      };
      const up = () => {
        drag.current = null;
        window.removeEventListener("pointermove", move);
        window.removeEventListener("pointerup", up);
      };
      window.addEventListener("pointermove", move);
      window.addEventListener("pointerup", up);
    },
    [height, onResize]
  );

  return (
    <div className="editor-terminals shrink-0 flex flex-col" style={{ height }}>
      <div
        className="editor-divider-h shrink-0"
        onPointerDown={onGrab}
        role="separator"
        aria-orientation="horizontal"
        aria-label="Resize the terminal"
      />

      <div className="editor-terminals-bar flex items-center gap-1 px-2 h-[26px] shrink-0">
        <SquareTerminal size={12} className="shrink-0 opacity-70" />
        <div className="flex items-center gap-0.5 flex-1 min-w-0 overflow-x-auto">
          {terms.map((term, i) => (
            <button
              key={term.id}
              className={`editor-terminal-tab ${term.id === active ? "on" : ""} ${
                term.dead ? "dead" : ""
              }`}
              onClick={() => setActive(term.id)}
              title={term.dead ? `${term.title} — exited` : term.title}
            >
              {/* Numbered, because `zsh` five times is not a tab bar. */}
              <span className="editor-terminal-tab-no">{i + 1}</span>
              <span className="editor-terminal-tab-name">{term.title}</span>
              <span
                className="editor-terminal-tab-x"
                role="button"
                tabIndex={-1}
                aria-label={`Close terminal ${i + 1}`}
                onClick={(e) => {
                  e.stopPropagation();
                  close(term.id);
                }}
              >
                <X size={10} />
              </span>
            </button>
          ))}
        </div>

        <button
          className="editor-icon-btn p-0.5 rounded shrink-0"
          onClick={add}
          title="New terminal"
          aria-label="New terminal"
        >
          <Plus size={12} />
        </button>
        <button
          className="editor-icon-btn p-0.5 rounded shrink-0"
          onClick={onClose}
          title="Hide the terminal"
          aria-label="Hide the terminal"
        >
          <X size={12} />
        </button>
      </div>

      {/*
        Every terminal is mounted and all but one is hidden.

        Unmounting would kill the pty — see the cleanup in
        `EditorTerminal` — so switching tabs would stop whatever was
        running in the one you left. Which is the opposite of what
        several terminals are for.
      */}
      <div className="editor-terminals-body flex-1 min-h-0 relative">
        {terms.map((term) => (
          <EditorTerminal
            key={term.id}
            sessionId={term.id}
            cwd={cwd}
            visible={term.id === active}
            onExit={(id) =>
              setTerms((was) =>
                was.map((one) => (one.id === id ? { ...one, dead: true } : one))
              )
            }
            onTitle={(id, title) =>
              setTerms((was) => was.map((one) => (one.id === id ? { ...one, title } : one)))
            }
          />
        ))}
      </div>
    </div>
  );
}
