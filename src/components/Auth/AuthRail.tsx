/**
 * The clients down the left, and the three views under them.
 *
 * This is navigation, not a filter stack. Choosing a client is what the window
 * is *about* — a collection is a company or a customer, and the entries under
 * it are that customer's accounts. All, Pinned and Trash sit beneath because
 * they cut across clients rather than being one.
 *
 * Dropping an entry on a row moves it there. That is the only move gesture on
 * the main screen; `EntryDialog` has the menu version, for keyboards and for
 * anyone who would rather not drag.
 *
 * # Two searches, not one
 *
 * The box at the top of this column finds a **client**. The box above the grid
 * finds an **account**. They are different questions — "which of my forty
 * clients is the one called Northwind" and "where is my AWS login" — and one
 * box answering both would have to guess which was meant on every keystroke.
 *
 * Filtering clients never changes which accounts are on screen: the rail is
 * navigation, and a navigation filter that silently emptied the grid would be
 * a filter pretending to be a selection.
 */

import { useMemo, useState } from "react";
import { Inbox, Pin, Plus, Search, Trash2, X } from "lucide-react";
import type { AuthCollection } from "../../types/auth";

export interface AuthRailProps {
  collections: AuthCollection[];
  view: string;
  pinnedCount: number;
  trashCount: number;
  onSelect: (view: string) => void;
  onNew: () => void;
  onEdit: (collection: AuthCollection) => void;
  onDropEntry: (entryId: string, collectionId: string) => void;
  onReorder: (id: string, before: string | null, after: string | null) => void;
}

/** What a dragged entry puts on the dataTransfer. */
export const ENTRY_MIME = "application/x-figy-auth-entry";
const COLLECTION_MIME = "application/x-figy-auth-collection";

export function AuthRail({
  collections,
  view,
  pinnedCount,
  trashCount,
  onSelect,
  onNew,
  onEdit,
  onDropEntry,
  onReorder,
}: AuthRailProps) {
  /** The row a drag is currently over, so it can say it will accept. */
  const [over, setOver] = useState<string | null>(null);
  const [filter, setFilter] = useState("");

  const shown = useMemo(() => {
    const needle = filter.trim().toLowerCase();
    if (!needle) return collections;
    return collections.filter(
      (collection) =>
        collection.name.toLowerCase().includes(needle) ||
        collection.description.toLowerCase().includes(needle)
    );
  }, [collections, filter]);

  /*
    Dragging is turned off while the list is filtered. A rank is computed from
    the row above the drop, and the row above in a filtered list is not the row
    above in the real one — so a reorder made here would move the collection
    somewhere nobody pointed at.
  */
  const sortable = filter.trim() === "";

  return (
    <nav className="auth-rail" aria-label="Collections">
      <div className="auth-rail-head">
        <span className="auth-rail-title">Collections</span>
        <button
          className="auth-iconbtn"
          onClick={onNew}
          title="New collection"
          aria-label="New collection"
        >
          <Plus size={13} />
        </button>
      </div>

      <div className="auth-rail-search">
        <Search size={11} className="auth-rail-search-icon" aria-hidden />
        <input
          className="auth-rail-search-input"
          value={filter}
          placeholder="Find a client"
          spellCheck={false}
          aria-label="Find a collection"
          onChange={(e) => setFilter(e.target.value)}
          onKeyDown={(e) => {
            // The window turns a printable key into an account search, so
            // plain typing has to stop here. A chord is still the window's —
            // ⌘B must hide this column even when the cursor is in it.
            if (!e.metaKey && !e.ctrlKey && !e.altKey) e.stopPropagation();
            if (e.key === "Escape" && filter) {
              e.preventDefault();
              setFilter("");
            }
          }}
        />
        {filter && (
          <button
            className="auth-rail-search-clear"
            onClick={() => setFilter("")}
            aria-label="Clear"
          >
            <X size={10} />
          </button>
        )}
      </div>

      <div className="auth-rail-list">
        {shown.length === 0 && (
          <p className="auth-rail-none">No client matches “{filter}”.</p>
        )}
        {shown.map((collection, index) => (
          <button
            key={collection.id}
            className={`auth-rail-row ${view === collection.id ? "on" : ""} ${
              over === collection.id ? "over" : ""
            }`}
            onClick={() => onSelect(collection.id)}
            onDoubleClick={() => onEdit(collection)}
            draggable={sortable}
            onDragStart={(e) => {
              e.dataTransfer.setData(COLLECTION_MIME, collection.id);
              e.dataTransfer.effectAllowed = "move";
            }}
            onDragOver={(e) => {
              // Only say yes to what this row can actually take; a drag from
              // somewhere else in the app must fall through.
              const kinds = e.dataTransfer.types;
              if (!kinds.includes(ENTRY_MIME) && !kinds.includes(COLLECTION_MIME)) return;
              e.preventDefault();
              e.dataTransfer.dropEffect = "move";
              setOver(collection.id);
            }}
            onDragLeave={() => setOver((id) => (id === collection.id ? null : id))}
            onDrop={(e) => {
              e.preventDefault();
              setOver(null);

              const entry = e.dataTransfer.getData(ENTRY_MIME);
              if (entry) {
                onDropEntry(entry, collection.id);
                return;
              }

              const moved = e.dataTransfer.getData(COLLECTION_MIME);
              if (moved && moved !== collection.id && sortable) {
                // Dropped *onto* a row means "take its place", so the new key
                // goes between that row and the one above it.
                onReorder(moved, shown[index - 1]?.rank ?? null, collection.rank);
              }
            }}
            title={collection.description || collection.name}
          >
            <span
              className="auth-rail-dot"
              style={collection.accent ? { background: collection.accent } : undefined}
              aria-hidden
            />
            <span className="auth-rail-name">{collection.name}</span>
            <span className="auth-rail-count">{collection.count}</span>
          </button>
        ))}
      </div>

      <div className="auth-rail-views">
        <button
          className={`auth-rail-row ${view === "all" ? "on" : ""}`}
          onClick={() => onSelect("all")}
        >
          <Inbox size={13} className="auth-rail-icon" />
          <span className="auth-rail-name">All</span>
        </button>
        <button
          className={`auth-rail-row ${view === "pinned" ? "on" : ""}`}
          onClick={() => onSelect("pinned")}
        >
          <Pin size={13} className="auth-rail-icon" />
          <span className="auth-rail-name">Pinned</span>
          {pinnedCount > 0 && <span className="auth-rail-count">{pinnedCount}</span>}
        </button>
        <button
          className={`auth-rail-row ${view === "trash" ? "on" : ""}`}
          onClick={() => onSelect("trash")}
        >
          <Trash2 size={13} className="auth-rail-icon" />
          <span className="auth-rail-name">Trash</span>
          {trashCount > 0 && <span className="auth-rail-count">{trashCount}</span>}
        </button>
      </div>
    </nav>
  );
}
