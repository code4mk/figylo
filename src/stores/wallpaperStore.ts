import { create } from "zustand";
import { emit, listen } from "@tauri-apps/api/event";
import { type BackgroundPick, readLibrary, writeLibrary } from "../services/background";
import { useSettingsStore } from "./settingsStore";

/**
 * The welcome screen's wallpapers: the list, and which one is up.
 *
 * Not in `settingsStore`, where these used to be. Settings live in the
 * webview's local storage, which the system clears whenever it decides the
 * origin has gone cold — a font size coming back as the default is a shrug,
 * and a list of wallpapers somebody went and found coming back empty is not.
 * This one is a file on disk, written through on every change.
 */
interface WallpaperStore {
  selected: string | null;
  added: BackgroundPick[];
  /**
   * False until the file has been read.
   *
   * It matters: an empty list before the file is read and an empty list after
   * it look the same, and one of them is grounds for deleting every wallpaper
   * file on the shelf.
   */
  ready: boolean;
  change: (partial: { selected?: string | null; added?: BackgroundPick[] }) => void;
}

/** Windows of one app share the file; this is how the others hear about it. */
const CHANGED = "wallpapers-changed";

export const useWallpaperStore = create<WallpaperStore>((set, get) => ({
  selected: null,
  added: [],
  ready: false,

  change: (partial) => {
    set(partial);
    const { selected, added } = get();
    writeLibrary({ selected, added })
      .then(() => emit(CHANGED))
      .catch(() => {});
  },
}));

async function hydrate() {
  let library = await readLibrary().catch(() => ({ selected: null, added: [] }));

  /*
    The wallpapers of anybody who had some before the list moved out of
    settings. Taken only when the file has nothing of its own, so this is the
    one launch that does it, and the settings copy is left alone until the file
    is safely written — a move that drops the list on the way is worse than one
    that never happened.
  */
  const { settings, updateSettings } = useSettingsStore.getState();
  const legacy = settings.backgrounds.length > 0 || settings.background !== null;
  if (legacy && !library.added.length && !library.selected) {
    const moved = { selected: settings.background, added: settings.backgrounds };
    try {
      await writeLibrary(moved);
      library = moved;
    } catch {
      // Still settings, then, and still there to try again next launch.
    }
  }
  if (legacy && (library.added.length > 0 || library.selected !== null)) {
    updateSettings({ background: null, backgrounds: [] });
  }

  useWallpaperStore.setState({ ...library, ready: true });
}

if (typeof window !== "undefined") {
  void hydrate();
  void listen(CHANGED, async () => {
    const library = await readLibrary().catch(() => null);
    if (library) useWallpaperStore.setState(library);
  });
}
