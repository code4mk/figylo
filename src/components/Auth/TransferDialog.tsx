/**
 * Getting accounts in, and getting them out.
 *
 * Three things people arrive wanting, so three tabs rather than three places
 * to look for them: bring accounts in from another authenticator, write a
 * backup, put a backup back.
 *
 * # Importing picks a destination first
 *
 * The collection is chosen above the paste box, not after it, because an
 * import of forty accounts into the wrong client is forty drags to put right.
 * A new collection can be made here, named after whatever the file turned out
 * to be — which is usually what somebody wants and never what they want to
 * type.
 *
 * # Nothing is written before the preview
 *
 * Reading the file and writing to the vault are two separate calls. The
 * preview says what is new, what is already here, and what is in another
 * collection already — and that last one is the case that saves somebody from
 * a second copy of a factor they will later wonder about.
 */

import { useState } from "react";
import { open as openFile, save as saveFile } from "@tauri-apps/plugin-dialog";
import { AlertTriangle, Check, Download, Upload, X } from "lucide-react";
import { Field, Select, type Choice } from "../FigyCode/FigyFields";
import * as vault from "../../services/auth/client";
import type { AuthCollection, AuthImportPreview } from "../../types/auth";

export interface TransferDialogProps {
  collections: AuthCollection[];
  /** Where the rail is pointed, as the default destination. */
  currentCollection: string | null;
  onDone: () => void;
  onClose: () => void;
}

type Tab = "import" | "backup" | "restore";

/** Typed before a plain-text export runs. */
const CONFIRM_WORD = "export";

