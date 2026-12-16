/**
 * Enrolling an account.
 *
 * Three ways in. **Scanning the screen** is first because it is the one that
 * matches what is actually happening: the site is showing a QR code in a
 * browser window right now, and every other route asks somebody to find the
 * "can't scan?" link, or to read a base32 secret off the screen and type it.
 * Pasting the link is second, for sites that show one. Typing the fields is
 * for the ones that print a secret and nothing else.
 *
 * Which collection it joins is asked here and is not guessable: an entry
 * belongs to a client, and a dialog that quietly picked one would be the
 * beginning of a vault nobody can navigate.
 *
 * The controls are `FigyFields`' — the same `Field`, `Select` and `Toggle`
 * the two settings screens are built from. A dialog with its own text boxes
 * is a second design to keep in step, and this one has nothing to say that
 * those cannot.
 */

import { useEffect, useState } from "react";
import { open as openFile } from "@tauri-apps/plugin-dialog";
import { emit, listen } from "@tauri-apps/api/event";
import { Image, Keyboard, Link2, Loader2, ScanLine } from "lucide-react";
import { Field, Select, type Choice } from "../FigyCode/FigyFields";
import * as vault from "../../services/auth/client";
import { SCAN_AIM, SCAN_FOUND, SCAN_GONE } from "./ScanViewfinder";
import type {
  AuthAlgorithm,
  AuthCollection,
  AuthKind,
  AuthScanned,
} from "../../types/auth";

export interface AddEntryDialogProps {
  collections: AuthCollection[];
  /** Where the window is now — the collection this opens on. */
  defaultCollection: string;
  error: string | null;
  onAddUri: (collectionId: string, uri: string) => Promise<boolean>;
  /** Adds what the held scan found; resolves with how many, or null. */
  onAddScanned: (collectionId: string) => Promise<number | null>;
  onAddFields: (entry: {
    collectionId: string;
    issuer: string;
    label: string;
    kind: AuthKind;
    secret: string;
    algorithm: AuthAlgorithm;
    digits: number;
    period: number;
    counter: number;
    notes: string;
  }) => Promise<boolean>;
  onClose: () => void;
}

const KINDS: Choice<AuthKind>[] = [
  { value: "totp", label: "Time-based", hint: "Changes every 30 seconds" },
  { value: "hotp", label: "Counter-based", hint: "Changes when you ask" },
];

const ALGORITHMS: Choice<AuthAlgorithm>[] = [
  { value: "SHA1", label: "SHA-1", hint: "What almost every site uses" },
  { value: "SHA256", label: "SHA-256" },
  { value: "SHA512", label: "SHA-512" },
];

const WAYS = [
  {
    id: "scan" as const,
    icon: ScanLine,
    name: "Scan a QR code",
    when: "It is on screen now",
  },
  {
    id: "link" as const,
    icon: Link2,
    name: "Paste a link",
    when: "From “can’t scan?”",
  },
  {
    id: "fields" as const,
    icon: Keyboard,
    name: "Type it in",
    when: "A secret and no link",
  },
];

const DIGITS: Choice<string>[] = [
  { value: "6", label: "6 digits" },
  { value: "7", label: "7 digits" },
  { value: "8", label: "8 digits" },
];

