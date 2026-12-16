/**
 * Figy Auth's state: which clients exist, what is under them, and what is on
 * screen right now.
 *
 * The store owns the crossing. Components call actions and read state; nothing
 * outside this file calls `services/auth/client.ts`. Which is what lets a card
 * be a component that knows about one entry and nothing about a vault.
 *
 * **Writes are not optimistic, and that is deliberate.** The drawing store
 * moves state first because a rename that waits for IndexedDB is a rename you
 * can watch happen. Here the writes are rare — enrolling a factor, deleting a
 * client — and several of them can be *refused* by Rust: a duplicate secret,
 * the last collection, an entry that is already gone. A list that moved before
 * the refusal arrived would have to be put back, and a vault that flickers
 * when it disagrees with you is a vault you stop trusting. So: call, then
 * reload, then draw.
 *
 * Codes are the exception to nothing: they are not state the user edits, they
 * are a photograph of a moment, replaced whole on every tick.
 */

import { create } from "zustand";
import * as vault from "../services/auth/client";
import { visible } from "../services/auth/format";
import { between, rankAfter } from "../services/api/rank";
import { waitFor } from "../services/auth/ticker";
import type {
  AuthCode,
  AuthCollection,
  AuthEntry,
  AuthSnapshot,
} from "../types/auth";

/**
 * Whether codes are on screen without being asked for.
 *
 * In `localStorage` rather than the vault: it is a preference about this
 * machine's screen, not a fact about the accounts, and reading it before the
 * database is open is what stops the first paint flashing every code in the
 * list at somebody sitting in a shared office.
 */
const REVEAL_KEY = "figy-term-auth-reveal";

const WAVED_KEY = "figy-term-auth-backup-waved";

function storedReveal(): boolean {
  try {
    return localStorage.getItem(REVEAL_KEY) === "1";
  } catch {
    return false;
  }
}

/** Whether the backup notice has been waved off on this machine. */
function waved(): boolean {
  try {
    return localStorage.getItem(WAVED_KEY) === "1";
  } catch {
    return false;
  }
}

interface AuthState {
  ready: boolean;
  /** The last thing Rust refused, in its own words. Cleared on the next act. */
  error: string | null;

  collections: AuthCollection[];
  entries: AuthEntry[];
  trash: AuthEntry[];

  /** A collection id, or `all`, `pinned`, `trash`. */
  view: string;
  query: string;
  /** Codes by entry id — a photograph of this moment, not durable state. */
  codes: Record<string, AuthCode>;
  /** Entry ids whose code is uncovered, when `alwaysReveal` is off. */
  uncovered: string[];
  alwaysReveal: boolean;
  /** Accounts here, no backup ever written, and the notice not waved off. */
  needsBackup: boolean;

  hydrate: () => Promise<void>;
  tick: () => Promise<void>;
  setView: (view: string) => void;
  setQuery: (query: string) => void;
  uncover: (id: string) => void;
  setAlwaysReveal: (on: boolean) => void;
  dismissBackupNotice: () => void;
  /** One entry as an SVG QR code, or null if it could not be made. */
  qr: (id: string) => Promise<string | null>;

  addUri: (collectionId: string, uri: string) => Promise<boolean>;
  addEntry: (entry: Omit<vault.NewEntry, "rank">) => Promise<boolean>;
  updateEntry: (
    entry: Pick<AuthEntry, "id" | "issuer" | "label" | "notes" | "icon" | "pinned">
  ) => Promise<boolean>;
  moveEntry: (id: string, collectionId: string) => Promise<boolean>;
  deleteEntry: (id: string) => Promise<boolean>;
  restoreEntry: (id: string) => Promise<boolean>;
  copyCode: (id: string) => Promise<string | null>;
  advance: (id: string) => Promise<boolean>;
  reveal: (id: string) => Promise<string | null>;

  createCollection: (
    name: string,
    description: string,
    accent: string | null
  ) => Promise<boolean>;
  updateCollection: (
    id: string,
    name: string,
    description: string,
    accent: string | null
  ) => Promise<boolean>;
  deleteCollection: (id: string) => Promise<boolean>;
  restoreCollection: (id: string) => Promise<boolean>;
  reorderCollection: (
    id: string,
    before: string | null,
    after: string | null
  ) => Promise<boolean>;
}

