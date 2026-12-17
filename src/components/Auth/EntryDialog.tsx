/**
 * One entry, up close: rename it, pin it, move it to another client, reveal
 * its secret, or throw it away.
 *
 * The secret is behind a button and stays behind one until it is asked for,
 * every time this opens — there is no "keep showing it". Revealing writes an
 * event in the vault, which is the point: the one screen that shows a secret
 * should be the one screen that remembers it did.
 *
 * Moving is here as well as by dragging, because a keyboard cannot drag and
 * because a client with forty accounts is a long way to drag anything.
 */

import { useEffect, useState } from "react";
import { Eye, EyeOff, QrCode } from "lucide-react";
import { Field, Select, Toggle, type Choice } from "../FigyCode/FigyFields";
import { lastUsed, title } from "../../services/auth/format";
import type { AuthCollection, AuthEntry } from "../../types/auth";

export interface EntryDialogProps {
  entry: AuthEntry;
  collections: AuthCollection[];
  error: string | null;
  onSave: (
    next: Pick<AuthEntry, "id" | "issuer" | "label" | "notes" | "icon" | "pinned">
  ) => Promise<boolean>;
  onMove: (id: string, collectionId: string) => Promise<boolean>;
  onDelete: (id: string) => Promise<boolean>;
  onRestore: (id: string) => Promise<boolean>;
  onReveal: (id: string) => Promise<string | null>;
  onQr: (id: string) => Promise<string | null>;
  onResync: (id: string, code: string) => Promise<number | null>;
  /** Seconds a revealed secret stays on screen; 0 keeps it until hidden. */
  revealSeconds: number;
  onClose: () => void;
}