export function AddEntryDialog({
  collections,
  defaultCollection,
  error,
  onAddUri,
  onAddScanned,
  onAddFields,
  onClose,
}: AddEntryDialogProps) {
  const [mode, setMode] = useState<"scan" | "link" | "fields">("scan");
  const [collectionId, setCollectionId] = useState(
    collections.some((c) => c.id === defaultCollection)
      ? defaultCollection
      : (collections[0]?.id ?? "")
  );
  const [uri, setUri] = useState("");
  const [issuer, setIssuer] = useState("");
  const [label, setLabel] = useState("");
  const [secret, setSecret] = useState("");
  const [kind, setKind] = useState<AuthKind>("totp");
  const [algorithm, setAlgorithm] = useState<AuthAlgorithm>("SHA1");
  const [digits, setDigits] = useState("6");
  const [period, setPeriod] = useState("30");
  const [advanced, setAdvanced] = useState(false);
  const [busy, setBusy] = useState(false);

  /** What the last scan found, and where it looked. */
  const [scanned, setScanned] = useState<AuthScanned | null>(null);
  const [scanError, setScanError] = useState<string | null>(null);
  const [scanning, setScanning] = useState(false);
  /** Whether the floating frame is up. */
  const [framing, setFraming] = useState(false);

  /* A link pasted into the field is almost always the whole gesture, so it
     takes focus the moment that tab is shown. */
  useEffect(() => {
    if (mode !== "link") return;
    const field = document.getElementById("auth-add-link");
    if (field instanceof HTMLElement) field.focus();
  }, [mode]);

  /* A scan describes the vault as it was when it ran, so moving the account
     to a different collection makes the "already here" column a lie. */
  useEffect(() => {
    setScanned(null);
    setScanError(null);
  }, [collectionId]);

  async function look(from: string | null) {
    if (scanning) return;
    setScanning(true);
    setScanError(null);
    setScanned(null);
    try {
      setScanned(
        from === null
          ? await vault.scanScreen(collectionId)
          : await vault.scanFile(collectionId, from)
      );
    } catch (failure) {
      setScanError(vault.message(failure));
    } finally {
      setScanning(false);
    }
  }

  /*
    The frame is a window of its own, so what it finds arrives as an event
    rather than as the result of a call. It reports what it read and closes
    itself; the decoded text stays in Rust for the Add that may follow.
  */
  useEffect(() => {
    const found = listen<AuthScanned>(SCAN_FOUND, (event) => {
      setScanned(event.payload);
      setScanError(null);
      setFraming(false);
    });
    // The frame asks what it is aiming at the moment it is ready, because it
    // opens before this dialog has told it.
    const asked = listen("auth://scan-ready", () => void emit(SCAN_AIM, collectionId));
    const gone = listen(SCAN_GONE, () => setFraming(false));
    return () => {
      void found.then((off) => off());
      void asked.then((off) => off());
      void gone.then((off) => off());
    };
  }, [collectionId]);

  /* A frame left floating over somebody's desktop after the dialog it belongs
     to has gone is a window with nothing behind it. */
  useEffect(() => {
    return () => {
      void vault.scanClose();
      void vault.scanForget();
    };
  }, []);

  async function frame() {
    setScanError(null);
    setScanned(null);
    setFraming(true);
    try {
      await vault.scanOpen();
      await emit(SCAN_AIM, collectionId);
    } catch (failure) {
      setScanError(vault.message(failure));
      setFraming(false);
    }
  }

  const ready =
    collectionId !== "" &&
    (mode === "scan"
      ? (scanned?.newCount ?? 0) > 0
      : mode === "link"
        ? uri.trim().length > 0
        : secret.trim().length > 0 &&
          (label.trim() !== "" || issuer.trim() !== ""));

  async function submit() {
    if (!ready || busy) return;

    if (mode === "scan") {
      setBusy(true);
      const added = await onAddScanned(collectionId);
      setBusy(false);
      if (added !== null) onClose();
      return;
    }

    setBusy(true);
    const done =
      mode === "link"
        ? await onAddUri(collectionId, uri.trim())
        : await onAddFields({
            collectionId,
            issuer: issuer.trim(),
            label: label.trim(),
            kind,
            secret: secret.trim(),
            algorithm,
            digits: Number(digits),
            period: Number(period),
            counter: 0,
            notes: "",
          });
    setBusy(false);
    if (done) onClose();
  }

  const collectionChoices: Choice<string>[] = collections.map((collection) => ({
    value: collection.id,
    label: collection.name,
    hint: collection.count === 0 ? "Empty" : `${collection.count} already`,
  }));

  return (
    <div className="auth-dialog-scrim" onMouseDown={onClose}>
      <div
        className="auth-dialog"
        role="dialog"
        aria-modal="true"
        aria-label="Add an account"
        onMouseDown={(e) => e.stopPropagation()}
        onKeyDown={(e) => {
          if (e.key === "Escape") {
            e.stopPropagation();
            onClose();
          }
          if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) void submit();
        }}
      >
        <h2 className="auth-dialog-title">Add an account</h2>

        {/*
          Three ways in, each with a word for what you do and a word for when
          it is the right one — "Paste a link" alone does not say which link,
          and somebody who has never enrolled an account before is reading
          these three for the first time at the moment they must choose.
        */}
        <div className="auth-ways" role="tablist" aria-label="How to add it">
          {WAYS.map((way, index) => (
            <button
              key={way.id}
              role="tab"
              id={`auth-way-${way.id}`}
              aria-selected={mode === way.id}
              aria-controls="auth-way-panel"
              /*
                One stop for the whole set, as a tablist should be: Tab moves
                past it, arrows move within it. Three separate tab stops meant
                three presses to get out of a control holding one choice.
              */
              tabIndex={mode === way.id ? 0 : -1}
              className={`auth-way ${mode === way.id ? "on" : ""}`}
              onClick={() => setMode(way.id)}
              onKeyDown={(e) => {
                const step = e.key === "ArrowRight" ? 1 : e.key === "ArrowLeft" ? -1 : 0;
                if (step === 0) return;
                e.preventDefault();
                const next = WAYS[(index + step + WAYS.length) % WAYS.length];
                setMode(next.id);
                document.getElementById(`auth-way-${next.id}`)?.focus();
              }}
            >
              <way.icon size={15} />
              <span className="auth-way-name">{way.name}</span>
              <span className="auth-way-when">{way.when}</span>
            </button>
          ))}
        </div>

        <div className="auth-dialog-row">
          <span className="auth-dialog-row-label">Collection</span>
          <Select
            value={collectionId}
            options={collectionChoices}
            onChange={setCollectionId}
            ariaLabel="Which collection this account joins"
          />
        </div>

        <div
          id="auth-way-panel"
          className="auth-way-panel"
          role="tabpanel"
          aria-labelledby={`auth-way-${mode}`}
        >
        {mode === "scan" ? (
          <div className="auth-scan">
            <div className="auth-scan-actions">
              <button
                className="auth-btn primary"
                onClick={() => void frame()}
                disabled={scanning || framing || collectionId === ""}
              >
                <ScanLine size={13} />
                {framing ? "Frame is open…" : "Scan with a frame"}
              </button>
              <button
                className="auth-btn"
                onClick={() => void look(null)}
                disabled={scanning || framing || collectionId === ""}
              >
                {scanning ? (
                  <Loader2 size={13} className="animate-spin" />
                ) : (
                  <Image size={13} />
                )}
                {scanning ? "Looking…" : "Whole screen"}
              </button>
              <button
                className="auth-btn"
                disabled={scanning || framing || collectionId === ""}
                onClick={async () => {
                  const chosen = await openFile({
                    multiple: false,
                    filters: [
                      { name: "Pictures", extensions: ["png", "jpg", "jpeg", "webp"] },
                    ],
                  });
                  if (typeof chosen === "string") void look(chosen);
                }}
              >
                Pick a picture
              </button>
            </div>

            {/*
              What this does, said before it is pressed rather than in a
              permission dialog the system shows afterwards with no context.
            */}
            {/*
              What this does to a desktop, said before the button rather than
              in a system permission dialog that appears with no context.
            */}
            <p className="auth-field-hint">
              {framing
                ? "Switch to your browser — the frame stays on top, across desktops and full screen — put it around the QR code, and press Scan on it. Figylo's own windows step out of the picture, so only the app behind the frame is read."
                : "A frame floats over everything on the machine — any app, any browser, any desktop. Put it around the QR code and press Scan. Whole screen reads every code on every monitor instead. Either way the picture is examined and dropped inside the app, and only what the QR says comes back. macOS will ask to allow screen recording the first time."}
            </p>

            {scanError && (
              <p className="auth-dialog-error" role="alert">
                {scanError}
              </p>
            )}

            {scanned && (
              <div className="auth-preview">
                <p className="auth-preview-head">
                  Found {scanned.rows.length}{" "}
                  {scanned.source === "frame"
                    ? "in the frame"
                    : scanned.source === "screen"
                      ? "on screen"
                      : `in ${scanned.source}`}
                  {scanned.newCount < scanned.rows.length &&
                    `, ${scanned.rows.length - scanned.newCount} already in the vault`}
                  .
                </p>
                <ul className="auth-preview-list">
                  {scanned.rows.map((row, index) => (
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
          </div>
        ) : mode === "link" ? (
          <label className="auth-field">
            <span className="auth-field-label">Setup link</span>
            <textarea
              id="auth-add-link"
              className="auth-area"
              value={uri}
              onChange={(e) => setUri(e.target.value)}
              placeholder="otpauth://totp/GitHub:you@example.com?secret=…"
              spellCheck={false}
              rows={3}
            />
            <span className="auth-field-hint">
              Most sites show this under the QR code, as “enter this code
              manually” or “can’t scan?”.
            </span>
          </label>
        ) : (
          <>
            <Field
              label="Issuer"
              value={issuer}
              onChange={setIssuer}
              placeholder="GitHub"
            />
            <Field
              label="Account"
              value={label}
              onChange={setLabel}
              placeholder="you@example.com"
            />
            <Field
              label="Secret"
              value={secret}
              onChange={setSecret}
              placeholder="JBSW Y3DP EHPK 3PXP"
              note="Spaces and capitals do not matter."
            />

            <button
              className="auth-disclosure"
              onClick={() => setAdvanced((on) => !on)}
              aria-expanded={advanced}
            >
              {advanced ? "Hide" : "Show"} advanced settings
            </button>

            {/*
              Behind a disclosure because the issuer decides these, not the
              person enrolling: changing one without being told to is how an
              account enrols and then never works.
            */}
            {advanced && (
              <>
                <div className="auth-dialog-row">
                  <span className="auth-dialog-row-label">Type</span>
                  <Select value={kind} options={KINDS} onChange={setKind} />
                </div>
                <div className="auth-dialog-row">
                  <span className="auth-dialog-row-label">Algorithm</span>
                  <Select
                    value={algorithm}
                    options={ALGORITHMS}
                    onChange={setAlgorithm}
                  />
                </div>
                <div className="auth-dialog-row">
                  <span className="auth-dialog-row-label">Code length</span>
                  <Select value={digits} options={DIGITS} onChange={setDigits} />
                </div>
                {kind === "totp" && (
                  <div className="auth-dialog-row">
                    <span className="auth-dialog-row-label">Changes every</span>
                    <Select
                      value={period}
                      options={[
                        { value: "30", label: "30 seconds" },
                        { value: "60", label: "60 seconds" },
                      ]}
                      onChange={setPeriod}
                    />
                  </div>
                )}
              </>
            )}
          </>
        )}

        </div>

        {error && (
          <p className="auth-dialog-error" role="alert">
            {error}
          </p>
        )}

        <div className="auth-dialog-actions">
          <button className="auth-btn" onClick={onClose}>
            Cancel
          </button>
          <button
            className="auth-btn primary"
            onClick={() => void submit()}
            disabled={!ready || busy}
          >
            {busy
              ? "Adding…"
              : mode === "scan" && (scanned?.newCount ?? 0) > 1
                ? `Add ${scanned!.newCount}`
                : "Add"}
          </button>
        </div>
      </div>
    </div>
  );
}
