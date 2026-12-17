import { platform } from "./platform";
import { DEFAULT_BACKGROUNDS, type BackgroundPick } from "./background";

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
  autoCheckUpdates: boolean;
  updateChannel: "stable" | "prerelease";
  /** Epoch millis of the last successful check, or null if never checked. */
  lastUpdateCheck: number | null;
  /** Version the user dismissed, so the same update doesn't nag every launch. */
  dismissedVersion: string | null;
  /**
   * The wallpaper the welcome screen is showing, by id, or null for none.
   *
   * An id and not an address: the file is on disk under it, and the entry it
   * names is either one of Figylo's or one of `backgrounds`.
   */
  background: string | null;
  /**
   * The wallpapers somebody added: a name and an address each.
   *
   * The files are the backend's business. This is the list — what is in it,
   * what the things in it are called — which is why it travels with the rest
   * of the settings and the megabytes do not.
   */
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

export function loadSettings(): Settings {
  try {
    const stored = localStorage.getItem(STORAGE_KEY);
    if (stored) {
      const parsed = JSON.parse(stored);
      const merged = { ...DEFAULT_SETTINGS, ...parsed };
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
  } catch {
    // Fall through to default
  }
  return DEFAULT_SETTINGS;
}

export function saveSettings(settings: Settings): void {
  localStorage.setItem(STORAGE_KEY, JSON.stringify(settings));
}

export function getDefaultSettings(): Settings {
  return { ...DEFAULT_SETTINGS };
}
