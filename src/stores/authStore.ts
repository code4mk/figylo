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
import * as preferences from "../services/auth/preferences";
import type { AuthPreferences } from "../services/auth/preferences";
import type {
  AuthCode,
  AuthCollection,
  AuthEntry,
  AuthEvent,
  AuthSnapshot,
} from "../types/auth";

/**
 * The pending clipboard wipe, if any.
 *
 * Module state rather than store state: it is a timer handle, nothing renders
 * from it, and putting it in the store would make every copy a re-render of
 * every card.
 */
let clipboardTimer: ReturnType<typeof setTimeout> | null = null;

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
  /**
   * When each uncovered code was uncovered, by entry id.
   *
   * A timestamp rather than a flag, because the auto-hide is worked out from
   * it on every redraw instead of run from a timer per card — see `revealed`
   * in `ticker.ts`.
   */
  uncoveredAt: Record<string, number>;
  /** Everything this machine remembers; see `services/auth/preferences.ts`. */
  preferences: AuthPreferences;
  /** Accounts here, no backup ever written, and the notice not waved off. */
  needsBackup: boolean;

  /** The recent log, loaded only when the Activity pane asks for it. */
  events: AuthEvent[];
  eventDays: number;

  hydrate: () => Promise<void>;
  tick: () => Promise<void>;
  setView: (view: string) => void;
  setQuery: (query: string) => void;
  uncover: (id: string) => void;
  cover: (id: string) => void;
  set: (changed: Partial<AuthPreferences>) => void;
  dismissBackupNotice: () => void;
  loadEvents: () => Promise<void>;
  /** One entry as an SVG QR code, or null if it could not be made. */
  qr: (id: string) => Promise<string | null>;
  /** Moves a drifted counter to where a code off the token says it is. */
  resync: (id: string, code: string) => Promise<number | null>;
  /** Re-scans and adds what is new; null if nothing could be added. */
  addScanned: (collectionId: string, path: string | null) => Promise<number | null>;

  addUri: (collectionId: string, uri: string) => Promise<boolean>;
  addEntry: (entry: Omit<vault.NewEntry, "rank">) => Promise<boolean>;
  updateEntry: (
    entry: Pick<AuthEntry, "id" | "issuer" | "label" | "notes" | "icon" | "pinned">
  ) => Promise<boolean>;
  moveEntry: (id: string, collectionId: string) => Promise<boolean>;
  deleteEntry: (id: string) => Promise<boolean>;
  restoreEntry: (id: string) => Promise<boolean>;
  /**
   * Puts an entry's code in the clipboard, and takes it back out later.
   *
   * Here rather than in the window because the command palette copies codes
   * too, and the clearing, the "last used" write and the business of not
   * wiping a clipboard somebody has since filled are one behaviour, not two
   * copies of one behaviour.
   *
   * Resolves with the code, so a caller can show a tick — or `null` if there
   * was nothing to copy or the clipboard refused.
   */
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
    uncoveredAt: {},
    preferences: preferences.read(),
    needsBackup: false,
    events: [],
    eventDays: 0,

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
            written === null &&
            get().entries.length > 0 &&
            !get().preferences.backupWaved,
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
      set({ view, query: "", uncoveredAt: {} });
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
      set((state) => ({ uncoveredAt: { ...state.uncoveredAt, [id]: Date.now() } })),

    cover: (id) =>
      set((state) => {
        const { [id]: gone, ...rest } = state.uncoveredAt;
        return gone === undefined ? state : { uncoveredAt: rest };
      }),

    addScanned: async (collectionId, path) => {
      set({ error: null });
      try {
        const added = await vault.addScanned(collectionId, path);
        await get().hydrate();
        return added;
      } catch (error) {
        set({ error: vault.message(error) });
        return null;
      }
    },

    resync: async (id, code) => {
      try {
        const at = await vault.resync(id, code);
        set({ error: null });
        await get().hydrate();
        return at;
      } catch (error) {
        set({ error: vault.message(error) });
        return null;
      }
    },

    qr: async (id) => {
      try {
        return await vault.qr(id);
      } catch (error) {
        set({ error: vault.message(error) });
        return null;
      }
    },

    dismissBackupNotice: () => {
      get().set({ backupWaved: true });
      set({ needsBackup: false });
    },

    loadEvents: async () => {
      try {
        const [events, eventDays] = await Promise.all([
          vault.events(100),
          vault.eventDays(),
        ]);
        set({ events, eventDays });
      } catch (error) {
        set({ error: vault.message(error) });
      }
    },

    set: (changed) => {
      preferences.write(changed);
      set((state) => ({ preferences: { ...state.preferences, ...changed } }));
      // Turning "show codes" on uncovers nothing retroactively — but turning
      // it off has to re-cover what was uncovered while it was on, or the
      // setting does nothing until the next view change.
      if (changed.alwaysReveal === false) set({ uncoveredAt: {} });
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
      /*
        The cached code if the window has one, and a fresh one otherwise: the
        palette copies entries that are not on screen and so were never in the
        last tick.
      */
      let code = get().codes[id]?.code ?? null;
      if (code === null) {
        try {
          const [fresh] = await vault.codes([id]);
          code = fresh?.code ?? null;
          if (fresh) set((state) => ({ codes: { ...state.codes, [id]: fresh } }));
        } catch (error) {
          set({ error: vault.message(error) });
          return null;
        }
      }
      if (code === null) return null;

      try {
        await navigator.clipboard.writeText(code);
      } catch {
        // A webview that refuses the clipboard still shows the code on the
        // card. Saying nothing beats a dialog about a permission nobody can
        // grant from here.
        return null;
      }

      void vault.used(id).then(
        () => get().hydrate(),
        () => {}
      );

      const after = get().preferences.clipboardSeconds;
      if (after <= 0) return code;

      if (clipboardTimer !== null) clearTimeout(clipboardTimer);
      clipboardTimer = setTimeout(async () => {
        try {
          /*
            Only if it is still ours. Wiping a clipboard somebody has since
            filled with something they care about would be a far worse bug
            than a code left lying in it.
          */
          if ((await navigator.clipboard.readText()) === code) {
            await navigator.clipboard.writeText("");
          }
        } catch {
          // Reading the clipboard can be refused where writing is not.
        }
      }, after * 1000);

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
