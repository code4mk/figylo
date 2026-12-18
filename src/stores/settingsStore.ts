import { create } from "zustand";
import {
  Settings,
  loadSettings,
  saveSettings,
  getDefaultSettings,
  readStoredSettings,
  writeStoredSettings,
  SETTINGS_STORAGE_KEY,
} from "../services/settings";

interface SettingsStore {
  settings: Settings;
  updateSettings: (partial: Partial<Settings>) => void;
  resetSettings: () => void;
}

/** Set when this window's copy is newer than the file it read at launch. */
let ahead = false;

/**
 * Settings are kept twice: the file on disk, and the webview's local storage.
 *
 * The file is the settings. Storage is a cache — it answers without waiting,
 * so it is what the window opens on and what the other windows hear about a
 * change through, but WebKit clears it whenever it decides this origin has
 * gone cold and writes it on a timer no shutdown waits for. Everything that
 * changes a setting goes through here, so there is one place where both are
 * written and the two cannot drift apart.
 */
function keep(settings: Settings): void {
  ahead = true;
  saveSettings(settings);
  writeStoredSettings(settings).catch(() => {});
}

export const useSettingsStore = create<SettingsStore>((set) => ({
  settings: loadSettings(),

  updateSettings: (partial: Partial<Settings>) => {
    set((state) => {
      const newSettings = { ...state.settings, ...partial };
      keep(newSettings);
      return { settings: newSettings };
    });
  },

  resetSettings: () => {
    const defaults = getDefaultSettings();
    keep(defaults);
    set({ settings: defaults });
  },
}));

/**
 * The file, once it has been read, over whatever the cache had.
 *
 * The cache is the older copy whenever the two differ: the file is written
 * every time it is, and outlives it. The window has already painted from the
 * cache by now, which is the point of keeping one — a settings file read over
 * IPC is not something a first paint can wait for.
 */
async function hydrate() {
  const stored = await readStoredSettings().catch(() => null);
  // Somebody changed a setting while the file was being read. Theirs is the
  // newer copy and it is already written; this one is history.
  if (ahead) return;
  if (stored) {
    saveSettings(stored);
    useSettingsStore.setState({ settings: stored });
  } else {
    // No file yet: the first launch on this machine, or the first on a build
    // that keeps one. What is in the cache is what there is to keep.
    keep(useSettingsStore.getState().settings);
  }
}

/*
  Settings follow the window that changed them, into every other window.

  All the windows of one app share an origin, so they share this `localStorage`
  key — and each one writes its *whole* settings object. Left alone that is
  last-writer-wins against a stale copy: change the font in one window, change
  anything at all in another, and the font change is gone, because the second
  window wrote the settings as they were when it started.

  The `storage` event is the other side of that sharing and the fix for it. It
  fires only in the windows that did *not* write, so this re-reads and never
  writes back — no echo, and no loop, and no second write of a file the window
  that changed it has already written. What it buys beyond correctness is the
  behaviour anybody would expect of a preference: change the font size in one
  window and both windows change.
*/
if (typeof window !== "undefined") {
  void hydrate();
  window.addEventListener("storage", (event) => {
    if (event.key !== SETTINGS_STORAGE_KEY) return;
    // Another window wrote, which means it wrote the file too, which means
    // whatever this one was still reading at launch is already behind.
    ahead = true;
    useSettingsStore.setState({ settings: loadSettings() });
  });
}