export function TransferDialog({
  collections,
  currentCollection,
  onDone,
  onClose,
}: TransferDialogProps) {
  const [tab, setTab] = useState<Tab>("import");
  const [error, setError] = useState<string | null>(null);
  const [note, setNote] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const [text, setText] = useState("");
  const [file, setFile] = useState<string | null>(null);
  const [into, setInto] = useState(currentCollection ?? collections[0]?.id ?? "");
  const [preview, setPreview] = useState<AuthImportPreview | null>(null);

  const [passphrase, setPassphrase] = useState("");
  const [again, setAgain] = useState("");
  const [scope, setScope] = useState<string>("all");
  const [plain, setPlain] = useState(false);
  const [confirmWord, setConfirmWord] = useState("");

  const destinations: Choice<string>[] = collections.map((collection) => ({
    value: collection.id,
    label: collection.name,
    current: collection.id === into,
  }));

  async function run<T>(work: () => Promise<T>, after: (result: T) => void) {
    if (busy) return;
    setBusy(true);
    setError(null);
    try {
      after(await work());
    } catch (failure) {
      setError(vault.message(failure));
    } finally {
      setBusy(false);
    }
  }

  const arriving = preview?.rows.filter((row) => row.status === "new").length ?? 0;

  return (
    <div className="auth-dialog-scrim" onMouseDown={onClose}>
      <div
        className="auth-dialog wide"
        role="dialog"
        aria-modal="true"
        aria-label="Import and export"
        onMouseDown={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            onClose();
          }
        }}
      >
        <div className="auth-tabs">
          {(
            [
              ["import", "Import"],
              ["backup", "Back up"],
              ["restore", "Restore"],
            ] as const
          ).map(([id, label]) => (
            <button
              key={id}
              className={`auth-tab ${tab === id ? "on" : ""}`}
              onClick={() => {
                setTab(id);
                setError(null);
                setNote(null);
              }}
            >
              {label}
            </button>
          ))}
        </div>

        {tab === "import" && (
          <>
            <div className="auth-dialog-row">
              <span className="auth-dialog-row-label">Into</span>
              <Select
                value={into}
                options={destinations}
                onChange={(id) => {
                  setInto(id);
                  setPreview(null);
                }}
                ariaLabel="Which collection to import into"
              />
            </div>

            <div className="auth-field">
              <span className="auth-field-label">Paste the export</span>
              <textarea
                className="auth-area"
                rows={6}
                value={text}
                spellCheck={false}
                placeholder={
                  "otpauth://… , otpauth-migration://… , or an Aegis, 2FAS or Bitwarden JSON export"
                }
                disabled={file !== null}
                onChange={(e) => {
                  setText(e.target.value);
                  setPreview(null);
                }}
              />
              <p className="auth-field-hint">
                {file
                  ? `Reading ${file.split("/").pop()}. Nothing is sent anywhere, and the file is opened by Figy Auth rather than by this window.`
                  : "Paste an export, or open a file — including a screenshot of a setup QR code. Nothing is sent anywhere. Delete the export afterwards; it holds the secrets in the clear."}
              </p>
            </div>

            {preview && (
              <div className="auth-preview">
                <p className="auth-preview-head">
                  Read as {preview.source}: {arriving} to add
                  {preview.rows.length - arriving > 0 &&
                    `, ${preview.rows.length - arriving} already here`}
                  {preview.unreadable > 0 && `, ${preview.unreadable} unreadable`}.
                </p>
                <ul className="auth-preview-list">
                  {preview.rows.map((row, index) => (
                    <li key={index} className={`auth-preview-row ${row.status}`}>
                      <span className="auth-preview-name">
                        {row.issuer || row.label || "Untitled"}
                      </span>
                      <span className="auth-preview-sub">{row.label}</span>
                      <span className="auth-preview-status">
                        {row.status === "new"
                          ? "new"
                          : row.status === "here"
                            ? "already here"
                            : `in ${row.collection}`}
                      </span>
                    </li>
                  ))}
                </ul>
              </div>
            )}

            {error && (
              <p className="auth-dialog-error" role="alert">
                {error}
              </p>
            )}
            {note && <p className="auth-dialog-note">{note}</p>}

            <div className="auth-dialog-actions">
              {file ? (
                <button
                  className="auth-btn"
                  onClick={() => {
                    setFile(null);
                    setPreview(null);
                  }}
                >
                  <X size={13} /> Paste instead
                </button>
              ) : (
                <button
                  className="auth-btn"
                  disabled={busy}
                  onClick={() =>
                    void run(
                      () =>
                        openFile({
                          multiple: false,
                          filters: [
                            {
                              name: "Exports and QR screenshots",
                              extensions: ["json", "txt", "png", "jpg", "jpeg", "webp"],
                            },
                          ],
                        }),
                      (chosen) => {
                        if (typeof chosen === "string") {
                          setFile(chosen);
                          setText("");
                          setPreview(null);
                        }
                      }
                    )
                  }
                >
                  <Upload size={13} /> Open a file or screenshot
                </button>
              )}
              <span className="auth-card-spacer" />
              <button className="auth-btn" onClick={onClose}>
                Cancel
              </button>
              {!preview ? (
                <button
                  className="auth-btn primary"
                  disabled={busy || (!text.trim() && !file) || !into}
                  onClick={() =>
                    void run(() => vault.importPreview(into, text, file), setPreview)
                  }
                >
                  See what is in it
                </button>
              ) : (
                <button
                  className="auth-btn primary"
                  disabled={busy || arriving === 0}
                  onClick={() =>
                    void run(
                      () => vault.importApply(into, text, file),
                      (added) => {
                        onDone();
                        setNote(`${added} added.`);
                        setText("");
                        setFile(null);
                        setPreview(null);
                      }
                    )
                  }
                >
                  Add {arriving}
                </button>
              )}
            </div>
          </>
        )}

        {tab === "backup" && (
          <>
            <div className="auth-dialog-row">
              <span className="auth-dialog-row-label">What to export</span>
              <Select
                value={scope}
                options={[
                  { value: "all", label: "The whole vault", current: scope === "all" },
                  ...collections.map((collection) => ({
                    value: collection.id,
                    label: collection.name,
                    current: collection.id === scope,
                  })),
                ]}
                onChange={setScope}
                ariaLabel="What to export"
              />
            </div>

            {!plain ? (
              <>
                <Field
                  label="Passphrase"
                  value={passphrase}
                  onChange={setPassphrase}
                  secret
                  placeholder="At least 10 characters"
                />
                <Field
                  label="Again"
                  value={again}
                  onChange={setAgain}
                  secret
                  placeholder=""
                />
                <p className="auth-field-hint">
                  This passphrase is the only thing protecting the file, and
                  there is no way to recover it. Write it down somewhere that
                  is not this computer.
                </p>
              </>
            ) : (
              <>
                {/*
                  The dangerous one, so it costs a word. A dialog somebody
                  clicks through without reading is not a confirmation; typing
                  is.
                */}
                <div className="auth-warning">
                  <AlertTriangle size={14} />
                  <p>
                    A plain export is every secret in the vault, readable by
                    anything that can open a text file. Anyone who gets a copy
                    can generate your codes until you change them.
                  </p>
                </div>
                <Field
                  label={`Type ${CONFIRM_WORD} to allow it`}
                  value={confirmWord}
                  onChange={setConfirmWord}
                  placeholder={CONFIRM_WORD}
                />
              </>
            )}

            <button
              className="auth-disclosure"
              onClick={() => {
                setPlain((on) => !on);
                setError(null);
              }}
            >
              {plain
                ? "Back to an encrypted backup"
                : "I need plain otpauth:// links instead"}
            </button>

            {error && (
              <p className="auth-dialog-error" role="alert">
                {error}
              </p>
            )}
            {note && <p className="auth-dialog-note">{note}</p>}

            <div className="auth-dialog-actions">
              <span className="auth-card-spacer" />
              <button className="auth-btn" onClick={onClose}>
                Cancel
              </button>
              <button
                className="auth-btn primary"
                disabled={
                  busy ||
                  (plain
                    ? confirmWord.trim().toLowerCase() !== CONFIRM_WORD
                    : passphrase.length === 0 || passphrase !== again)
                }
                onClick={() =>
                  void run(
                    async () => {
                      const only = scope === "all" ? null : scope;
                      const path = await saveFile({
                        defaultPath: plain ? "figy-auth.txt" : "figy-auth.figyauth",
                        filters: plain
                          ? [{ name: "Text", extensions: ["txt"] }]
                          : [{ name: "Figy Auth backup", extensions: ["figyauth"] }],
                      });
                      if (!path) return null;
                      return plain
                        ? `${await vault.exportPlain(path, only)} accounts written in the clear.`
                        : `Backup written: ${Math.max(
                            1,
                            Math.round((await vault.exportBackup(path, passphrase, only)) / 1024)
                          )} KB.`;
                    },
                    (said) => {
                      if (said) {
                        setNote(said);
                        setPassphrase("");
                        setAgain("");
                        setConfirmWord("");
                        onDone();
                      }
                    }
                  )
                }
              >
                <Download size={13} /> {plain ? "Write it in the clear" : "Write the backup"}
              </button>
            </div>
          </>
        )}

        {tab === "restore" && (
          <>
            <p className="auth-field-hint">
              A restore only adds. Collections are matched by name, accounts
              already here are left exactly as they are, and nothing is
              deleted or renamed.
            </p>
            <Field
              label="Passphrase"
              value={passphrase}
              onChange={setPassphrase}
              secret
              placeholder="The one the backup was written with"
            />

            {error && (
              <p className="auth-dialog-error" role="alert">
                {error}
              </p>
            )}
            {note && (
              <p className="auth-dialog-note">
                <Check size={12} /> {note}
              </p>
            )}

            <div className="auth-dialog-actions">
              <span className="auth-card-spacer" />
              <button className="auth-btn" onClick={onClose}>
                Cancel
              </button>
              <button
                className="auth-btn primary"
                disabled={busy || passphrase.length === 0}
                onClick={() =>
                  void run(
                    async () => {
                      const chosen = await openFile({
                        multiple: false,
                        filters: [
                          { name: "Figy Auth backup", extensions: ["figyauth"] },
                        ],
                      });
                      if (typeof chosen !== "string") return null;
                      return await vault.restoreBackup(chosen, passphrase);
                    },
                    (done) => {
                      if (!done) return;
                      onDone();
                      setPassphrase("");
                      setNote(
                        `${done.added} added, ${done.alreadyHere} already here` +
                          (done.collectionsAdded > 0
                            ? `, ${done.collectionsAdded} new collection${
                                done.collectionsAdded === 1 ? "" : "s"
                              }.`
                            : ".")
                      );
                    }
                  )
                }
              >
                <Upload size={13} /> Choose a backup
              </button>
            </div>
          </>
        )}
      </div>
    </div>
  );
}
