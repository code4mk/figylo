/**
 * The Figy Code window.
 *
 * `docs/CODE-AGENT.md` argues for an agent of our own and says the body of
 * its window should be ours rather than a pty. This is that window, and as
 * of this version it is telling the truth: every line in the transcript
 * came from `src-tauri/src/agent/`, every tool call ran, and the cost in
 * the status bar is what the provider reported.
 *
 * **There is no turn loop here.** The window sends a message and renders
 * events; `agent/session.rs` decides what happens after a tool call. Two
 * implementations of that would diverge within a month, and the one in the
 * front end would be the one nobody tested.
 *
 * ## What this file is now
 *
 * The frame, and nothing that happens inside a conversation. A title bar, a
 * navigator down the left listing every open project, the lanes filling what
 * is left, and the project picker.
 *
 * The one structural thing worth knowing before reading it: **every open
 * project stays mounted.** `lanes` is that list, `FigyLane` hides itself when
 * it is not the one on screen, and a conversation is ended when its project
 * is closed and at no other time. Switching project, closing the window and
 * quitting the app are three different things, and only the last of them
 * stops anything.
 *
 * That is also why the handlers below take a slot rather than reading the
 * active one: the navigator can close a project that is not on screen, and a
 * lane running a turn behind another one is the point of the feature.
 *
 * Keys are the one place the frame and the conversation meet. The window owns
 * the handler — only one lane is on screen to receive them — takes the few
 * chords that are unambiguously its own, and hands the rest down through
 * `FigyLaneHandle`.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { WindowControls } from "../Shared/WindowControls";
import { ServiceTitle } from "../Shared/ServiceTitle";
import { PrimaryHome } from "../AppShell/PrimaryChrome";
import { ChevronRight, FolderOpen, FolderPlus, PanelLeft } from "lucide-react";
import { OverlayPortal } from "../Overlay/OverlayPortal";
import {
  claimFront,
  isFront,
  noOverlayOpen,
  releaseFront,
} from "../../services/overlay-stack";
import { useOverlayRect } from "../../hooks/useOverlayRect";
import { useOverlayZSync } from "../../hooks/useOverlayZSync";
import { fullscreenRect, useDraggableModal } from "../../hooks/useDraggableModal";
import { BASE_SLOT_Z, useBaseSlot } from "../../hooks/useBaseSlot";
import { normalizeDir, recentDirs } from "../../services/recent-dirs";
import { projectLabel } from "../../services/figycode-projects";
import { isMac } from "../../services/platform";
import { agentCancel, agentClear, type Lane } from "../../services/figycode-agent";
import {
  addExtraDir,
  removeExtraDir,
  forgetProject,
  loadFavorites,
  loadProjects,
  rememberProject,
  saveFavorites,
  saveProjects,
  toggleFavorite,
  type FigyProject,
} from "../../services/figycode-projects";
import {
  closeAt,
  laneAt,
  laneOf,
  loadBench,
  loadNav,
  MAX_LANES,
  NAV_WIDTH,
  openOn,
  saveBench,
  saveNav,
  show as showLane,
  type Bench,
  type NavChrome,
} from "../../services/figycode-lanes";
import { FigyProjects } from "./FigyProjects";
import { FigyNavigator } from "./FigyNavigator";
import { FigyLane, QUIET_LANE, type FigyLaneHandle, type LaneReport } from "./FigyLane";

export interface FigyCodeModalProps {
  visible: boolean;
  onClose: () => void;
  /** The folder the focused terminal is in, so the window opens on it. */
  cwd?: string;
  /**
   * This is the base: it fills the slot above the status bar, never moves and
   * cannot be put away. See `useBaseSlot` for why that is a prop rather than a
   * second component.
   */
  docked?: boolean;
}

const MIN_SIZE = { w: 700, h: 480 };
const MAX_SIZE = { w: 2000, h: 1400 };
const DEFAULT_SIZE = { w: 1060, h: 700 };

