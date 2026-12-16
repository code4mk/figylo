/**
 * The webview's side of the vault.
 *
 * Thin on purpose, like `api/client.ts`: one function per command, no logic.
 * Everything that can be decided without SQLite — which entries are on screen,
 * when a code rolls over, how a code is grouped for reading — is a pure
 * function in `ticker.ts` and `format.ts`, tested under Node.
 *
 * Errors arrive as plain strings, because that is what `VaultResult` is: there
 * is no remedy the UI can offer for a database that will not open, and the
 * messages Rust sends are already written to be shown to a person.
 */

import { invoke } from "@tauri-apps/api/core";
import type {
  AuthScanned,
  AuthDrift,
  AuthEvent,
  AuthImportPreview,
  AuthRestored,
  AuthAlgorithm,
  AuthCode,
  AuthEntry,
  AuthKind,
  AuthSnapshot,
} from "../../types/auth";

export function message(error: unknown): string {
  return typeof error === "string" ? error : String(error);
}

export function bootstrap(): Promise<AuthSnapshot> {
  return invoke<AuthSnapshot>("vault_bootstrap");
}

export function databasePath(): Promise<string> {
  return invoke<string>("vault_path");
}

// ─── Collections ─────────────────────────────────────────────────────────────

export function createCollection(
  name: string,
  description: string,
  accent: string | null,
  rank: string
): Promise<string> {
  return invoke<string>("vault_collection_create", {
    name,
    description,
    accent,
    rank,
  });
}

export function updateCollection(
  id: string,
  name: string,
  description: string,
  accent: string | null
): Promise<void> {
  return invoke("vault_collection_update", { id, name, description, accent });
}

export function deleteCollection(id: string): Promise<void> {
  return invoke("vault_collection_delete", { id });
}

export function restoreCollection(id: string): Promise<void> {
  return invoke("vault_collection_restore", { id });
}

export function reorderCollection(id: string, rank: string): Promise<void> {
  return invoke("vault_collection_reorder", { id, rank });
}

/** Remembers where the window is, so it reopens there. */
export function selectCollection(id: string): Promise<void> {
  return invoke("vault_collection_select", { id });
}

// ─── Entries ─────────────────────────────────────────────────────────────────

export interface NewEntry {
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
  rank: string;
}

export function add(entry: NewEntry): Promise<string> {
  return invoke<string>("vault_add", { ...entry });
}

/** The ordinary path: what a QR code carries, pasted. */
export function addUri(
  collectionId: string,
  uri: string,
  rank: string
): Promise<string> {
  return invoke<string>("vault_add_uri", { collectionId, uri, rank });
}

export function update(
  entry: Pick<AuthEntry, "id" | "issuer" | "label" | "notes" | "icon" | "pinned">
): Promise<void> {
  return invoke("vault_update", { ...entry });
}

export function move(
  id: string,
  collectionId: string,
  rank: string
): Promise<void> {
  return invoke("vault_move", { id, collectionId, rank });
}

export function reorder(id: string, rank: string): Promise<void> {
  return invoke("vault_reorder", { id, rank });
}

export function remove(id: string): Promise<void> {
  return invoke("vault_delete", { id });
}

export function restore(id: string): Promise<void> {
  return invoke("vault_restore", { id });
}

// ─── Codes ───────────────────────────────────────────────────────────────────

/** Every visible entry's code, in one call. */
export function codes(ids: string[]): Promise<AuthCode[]> {
  return invoke<AuthCode[]>("vault_codes", { ids });
}

/** Records that a code was copied, for the "last used" line. */
export function used(id: string): Promise<void> {
  return invoke("vault_used", { id });
}

/** Advances a counter-based entry; the counter is written before this
 * resolves. */
export function advance(id: string): Promise<AuthCode> {
  return invoke<AuthCode>("vault_advance", { id });
}

/** Finds where a drifted token actually is, from a code read off it. */
export function resync(id: string, code: string): Promise<number> {
  return invoke<number>("vault_resync", { id, code });
}

/** The secret itself. Records an event every time it is called. */
export function reveal(id: string): Promise<string> {
  return invoke<string>("vault_reveal", { id });
}

