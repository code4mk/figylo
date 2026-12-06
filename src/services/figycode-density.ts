/**
 * How much air the transcript is drawn with.
 *
 * Two people read this window very differently. One has it full-screen on
 * a 27" display and wants the conversation to breathe; the other has it
 * as a 320px column beside an editor, where the gaps between blocks are
 * the reason the answer is off screen. The rows are the same rows — what
 * differs is the rhythm — so this is one class on the transcript and a
 * block of CSS, not a second set of components.
 *
 * Kept here rather than in the backend's settings file, which is the
 * agent's configuration: models, keys, what it is allowed to do. This is
 * a preference about a pane, and it belongs where the project list is —
 * in the window's own storage, where losing it costs nothing.
 */

export type Density = "cosy" | "compact";

export const DENSITY_KEY = "figycode-density";

/**
 * What a stored value means, with everything unrecognised meaning the
 * default.
 *
 * Pure, and separate from the storage, so it can be tested without a
 * browser: the interesting half of a preference is what it does with a
 * value it has never seen, and that is this function.
 */
export function parseDensity(raw: string | null | undefined): Density {
  return raw === "compact" ? "compact" : "cosy";
}

/** The other one. A toggle has somewhere to go. */
export function otherDensity(density: Density): Density {
  return density === "compact" ? "cosy" : "compact";
}

export function loadDensity(): Density {
  try {
    return parseDensity(localStorage.getItem(DENSITY_KEY));
  } catch {
    // Private mode, a blocked origin: a preference is not the work.
    return "cosy";
  }
}

/**
 * Everything currently drawing a transcript.
 *
 * The window and the editor's panel are two React trees in one Tauri
 * window, so the `storage` event that keeps real windows in step never
 * fires between them: toggle in the window and the panel beside it
 * would keep the old spacing until it was next opened. This is the
 * missing half of that event, for the surfaces that share an origin
 * *and* a page.
 */
const watchers = new Set<(density: Density) => void>();

export function subscribeDensity(fn: (density: Density) => void): () => void {
  watchers.add(fn);
  return () => {
    watchers.delete(fn);
  };
}

export function saveDensity(density: Density): void {
  try {
    localStorage.setItem(DENSITY_KEY, density);
  } catch {
    // As above. The pane is still drawn, at whatever it is set to now.
  }
  for (const fn of watchers) fn(density);
}
