/**
 * The Figy Auth window.
 *
 * The frame, the rail, the grid and the keyboard. Everything that outlives the
 * window is in `stores/authStore.ts`, and everything that touches a secret is
 * in Rust — what is left here is layout and which key does what.
 *
 * Built on the same primitives as the browser, editor, drawing and API windows
 * (`useDraggableModal`, `OverlayPortal`, `useBaseSlot`), so it stacks, docks
 * and behaves like they do.
 *
 * # Typing searches
 *
 * There is no search box to click into: a printable key goes to the filter,
 * as it does in the command palette, and `Enter` copies the top match. The
 * whole interaction is `⌘⇧O`, `git`, `Enter` — which is the reason to have
 * this in the window rather than on a phone, and it would not survive a field
 * you had to aim at first.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowLeftRight,
  KeyRound,
  PanelLeft,
  Plus,
  Search,
  ShieldAlert,
  SlidersHorizontal,
  X,
} from "lucide-react";
import { WindowControls } from "../Shared/WindowControls";
import { ServiceTitle } from "../Shared/ServiceTitle";
import { PrimaryHome } from "../AppShell/PrimaryChrome";
import { OverlayPortal } from "../Overlay/OverlayPortal";
import { claimFront, releaseFront } from "../../services/overlay-stack";
import { isMac } from "../../services/platform";
import { useOverlayZSync } from "../../hooks/useOverlayZSync";
import { fullscreenRect, useDraggableModal } from "../../hooks/useDraggableModal";
import { BASE_SLOT_Z, useBaseSlot } from "../../hooks/useBaseSlot";
import { useAuthStore, nextTickDelay } from "../../stores/authStore";
import { collectionName, visible } from "../../services/auth/format";
import { revealed } from "../../services/auth/ticker";
import { AuthRail } from "./AuthRail";
import { AuthCard } from "./AuthCard";
import { AddEntryDialog } from "./AddEntryDialog";
import { CollectionDialog } from "./CollectionDialog";
import { TransferDialog } from "./TransferDialog";
import { AuthSettings } from "./AuthSettings";
import { EntryDialog } from "./EntryDialog";
import type { AuthCollection } from "../../types/auth";

export interface AuthModalProps {
  visible: boolean;
  onClose: () => void;
  /** This is the base: it fills the slot above the status bar. */
  docked?: boolean;
}

const MIN_SIZE = { w: 560, h: 420 };
const MAX_SIZE = { w: 2000, h: 1400 };
const DEFAULT_SIZE = { w: 880, h: 640 };

/** How long the copied tick stays on a card. */
const COPIED_MS = 1_600;

const RAIL_KEY = "figy-term-auth-rail";