// ─── In and out ──────────────────────────────────────────────────────────────

/**
 * What an import would do, without doing it.
 *
 * The preview carries no secrets, which is why applying takes the same source
 * again rather than the rows: Rust parses it twice so the window never holds
 * a secret it has no use for. With `path`, the window never sees the file's
 * contents at all — Rust opens it.
 */
export function importPreview(
  collectionId: string,
  text: string,
  path: string | null
): Promise<AuthImportPreview> {
  return invoke<AuthImportPreview>("vault_import_preview", { collectionId, text, path });
}

/** Adds everything new, in one transaction. Resolves with how many arrived. */
export function importApply(
  collectionId: string,
  text: string,
  path: string | null
): Promise<number> {
  return invoke<number>("vault_import_apply", { collectionId, text, path });
}

/** Writes an encrypted backup. Resolves with the file's size in bytes. */
export function exportBackup(
  path: string,
  passphrase: string,
  collectionId: string | null
): Promise<number> {
  return invoke<number>("vault_export_backup", { path, passphrase, collectionId });
}

export function restoreBackup(path: string, passphrase: string): Promise<AuthRestored> {
  return invoke<AuthRestored>("vault_restore_backup", { path, passphrase });
}

/** Plain otpauth:// links. Resolves with how many lines were written. */
export function exportPlain(path: string, collectionId: string | null): Promise<number> {
  return invoke<number>("vault_export_plain", { path, collectionId });
}

/** One account as an SVG QR code, for a phone's camera. */
export function qr(id: string): Promise<string> {
  return invoke<string>("vault_qr", { id });
}

/** When the vault was last backed up, or null if it never was. */
export function backedUpAt(): Promise<number | null> {
  return invoke<number | null>("vault_backed_up_at");
}

// ─── The log and the clock ───────────────────────────────────────────────────

/** The recent events, newest first. Capped in Rust at 500. */
export function events(limit: number): Promise<AuthEvent[]> {
  return invoke<AuthEvent[]>("vault_events", { limit });
}

/** How many days of log there are. Pruned to 90, so it tops out there. */
export function eventDays(): Promise<number> {
  return invoke<number>("vault_event_days");
}

/**
 * Compares this computer's clock to a server's.
 *
 * The one call in Figy Auth that touches the network, and only when a button
 * is pressed. See the command's own note for why it is never automatic.
 */
export function drift(): Promise<AuthDrift> {
  return invoke<AuthDrift>("vault_drift");
}

// ─── Scanning ────────────────────────────────────────────────────────────────

/**
 * Looks for QR codes on every screen and says what is on them.
 *
 * The capture never leaves Rust — what comes back is who the accounts are
 * with and whether the vault already has them, never a secret. Adding scans
 * again rather than being handed one back.
 */
export function scanScreen(collectionId: string): Promise<AuthScanned> {
  return invoke<AuthScanned>("vault_scan_screen", { collectionId });
}

/** The same, for a picture somebody saved. */
export function scanFile(collectionId: string, path: string): Promise<AuthScanned> {
  return invoke<AuthScanned>("vault_scan_file", { collectionId, path });
}

/** Reads the QR codes inside the viewfinder's frame. */
export function scanRegion(collectionId: string): Promise<AuthScanned> {
  return invoke<AuthScanned>("vault_scan_region", { collectionId });
}

/** Opens the floating viewfinder. */
export function scanOpen(): Promise<void> {
  return invoke<void>("vault_scan_open");
}

/** Closes it, if it is open. */
export function scanClose(): Promise<void> {
  return invoke<void>("vault_scan_close");
}

/**
 * Lets go of the held scan.
 *
 * A scan's decoded text waits in Rust for the Add that may follow, so leaving
 * a dialog without adding has to say so — otherwise somebody's secrets sit in
 * memory until the app stops, for a decision they already made.
 */
export function scanForget(): Promise<void> {
  return invoke<void>("vault_scan_forget");
}

/** Adds what the held scan found. Resolves with how many arrived. */
export function addScanned(collectionId: string): Promise<number> {
  return invoke<number>("vault_add_scanned", { collectionId });
}
