import { useCallback, useEffect, useRef, useState } from "react";
import { Terminal as XTerm } from "@xterm/xterm";
import { FitAddon } from "@xterm/addon-fit";
import { Unicode11Addon } from "@xterm/addon-unicode11";
import { WebLinksAddon } from "@xterm/addon-web-links";
import { invoke } from "@tauri-apps/api/core";

import {
  closeTerminalSession,
  createTerminalSession,
  resizeTerminalSession,
  writeTerminalSession,
} from "../../services/terminal";
import { subscribeSession } from "../../services/terminal-bus";
import {
  DARK_THEME,
  LIGHT_THEME,
  ensureMonospaceFallback,
  measureDimensions,
  minimumContrastFor,
  pathLinkProvider,
  waitForLayout,
} from "../../services/xterm";
import { useSettingsStore } from "../../stores/settingsStore";
import { useThemeStore } from "../../stores/themeStore";

/**
 * One shell, inside the editor.
 *
 * Figylo is a terminal, so nothing here is new machinery: it is the
 * same pty, the same bus and the same xterm the shell panes and the
 * Claude window use. What is new is where it sits — under the buffer,
 * in the folder the editor has open — and the reason that is worth
 * having rather than "switch to a terminal tab" is the loop it
 * closes. Run the test, click the path in the failure, land on the
 * line.
 *
 * The three rules a terminal needs when it is not the one on screen,
 * learned in `ClaudeSurface` and the same here:
 *
 * 1. **Mounted stays mounted.** Every open terminal renders and hides
 *    itself. Unmounting would throw away the scrollback of a build
 *    that is still running.
 * 2. **Never fit while hidden.** A hidden container measures zero,
 *    and a fit against zero proposes nonsense — then the pty is
 *    resized to one column and anything drawing a TUI redraws itself
 *    into it. Fit on show and on real size changes only.
 * 3. **One output listener for the app**, not one per terminal. See
 *    `terminal-bus.ts`.
 */

/**
 * Deeper than a conversation's and shallower than a shell pane's.
 *
 * This is where a build log lands, so scrolling back through one has
 * to work — but the editor may hold half a dozen of these and a pane's
 * full buffer six times over is memory spent on terminals nobody is
 * looking at.
 */
const SCROLLBACK = 5000;

export interface EditorTerminalProps {
  /** Minted by the drawer, so the subscription can precede the pty. */
  sessionId: string;
  /** The folder it opens in: the editor's own. */
  cwd: string;
  /** True only when this is the terminal the drawer is showing. */
  visible: boolean;
  /** The child ended on its own. */
  onExit: (sessionId: string) => void;
  /** Reports the shell's name once it is known, for the tab. */
  onTitle: (sessionId: string, title: string) => void;
}