export function EntryDialog({
  entry,
  collections,
  error,
  onSave,
  onMove,
  onDelete,
  onRestore,
  onReveal,
  onQr,
  onResync,
  revealSeconds,
  onClose,
}: EntryDialogProps) {
  const [issuer, setIssuer] = useState(entry.issuer);
  const [label, setLabel] = useState(entry.label);
  const [notes, setNotes] = useState(entry.notes);
  const [pinned, setPinned] = useState(entry.pinned);
  const [secret, setSecret] = useState<string | null>(null);
  const [square, setSquare] = useState<string | null>(null);
  const [confirming, setConfirming] = useState(false);
  const [resyncing, setResyncing] = useState(false);
  const [readCode, setReadCode] = useState("");
  const [resynced, setResynced] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);

  /*
    The secret and the QR hide themselves, on the same clock as the cards.
    This one is a timer rather than a timestamp: a dialog does not redraw
    twice a second the way the grid does, and there is nothing here to hang a
    recomputation on.
  */
  useEffect(() => {
    if (revealSeconds <= 0 || (!secret && !square)) return;
    const timer = window.setTimeout(() => {
      setSecret(null);
      setSquare(null);
    }, revealSeconds * 1000);
    return () => window.clearTimeout(timer);
  }, [secret, square, revealSeconds]);

  const choices: Choice<string>[] = collections.map((collection) => ({
    value: collection.id,
    label: collection.name,
    current: collection.id === entry.collectionId,
  }));

  async function save() {
    if (busy) return;
    setBusy(true);
    const done = await onSave({
      id: entry.id,
      issuer: issuer.trim(),
      label: label.trim(),
      notes,
      icon: entry.icon,
      pinned,
    });
    setBusy(false);
    if (done) onClose();
  }

  return (
    <div className="auth-dialog-scrim" onMouseDown={onClose}>
      <div
        className="auth-dialog"
        role="dialog"
        aria-modal="true"
        aria-label={title(entry)}
        onMouseDown={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            onClose();
          }
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void save();
        }}
      >
        <h2 className="auth-dialog-title">{title(entry)}</h2>

        {entry.deletedAt ? (
          <>
            <p className="auth-field-hint">
              This is in the trash. Nothing generates codes from it while it is
              here.
            </p>
            <div className="auth-dialog-actions">
              <span className="auth-card-spacer" />
              <button className="auth-btn" onClick={onClose}>
                Close
              </button>
              <button
                className="auth-btn primary"
                onClick={async () => {
                  if (await onRestore(entry.id)) onClose();
                }}
              >
                Put it back
              </button>
            </div>
          </>
        ) : (
          <>
            <Field label="Issuer" value={issuer} onChange={setIssuer} placeholder="GitHub" />
            <Field
              label="Account"
              value={label}
              onChange={setLabel}
              placeholder="you@example.com"
            />
            <Field label="Note" value={notes} onChange={setNotes} placeholder="" />

            <Toggle
              on={pinned}
              label="Pin to the top"
              note="Pinned accounts come first, in every collection and in Pinned."
              onClick={() => setPinned((on) => !on)}
            />

            <div className="auth-dialog-row">
              <span className="auth-dialog-row-label">Collection</span>
              <Select
                value={entry.collectionId}
                options={choices}
                onChange={(id) => {
                  if (id !== entry.collectionId) void onMove(entry.id, id);
                }}
                ariaLabel="Move to another collection"
              />
            </div>

            {/*
              Counter-based tokens drift: the hardware one in a drawer gets
              its button pressed by a pocket, and after that every code it
              shows is one the server will not take. Finding where it actually
              is means trying a window of counters against a code read off it,
              which is what this does — and it is the only way back short of
              re-enrolling the token.
            */}
            {entry.kind === "hotp" &&
              (resyncing ? (
                <div className="auth-resync">
                  <Field
                    label="A code from the token"
                    value={readCode}
                    onChange={(value) => {
                      setReadCode(value.replace(/\D/g, "").slice(0, 10));
                      setResynced(null);
                    }}
                    placeholder={"0".repeat(entry.digits)}
                    onSubmit={async () => {
                      const at = await onResync(entry.id, readCode);
                      if (at !== null) {
                        setResynced(at);
                        setReadCode("");
                      }
                    }}
                  />
                  <p className="auth-field-hint">
                    {resynced !== null
                      ? `Found it at ${resynced}. The next code this shows is the one the token will show.`
                      : `Press the token's button, type what it shows, and the counter moves to match. Nothing changes if no counter in the next 50 produces that code.`}
                  </p>
                  <div className="auth-dialog-actions">
                    <span className="auth-card-spacer" />
                    <button className="auth-btn" onClick={() => setResyncing(false)}>
                      Done
                    </button>
                    <button
                      className="auth-btn primary"
                      disabled={readCode.length < entry.digits}
                      onClick={async () => {
                        const at = await onResync(entry.id, readCode);
                        if (at !== null) {
                          setResynced(at);
                          setReadCode("");
                        }
                      }}
                    >
                      Find it
                    </button>
                  </div>
                </div>
              ) : (
                <button className="auth-disclosure" onClick={() => setResyncing(true)}>
                  This token is out of step — find where its counter is
                </button>
              ))}

            <div className="auth-facts">
              <span>{entry.kind === "hotp" ? "Counter-based" : `Every ${entry.period}s`}</span>
              <span>{entry.digits} digits</span>
              <span>{entry.algorithm.replace("SHA", "SHA-")}</span>
              <span>{lastUsed(entry.lastUsedAt, Date.now())}</span>
            </div>

            {/*
              The secret, and only when asked — as text to type in by hand, or
              as a square for a phone's camera. Both are the same secret and
              both write an event; the QR is simply the one you can enrol a
              phone with, which is the copy worth having when this computer is
              the thing that gets lost.
            */}
            <div className="auth-secret">
              {square ? (
                <div className="auth-qr">
                  <div
                    className="auth-qr-square"
                    /* The SVG is built by `qrcode` in Rust from a string this
                       process made. It never came off a network. */
                    dangerouslySetInnerHTML={{ __html: square }}
                  />
                  <p className="auth-field-hint">
                    Point a phone at this to add the same account there. Anyone
                    who photographs it has the account too.
                  </p>
                  <button className="auth-btn" onClick={() => setSquare(null)}>
                    <EyeOff size={13} /> Hide
                  </button>
                </div>
              ) : secret ? (
                <>
                  <code className="auth-secret-text">{secret}</code>
                  <button
                    className="auth-btn"
                    onClick={() => setSecret(null)}
                    aria-label="Hide the secret"
                  >
                    <EyeOff size={13} /> Hide
                  </button>
                </>
              ) : (
                <>
                  <button
                    className="auth-btn"
                    onClick={async () => setSecret(await onReveal(entry.id))}
                  >
                    <Eye size={13} /> Show the secret
                  </button>
                  <button
                    className="auth-btn"
                    onClick={async () => setSquare(await onQr(entry.id))}
                  >
                    <QrCode size={13} /> As a QR code
                  </button>
                </>
              )}
            </div>

            {error && (
              <p className="auth-dialog-error" role="alert">
                {error}
              </p>
            )}

            <div className="auth-dialog-actions">
              {!confirming ? (
                <button className="auth-btn danger" onClick={() => setConfirming(true)}>
                  Delete
                </button>
              ) : (
                <button
                  className="auth-btn danger"
                  onClick={async () => {
                    if (await onDelete(entry.id)) onClose();
                  }}
                >
                  Move it to the trash
                </button>
              )}
              <span className="auth-card-spacer" />
              <button className="auth-btn" onClick={onClose}>
                Cancel
              </button>
              <button className="auth-btn primary" onClick={() => void save()} disabled={busy}>
                Save
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
