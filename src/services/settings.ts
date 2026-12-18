import { invoke } from "@tauri-apps/api/core";
import { platform } from "./platform";
import { DEFAULT_BACKGROUNDS, type BackgroundPick } from "./background";

export type SheerLevel = "light" | "medium" | "heavy";

/**
 * How solid the terminal stays at each level.
 *
 * Named levels rather than a number anybody can type: below about half, text
 * over a photograph stops being readable whatever the photograph is, and a
 * field that offers that is a field that will be set to it once.
 */
export const SHEER_OPACITY: Record<SheerLevel, number> = {
  light: 0.9,
  medium: 0.78,
  heavy: 0.62,
};

export interface Settings {
  theme: string;
  fontFamily: string;
  fontSize: number;
  lineHeight: number;
  letterSpacing: number;
  cursorStyle: "block" | "underline" | "bar";
  cursorBlink: boolean;
  scrollback: number;
  shell: string | null;
  showSuggestionPopup: boolean;
  showSystemStats: boolean;
  /**
   * Whether the terminal, while it is the primary, lets the wallpaper through.
   *
   * Only then. A window floating over something being used is opaque, because
   * what is behind it is work and not a picture; the primary fills the window
   * and has nothing but the wallpaper behind it.
   */
  terminalTransparent: boolean;
  /** How much shows through when it does. */
  terminalSheer: SheerLevel;
  autoCheckUpdates: boolean;
  updateChannel: "stable" | "prerelease";
  /** Epoch millis of the last successful check, or null if never checked. */
  lastUpdateCheck: number | null;
  /** Version the user dismissed, so the same update doesn't nag every launch. */
  dismissedVersion: string | null;
  /**
   * Where the chosen wallpaper used to be kept, emptied into the list on disk
   * at the first launch after it moved. See `stores/wallpaperStore`.
   */
  background: string | null;
  /** Where the wallpapers somebody added used to be kept. Same move. */
  backgrounds: BackgroundPick[];
}

/**
 * The monospace stack, per platform.
 *
 * Menlo and Monaco ship with macOS and exist nowhere else, so the old default
 * fell all the way through to Courier New on Windows and Linux — a thin,
 * loosely spaced face that is a poor thing to read a terminal in. Each platform
 * now leads with the font its own terminal uses.
 */
const MAC_FONT = "Menlo, Monaco, 'Courier New', monospace";
const WINDOWS_FONT = "'Cascadia Mono', Consolas, 'Courier New', monospace";
const LINUX_FONT = "'DejaVu Sans Mono', 'Liberation Mono', 'Ubuntu Mono', monospace";

const PLATFORM_FONT =
  platform === "windows" ? WINDOWS_FONT : platform === "linux" ? LINUX_FONT : MAC_FONT;

const DEFAULT_SETTINGS: Settings = {
  theme: "dark",
  fontFamily: PLATFORM_FONT,
  fontSize: 14,
  lineHeight: 1.2,
  letterSpacing: 0,
  cursorStyle: "bar",
  cursorBlink: true,
  scrollback: 10000,
  shell: null,
  showSuggestionPopup: true,
  showSystemStats: false,
  terminalTransparent: false,
  terminalSheer: "medium",
  autoCheckUpdates: true,
  updateChannel: "stable",
  lastUpdateCheck: null,
  dismissedVersion: null,
  background: null,
  backgrounds: [],
};

/**
 * Exported so the store can tell which `storage` event is about these.
 *
 * Windows of one app share an origin and so share this; see the listener in
 * `settingsStore` for what that means and why it is the behaviour you want.
 */
export const SETTINGS_STORAGE_KEY = "figy-term-settings";
const STORAGE_KEY = SETTINGS_STORAGE_KEY;

/**
 * Settings as they were written, brought up to date with what they are now.
 *
 * Every copy goes through here — the file on disk and the one in storage,
 * which can be of different ages and either of which can have been written by
 * a version that spelled things differently.
 */
function normalize(parsed: Record<string, unknown>): Settings {
  const merged: Settings = { ...DEFAULT_SETTINGS, ...parsed };
  // Migrate: if letterSpacing was never explicitly set (missing or 0),
  // apply the improved default for proper font rendering
  if (!("letterSpacing" in parsed)) {
    merged.letterSpacing = DEFAULT_SETTINGS.letterSpacing;
  }
  // Migrate: settings saved before the font default became platform-aware
  // carry the macOS stack. Only a value the user never chose is replaced.
  if (parsed.fontFamily === MAC_FONT) {
    merged.fontFamily = PLATFORM_FONT;
  }
  // Migrate: the wallpaper was an address, back when there was one of
  // them. It names an entry now, so the address becomes an entry — a
  // picture somebody chose is not worth losing to a change of shape.
  const address = parsed.background ?? parsed.backgroundImage;
  if (typeof address === "string" && address.startsWith("http")) {
    const shipped = DEFAULT_BACKGROUNDS.find((pick) => pick.url === address);
    const pick = shipped ?? { id: "wallpaper", label: "Wallpaper", url: address };
    if (!shipped) {
      merged.backgrounds = [
        pick,
        ...merged.backgrounds.filter((entry: BackgroundPick) => entry.id !== pick.id),
      ];
    }
    merged.background = pick.id;
  }
  return merged;
}

/**
 * The copy in the webview's storage.
 *
 * Read without waiting, which is why it is still here and why it is what the
 * first paint uses. It is a cache and not the settings themselves: WebKit
 * clears this storage when it decides the origin has gone cold, and flushes
 * its writes on a timer that a shutdown does not wait for. The file is the
 * one that lasts.
 */
export function loadSettings(): Settings {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored) return normalize(JSON.parse(stored));
  } catch {
    // Fall through to default
  }
  return DEFAULT_SETTINGS;
}

export function saveSettings(settings: Settings): void {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
}

/** The settings on disk, or null on a machine that has none yet. */
export async function readStoredSettings(): Promise<Settings | null> {
  const stored = await invoke<Record<string, unknown> | null>("read_settings");
  return stored ? normalize(stored) : null;
}

export async function writeStoredSettings(settings: Settings): Promise<void> {
  await invoke("write_settings", { settings });
}

export function getDefaultSettings(): Settings {
  return { ...DEFAULT_SETTINGS };
}
