/**
 * The picture or video behind the welcome screen.
 *
 * Kept rather than linked. A wallpaper fetched at every launch is a window
 * that opens plain on a slow connection and plainer on none at all, so it is
 * downloaded once — by the backend, which has the network without having to
 * carry the bytes through the IPC boundary — and read from disk afterwards.
 * What `settings` hold is only the address it came from: enough to say which
 * one is in use, and to fetch it again where the file never reached.
 */

import { convertFileSrc, invoke } from "@tauri-apps/api/core";

export interface BackgroundPick {
  label: string;
  url: string;
}

/** The pictures Figylo offers, from the Omarchy themes they were drawn for. */
export const DEFAULT_BACKGROUNDS: BackgroundPick[] = [
  {
    label: "Jade Crane",
    url: "https://raw.githubusercontent.com/rafalyovson/omarchy-jade-crane-dark-theme/main/backgrounds/01-jade-crane-dark.webp",
  },
  {
    label: "Fuchslicht Küste",
    url: "https://raw.githubusercontent.com/fuchsblau/omarchy-fuchsblau-theme/master/backgrounds/0-fuchslicht-kueste.jpg",
  },
  {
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
 * `version` is the file's own, so a wallpaper replaced by another of the same
 * format — which keeps the path, there being one — is not answered out of the
 * webview's cache.
 */
function served(stored: StoredBackground): Background {
  return { src: `${convertFileSrc(stored.path)}?v=${stored.version}`, kind: stored.kind };
}

/**
 * Downloads what is at `address` and keeps it.
 *
 * Throws with a sentence worth showing. The backend decides what it will
 * accept — it is the one that sees the `content-type` — and says why in words,
 * because this is a box somebody typed an address into.
 */
export async function saveBackground(address: string): Promise<Background> {
  return served(
    await invoke<StoredBackground>("save_background", { url: rawFileUrl(address) })
  );
}

/**
 * What is stored, downloading it again if the file is not there.
 *
 * Settings travel between windows and machines; the file does not. The address
 * is what makes that recoverable — but it is the setting that decides whether
 * there is a wallpaper at all, so a caller with nothing set asks for nothing.
 */
export async function loadBackground(address: string): Promise<Background | null> {
  const stored = await invoke<StoredBackground | null>("read_background");
  if (stored) return served(stored);
  try {
    return await saveBackground(address);
  } catch {
    return null;
  }
}

export async function clearBackground(): Promise<void> {
  await invoke("clear_background");
}
