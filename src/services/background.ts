/**
 * The picture behind the welcome screen.
 *
 * Stored rather than linked. A wallpaper fetched at every launch is a window
 * that opens grey on a slow connection and plain on none at all, so the bytes
 * are downloaded once and kept by the backend. What `settings` holds is only
 * the address they came from — enough to say which picture is in use, and to
 * fetch it again on a machine whose copy of the file is not there.
 */

import { invoke } from "@tauri-apps/api/core";
import { imageMimeFor } from "./editor-image";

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

/**
 * Past what a wallpaper ever needs to be.
 *
 * It is held in memory as base64 for as long as the window is open — a third
 * larger again than the file — so the cap is about the window's footprint, not
 * about the disk.
 */
const MAX_BYTES = 12 * 1024 * 1024;

/** Extension per `content-type`, for the formats every webview here draws. */
const EXTENSION_BY_MIME: Record<string, string> = {
  "image/png": "png",
  "image/jpeg": "jpg",
  "image/webp": "webp",
  "image/avif": "avif",
  "image/gif": "gif",
  "image/bmp": "bmp",
};

interface StoredBackground {
  file: string;
  data: string;
}

/**
 * The file behind a GitHub page.
 *
 * `github.com/<owner>/<repo>/blob/<ref>/<path>` is what the address bar holds
 * while you are looking at a picture on GitHub, and so what gets pasted — and
 * it answers with a page of HTML rather than the picture.
 */
export function rawImageUrl(address: string): string {
  const trimmed = address.trim();
  const match = trimmed.match(/^https:\/\/github\.com\/([^/\s]+)\/([^/\s]+)\/blob\/(\S+)$/);
  if (!match) return trimmed;
  const [, owner, repo, path] = match;
  return `https://raw.githubusercontent.com/${owner}/${repo}/${path}`;
}

async function stored(): Promise<string | null> {
  const image = await invoke<StoredBackground | null>("read_background_image");
  if (!image) return null;
  const mime = imageMimeFor(image.file);
  return mime ? `data:${mime};base64,${image.data}` : null;
}

/**
 * Downloads the picture at `address`, keeps it, and gives it back as a `src`.
 *
 * Every failure carries a sentence worth showing: this is a box somebody typed
 * an address into, and "that didn't work" is not an answer to what is wrong
 * with what they typed.
 */
export async function saveBackground(address: string): Promise<string | null> {
  const url = rawImageUrl(address);

  let response: Response;
  try {
    response = await fetch(url);
  } catch {
    throw new Error("That address could not be reached.");
  }
  if (!response.ok) throw new Error(`That address answered ${response.status}.`);

  const mime = (response.headers.get("content-type") ?? "").split(";")[0].trim().toLowerCase();
  const extension = EXTENSION_BY_MIME[mime];
  if (!extension) {
    throw new Error(
      mime
        ? `${mime} is not a picture Figylo can draw.`
        : "That address did not answer with a picture."
    );
  }

  const bytes = new Uint8Array(await response.arrayBuffer());
  if (bytes.byteLength > MAX_BYTES) {
    throw new Error(
      `That picture is ${Math.round(bytes.byteLength / 1_048_576)} MB — the limit is ${
        MAX_BYTES / 1_048_576
      } MB.`
    );
  }

  await invoke("save_background_image", { extension, data: Array.from(bytes) });
  return stored();
}

/**
 * The stored picture, downloading it again if the file is not there.
 *
 * Settings travel between windows and machines; the file does not. The address
 * is what makes that recoverable — but it is the setting that decides whether
 * there is a wallpaper at all, so a caller with nothing set asks for nothing.
 */
export async function loadBackground(address: string): Promise<string | null> {
  const image = await stored();
  if (image) return image;
  try {
    return await saveBackground(address);
  } catch {
    return null;
  }
}

export async function clearBackground(): Promise<void> {
  await invoke("clear_background_image");
}
