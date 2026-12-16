/**
 * Naming a client, and the colour their cards wear.
 *
 * The same dialog makes one and edits one: there is nothing about creating a
 * collection that a second screen would say differently, and two of them would
 * be two places to fix a label.
 *
 * Deleting is here rather than on the rail row, behind a confirmation that
 * says the number of accounts going with it. A collection is a dozen
 * enrolments that each cost a round trip to somebody's security settings, and
 * "Are you sure?" without the number is not a question anybody can answer.
 */

import { useState } from "react";
import { Field } from "../FigyCode/FigyFields";
import type { AuthCollection } from "../../types/auth";

export interface CollectionDialogProps {
  /** Null when this is a new one. */
  collection: AuthCollection | null;
  error: string | null;
  onSave: (name: string, description: string, accent: string | null) => Promise<boolean>;
  onDelete: (id: string) => Promise<boolean>;
  onClose: () => void;
}

/**
 * The colours a client can wear.
 *
 * Fixed rather than a colour picker: these are tints behind text at small
 * sizes, and a free picker is how a rail ends up with a row nobody can read.
 * Every one of them carries the other seven services' accents or a neighbour
 * of them, so a vault looks like the rest of the app.
 */
const ACCENTS = [
  "#fbbf24",
  "#34d399",
  "#38bdf8",
  "#6366f1",
  "#f472b6",
  "#22d3ee",
  "#e08a5f",
  "#94a3b8",
];

export function CollectionDialog({
  collection,
  error,
  onSave,
  onDelete,
  onClose,
}: CollectionDialogProps) {
  const [name, setName] = useState(collection?.name ?? "");
  const [description, setDescription] = useState(collection?.description ?? "");
  const [accent, setAccent] = useState<string | null>(collection?.accent ?? null);
  const [confirming, setConfirming] = useState(false);
  const [busy, setBusy] = useState(false);

  async function save() {
    if (!name.trim() || busy) return;
    setBusy(true);
    const done = await onSave(name.trim(), description.trim(), accent);
    setBusy(false);
    if (done) onClose();
  }

  async function remove() {
    if (!collection || busy) return;
    setBusy(true);
    const done = await onDelete(collection.id);
    setBusy(false);
    if (done) onClose();
  }

  return (
    <div className="auth-dialog-scrim" onMouseDown={onClose}>
      <div
        className="auth-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={collection ? `Edit ${collection.name}` : "New collection"}
        onMouseDown={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            onClose();
          }
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void save();
        }}
      >
        <h2 className="auth-dialog-title">
          {collection ? "Edit collection" : "New collection"}
        </h2>

        <Field
          label="Name"
          value={name}
          onChange={setName}
          placeholder="Acme Corp"
          note="A company or a client — whoever these accounts belong to."
          onSubmit={() => void save()}
        />
        <Field
          label="Note"
          value={description}
          onChange={setDescription}
          placeholder="Production, via the ops team"
        />

        <div className="auth-dialog-row">
          <span className="auth-dialog-row-label">Colour</span>
          <div className="auth-swatches" role="radiogroup" aria-label="Colour">
            {ACCENTS.map((colour) => (
              <button
                key={colour}
                role="radio"
                aria-checked={accent === colour}
                aria-label={colour}
                className={`auth-swatch ${accent === colour ? "on" : ""}`}
                style={{ background: colour }}
                onClick={() => setAccent(accent === colour ? null : colour)}
              />
            ))}
          </div>
        </div>

        {error && (
          <p className="auth-dialog-error" role="alert">
            {error}
          </p>
        )}

        <div className="auth-dialog-actions">
          {collection && !confirming && (
            <button
              className="auth-btn danger"
              onClick={() => setConfirming(true)}
            >
              Delete
            </button>
          )}
          {collection && confirming && (
            <button className="auth-btn danger" onClick={() => void remove()}>
              {collection.count === 0
                ? "Delete this collection"
                : `Delete it and ${collection.count} account${
                    collection.count === 1 ? "" : "s"
                  }`}
            </button>
          )}
          <span className="auth-card-spacer" />
          <button className="auth-btn" onClick={onClose}>
            Cancel
          </button>
          <button
            className="auth-btn primary"
            onClick={() => void save()}
            disabled={!name.trim() || busy}
          >
            Save
          </button>
        </div>

        {confirming && collection && collection.count > 0 && (
          <p className="auth-field-hint">
            They go to the trash, together, and come back together if you
            restore the collection.
          </p>
        )}
      </div>
    </div>
  );
}
