/**
 * The wallpapers the welcome screen can be given.
 *
 * A list rather than a slot: a wallpaper somebody found is worth keeping even
 * while another one is up, and swapping between them should not mean pasting
 * an address again. The list is a name and an address each, and it lives on
 * disk beside the files — not with the settings, which live in storage the
 * system clears. The files are kept under the entry's id, downloaded once by
 * the backend and read from there afterwards.
 *
 * Nothing here knows about the three that ship with Figylo beyond listing
 * them: a default is an entry like any other, and picking one downloads it
 * the same way.
 */

import { convertFileSrc, invoke } from "@tauri-apps/api/core";

export interface BackgroundPick {
  /** Stable, and the name of its file on disk. Letters, digits, `-` and `_`. */
  id: string;
  label: string;
  url: string;
}

/** The pictures Figylo offers, from the Omarchy themes they were drawn for. */
export const DEFAULT_BACKGROUNDS: BackgroundPick[] = [
  {
    id: "jade-crane",
    label: "Jade Crane",
    url: "https://raw.githubusercontent.com/rafalyovson/omarchy-jade-crane-dark-theme/main/backgrounds/01-jade-crane-dark.webp",
  },
  {
    id: "fuchslicht-kueste",
    label: "Fuchslicht Küste",
    url: "https://raw.githubusercontent.com/fuchsblau/omarchy-fuchsblau-theme/master/backgrounds/0-fuchslicht-kueste.jpg",
  },
  {
    id: "hero",
    label: "Hero",
    url: "https://raw.githubusercontent.com/justinhhorner/omarchy-hero-theme/master/hero.webp",
  },
];

export interface Background {
  /** What an element can be pointed at: an asset URL, not a path. */
  src: string;
  kind: "image" | "video";
}

interface StoredBackground {
  path: string;
  kind: "image" | "video";
  version: number;
}

/**
 * The file behind a GitHub page.
 *
 * `github.com/<owner>/<repo>/blob/<ref>/<path>` is what the address bar holds
 * while you are looking at a file on GitHub, and so what gets pasted — and it
 * answers with a page of HTML rather than the file.
 */
export function rawFileUrl(address: string): string {
  const trimmed = address.trim();
  const match = trimmed.match(/^https:\/\/github\.com\/([^/\s]+)\/([^/\s]+)\/blob\/(\S+)$/);
  if (!match) return trimmed;
  const [, owner, repo, path] = match;
  return `https://raw.githubusercontent.com/${owner}/${repo}/${path}`;
}

/**
 * A name for a wallpaper nobody named, from the file at the end of the address.
 *
 * `0-fuchslicht-kueste.jpg` becomes "Fuchslicht kueste" — the leading number
 * is how these files are ordered in the themes they come from and says nothing
 * about the picture. Empty when the address ends in nothing worth reading, and
 * the caller falls back to the address itself.
 */
export function labelFromUrl(address: string): string {
  const file = rawFileUrl(address).split(/[?#]/)[0].split("/").pop() ?? "";
  const words = file
    .replace(/\.[a-z0-9]+$/i, "")
    .replace(/^[\d]+[-_]/, "")
    .replace(/[-_]+/g, " ")
    .trim();
  return words ? words.charAt(0).toUpperCase() + words.slice(1) : "";
}

/** An id for a wallpaper being added: unique, and a legal file name. */
export function newBackgroundId(): string {
  return `w-${Date.now().toString(36)}-${Math.floor(Math.random() * 1296).toString(36)}`;
}

/** The entry an id names, from the ones that ship and the ones that were added. */
export function findBackground(
  id: string | null,
  added: BackgroundPick[]
): BackgroundPick | null {
  if (!id) return null;
  return (
    DEFAULT_BACKGROUNDS.find((pick) => pick.id === id) ??
    added.find((pick) => pick.id === id) ??
    null
  );
}

/**
 * `version` is the file's own, so a wallpaper re-fetched at the same address —
 * which keeps the path it had — is not answered out of the webview's cache.
 */
function served(stored: StoredBackground): Background {
  return { src: `${convertFileSrc(stored.path)}?v=${stored.version}`, kind: stored.kind };
}

/**
 * Downloads what `pick` points at and keeps it.
 *
 * Throws with a sentence worth showing. The backend decides what it will
 * accept — it is the one that sees the `content-type` — and says why in words,
 * because this is a box somebody typed an address into.
 */
export async function saveBackground(pick: BackgroundPick): Promise<Background> {
  return served(
    await invoke<StoredBackground>("save_background", {
      id: pick.id,
      url: rawFileUrl(pick.url),
    })
  );
}

/**
 * The stored file for `pick`, downloading it if it is not there.
 *
 * Which is every first use of one of the three that ship, and every entry on a
 * machine the files never reached: settings travel between windows and between
 * computers, and the files do not.
 */
export async function loadBackground(pick: BackgroundPick): Promise<Background | null> {
  const stored = await invoke<StoredBackground | null>("read_background", { id: pick.id });
  if (stored) return served(stored);
  try {
    return await saveBackground(pick);
  } catch {
    return null;
  }
}

export async function removeBackground(id: string): Promise<void> {
  await invoke("remove_background", { id });
}

/** Throws away the files of wallpapers that are no longer on the list. */
export async function pruneBackgrounds(keep: string[]): Promise<void> {
  await invoke("prune_backgrounds", { keep });
}

/** The list as it is on disk: what was added, and which id is in use. */
export interface Library {
  selected: string | null;
  added: BackgroundPick[];
}

export async function readLibrary(): Promise<Library> {
  return await invoke<Library>("read_library");
}

export async function writeLibrary(library: Library): Promise<void> {
  await invoke("write_library", { library });
}
