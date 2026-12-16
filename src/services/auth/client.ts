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