export function EditorTerminal({
  sessionId,
  cwd,
  visible,
  onExit,
  onTitle,
}: EditorTerminalProps) {
  const containerRef = useRef<HTMLDivElement>(null);
  const xtermRef = useRef<XTerm | null>(null);
  const fitRef = useRef<FitAddon | null>(null);
  const startedRef = useRef(false);
  const aliveRef = useRef(false);
  const theme = useThemeStore((s) => s.theme);
  const settings = useSettingsStore((s) => s.settings);
  /** Set only when it broke before there was an xterm to print into. */
  const [failed, setFailed] = useState<string | null>(null);

  /*
    Read through refs by the start effect, which must run exactly once.
    Depending on them directly would kill and respawn the shell every
    time somebody changed the font size — and with it whatever was
    running in it.
  */
  const settingsRef = useRef(settings);
  settingsRef.current = settings;
  const themeRef = useRef(theme);
  themeRef.current = theme;
  const cwdRef = useRef(cwd);
  cwdRef.current = cwd;
  const callbacks = useRef({ onExit, onTitle });
  callbacks.current = { onExit, onTitle };

  /** Fits, but only when there is a real size to fit to. See rule 2. */
  const fit = useCallback(() => {
    const container = containerRef.current;
    const fitAddon = fitRef.current;
    if (!container || !fitAddon) return;
    if (container.clientWidth === 0 || container.clientHeight === 0) return;
    fitAddon.fit();
  }, []);

  /* ─── Start ─────────────────────────────────────────────────────────────── */

  useEffect(() => {
    if (startedRef.current) return;
    const container = containerRef.current;
    if (!container) return;
    startedRef.current = true;

    let disposed = false;
    let unsubscribe: (() => void) | null = null;

    const run = async () => {
      const s = settingsRef.current;
      const xterm = new XTerm({
        fontFamily: ensureMonospaceFallback(s.fontFamily),
        fontSize: s.fontSize,
        lineHeight: s.lineHeight,
        cursorStyle: s.cursorStyle,
        cursorBlink: s.cursorBlink,
        scrollback: SCROLLBACK,
        theme: themeRef.current === "dark" ? DARK_THEME : LIGHT_THEME,
        allowProposedApi: true,
        drawBoldTextInBrightColors: true,
        minimumContrastRatio: minimumContrastFor(themeRef.current),
      });

      const fitAddon = new FitAddon();
      xterm.loadAddon(fitAddon);
      xterm.loadAddon(new Unicode11Addon());
      xterm.loadAddon(
        new WebLinksAddon((_event, uri) => {
          invoke("plugin:shell|open", { path: uri }).catch(() => {
            window.open(uri, "_blank");
          });
        })
      );
      xterm.unicode.activeVersion = "11";

      /*
        The loop this terminal exists for.

        A path printed by a failing test is a link, and following it
        opens the file in the editor above — which is the whole
        argument for a terminal *here* rather than a tab away. The
        provider emits `editor://open-path`, which this editor is
        already listening for.
      */
      xterm.registerLinkProvider(pathLinkProvider(xterm, () => cwdRef.current));

      xterm.open(container);
      xtermRef.current = xterm;
      fitRef.current = fitAddon;

      // A container can mount a frame or two before it has a size, and
      // measuring before then is what produces an 80×24 shell in a
      // 200-column drawer.
      await waitForLayout(container);
      if (disposed) return;

      fitAddon.fit();
      const dims = await measureDimensions(fitAddon);
      if (disposed) return;

      const cols = dims?.cols ?? 80;
      const rows = dims?.rows ?? 24;

      /*
        Subscribed *before* the pty exists. `create_terminal_session`
        spawns the child and starts its reader before it returns, so a
        subscription taken afterwards can miss the shell's own prompt.
      */
      unsubscribe = subscribeSession(sessionId, {
        onOutput: (data) => xterm.write(data),
        onExit: () => {
          aliveRef.current = false;
          xterm.write("\r\n\x1b[2m── the shell exited ──\x1b[0m\r\n");
          callbacks.current.onExit(sessionId);
        },
      });

      try {
        const session = await createTerminalSession(cols, rows, {
          cwd: cwdRef.current,
          sessionId,
        });
        if (disposed) return;
        aliveRef.current = true;
        callbacks.current.onTitle(sessionId, session.shell);
      } catch (error) {
        unsubscribe?.();
        unsubscribe = null;
        const message = error instanceof Error ? error.message : String(error);
        xterm.write(`\r\n\x1b[31m${message}\x1b[0m\r\n`);
        callbacks.current.onExit(sessionId);
        return;
      }

      xterm.onData((data) => {
        if (!aliveRef.current) return;
        void writeTerminalSession(sessionId, new TextEncoder().encode(data));
      });

      xterm.onResize(({ cols, rows }) => {
        if (!aliveRef.current) return;
        void resizeTerminalSession(sessionId, cols, rows);
      });
    };

    /*
      Every failure ends up on screen.

      `run` does a dozen things before it reaches its own try/catch —
      building addons, registering the link provider, waiting for
      layout — and an exception in any of them rejected a floating
      promise and left a pane that was simply blank. A terminal that
      silently does not appear is the hardest kind of bug to report:
      the person looking at it has nothing to say but "nothing
      happened".
    */
    void run().catch((error: unknown) => {
      const message = error instanceof Error ? error.message : String(error);
      const xterm = xtermRef.current;
      if (xterm) xterm.write(`\r\n\x1b[31m${message}\x1b[0m\r\n`);
      else setFailed(message);
      callbacks.current.onExit(sessionId);
    });

    return () => {
      disposed = true;
      unsubscribe?.();
      /*
        The pty goes with the component.

        A terminal nobody can see is a process nobody can stop: the
        drawer unmounts one only when its tab is closed or the editor
        is, and both of those mean the shell is finished with.
      */
      if (aliveRef.current) void closeTerminalSession(sessionId).catch(() => {});
      xtermRef.current?.dispose();
      xtermRef.current = null;
      fitRef.current = null;
    };
  }, [sessionId]);

  /* ─── Theme and type ────────────────────────────────────────────────────── */

  useEffect(() => {
    const xterm = xtermRef.current;
    if (!xterm) return;
    xterm.options.theme = theme === "dark" ? DARK_THEME : LIGHT_THEME;
    xterm.options.minimumContrastRatio = minimumContrastFor(theme);
  }, [theme]);

  useEffect(() => {
    const xterm = xtermRef.current;
    if (!xterm) return;
    xterm.options.fontFamily = ensureMonospaceFallback(settings.fontFamily);
    xterm.options.fontSize = settings.fontSize;
    xterm.options.lineHeight = settings.lineHeight;
    xterm.options.cursorStyle = settings.cursorStyle;
    xterm.options.cursorBlink = settings.cursorBlink;
    // A type change moves every cell, so the pty's idea of the grid is
    // wrong until this lands.
    fit();
  }, [settings, fit]);

  /* ─── Size ──────────────────────────────────────────────────────────────── */

  /*
    On show, and on every real change of the box.

    A `ResizeObserver` rather than a window listener: the drawer is
    dragged, the side panel opens, the agent column appears — none of
    those resize the window and all of them resize this.
  */
  useEffect(() => {
    const container = containerRef.current;
    if (!container) return;
    const observer = new ResizeObserver(() => fit());
    observer.observe(container);
    return () => observer.disconnect();
  }, [fit]);

  useEffect(() => {
    if (!visible) return;
    // A frame for the container to have a size again.
    const id = window.requestAnimationFrame(() => {
      fit();
      xtermRef.current?.focus();
    });
    return () => window.cancelAnimationFrame(id);
  }, [visible, fit]);

  return (
    <div
      ref={containerRef}
      className={`editor-terminal-pane ${visible ? "" : "hidden"}`}
      onClick={() => xtermRef.current?.focus()}
    >
      {failed && <div className="editor-terminal-failed">{failed}</div>}
    </div>
  );
}
