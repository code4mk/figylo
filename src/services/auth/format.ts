/**
 * How an entry reads: its code, its name, when it was last used, and what a
 * search matches.
 *
 * Pure, and tested under Node. The window is a list of these decisions and
 * nothing else.
 */

import type { AuthCollection, AuthEntry } from "../../types/auth";

/**
 * `123 456`, because a six-digit run is read in two glances and typed in two.
 *
 * Six and eight split in half; seven splits 4+3 rather than leaving a single
 * digit stranded. Anything else is left alone — a format nobody uses is not
 * worth a rule that might be wrong.
 */
export function groupCode(code: string): string {
  if (code.length === 6 || code.length === 8) {
    const half = code.length / 2;
    return `${code.slice(0, half)} ${code.slice(half)}`;
  }
  if (code.length === 7) return `${code.slice(0, 4)} ${code.slice(4)}`;
  return code;
}

/** What the card's heading says. */
export function title(entry: AuthEntry): string {
  return entry.issuer || entry.label || "Untitled";
}

/** The line under it — empty when the title already said everything. */
export function subtitle(entry: AuthEntry): string {
  if (!entry.issuer) return "";
  return entry.label;
}

/**
 * "4 minutes ago", for the line nobody reads until they need it.
 *
 * Coarse on purpose: this answers "was that me, just now?" and never needs to
 * be more exact than the question.
 */
export function lastUsed(at: number | null, now: number): string {
  if (!at) return "Never used";
  const seconds = Math.max(0, Math.round((now - at) / 1000));
  if (seconds < 45) return "Just now";

  const minutes = Math.round(seconds / 60);
  if (minutes < 60) return `${minutes} minute${minutes === 1 ? "" : "s"} ago`;

  const hours = Math.round(minutes / 60);
  if (hours < 24) return `${hours} hour${hours === 1 ? "" : "s"} ago`;

  const days = Math.round(hours / 24);
  if (days < 30) return `${days} day${days === 1 ? "" : "s"} ago`;

  return new Date(at).toLocaleDateString();
}

/**
 * Whether an entry answers to what was typed.
 *
 * Every word has to match somewhere, in any order and in any field — so
 * "acme aws" finds the AWS entry under Acme however the two are spelled
 * across issuer, label and tags. Case is ignored; nobody searches in caps.
 */
export function matches(entry: AuthEntry, query: string): boolean {
  const words = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (words.length === 0) return true;

  const haystack = [entry.issuer, entry.label, entry.notes, ...entry.tags]
    .join(" ")
    .toLowerCase();
  return words.every((word) => haystack.includes(word));
}

/**
 * What the grid shows, in the order it shows it.
 *
 * Searching looks across **every** collection, not the selected one. A code
 * you need is a code you need, and remembering which client it was filed
 * under is precisely the work this window should not make somebody do. The
 * card says where an out-of-collection match lives.
 *
 * Pinned first, then by rank, which is where dragging put them.
 */
export function visible(
  entries: AuthEntry[],
  view: string,
  query: string
): AuthEntry[] {
  const searching = query.trim().length > 0;

  const scope = entries.filter((entry) => {
    if (view === "trash") return entry.deletedAt !== null;
    if (entry.deletedAt !== null) return false;
    if (searching || view === "all") return true;
    if (view === "pinned") return entry.pinned;
    return entry.collectionId === view;
  });

  return scope
    .filter((entry) => matches(entry, query))
    .sort((a, b) => {
      if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
      return a.rank < b.rank ? -1 : a.rank > b.rank ? 1 : 0;
    });
}

/** The name of the client an entry belongs to, for a search result's chip. */
export function collectionName(
  collections: AuthCollection[],
  id: string
): string {
  return collections.find((collection) => collection.id === id)?.name ?? "";
}