export function FigyCodeModal({
  visible,
  onClose,
  cwd,
  docked = false,
}: FigyCodeModalProps) {
  const modalRef = useRef<HTMLDivElement>(null);

  /* ─── Window state ─────────────────────────────────────────────────────── */

  const [fullscreen, setFullscreen] = useState(false);
  const [pickerOpen, setPickerOpen] = useState(false);
  const [nav, setNav] = useState<NavChrome>(loadNav);

  useEffect(() => {
    // Debounced: `width` changes once per pointer move while the divider is
    // being dragged, and that is thirty writes a second otherwise.
    const timer = window.setTimeout(() => saveNav(nav), 250);
    return () => window.clearTimeout(timer);
  }, [nav]);

  /* ─── The projects ─────────────────────────────────────────────────────── */

  const [projects, setProjects] = useState<FigyProject[]>(() => loadProjects());
  /* Pinned folders, kept apart from the projects so forgetting one does not
     throw away the pin somebody put on it. */
  const [favorites, setFavorites] = useState<string[]>(() => loadFavorites());
  const recent = useMemo(() => (visible ? recentDirs() : []), [visible]);

  /* ─── The bench ────────────────────────────────────────────────────────── */

  const [bench, setBench] = useState<Bench>(loadBench);
  const update = useCallback((next: Bench) => {
    setBench(next);
    saveBench(next);
  }, []);

  /*
    What each open project is doing, for the navigator and the title bar.

    Reported by the lanes rather than read out of them: the window has no
    business holding a second copy of a transcript, and three facts are all
    either reader needs.
  */
  const [reports, setReports] = useState<Partial<Record<Lane, LaneReport>>>({});
  const report = useCallback((lane: Lane, next: LaneReport) => {
    setReports((all) => {
      const had = all[lane];
      return had &&
        had.title === next.title &&
        had.running === next.running &&
        had.waiting === next.waiting
        ? all
        : { ...all, [lane]: next };
    });
  }, []);

  /*
    The folder the window opens on, the first time it is opened at all.

    Whatever it was last pointed at, else the terminal's own. A window
    claiming a project while the shell behind it is somewhere else is the
    kind of small lie that costs trust in everything else on screen. Only
    when the bench is empty: a restored bench is what somebody left open.
  */
  useEffect(() => {
    if (!visible || bench.lanes.length > 0) return;
    const fallback = projects[0]?.root ?? (cwd ? normalizeDir(cwd) : null);
    if (!fallback) return;
    update(openOn(bench, fallback));
    if (!projects.some((p) => p.root === fallback)) {
      const next = rememberProject(projects, fallback);
      setProjects(next);
      saveProjects(next);
    }
  }, [bench, cwd, projects, update, visible]);

  const active = laneAt(bench, bench.active);

  const openProject = useCallback(
    (root: string) => {
      const next = rememberProject(projects, root);
      setProjects(next);
      saveProjects(next);
      update(openOn(bench, root));
    },
    [bench, projects, update]
  );

  /**
   * Closes a project: ends its conversation and takes it off the bench.
   *
   * Both calls matter, and in this order. Unmounting the lane stops the
   * window drawing it and nothing else — the backend still holds the turn
   * and the session under `window/3`, so without the first a closed project
   * would go on burning a model's time where nobody could see it, and
   * without the second its history would be waiting for whatever opened
   * that slot next.
   *
   * Which is also why a slot is never handed out twice: the workspace root
   * filed under this key stays until the window itself goes, and a root is
   * harmless where a conversation would not be.
   */
  const close = useCallback(
    (slot: number) => {
      const lane = laneOf(slot);
      void agentCancel(lane).catch(() => {});
      void agentClear(lane).catch(() => {});
      setReports(({ [lane]: _gone, ...rest }) => rest);
      update(closeAt(bench, slot));
    },
    [bench, update]
  );

  const forget = useCallback(
    (root: string) => {
      const next = forgetProject(projects, root);
      setProjects(next);
      saveProjects(next);
    },
    [projects]
  );

  const togglePin = useCallback(
    (root: string) => {
      const next = toggleFavorite(favorites, root);
      setFavorites(next);
      saveFavorites(next);
    },
    [favorites]
  );

  const addDir = useCallback(
    (root: string, dir: string) => {
      const next = addExtraDir(projects, root, dir);
      setProjects(next);
      saveProjects(next);
    },
    [projects]
  );

  const dropDir = useCallback(
    (root: string, dir: string) => {
      const next = removeExtraDir(projects, root, dir);
      setProjects(next);
      saveProjects(next);
    },
    [projects]
  );

  /* ─── Keyboard ─────────────────────────────────────────────────────────── */

  /*
    One handle per mounted lane, so the keys reach the one on screen.

    A `Map` in a ref rather than state: it is written during render by the
    `ref` callbacks and read only in handlers, and putting it in state would
    re-render the window on every switch for a value nothing draws.
  */
  const handles = useRef(new Map<number, FigyLaneHandle | null>());
  const current = () => (bench.active === null ? null : handles.current.get(bench.active) ?? null);

  const browseChord = `${isMac ? "⌘" : "Ctrl"}P`;
  const navChord = isMac ? "⌘B" : "Ctrl+Shift+B";

  const toggleNav = useCallback(() => setNav((it) => ({ ...it, open: !it.open })), []);

  const onKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      const mod = e.metaKey || e.ctrlKey;
      const take = () => {
        e.preventDefault();
        e.stopPropagation();
      };

      if (mod && !e.shiftKey && e.key.toLowerCase() === "p") {
        take();
        setPickerOpen(true);
        return;
      }

      if (mod && e.key.toLowerCase() === "b" && e.shiftKey === !isMac) {
        /*
          The navigator, spelled the way the editor spells its file tree.

          Off macOS it asks for Shift as well, and that is not a style
          choice: `mod` is Ctrl there, and **Ctrl+B belongs to the lane** —
          it is how a command that is taking too long is let go of. Taking
          it would break the thing the window is for.
        */
        take();
        toggleNav();
        return;
      }

      if (mod && !e.shiftKey && e.key >= "1" && e.key <= "9") {
        // The nth open project. The only way to switch with the navigator
        // hidden, and the quickest with it showing.
        take();
        const target = bench.lanes[Number(e.key) - 1];
        if (target) update(showLane(bench, target.slot));
        return;
      }

      /*
        Everything else is the conversation's — Escape above all, which is
        how a turn is interrupted. With no lane open there is nothing below
        this handler, so Escape closes the window itself.

        Except what came from the frame. The lane's handler claims Enter,
        Tab, the arrows and the digits on behalf of its composer, and the
        navigator is a column of buttons inside the same element: without
        this, Enter on a project row would switch project *and* send
        whatever was in the box. Escape still goes down, because what it
        means is the conversation's business wherever it was pressed.
      */
      const from = e.target as HTMLElement | null;
      if (e.key !== "Escape" && from?.closest(".figy-nav, .figy-header")) return;

      const lane = current();
      if (lane) lane.keyDown(e);
      else if (e.key === "Escape") {
        take();
        onClose();
      }
    },
    // `current` reads a ref, and `bench` is what the chords act on.
    // eslint-disable-next-line react-hooks/exhaustive-deps
    [bench, onClose, toggleNav, update]
  );

  /* ─── Window plumbing ──────────────────────────────────────────────────── */

  const { style, onDragStart, onResizeStart, place, expand, collapse, reset } =
    useDraggableModal({
      defaultSize: DEFAULT_SIZE,
      minSize: MIN_SIZE,
      maxSize: MAX_SIZE,
      elementRef: modalRef,
    });

  /*
    Back to a window's own geometry when something else takes the primary
    slot: centred, default size, not fullscreen. See `useBaseSlot`.
  */
  const undock = useCallback(() => {
    setFullscreen(false);
    reset();
  }, [reset]);

  useBaseSlot(docked, place, undock);

  const [frontZ, setFrontZ] = useState<number | null>(null);
  /*
    The base never joins the overlay stack.

    `claimFront` exists to answer "which of these windows is on top", and the
    base is not one of these windows — it is what they are on top of. Letting
    it claim a rank would put it above whatever was already open the moment it
    was clicked, which is every floating window, all of them.
  */
  const raise = useCallback(() => {
    if (docked) return;
    setFrontZ(claimFront("figy-code"));
  }, [docked]);
  useOverlayZSync("figy-code", setFrontZ);
  // Registered either way: the browser's native webview has to know this
  // rectangle is here whether it is the base or a window above it.
  useOverlayRect("figy-code", modalRef, visible);

  /*
    Escape, from wherever the focus happens to be.

    The window's own handler is a React `onKeyDown` on the modal, so it
    only fires while something inside it has focus. Clicking a tool row
    to read it, or the transcript to scroll, puts focus on the document
    — and then the key that stops the agent silently does nothing,
    which is exactly when somebody is reaching for it.

    Only when this window is the front overlay, and only for events
    that did not come from inside it: anything in the modal is the
    handler above's, and handling it twice would close a dialog *and*
    interrupt the turn behind it.
  */
  useEffect(() => {
    if (!visible && !docked) return;
    const onEscape = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (modalRef.current?.contains(e.target as Node)) return;
      // Not ours if something else is on top: the rank alone does not
      // say, because every open overlay has one. The base has no rank at
      // all, so it asks the other question — whether anything is above it.
      if (docked ? !noOverlayOpen() : !isFront("figy-code")) return;
      e.preventDefault();
      const lane = current();
      if (lane) lane.escape();
      else onClose();
    };
    document.addEventListener("keydown", onEscape);
    return () => document.removeEventListener("keydown", onEscape);
    // `current` reads a ref; the active slot is what decides whose Escape
    // this is, and it is read at the moment the key lands.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [docked, visible, onClose, bench.active]);

  useEffect(() => {
    /*
      Becoming the primary gives up the claim.

      A window that is promoted was in the overlay stack, and `if (docked)
      return` left its rank there — so the stack still believed a floating
      window was open and frontmost. `noOverlayOpen()` then said no for the
      primary's own Escape, and the browser went on hiding its native page
      behind a window that had become the thing underneath.
    */
    if (docked) {
      releaseFront("figy-code");
      setFrontZ(null);
      return;
    }
    if (visible) {
      raise();
      return;
    }
    releaseFront("figy-code");
    setFrontZ(null);
  }, [docked, visible, raise]);

  const toggleFullscreen = useCallback(() => {
    setFullscreen((prev) => {
      if (prev) collapse();
      else expand(fullscreenRect());
      return !prev;
    });
  }, [expand, collapse]);

  useEffect(() => {
    if (!fullscreen) return;
    const follow = () => {
      const rect = fullscreenRect();
      place({ x: rect.x, y: rect.y }, { w: rect.w, h: rect.h });
    };
    window.addEventListener("resize", follow);
    return () => window.removeEventListener("resize", follow);
  }, [fullscreen, place]);

  /**
   * Dragging the divider between the navigator and the lane.
   *
   * Pointer capture rather than window listeners, for the reason every other
   * drag in this app uses it: the pointer leaves a 4px strip immediately, and
   * a capture is what keeps the moves coming to the element that started it.
   */
  const onNavResizeStart = useCallback(
    (e: React.PointerEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const handle = e.currentTarget as HTMLElement;
      const startX = e.clientX;
      const startWidth = nav.width;
      handle.setPointerCapture(e.pointerId);

      const move = (event: PointerEvent) => {
        const next = Math.round(
          Math.min(NAV_WIDTH.max, Math.max(NAV_WIDTH.min, startWidth + event.clientX - startX))
        );
        setNav((it) => (it.width === next ? it : { ...it, width: next }));
      };
      const finish = () => {
        handle.releasePointerCapture?.(e.pointerId);
        handle.removeEventListener("pointermove", move);
        handle.removeEventListener("pointerup", finish);
        handle.removeEventListener("pointercancel", finish);
      };
      handle.addEventListener("pointermove", move);
      handle.addEventListener("pointerup", finish);
      handle.addEventListener("pointercancel", finish);
    },
    [nav.width]
  );

  // The base is never hidden; that is what being the base means.
  if (!visible && !docked) return null;

  const activeReport = (active && reports[laneOf(active.slot)]) || QUIET_LANE;
  const runningTotal = bench.lanes.filter(
    (lane) => reports[laneOf(lane.slot)]?.running
  ).length;
  const full = bench.lanes.length >= MAX_LANES;

  const modal = (
    <div
      ref={modalRef}
      role="dialog"
      aria-modal={false}
      aria-label="Figy Harness"
      className={`figy-modal service-window pointer-events-auto flex flex-col overflow-hidden ${
        fullscreen || docked ? "rounded-none" : "rounded-xl"
      }`}
      style={style}
      onPointerDownCapture={raise}
      onMouseDown={(e) => e.stopPropagation()}
      onMouseUp={(e) => e.stopPropagation()}
      onClick={(e) => e.stopPropagation()}
      onKeyDown={onKeyDown}
      onKeyUp={(e) => e.stopPropagation()}
      tabIndex={-1}
    >
      <header
        className={`figy-header flex items-center gap-2 px-2 select-none ${
          docked ? "" : "cursor-grab active:cursor-grabbing"
        }`}
        onPointerDown={docked ? undefined : onDragStart}
      >
        <div className="flex items-center gap-1.5 shrink-0" onPointerDown={(e) => e.stopPropagation()}>
          {docked && <PrimaryHome />}
          <button
            className={`editor-icon-btn p-1 rounded ${nav.open ? "on" : ""}`}
            onClick={toggleNav}
            title={`${nav.open ? "Hide" : "Show"} the sidebar (${navChord})`}
            aria-label={`${nav.open ? "Hide" : "Show"} the sidebar`}
            aria-pressed={nav.open}
          >
            <PanelLeft size={12} />
          </button>
          <ServiceTitle id="figy-harness" />
        </div>

        <span className="figy-sep" />

        {/*
          Where you are: the project, then the conversation inside it.

          A label, not a menu — but the project half is still a button,
          because "take me to the list of these" is the one thing anyone
          tries to click on a breadcrumb, and a dead crumb that ignores the
          click is worse than no crumb. It says which project the transcript
          below it belongs to, which is a question the navigator answers only
          while the navigator is showing.
        */}
        <div className="figy-locator flex items-center gap-1.5 flex-1 min-w-0">
          {active ? (
            <>
              <button
                className="figy-locator-project flex items-center gap-1.5 min-w-0"
                onClick={() => setPickerOpen(true)}
                onPointerDown={(e) => e.stopPropagation()}
                title={`${active.root}\nAll projects (${browseChord})`}
              >
                <FolderOpen size={11} className="shrink-0 opacity-70" />
                <span className="truncate">{projectLabel(active.root)}</span>
              </button>
              <ChevronRight size={11} className="figy-locator-sep shrink-0" />
              <span
                className={`figy-locator-conv truncate ${activeReport.title ? "" : "idle"}`}
                title={activeReport.title ?? undefined}
              >
                {activeReport.title ?? "New conversation"}
              </span>
            </>
          ) : (
            <span className="figy-locator-conv idle truncate">No project open</span>
          )}
        </div>

        <div className="flex items-center gap-0.5 shrink-0" onPointerDown={(e) => e.stopPropagation()}>
          {/*
            What is running, everywhere — not only in the project on screen.

            The one fact the navigator cannot be relied on for, because it can
            be hidden, and the one that changed when a window stopped having a
            single conversation. The card on screen still takes precedence:
            something waiting for an answer is more urgent than a count.
          */}
          {(activeReport.running || runningTotal > 0) && (
            <span
              className="figy-live-count mr-1.5"
              title={
                activeReport.waiting
                  ? "Waiting for your answer"
                  : `${runningTotal} turn${runningTotal === 1 ? "" : "s"} in progress, across every open project`
              }
            >
              <span className={`figy-dot ${activeReport.waiting ? "" : "live"}`} />
              {activeReport.waiting
                ? "waiting for you"
                : runningTotal === 1 && activeReport.running
                  ? "running"
                  : `${runningTotal} running`}
            </span>
          )}

          {/*
            No window controls on the base. Minimize, maximize and close are
            all answers to "put this away", and the base is what is left when
            everything is put away — a close button here would empty the
            window, and a minimize would send it to a dock it cannot be
            restored over. Changing the base is a settings decision, which is
            where the control for it lives.
          */}
          {!docked && (
            <>
              <span className="figy-sep" />

              <WindowControls
                id="figy-harness"
                docked={docked}
                fullscreen={fullscreen}
                onToggleFullscreen={toggleFullscreen}
                onClose={onClose}
                closeTitle="Close (Esc) — every conversation keeps running"
              />
            </>
          )}
        </div>
      </header>

      {/*
        The navigator, and the conversations beside it.

        The split is the feature: what is a *list* lives on the left, and the
        right is one project's conversation at a time out of however many are
        running.
      */}
      <div className="flex-1 min-h-0 flex">
        {nav.open && (
          <>
            <FigyNavigator
              width={nav.width}
              lanes={bench.lanes}
              activeSlot={bench.active}
              reports={reports}
              onShow={(slot) => update(showLane(bench, slot))}
              onClose={close}
              onBrowse={() => setPickerOpen(true)}
              browseChord={browseChord}
            />
            <div
              className="figy-nav-divider shrink-0"
              onPointerDown={onNavResizeStart}
              onDoubleClick={toggleNav}
              role="separator"
              aria-orientation="vertical"
              aria-label="Resize the sidebar"
              title="Drag to resize · double-click to hide"
            />
          </>
        )}

        <div className="flex-1 min-w-0 flex flex-col">
          {bench.lanes.map((lane) => {
            const project = projects.find((p) => p.root === lane.root);
            return (
              <FigyLane
                key={lane.slot}
                ref={(handle) => {
                  if (handle) handles.current.set(lane.slot, handle);
                  else handles.current.delete(lane.slot);
                }}
                lane={laneOf(lane.slot)}
                root={lane.root}
                extraDirs={project?.extraDirs ?? []}
                shown={(visible || docked) && lane.slot === bench.active}
                live={visible || docked}
                /* Folders this project is not, for the welcome card's
                   shortcuts. Known rather than open: what is open is in the
                   column beside it, and offering those again here would be
                   the window saying the same thing twice. */
                others={projects.filter((p) => p.root !== lane.root).slice(0, 3)}
                onOpenProject={openProject}
                onBrowse={() => setPickerOpen(true)}
                onAddDir={addDir}
                onRemoveDir={dropDir}
                onReport={report}
                onCloseWindow={onClose}
                onResizeStart={onResizeStart}
                docked={docked}
              />
            );
          })}

          {/*
            Nothing open.

            Where closing the last project lands, which is a perfectly good
            place to be rather than an error — and where a first launch with
            no folder to guess from starts.
          */}
          {bench.lanes.length === 0 && (
            <>
            <div className="flex-1 flex flex-col items-center justify-center gap-3 px-6">
              <span className="figy-medallion">
                <FolderOpen size={18} />
              </span>
              <span className="figy-nothing-title">
                {projects.length ? "Nothing open" : "No project yet"}
              </span>
              <span className="figy-nothing-body max-w-[420px] text-center">
                {projects.length
                  ? `Open one to carry on. Up to ${MAX_LANES} can be open at once, and each keeps its own conversation running while you work in another.`
                  : "A project is a folder the agent works in, plus any other folders it may reach. It takes the folder’s name."}
              </span>
              <button className="figy-chip-sm add" onClick={() => setPickerOpen(true)}>
                <FolderPlus size={10} />
                Choose a folder
              </button>
            </div>

            {/*
              The bar, for the grip alone.

              The status bar belongs to a lane — it reports a folder, a
              context and a spend, and with nothing open there is none of
              that to report. The grip is the window's, though, and a window
              that cannot be resized because its last project was closed is
              a window somebody has to restart.
            */}
            {!docked && (
              <div className="figy-statusbar flex items-center px-3 shrink-0">
                <div className="flex-1" />
                <div
                  className="editor-resize-handle"
                  onPointerDown={(e) => onResizeStart(e, "se")}
                  title="Resize"
                  role="separator"
                  aria-orientation="horizontal"
                >
                  <svg width="10" height="10" viewBox="0 0 10 10" className="editor-resize-icon">
                    <path
                      d="M9 1L1 9M9 5L5 9"
                      stroke="currentColor"
                      strokeWidth="1.2"
                      strokeLinecap="round"
                    />
                  </svg>
                </div>
              </div>
            )}
            </>
          )}
        </div>
      </div>

      {pickerOpen && (
        <FigyProjects
          projects={projects}
          recent={recent}
          favorites={favorites}
          cwd={cwd}
          activeRoot={active?.root ?? null}
          openRoots={bench.lanes.map((lane) => lane.root)}
          full={full}
          onOpen={openProject}
          onForget={forget}
          onToggleFavorite={togglePin}
          onClose={() => setPickerOpen(false)}
        />
      )}
    </div>
  );

  return (
    <OverlayPortal>
      {/*
        There is no backdrop, only a layer that places the window. A click
        outside must not dismiss — a conversation is work in progress — and
        a sheet that merely stops dismissing swallows every click instead,
        which leaves the app behind it looking broken.
      */}
      <div
        className={`overlay-layer fixed inset-0 ${
          docked ? "" : "flex items-start justify-center pt-[6vh]"
        }`}
        // The base is placed by `useBaseSlot` rather than by this layer, so it
        // needs no centring — and it takes a constant z below the stack, since
        // it has no rank of its own to paint at.
        style={{ zIndex: docked ? BASE_SLOT_Z : (frontZ ?? undefined) }}
        onKeyUp={(e) => e.stopPropagation()}
      >
        {modal}
      </div>
    </OverlayPortal>
  );
}