export function AuthModal({ visible: shown, onClose, docked = false }: AuthModalProps) {
  const [fullscreen, setFullscreen] = useState(false);
  const modalRef = useRef<HTMLDivElement>(null);

  const ready = useAuthStore((s) => s.ready);
  const error = useAuthStore((s) => s.error);
  const collections = useAuthStore((s) => s.collections);
  const entries = useAuthStore((s) => s.entries);
  const trash = useAuthStore((s) => s.trash);
  const view = useAuthStore((s) => s.view);
  const query = useAuthStore((s) => s.query);
  const codes = useAuthStore((s) => s.codes);
  const uncoveredAt = useAuthStore((s) => s.uncoveredAt);
  const prefs = useAuthStore((s) => s.preferences);
  const hydrate = useAuthStore((s) => s.hydrate);
  const tick = useAuthStore((s) => s.tick);
  const setView = useAuthStore((s) => s.setView);
  const setQuery = useAuthStore((s) => s.setQuery);
  const uncover = useAuthStore((s) => s.uncover);
  const needsBackup = useAuthStore((s) => s.needsBackup);
  const dismissBackupNotice = useAuthStore((s) => s.dismissBackupNotice);
  const store = useAuthStore;

  const [now, setNow] = useState(() => Date.now());
  const [copied, setCopied] = useState<string | null>(null);
  const [adding, setAdding] = useState(false);
  const [editing, setEditing] = useState<AuthCollection | null>(null);
  const [creating, setCreating] = useState(false);
  const [openEntry, setOpenEntry] = useState<string | null>(null);
  const [transferring, setTransferring] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  /**
   * Whether the collections column is showing.
   *
   * In `localStorage` rather than the vault: it is a fact about this screen,
   * as the reveal default is, and a window left collapsed should open
   * collapsed.
   */
  const [railOpen, setRailOpen] = useState(() => {
    try {
      return localStorage.getItem(RAIL_KEY) !== "0";
    } catch {
      return true;
    }
  });
  const findRef = useRef<HTMLInputElement>(null);
  const navChord = isMac ? "⌘B" : "Ctrl+Shift+B";

  useEffect(() => {
    try {
      localStorage.setItem(RAIL_KEY, railOpen ? "1" : "0");
    } catch {
      // Then it comes back open next time, which is the right direction for
      // a navigation column to fail in.
    }
  }, [railOpen]);

  const everything = useMemo(() => [...entries, ...trash], [entries, trash]);
  const onScreen = useMemo(
    () => visible(everything, view, query),
    [everything, view, query]
  );

  // ─── Window plumbing ─────────────────────────────────────────────────────

  const { style, onDragStart, onResizeStart, place, expand, collapse, reset } =
    useDraggableModal({
      defaultSize: DEFAULT_SIZE,
      minSize: MIN_SIZE,
      maxSize: MAX_SIZE,
      elementRef: modalRef,
    });

  const undock = useCallback(() => {
    setFullscreen(false);
    reset();
  }, [reset]);

  useBaseSlot(docked, place, undock);

  const [frontZ, setFrontZ] = useState<number | null>(null);
  const raise = useCallback(() => {
    if (docked) return;
    setFrontZ(claimFront("auth"));
  }, [docked]);
  useOverlayZSync("auth", setFrontZ);

  useEffect(() => {
    if (docked) {
      releaseFront("auth");
      setFrontZ(null);
      return;
    }
    if (shown) {
      raise();
      return;
    }
    releaseFront("auth");
    setFrontZ(null);
  }, [docked, shown, raise]);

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

  // ─── The vault ───────────────────────────────────────────────────────────

  const live = shown || docked;

  useEffect(() => {
    if (live) void hydrate();
  }, [live, hydrate]);

  /*
    One timer for every card, scheduled from the soonest expiry rather than
    run once a second. `waitFor` is where the arithmetic lives and where it is
    tested — including the case that matters, a laptop coming back from sleep
    with every code on screen long dead.
  */
  useEffect(() => {
    if (!live) return;
    const timer = window.setTimeout(() => void tick(), nextTickDelay(codes));
    return () => window.clearTimeout(timer);
  }, [live, codes, tick]);

  /*
    The ring is redrawn on its own clock. Twice a second rather than per
    frame: a countdown arc a few pixels across cannot show more than that, and
    an animation frame loop in a window somebody leaves open all day is a
    laptop fan.
  */
  useEffect(() => {
    if (!live) return;
    const timer = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(timer);
  }, [live]);

  // ─── Copying ─────────────────────────────────────────────────────────────

  /* The copying itself is the store's, because the command palette does it
     too; what is left here is the tick on the card. */
  const copy = useCallback(
    async (id: string) => {
      if (!(await store.getState().copyCode(id))) return;
      setCopied(id);
      window.setTimeout(() => setCopied((at) => (at === id ? null : at)), COPIED_MS);
    },
    [store]
  );

  // ─── Keyboard ────────────────────────────────────────────────────────────

  const anyDialog =
    adding ||
    creating ||
    transferring ||
    settingsOpen ||
    editing !== null ||
    openEntry !== null;

  const onKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      if (anyDialog) return;

      if (e.key === "Escape" && !e.defaultPrevented) {
        e.stopPropagation();
        if (query) {
          setQuery("");
          return;
        }
        if (!docked) onClose();
        return;
      }

      if (e.key === "Enter" && onScreen[0]) {
        e.stopPropagation();
        const top = onScreen[0];
        if (!prefs.alwaysReveal && !revealed(uncoveredAt[top.id], Date.now(), prefs.revealSeconds)) {
          uncover(top.id);
          return;
        }
        void copy(top.id);
        return;
      }

      if (e.key === "Backspace" && query) {
        e.stopPropagation();
        setQuery(query.slice(0, -1));
        return;
      }

      // ⌘B / Ctrl+Shift+B shows and hides the sidebar, the same chord the
      // Claude window and the harness use for theirs.
      if (
        e.key.toLowerCase() === "b" &&
        (isMac ? e.metaKey && !e.shiftKey : e.ctrlKey && e.shiftKey)
      ) {
        e.preventDefault();
        e.stopPropagation();
        setRailOpen((open) => !open);
        return;
      }

      // ⌘F / Ctrl+F goes to the search box, as it does everywhere else.
      if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
        e.preventDefault();
        e.stopPropagation();
        findRef.current?.focus();
        findRef.current?.select();
        return;
      }

      /*
        A printable key still starts a search, and now puts the cursor in the
        box it is filling — so the next keystroke goes there and backspace,
        selection and the mouse all work from then on. It used to append to a
        chip in the title bar that could not be clicked into.

        Modifier chords belong to the shell and to the window's own shortcuts,
        so they are left alone.
      */
      if (e.key.length === 1 && !e.metaKey && !e.ctrlKey && !e.altKey) {
        e.stopPropagation();
        setQuery(query + e.key);
        findRef.current?.focus();
      }
    },
    [
      anyDialog,
      query,
      docked,
      onClose,
      onScreen,
      prefs,
      uncoveredAt,
      uncover,
      copy,
      setQuery,
    ]
  );

  if (!shown && !docked) return null;

  const current = collections.find((c) => c.id === view) ?? null;
  const heading =
    view === "all"
      ? "All accounts"
      : view === "pinned"
        ? "Pinned"
        : view === "trash"
          ? "Trash"
          : (current?.name ?? "Figy Auth");

  const modal = (
    <div
      ref={modalRef}
      role="dialog"
      aria-modal={false}
      aria-label={`Figy Auth — ${heading}`}
      className={`auth-modal service-window flex flex-col overflow-hidden ${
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
        className={`auth-header flex items-center gap-2 px-2 select-none ${
          docked ? "" : "cursor-grab active:cursor-grabbing"
        }`}
        onPointerDown={docked ? undefined : onDragStart}
      >
        <div
          className="flex items-center gap-1.5 shrink-0"
          onPointerDown={(e) => e.stopPropagation()}
        >
          {docked && <PrimaryHome />}
          {/*
            Beside the title, as Claude Code's and the harness's are, on the
            same ⌘B. Three windows had it in three places; a chord somebody
            learns in one of them should land in the same spot in all of them.
          */}
          <button
            className={`auth-iconbtn ${railOpen ? "on" : ""}`}
            onClick={() => setRailOpen((open) => !open)}
            title={`${railOpen ? "Hide" : "Show"} the sidebar (${navChord})`}
            aria-label={`${railOpen ? "Hide" : "Show"} the sidebar`}
            aria-pressed={railOpen}
          >
            <PanelLeft size={13} />
          </button>
          <ServiceTitle id="figy-auth" />
        </div>

        <span className="auth-header-crumb truncate">{heading}</span>

        <div className="flex-1" />

        <div
          className="flex items-center gap-1"
          onPointerDown={(e) => e.stopPropagation()}
        >
          <WindowControls
            id="figy-auth"
            docked={docked}
            fullscreen={fullscreen}
            onToggleFullscreen={toggleFullscreen}
            onClose={onClose}
          />
        </div>
      </header>

      <div className="auth-body">
        {railOpen && (
          <AuthRail
            collections={collections}
            view={view}
            pinnedCount={entries.filter((entry) => entry.pinned).length}
            trashCount={trash.length}
            onSelect={setView}
            onNew={() => setCreating(true)}
            onEdit={setEditing}
            onDropEntry={(entryId, collectionId) =>
              void store.getState().moveEntry(entryId, collectionId)
            }
            onReorder={(id, before, after) =>
              void store.getState().reorderCollection(id, before, after)
            }
          />
        )}

        <main className="auth-main">
          {/*
            The row the work starts from: which clients are on screen, which
            accounts, and the one button that adds another.

            All three were in the title bar, beside the window's own close and
            maximise. A header is the window's — what it is called and what to
            do with the window — so hanging the service's verbs off it put
            "add an account" next to "close this window", in the far corner
            from everything they act on. Here they sit over the grid they
            change.
          */}
          <div className="auth-toolbar">
            <div className="auth-find">
              <Search size={12} className="auth-find-icon" aria-hidden />
              <input
                ref={findRef}
                className="auth-find-input"
                value={query}
                placeholder={
                  view === "all"
                    ? "Search every collection"
                    : `Search ${heading}`
                }
                spellCheck={false}
                aria-label="Search accounts"
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => {
                  /*
                    Plain typing is this box's; a chord is the window's. Without
                    the test, ⌘B and ⌘F stopped working the moment the cursor
                    was in here — which is most of the time somebody would
                    reach for them.
                  */
                  if (!e.metaKey && !e.ctrlKey && !e.altKey) e.stopPropagation();
                  if (e.key === "Escape") {
                    e.preventDefault();
                    if (query) setQuery("");
                    else findRef.current?.blur();
                  }
                  if (e.key === "Enter" && onScreen[0]) void copy(onScreen[0].id);
                }}
              />
              {query && (
                <button
                  className="auth-find-clear"
                  onClick={() => setQuery("")}
                  aria-label="Clear the search"
                >
                  <X size={11} />
                </button>
              )}
            </div>

            <button
              className="auth-btn primary"
              onClick={() => setAdding(true)}
              title="Add an account"
            >
              <Plus size={13} /> Add
            </button>
          </div>

          <div className="auth-scroll">
            {needsBackup && (
                <div className="auth-banner">
                <ShieldAlert size={14} />
                <p>
                  This vault has never been backed up. If this computer is lost,
                  these codes go with it.
                </p>
                <button className="auth-btn" onClick={() => setTransferring(true)}>
                  Back it up
                </button>
                <button
                  className="auth-iconbtn"
                  onClick={dismissBackupNotice}
                  aria-label="Not now"
                >
                  <X size={13} />
                </button>
              </div>
            )}
            {!ready ? (
              <p className="auth-empty">Opening the vault…</p>
            ) : onScreen.length === 0 ? (
              <div className="auth-empty">
                {query ? (
                  <p>Nothing matches “{query}”.</p>
                ) : view === "trash" ? (
                  <p>The trash is empty.</p>
                ) : (
                  <>
                    <KeyRound size={22} className="auth-empty-mark" />
                    <p>
                      {current
                        ? `No accounts in ${current.name} yet.`
                        : "No accounts yet."}
                    </p>
                    <button className="auth-btn primary" onClick={() => setAdding(true)}>
                      Add your first account
                    </button>
                    {/*
                      Said once, where it cannot be missed, and not repeated
                      afterwards. The decision behind it is §3 of the plan.
                    */}
                    <p className="auth-empty-note">
                      Codes are kept in a database on this computer, as plain
                      text. Anything that can read that file can generate these
                      codes — keep anything that protects money or production on
                      a phone.
                    </p>
                  </>
                )}
              </div>
            ) : (
              <div className="auth-grid">
                {onScreen.map((entry) => (
                  <AuthCard
                    key={entry.id}
                    entry={entry}
                    code={codes[entry.id]}
                    now={now}
                    shown={
                      prefs.alwaysReveal ||
                      revealed(uncoveredAt[entry.id], now, prefs.revealSeconds)
                    }
                    copied={copied === entry.id}
                    clipboardSeconds={prefs.clipboardSeconds}
                    collectionName={
                      view === entry.collectionId
                        ? ""
                        : collectionName(collections, entry.collectionId)
                    }
                    onCopy={() => void copy(entry.id)}
                    onShow={() => uncover(entry.id)}
                    onOpen={() => setOpenEntry(entry.id)}
                    onAdvance={() => void store.getState().advance(entry.id)}
                  />
                ))}
              </div>
            )}
          </div>
        </main>
      </div>

      {/*
        The bar along the bottom, holding what the other services keep down
        here: what the window has, and the two doors that are about the vault
        rather than about one account.

        Settings and Import were in the title bar. Neither is something you do
        to a *window*, and both the editor and Figy Man put this class of thing
        in the footer — so this is where somebody already looks.
      */}
      <div className="auth-status">
        <span className={`truncate ${error ? "auth-status-error" : ""}`} role="status">
          {error ??
            `${entries.length} account${entries.length === 1 ? "" : "s"}` +
              (collections.length > 1 ? ` · ${collections.length} collections` : "")}
        </span>
        <div className="flex-1" />

        <label className="auth-status-toggle">
          <input
            type="checkbox"
            checked={prefs.alwaysReveal}
            onChange={(e) => store.getState().set({ alwaysReveal: e.target.checked })}
          />
          Show codes
        </label>

        <span className="auth-status-rule" aria-hidden />

        <button
          className="auth-status-btn"
          onClick={() => setTransferring(true)}
          title="Import accounts, or write a backup"
        >
          <ArrowLeftRight size={11} />
          Import &amp; export
        </button>
        <button
          className="auth-status-btn"
          onClick={() => setSettingsOpen(true)}
          title="Figy Auth settings"
        >
          <SlidersHorizontal size={11} />
          Settings
        </button>
        {!docked && (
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
        )}
      </div>

      {adding && (
        <AddEntryDialog
          collections={collections}
          defaultCollection={view}
          error={error}
          onAddUri={(id, uri) => store.getState().addUri(id, uri)}
          onAddScanned={(id, path) => store.getState().addScanned(id, path)}
          onAddFields={(entry) => store.getState().addEntry(entry)}
          onClose={() => setAdding(false)}
        />
      )}

      {settingsOpen && (
        <AuthSettings
          onTransfer={() => setTransferring(true)}
          onClose={() => setSettingsOpen(false)}
        />
      )}

      {transferring && (
        <TransferDialog
          collections={collections}
          currentCollection={
            collections.some((collection) => collection.id === view) ? view : null
          }
          onDone={() => void hydrate()}
          onClose={() => setTransferring(false)}
        />
      )}

      {(creating || editing) && (
        <CollectionDialog
          collection={editing}
          error={error}
          onSave={(name, description, accent) =>
            editing
              ? store.getState().updateCollection(editing.id, name, description, accent)
              : store.getState().createCollection(name, description, accent)
          }
          onDelete={(id) => store.getState().deleteCollection(id)}
          onClose={() => {
            setCreating(false);
            setEditing(null);
          }}
        />
      )}

      {openEntry && everything.some((entry) => entry.id === openEntry) && (
        <EntryDialog
          entry={everything.find((entry) => entry.id === openEntry)!}
          collections={collections}
          error={error}
          onSave={(next) => store.getState().updateEntry(next)}
          onMove={(id, collectionId) => store.getState().moveEntry(id, collectionId)}
          onDelete={(id) => store.getState().deleteEntry(id)}
          onRestore={(id) => store.getState().restoreEntry(id)}
          onReveal={(id) => store.getState().reveal(id)}
          onQr={(id) => store.getState().qr(id)}
          onResync={(id, code) => store.getState().resync(id, code)}
          revealSeconds={prefs.revealSeconds}
          onClose={() => setOpenEntry(null)}
        />
      )}
    </div>
  );

  return (
    <OverlayPortal>
      <div
        className={`overlay-layer fixed inset-0 ${
          docked ? "" : "z-[250] flex items-start justify-center pt-[6vh]"
        }`}
        style={{ zIndex: docked ? BASE_SLOT_Z : (frontZ ?? undefined) }}
        onMouseDown={(e) => e.stopPropagation()}
        onKeyUp={(e) => e.stopPropagation()}
      >
        {modal}
      </div>
    </OverlayPortal>
  );
}