export const useAuthStore = create<AuthState>((set, get) => {
  /** Runs a write, then reloads — see the note at the top of this file. */
  async function act(work: () => Promise<unknown>): Promise<boolean> {
    set({ error: null });
    try {
      await work();
      await get().hydrate();
      return true;
    } catch (error) {
      set({ error: vault.message(error) });
      return false;
    }
  }

  function apply(snapshot: AuthSnapshot, keepView: boolean) {
    const live = new Set(snapshot.collections.map((c) => c.id));
    const current = get().view;
    const view =
      keepView && (live.has(current) || ["all", "pinned", "trash"].includes(current))
        ? current
        : snapshot.selected;

    set({
      ready: true,
      collections: snapshot.collections,
      entries: snapshot.accounts,
      trash: snapshot.trash,
      view,
    });
  }

  return {
    ready: false,
    error: null,
    collections: [],
    entries: [],
    trash: [],
    view: "all",
    query: "",
    codes: {},
    uncovered: [],
    alwaysReveal: storedReveal(),
    needsBackup: false,

    hydrate: async () => {
      try {
        const snapshot = await vault.bootstrap();
        apply(snapshot, get().ready);
        await get().tick();
      } catch (error) {
        set({ ready: true, error: vault.message(error) });
        return;
      }

      /*
        The banner, worked out after the vault is on screen rather than
        before: it is the least urgent thing here, and a window that waits on
        it to draw has got its priorities backwards.

        It asks every hydrate because a backup written in the dialog has to
        make it go away, and `hydrate` is what runs when that finishes.
      */
      try {
        const written = await vault.backedUpAt();
        set({
          needsBackup:
            written === null && get().entries.length > 0 && !waved(),
        });
      } catch {
        // A vault that cannot answer this is a vault with bigger problems,
        // and all that is lost is a reminder.
      }
    },

    /**
     * Fetches the codes for everything on screen.
     *
     * Only what is on screen: a vault with two hundred entries would otherwise
     * run two hundred HMACs twice a minute to draw the eight somebody can see.
     */
    tick: async () => {
      const { entries, view, query } = get();
      const ids = visible(entries, view, query).map((entry) => entry.id);
      if (ids.length === 0) {
        set({ codes: {} });
        return;
      }
      try {
        const fresh = await vault.codes(ids);
        set({
          codes: Object.fromEntries(fresh.map((code) => [code.id, code])),
        });
      } catch (error) {
        set({ error: vault.message(error) });
      }
    },

    setView: (view) => {
      set({ view, query: "", uncovered: [] });
      // Remembered in the vault's `meta`, so the window reopens here. A real
      // view rather than All/Pinned/Trash, which are lenses, not places.
      if (!["all", "pinned", "trash"].includes(view)) {
        void vault.selectCollection(view).catch(() => {});
      }
      void get().tick();
    },

    setQuery: (query) => {
      set({ query });
      void get().tick();
    },

    uncover: (id) =>
      set((state) =>
        state.uncovered.includes(id)
          ? state
          : { uncovered: [...state.uncovered, id] }
      ),

    qr: async (id) => {
      try {
        return await vault.qr(id);
      } catch (error) {
        set({ error: vault.message(error) });
        return null;
      }
    },

    dismissBackupNotice: () => {
      try {
        localStorage.setItem(WAVED_KEY, "1");
      } catch {
        // Then it comes back next time, which is the safe direction for a
        // warning to fail in.
      }
      set({ needsBackup: false });
    },

    setAlwaysReveal: (on) => {
      try {
        localStorage.setItem(REVEAL_KEY, on ? "1" : "0");
      } catch {
        // A browser with storage disabled still gets the setting for this
        // session; it simply does not remember it.
      }
      set({ alwaysReveal: on });
    },

    addUri: (collectionId, uri) =>
      act(() => vault.addUri(collectionId, uri, rankAfter(get().entries))),

    addEntry: (entry) =>
      act(() => vault.add({ ...entry, rank: rankAfter(get().entries) })),

    updateEntry: (entry) => act(() => vault.update(entry)),

    moveEntry: (id, collectionId) =>
      act(() =>
        vault.move(
          id,
          collectionId,
          rankAfter(get().entries.filter((e) => e.collectionId === collectionId))
        )
      ),

    deleteEntry: (id) => act(() => vault.remove(id)),
    restoreEntry: (id) => act(() => vault.restore(id)),

    /**
     * The code, for the clipboard, and the record that it was used.
     *
     * Returns what to copy rather than copying: a store that touches the
     * clipboard is a store that cannot be reasoned about from a test, and the
     * card already knows what it wants to do with the string.
     */
    copyCode: async (id) => {
      const code = get().codes[id]?.code ?? null;
      if (code) {
        void vault.used(id).then(
          () => get().hydrate(),
          () => {}
        );
      }
      return code;
    },

    advance: async (id) => {
      set({ error: null });
      try {
        const code = await vault.advance(id);
        set((state) => ({ codes: { ...state.codes, [id]: code } }));
        return true;
      } catch (error) {
        set({ error: vault.message(error) });
        return false;
      }
    },

    reveal: async (id) => {
      set({ error: null });
      try {
        return await vault.reveal(id);
      } catch (error) {
        set({ error: vault.message(error) });
        return null;
      }
    },

    createCollection: (name, description, accent) =>
      act(() =>
        vault.createCollection(
          name,
          description,
          accent,
          rankAfter(get().collections)
        )
      ),

    updateCollection: (id, name, description, accent) =>
      act(() => vault.updateCollection(id, name, description, accent)),

    deleteCollection: (id) => act(() => vault.deleteCollection(id)),
    restoreCollection: (id) => act(() => vault.restoreCollection(id)),

    /**
     * Puts a collection between two of its neighbours.
     *
     * `between` throws when the two keys are out of order, which is a caller
     * bug rather than something to show a person — a drop handler that has
     * computed its neighbours wrongly should not leave the rail in a state
     * nobody asked for, so the move is simply abandoned.
     */
    reorderCollection: async (id, before, after) => {
      let rank: string;
      try {
        rank = between(before, after);
      } catch {
        return false;
      }
      return act(() => vault.reorderCollection(id, rank));
    },
  };
});

/** How long to wait before the next `tick`, from what is on screen now. */
export function nextTickDelay(codes: Record<string, AuthCode>): number {
  return waitFor(Object.values(codes), Date.now());
}
