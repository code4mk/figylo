/**
 * Figy Auth's shapes, as Rust sends them.
 *
 * One per `serde` struct in `src-tauri/src/vault/model.rs`, camelCase both
 * sides. **There is no secret in any of them** — the window deals in codes,
 * and the one command that returns a secret returns a bare string.
 */

export type AuthKind = "totp" | "hotp";
export type AuthAlgorithm = "SHA1" | "SHA256" | "SHA512";

/** A company or a client, and the only container there is. */
export interface AuthCollection {
  id: string;
  name: string;
  description: string;
  /** Hex, tinting the rail row and the cards. Null is the service accent. */
  accent: string | null;
  icon: string | null;
  rank: string;
  /** Live entries in it, so the rail needs no second pass. */
  count: number;
  createdAt: number;
  updatedAt: number;
}

/** One account that issues codes, inside one collection. */
export interface AuthEntry {
  id: string;
  collectionId: string;
  issuer: string;
  label: string;
  kind: AuthKind;
  algorithm: AuthAlgorithm;
  digits: number;
  period: number;
  counter: number;
  notes: string;
  icon: string | null;
  pinned: boolean;
  rank: string;
  tags: string[];
  lastUsedAt: number | null;
  useCount: number;
  createdAt: number;
  updatedAt: number;
  /** Set while the entry is in the trash. */
  deletedAt: number | null;
}

/** What a card draws, for one entry, right now. */
export interface AuthCode {
  id: string;
  code: string;
  /** The one after it, so a card about to roll over can offer what comes
   * next without a second round trip. */
  next: string;
  /** Milliseconds since the epoch. Null for counter-based entries, which
   * expire when they are used and not before. */
  expiresAt: number | null;
}

export interface AuthSnapshot {
  collections: AuthCollection[];
  accounts: AuthEntry[];
  trash: AuthEntry[];
  selected: string;
}

/** What the rail can have selected: a collection id, or one of these views. */
export type AuthView = "all" | "pinned" | "trash";

/** One line of an import preview. Deliberately without a secret in it. */
export interface AuthImportRow {
  issuer: string;
  label: string;
  status: "new" | "here" | "elsewhere";
  /** Which collection it is already in, when that is not the chosen one. */
  collection: string;
}

export interface AuthImportPreview {
  /** Which authenticator this was read as. */
  source: string;
  /** How many records could not be read. A count, never the text. */
  unreadable: number;
  rows: AuthImportRow[];
}

export interface AuthRestored {
  added: number;
  alreadyHere: number;
  collectionsAdded: number;
}

/** One line of the vault's local log. Never a secret, never a code. */
export interface AuthEvent {
  id: number;
  /** `add`, `copy`, `reveal`, `delete`, `import`, `restore`, and so on. */
  kind: string;
  at: number;
  /** What the entry is called, or was called. Empty for vault-wide events. */
  name: string;
  detail: string;
}

/** How far this computer's clock is from a server's. */
export interface AuthDrift {
  /** Milliseconds ahead of the server. Negative is behind. */
  offsetMs: number;
  source: string;
}

/** What a QR scan found. Deliberately without a secret in it. */
export interface AuthScanned {
  rows: AuthImportRow[];
  /** How many are new, which is how many adding would add. */
  newCount: number;
  /** `screen`, or the picture's file name. */
  source: string;
}
