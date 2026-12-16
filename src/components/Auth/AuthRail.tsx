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
 */

import { useState } from "react";
import { Inbox, Pin, Plus, Trash2 } from "lucide-react";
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

      <div className="auth-rail-list">
        {collections.map((collection, index) => (
          <button
            key={collection.id}
            className={`auth-rail-row ${view === collection.id ? "on" : ""} ${
              over === collection.id ? "over" : ""
            }`}
            onClick={() => onSelect(collection.id)}
            onDoubleClick={() => onEdit(collection)}
            draggable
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
              if (moved && moved !== collection.id) {
                // Dropped *onto* a row means "take its place", so the new key
                // goes between that row and the one above it.
                onReorder(
                  moved,
                  collections[index - 1]?.rank ?? null,
                  collection.rank
                );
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
