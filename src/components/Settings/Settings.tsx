import { Fragment, useEffect, useRef, useState, useMemo } from "react";
import { Dialog, Transition } from "@headlessui/react";
import { APP_DIALOG_Z } from "../../services/overlay-stack";
/*
  The settings kit the editor's and the harness's screens are built from.

  Imported across windows deliberately: these three were three designs for
  one job, and the way a settings row looks is not a fact about which window
  opened it. The kit lives with the harness because that is where it was
  written, not because it belongs to it.
*/
import {
  Field,
  NumberField,
  PageHead,
  Row,
  SectionHead,
  Select,
  SettingsRail,
  Toggle,
  type SettingsEntry,
  type SettingsPage,
} from "../FigyCode/FigyFields";
import {
  X,
  Palette,
  Check,
  Eye,
  Keyboard,
  Terminal as TerminalIcon,
  Command,
  SplitSquareHorizontal,
  Package,
  Download,
  Trash2,
  RefreshCw,
  Search,
  Loader2,
  ArrowUpCircle,
  ExternalLink,
  Image as ImageIcon,
  Pencil,
} from "lucide-react";
import { open as openExternal } from "@tauri-apps/plugin-shell";
import { invoke } from "@tauri-apps/api/core";
import { useSettingsStore } from "../../stores/settingsStore";
import { useThemeStore } from "../../stores/themeStore";
import { Settings as SettingsType } from "../../services/settings";
import {
  fetchRegistry,
  installSpec,
  removeSpec,
  listInstalledSpecs,
  type RemoteSpecEntry,
  type InstalledSpec,
} from "../../services/spec-store";
import { specRegistry } from "../../services/figy-spec-registry";
import {
  isMac,
  EMBEDDED_BROWSER_SUPPORTED,
  OH_MY_ZSH_SUPPORTED,
} from "../../services/platform";
import { MOD, SHORTCUTS, keys } from "../../services/shortcuts";
import {
  DEFAULT_BACKGROUNDS,
  findBackground,
  labelFromUrl,
  loadBackground,
  newBackgroundId,
  pruneBackgrounds,
  removeBackground,
  saveBackground,
  type Background,
  type BackgroundPick,
} from "../../services/background";
import { useWallpaperStore } from "../../stores/wallpaperStore";
import {
  checkForUpdates,
  getCurrentVersion,
  formatCheckedAt,
  RELEASES_URL,
  type UpdateInfo,
} from "../../services/updater";

interface SettingsProps {
  isOpen: boolean;
  onClose: () => void;
  activeSessionId?: string | null;
  /**
   * Whose settings these are.
   *
   * "Settings" was one word answering two questions. The native Menu's is
   * about the whole of Figylo — the theme, updates, shortcuts, which service
   * is primary. The terminal's button is about the terminal — its font, its
   * cursor, its shell, its prompt. Opening the same six tabs from both and
   * only landing on a different one meant either could reach the other's, so
   * the terminal's settings offered to change the app's update channel and
   * the app's offered a picture of a terminal that might not be running.
   *
   * The scope decides which tabs exist, not which one is selected.
   */
  scope?: SettingsScope;
}

export type SettingsScope = "app" | "terminal";

/**
 * Which tabs each scope has, in order. The first is where it opens.
 *
 * Specs is with the terminal. A command spec is the autocomplete that appears
 * as you type at the prompt — it is only ever seen in the terminal and only
 * ever affects the terminal, and the fact that the library behind it is
 * downloaded once and shared is a detail of how it is stored, not of what it
 * is for.
 */
const SCOPE_TABS: Record<SettingsScope, SettingsTab[]> = {
  app: ["general", "background", "shortcuts", "updates"],
  terminal: ["terminal", "theme", "specs"],
};

interface ShellCommandOutput {
  stdout: string;
  stderr: string;
  status: number;
}

export type SettingsTab =
  | "general"
  | "background"
  | "terminal"
  | "theme"
  | "shortcuts"
  | "specs"
  | "updates";

/**
 * The pages, as the rail draws them.
 *
 * The same shape the editor's and the harness's settings use, because this
 * was the third design for one job: a 176px column of chips with no headings
 * and no search, where those two have a rail that groups its pages and finds
 * a setting by a word somebody half-remembers. Which pages a scope shows is
 * still `SCOPE_TABS`; this says what each one looks like.
 */
const PAGES: Record<SettingsTab, SettingsPage<SettingsTab>> = {
  general: {
    id: "general",
    group: "Figylo",
    label: "General",
    icon: Eye,
    blurb: "How the app looks, everywhere.",
  },
  background: {
    id: "background",
    group: "Figylo",
    label: "Background",
    icon: ImageIcon,
    blurb: "The picture or video behind the welcome screen.",
  },
  shortcuts: {
    id: "shortcuts",
    group: "Figylo",
    label: "Shortcuts",
    icon: Keyboard,
    blurb: "Every key the app and the shell answer to.",
  },
  updates: {
    id: "updates",
    group: "Figylo",
    label: "Updates",
    icon: ArrowUpCircle,
    blurb: "Which versions you are offered, and when you are told.",
  },
  terminal: {
    id: "terminal",
    group: "Terminal",
    label: "Terminal",
    icon: TerminalIcon,
    blurb: "The font, the cursor, and what the terminal shows while you type.",
  },
  theme: {
    id: "theme",
    /* "Prompt" named the thing it changes and not the thing it is: what
       this page picks is an Oh My Zsh theme, which is what the file is
       called, what the docs call it, and what somebody arrives here
       looking for. The prompt is what comes out the other end. */
    label: "Zsh Theme",
    group: "Terminal",
    icon: Palette,
    blurb: "The Oh My Zsh theme your shell draws its prompt with.",
  },
  specs: {
    id: "specs",
    group: "Autocomplete",
    label: "Specs",
    icon: Package,
    blurb: "The command definitions behind the suggestions at the prompt.",
  },
};

/**
 * What the rail's search can find.
 *
 * An index rather than a copy of the screen: half of what anybody types is a
 * word these pages do not contain. Nobody searches for "scrollback" when what
 * they want is *history*, and "prompt" is where somebody looks for the thing
 * this app calls a shell theme.
 */
const INDEX: SettingsEntry<SettingsTab>[] = [
  {
    tab: "general",
    label: "Appearance",
    anchor: "general.theme",
    words: "dark light mode theme colour color appearance night day",
  },
  {
    tab: "background",
    label: "Background picture",
    anchor: "background.image",
    words:
      "background wallpaper picture image video photo welcome screen home url address jade crane hero",
  },
  {
    tab: "terminal",
    label: "Font",
    anchor: "terminal.font",
    words:
      "font family typeface monospace ligatures size px line height leading letter spacing tracking",
  },
  {
    tab: "terminal",
    label: "Scrollback",
    anchor: "terminal.scrollback",
    words: "scrollback history lines buffer how far back memory",
  },
  {
    tab: "terminal",
    label: "Cursor",
    anchor: "terminal.cursor",
    words: "cursor block underline bar beam caret blink flashing",
  },
  {
    tab: "terminal",
    label: "Transparency",
    anchor: "terminal.transparency",
    words:
      "transparent transparency translucent see through opacity opaque glass blur wallpaper background picture behind primary",
  },
  {
    tab: "terminal",
    label: "While you type",
    anchor: "terminal.typing",
    words:
      "suggestion popup autocomplete completion ghost text system stats cpu memory status bar",
  },
  {
    tab: "theme",
    label: "Zsh theme",
    anchor: "theme.prompt",
    words:
      "oh my zsh theme prompt powerlevel10k p10k spaceship agnoster robbyrussell custom zsh-theme",
  },
  {
    tab: "shortcuts",
    label: "Keyboard shortcuts",
    anchor: "shortcuts.all",
    words: "keyboard shortcut key binding hotkey chord tab pane split copy paste find",
  },
  {
    tab: "specs",
    label: "Command specs",
    anchor: "specs.all",
    words: "spec autocomplete completion registry install remove built-in library git docker npm",
  },
  {
    tab: "updates",
    label: "Version",
    anchor: "updates.version",
    words: "version update check now release latest build",
  },
  {
    tab: "updates",
    label: "Channel",
    anchor: "updates.channel",
    words: "update channel stable prerelease beta automatic background daily",
  },
];

export function Settings({
  isOpen,
  onClose,
  activeSessionId,
  scope = "app",
}: SettingsProps) {
  const { settings, updateSettings, resetSettings } = useSettingsStore();
  const { theme, setTheme } = useThemeStore();
  const [activeTab, setActiveTab] = useState<SettingsTab>(SCOPE_TABS[scope][0]);

  /** What is typed in the rail's search box. */
  const [query, setQuery] = useState("");
  /** The anchor a search result asked for, until it has been shown. */
  const [flash, setFlash] = useState<string | null>(null);
  const searchRef = useRef<HTMLInputElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);

  /*
    Each opening starts at the front of its own scope.

    Not only the first: the dialog is mounted for the life of the window and
    merely hidden, so without this the second open would land on whatever tab
    was last clicked — and once the two scopes have different tabs, that tab
    may not even be in the list being drawn.
  */
  useEffect(() => {
    if (isOpen) setActiveTab(SCOPE_TABS[scope][0]);
  }, [isOpen, scope]);

  const [zshTheme, setZshTheme] = useState<string>("");
  const [availableThemes, setAvailableThemes] = useState<string[]>([]);
  const [customThemes, setCustomThemes] = useState<string[]>([]);
  const [loadingThemes, setLoadingThemes] = useState(false);
  const [customThemePath, setCustomThemePath] = useState<string>("");
  const [customThemeError, setCustomThemeError] = useState<string>("");
  const [isCustomTheme, setIsCustomTheme] = useState(false);

  useEffect(() => {
    if (!isOpen || !OH_MY_ZSH_SUPPORTED) return;
    loadOhMyZshThemes();
  }, [isOpen]);

  async function getHomeDir(): Promise<string> {
    try {
      const result = await invoke<ShellCommandOutput>("execute_shell_command", {
        command: "sh",
        args: ["-c", "echo $HOME"],
        cwd: null,
      });
      if (result.status === 0 && result.stdout.trim()) return result.stdout.trim();
    } catch {}
    return "/tmp";
  }

  async function loadOhMyZshThemes() {
    setLoadingThemes(true);
    try {
      const home = await getHomeDir();

      const [activeResult, listResult, customListResult, customSourceResult] = await Promise.all([
        invoke<ShellCommandOutput>("execute_shell_command", {
          command: "grep",
          args: ["-E", "^ZSH_THEME=", `${home}/.zshrc`],
          cwd: null,
        }),
        invoke<ShellCommandOutput>("execute_shell_command", {
          command: "ls",
          args: [`${home}/.oh-my-zsh/themes`],
          cwd: null,
        }),
        invoke<ShellCommandOutput>("execute_shell_command", {
          command: "sh",
          args: ["-c", `ls ${home}/.oh-my-zsh/custom/themes/ 2>/dev/null`],
          cwd: null,
        }),
        invoke<ShellCommandOutput>("execute_shell_command", {
          command: "grep",
          args: ["-E", "^source.*\\.zsh-theme", `${home}/.zshrc`],
          cwd: null,
        }),
      ]);

      if (activeResult.status === 0 && activeResult.stdout.trim()) {
        const match = activeResult.stdout.trim().match(/ZSH_THEME="([^"]+)"/);
        if (match) setZshTheme(match[1]);
      }

      if (customSourceResult.status === 0 && customSourceResult.stdout.trim()) {
        const srcMatch = customSourceResult.stdout.trim().match(/source\s+["']?([^"'\s]+\.zsh-theme)["']?/);
        if (srcMatch) {
          setCustomThemePath(srcMatch[1]);
          setIsCustomTheme(true);
        }
      }

      if (listResult.status === 0 && listResult.stdout.trim()) {
        const themes = listResult.stdout
          .trim()
          .split("\n")
          .filter((f) => f.endsWith(".zsh-theme"))
          .map((f) => f.replace(".zsh-theme", ""))
          .sort();
        setAvailableThemes(themes);
      }

      if (customListResult.status === 0 && customListResult.stdout.trim()) {
        const cThemes = customListResult.stdout
          .trim()
          .split("\n")
          .filter((f) => f.endsWith(".zsh-theme"))
          .map((f) => f.replace(".zsh-theme", ""))
          .sort();
        setCustomThemes(cThemes);
      }
    } catch {}
    setLoadingThemes(false);
  }

  async function reloadShellTheme(themeName: string, isCustomPath?: string) {
    if (!activeSessionId) return;
    const home = await getHomeDir();

    let cmd: string;
    if (isCustomPath) {
      cmd = `export ZSH_THEME="" && source "${isCustomPath}"\n`;
    } else {
      cmd = `export ZSH_THEME="${themeName}" && ` +
        `if [ -f "${home}/.oh-my-zsh/custom/themes/${themeName}.zsh-theme" ]; then ` +
        `source "${home}/.oh-my-zsh/custom/themes/${themeName}.zsh-theme"; ` +
        `elif [ -f "${home}/.oh-my-zsh/themes/${themeName}.zsh-theme" ]; then ` +
        `source "${home}/.oh-my-zsh/themes/${themeName}.zsh-theme"; fi\n`;
    }

    const data = Array.from(new TextEncoder().encode(cmd));
    try {
      await invoke("write_terminal_session", { sessionId: activeSessionId, data });
    } catch {}
  }

  async function changeZshTheme(newTheme: string, isFromCustomDir = false) {
    const home = await getHomeDir();
    try {
      await invoke<ShellCommandOutput>("execute_shell_command", {
        command: "sed",
        args: ["-i", "", "/^source.*\\.zsh-theme/d", `${home}/.zshrc`],
        cwd: null,
      });

      if (isFromCustomDir) {
        const themePath = `${home}/.oh-my-zsh/custom/themes/${newTheme}.zsh-theme`;
        await invoke<ShellCommandOutput>("execute_shell_command", {
          command: "sed",
          args: ["-i", "", `s/^ZSH_THEME=".*"/ZSH_THEME=""/`, `${home}/.zshrc`],
          cwd: null,
        });
        await invoke<ShellCommandOutput>("execute_shell_command", {
          command: "sed",
          args: ["-i", "", `/^ZSH_THEME=/a\\
source "${themePath}"`, `${home}/.zshrc`],
          cwd: null,
        });
        setZshTheme(newTheme);
        setIsCustomTheme(true);
        setCustomThemePath(themePath);
        setCustomThemeError("");
        await reloadShellTheme("", themePath);
      } else {
        await invoke<ShellCommandOutput>("execute_shell_command", {
          command: "sed",
          args: ["-i", "", `s/^ZSH_THEME=".*"/ZSH_THEME="${newTheme}"/`, `${home}/.zshrc`],
          cwd: null,
        });
        setZshTheme(newTheme);
        setIsCustomTheme(false);
        setCustomThemePath("");
        setCustomThemeError("");
        await reloadShellTheme(newTheme);
      }
    } catch {}
  }

  async function expandPath(p: string): Promise<string> {
    const home = await getHomeDir();
    if (p.startsWith("~/")) return home + p.slice(1);
    if (p.startsWith("$HOME/")) return home + p.slice(5);
    return p;
  }

  async function applyCustomThemePath() {
    setCustomThemeError("");
    const rawPath = customThemePath.trim();
    if (!rawPath) {
      setCustomThemeError("Please enter a file path");
      return;
    }
    if (!rawPath.endsWith(".zsh-theme")) {
      setCustomThemeError("File must end with .zsh-theme");
      return;
    }

    const resolvedPath = await expandPath(rawPath);

    const checkResult = await invoke<ShellCommandOutput>("execute_shell_command", {
      command: "sh",
      args: ["-c", `test -f "${resolvedPath}" && echo "ok"`],
      cwd: null,
    }).catch(() => null);

    if (!checkResult || checkResult.status !== 0) {
      setCustomThemeError(`File not found at: ${resolvedPath}`);
      return;
    }

    const home = await getHomeDir();
    try {
      await invoke<ShellCommandOutput>("execute_shell_command", {
        command: "sed",
        args: ["-i", "", `s/^ZSH_THEME=".*"/ZSH_THEME=""/`, `${home}/.zshrc`],
        cwd: null,
      });

      await invoke<ShellCommandOutput>("execute_shell_command", {
        command: "sed",
        args: ["-i", "", "/^source.*\\.zsh-theme/d", `${home}/.zshrc`],
        cwd: null,
      });

      await invoke<ShellCommandOutput>("execute_shell_command", {
        command: "sed",
        args: ["-i", "", `/^ZSH_THEME=/a\\
source "${resolvedPath}"`, `${home}/.zshrc`],
        cwd: null,
      });

      setIsCustomTheme(true);
      setZshTheme("custom");
      await reloadShellTheme("", resolvedPath);
    } catch {
      setCustomThemeError("Failed to update .zshrc");
    }
  }

  const pages = SCOPE_TABS[scope].map((id) => PAGES[id]);
  const index = INDEX.filter((entry) => SCOPE_TABS[scope].includes(entry.tab));
  const page = PAGES[activeTab];

  /* Take the page to the setting a search result named, once the click
     that opened that page has drawn it. */
  useEffect(() => {
    if (!flash) return;
    bodyRef.current
      ?.querySelector(`[data-setting="${flash}"]`)
      ?.scrollIntoView({ block: "center", behavior: "smooth" });
    const timer = window.setTimeout(() => setFlash(null), 1800);
    return () => window.clearTimeout(timer);
  }, [flash, activeTab]);

  /* Marks the section a search sent us to: landing on a page that has the
     thing somewhere on it is not the same as being shown the thing. */
  const section = (anchor: string, first?: boolean) => ({
    className: `figy-dialog-section${first ? " first" : ""}${
      flash === anchor ? " hit" : ""
    }`,
    "data-setting": anchor,
  });

  return (
    <Transition appear show={isOpen} as={Fragment}>
      {/*
        Above every floating window, which `z-50` was emphatically not.

        The overlays paint from 260 up and the modals' own backdrops sit at
        240–250, so Settings at 50 opened *underneath* the editor, the browser,
        the Claude and drawing windows, the API client, the system monitor and
        history search — all of them. With any window open you pressed ⌘, and
        nothing appeared to happen.
      */}
      <Dialog as="div" className="relative" style={{ zIndex: APP_DIALOG_Z }} onClose={onClose}>
        <Transition.Child
          as={Fragment}
          enter="ease-out duration-150"
          enterFrom="opacity-0"
          enterTo="opacity-100"
          leave="ease-in duration-100"
          leaveFrom="opacity-100"
          leaveTo="opacity-0"
        >
          <div className="fixed inset-0 bg-black/50 backdrop-blur-sm" />
        </Transition.Child>

        <div className="fixed inset-0 flex items-center justify-center p-4">
          <Transition.Child
            as={Fragment}
            enter="ease-out duration-150"
            enterFrom="opacity-0 scale-95"
            enterTo="opacity-100 scale-100"
            leave="ease-in duration-100"
            leaveFrom="opacity-100 scale-100"
            leaveTo="opacity-0 scale-95"
          >
            <Dialog.Panel
              className="figy-dialog wide"
              onKeyDown={(e) => {
                if (e.key === "Escape" && query) {
                  // A box with something in it is what Escape is for before
                  // it is for the dialog. Headless UI closes on Escape from
                  // a listener of its own, so this has to stop it.
                  e.stopPropagation();
                  setQuery("");
                } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
                  e.preventDefault();
                  searchRef.current?.focus();
                  searchRef.current?.select();
                }
              }}
            >
              <header className="figy-dialog-head">
                <Dialog.Title className="figy-dialog-title">
                  {scope === "terminal" ? "Terminal Settings" : "Settings"}
                </Dialog.Title>
                <button
                  type="button"
                  className="figy-iconbtn"
                  onClick={onClose}
                  title="Close"
                  aria-label="Close settings"
                >
                  <X size={13} />
                </button>
              </header>

              <div className="figy-dialog-split">
                <SettingsRail
                  label={scope === "terminal" ? "Terminal settings" : "Figylo settings"}
                  pages={pages}
                  index={index}
                  tab={activeTab}
                  onTab={setActiveTab}
                  onPick={(entry) => {
                    setActiveTab(entry.tab);
                    setFlash(entry.anchor);
                  }}
                  query={query}
                  onQuery={setQuery}
                  searchRef={searchRef}
                />

                <div className="figy-dialog-body" ref={bodyRef} role="tabpanel">
                  <PageHead page={page} />

                  {activeTab === "general" && (
                    <GeneralTab theme={theme} setTheme={setTheme} section={section} />
                  )}
                  {activeTab === "background" && (
                    <BackgroundTab section={section} />
                  )}
                  {activeTab === "terminal" && (
                    <TerminalTab
                      settings={settings}
                      updateSettings={updateSettings}
                      theme={theme}
                      zshTheme={zshTheme}
                      section={section}
                    />
                  )}
                  {activeTab === "theme" && (
                    <ThemeTab
                      zshTheme={zshTheme}
                      availableThemes={availableThemes}
                      customThemes={customThemes}
                      loadingThemes={loadingThemes}
                      customThemePath={customThemePath}
                      customThemeError={customThemeError}
                      isCustomTheme={isCustomTheme}
                      setCustomThemePath={setCustomThemePath}
                      setCustomThemeError={setCustomThemeError}
                      applyCustomThemePath={applyCustomThemePath}
                      changeZshTheme={changeZshTheme}
                      section={section}
                    />
                  )}
                  {activeTab === "shortcuts" && <ShortcutsTab section={section} />}
                  {activeTab === "specs" && <SpecsTab section={section} />}
                  {activeTab === "updates" && (
                    <UpdatesTab
                      settings={settings}
                      updateSettings={updateSettings}
                      section={section}
                    />
                  )}
                </div>
              </div>

              <footer className="figy-dialog-foot">
                <button type="button" className="figy-button ghost" onClick={resetSettings}>
                  Reset defaults
                </button>
                <span className="figy-foot-note">
                  Every change here is already in effect — there is nothing to apply.
                </span>
                <button type="button" className="figy-button primary" onClick={onClose}>
                  Done
                </button>
              </footer>
            </Dialog.Panel>
          </Transition.Child>
        </div>
      </Dialog>
    </Transition>
  );
}

/**
 * What a page needs to mark the section a search result asked for.
 *
 * Passed down rather than recomputed per tab, because the thing it compares
 * against lives in the dialog — the page a result opens is not the page that
 * was on screen when it was clicked.
 */
type Section = (
  anchor: string,
  first?: boolean
) => { className: string; "data-setting": string };

/* ---------- General ---------- */

function GeneralTab({
  theme,
  setTheme,
  section,
}: {
  theme: "dark" | "light";
  setTheme: (t: "dark" | "light") => void;
  section: Section;
}) {
  return (
    <div {...section("general.theme", true)}>
      <div className="figy-form">
        <Row
          label="Appearance"
          hint="Every window follows it — the terminal, the editor, the harness and this dialog. The colours inside a terminal come from its Zsh theme instead, which the terminal's own settings have a page for."
        >
          <Select
            value={theme}
            onChange={setTheme}
            ariaLabel="Appearance"
            options={[
              { value: "dark", label: "Dark" },
              { value: "light", label: "Light" },
            ]}
          />
        </Row>
      </div>
    </div>
  );
}

/* ---------- Background ---------- */

/**
 * The wallpapers the welcome screen can be given, and which one it has.
 *
 * A library, not a box to paste into: an address pasted once becomes an entry
 * that can be picked again, renamed, repointed or thrown away. Figylo's own
 * three are entries of the same kind — they cannot be edited, which is the
 * only difference, and that is because they are not yours to edit.
 *
 * Picking downloads, and downloading can fail, so every failure here says what
 * was wrong with the address rather than that something was.
 */
function BackgroundTab({ section }: { section: Section }) {
  const added = useWallpaperStore((state) => state.added);
  const current = useWallpaperStore((state) => state.selected);
  const ready = useWallpaperStore((state) => state.ready);
  const change = useWallpaperStore((state) => state.change);
  const chosen = findBackground(current, added);

  const [media, setMedia] = useState<Background | null>(null);
  /** The entry being fetched, so its row can say so. */
  const [busy, setBusy] = useState<string | null>(null);
  const [error, setError] = useState("");
  /**
   * The entry being written: `id` null while it is a new one.
   *
   * One form for adding and for editing, because they are the same two fields
   * and the same download — what changes is which entry the answer replaces.
   */
  const [draft, setDraft] = useState<{ id: string | null; label: string; url: string }>({
    id: null,
    label: "",
    url: "",
  });

  useEffect(() => {
    if (!chosen) {
      setMedia(null);
      return;
    }
    let live = true;
    loadBackground(chosen)
      .then((stored) => {
        if (live) setMedia(stored);
      })
      .catch(() => {});
    return () => {
      live = false;
    };
    // The entry's identity is what matters here, not the object's.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [chosen?.id, chosen?.url]);

  /* The files of entries that are no longer on the list — a delete that
     failed, a wallpaper from a version that named its files differently —
     are megabytes nobody can see or reach. This page is the one place that
     knows the whole list, and it has to be the list as it is now: a sweep
     working from the list as it was when the page opened would take the
     files of everything added since — and one working from the list before
     it has been read off disk would take all of them. */
  useEffect(() => {
    if (!ready) return;
    pruneBackgrounds([
      ...DEFAULT_BACKGROUNDS.map((pick) => pick.id),
      ...added.map((pick) => pick.id),
    ]).catch(() => {});
  }, [added, ready]);

  async function choose(pick: BackgroundPick) {
    setBusy(pick.id);
    setError("");
    const stored = await loadBackground(pick).catch(() => null);
    setBusy(null);
    if (!stored) {
      setError(`${pick.label} could not be fetched. Check the address and your connection.`);
      return;
    }
    setMedia(stored);
    change({ selected: pick.id });
  }

  /** Writes the draft: a new entry, or the one it was opened from. */
  async function keep() {
    const url = draft.url.trim();
    if (!url) return;
    const pick: BackgroundPick = {
      id: draft.id ?? newBackgroundId(),
      label: draft.label.trim() || labelFromUrl(url) || url,
      url,
    };

    /*
      The list first, and whatever the download does afterwards.

      The list is the library — a name and an address — and the file is a copy
      of something that is on the web either way. Making the entry conditional
      on the download meant an address added on a train was an address thrown
      away, and that a second wallpaper could not be put on the list while the
      first one's server was having a bad morning.
    */
    change({
      added: added.some((entry) => entry.id === pick.id)
        ? added.map((entry) => (entry.id === pick.id ? pick : entry))
        : [...added, pick],
    });
    setDraft({ id: null, label: "", url: "" });

    setBusy(pick.id);
    setError("");
    try {
      setMedia(await saveBackground(pick));
      // A wallpaper just fetched is the one somebody wants to see.
      change({ selected: pick.id });
    } catch (e) {
      setError(
        `${typeof e === "string" ? e : "That file could not be downloaded."} ${pick.label} is on the list — picking it tries again.`
      );
    }
    setBusy(null);
  }

  async function discard(pick: BackgroundPick) {
    await removeBackground(pick.id).catch(() => {});
    change({
      added: added.filter((entry) => entry.id !== pick.id),
      ...(current === pick.id ? { selected: null } : {}),
    });
    if (current === pick.id) setMedia(null);
    if (draft.id === pick.id) setDraft({ id: null, label: "", url: "" });
  }

  const row = (pick: BackgroundPick, own: boolean) => (
    <div className="wallpaper-row" key={pick.id}>
      <button
        type="button"
        className={`theme-row ${pick.id === current ? "on" : ""}`}
        onClick={() => choose(pick)}
        aria-pressed={pick.id === current}
        title={pick.url}
      >
        <span className="truncate">{pick.label}</span>
        {busy === pick.id && <Loader2 size={11} className="animate-spin" />}
        {pick.id === current && <Check size={11} className="theme-row-tick" />}
      </button>
      {own && (
        <>
          <button
            type="button"
            className="figy-button small"
            onClick={() => setDraft({ id: pick.id, label: pick.label, url: pick.url })}
          >
            <Pencil size={10} />
            Edit
          </button>
          <button
            type="button"
            className="figy-button small"
            onClick={() => discard(pick)}
            aria-label={`Delete ${pick.label}`}
          >
            <Trash2 size={10} />
          </button>
        </>
      )}
    </div>
  );

  return (
    <>
      <div {...section("background.image", true)}>
        {media?.kind === "video" ? (
          /* Muted and looping, as it is on the welcome screen: a preview that
             played sound, or stopped, would be a preview of something else. */
          <video
            className="wallpaper-preview"
            src={media.src}
            autoPlay
            loop
            muted
            playsInline
            aria-label={`${chosen?.label ?? "The video"}, as the welcome screen shows it`}
          />
        ) : media ? (
          <div
            className="wallpaper-preview"
            style={{ backgroundImage: `url("${media.src}")` }}
            role="img"
            aria-label={`${chosen?.label ?? "The picture"}, as the welcome screen shows it`}
          />
        ) : (
          <div className="figy-empty">
            Nothing chosen — the welcome screen shows the window&rsquo;s own colour.
          </div>
        )}

        <div className="figy-rule-add">
          <span className="figy-field-hint">
            {chosen ? (
              <>
                In use: <strong>{chosen.label}</strong>
              </>
            ) : (
              "Pick one below, or add your own."
            )}
          </span>
          {chosen && (
            <button
              type="button"
              className="figy-button"
              onClick={() => {
                setMedia(null);
                change({ selected: null });
              }}
            >
              Use none
            </button>
          )}
        </div>

        {error && <div className="figy-field-hint warn">{error}</div>}
      </div>

      <div {...section("background.picks")}>
        <SectionHead
          title="Default"
          hint="Wallpapers from the Omarchy themes they were drawn for. Picking one downloads it, the same as an address of your own."
        />
        <div className="theme-list">
          {DEFAULT_BACKGROUNDS.map((pick) => row(pick, false))}
        </div>

        <SectionHead
          title={added.length > 0 ? `Yours (${added.length})` : "Yours"}
          hint="A PNG, JPEG, WebP, AVIF, GIF or BMP, or an MP4, WebM or OGG video. Each is downloaded once and kept, so the welcome screen draws it at launch and with no connection at all — a video plays there muted and on a loop."
        />
        {added.length > 0 ? (
          <div className="theme-list">{added.map((pick) => row(pick, true))}</div>
        ) : (
          <div className="figy-empty">None yet. An address below adds one.</div>
        )}

        <div className="figy-form">
          <Field
            label="Name"
            value={draft.label}
            onChange={(label) => setDraft({ ...draft, label })}
            onSubmit={keep}
            placeholder={labelFromUrl(draft.url) || "Whatever you call it"}
            hint="Optional — the file's own name is used when this is left empty."
          />
          <Field
            label="Address"
            value={draft.url}
            onChange={(url) => {
              setDraft({ ...draft, url });
              setError("");
            }}
            onSubmit={keep}
            placeholder="https://raw.githubusercontent.com/…/wallpaper.webp"
            hint="A GitHub page address is turned into the file behind it."
          />
        </div>

        <div className="figy-rule-add">
          <button
            type="button"
            className="figy-button primary"
            onClick={keep}
            disabled={!!busy || !draft.url.trim()}
          >
            {busy ? <Loader2 size={12} className="animate-spin" /> : <Download size={12} />}
            {draft.id ? "Save this one" : "Add it"}
          </button>
          {draft.id && (
            <button
              type="button"
              className="figy-button ghost"
              onClick={() => setDraft({ id: null, label: "", url: "" })}
            >
              Cancel
            </button>
          )}
        </div>
      </div>
    </>
  );
}

/* ---------- Terminal ---------- */

function TerminalTab({
  settings,
  updateSettings,
  theme,
  zshTheme,
  section,
}: {
  settings: SettingsType;
  updateSettings: (partial: Partial<SettingsType>) => void;
  theme: "dark" | "light";
  zshTheme: string;
  section: Section;
}) {
  /** Whether there is a picture to see through to; see the toggle below. */
  const wallpaperUp = useWallpaperStore(
    (state) => findBackground(state.selected, state.added) !== null
  );

  return (
    <>
      {/*
        The preview sits with the controls it previews. It was in General,
        back when General was most of the terminal's appearance; now that the
        terminal has its own settings, a picture of the terminal in the app's
        settings would be a picture of something that is not there.
      */}
      <div {...section("terminal.font", true)}>
        <TerminalPreview
          fontFamily={settings.fontFamily}
          fontSize={settings.fontSize}
          lineHeight={settings.lineHeight}
          cursorStyle={settings.cursorStyle}
          cursorBlink={settings.cursorBlink}
          theme={theme}
          zshTheme={zshTheme}
        />

        <SectionHead title="Text" />
        <div className="figy-form">
          <Field
            label="Font"
            value={settings.fontFamily}
            onChange={(fontFamily) => updateSettings({ fontFamily })}
            placeholder="JetBrains Mono, Menlo, monospace"
            hint="A CSS font stack. The first family the system has wins, so the ones after it are the fallbacks — keep a generic `monospace` at the end."
          />

          <Row label="Size">
            <span className="figy-field-group">
              <NumberField
                label="Font"
                value={settings.fontSize}
                placeholder="14"
                onChange={(fontSize) => fontSize && updateSettings({ fontSize })}
              />
              <NumberField
                label="Line height"
                value={settings.lineHeight}
                placeholder="1.4"
                onChange={(lineHeight) => lineHeight && updateSettings({ lineHeight })}
              />
              <NumberField
                label="Letter spacing"
                value={settings.letterSpacing ?? 0}
                placeholder="0"
                onChange={(letterSpacing) =>
                  letterSpacing != null && updateSettings({ letterSpacing })
                }
              />
            </span>
          </Row>
        </div>
      </div>

      <div {...section("terminal.scrollback")}>
        <SectionHead title="History" />
        <div className="figy-form">
          <Row
            label="Scrollback"
            hint="Lines kept above the top of the window, per pane. They live in memory, so a large number here is paid for by every pane you have open — not only the one that filled it."
          >
            <span className="figy-field-group">
              <NumberField
                label="Lines"
                value={settings.scrollback}
                placeholder="5000"
                onChange={(scrollback) => scrollback && updateSettings({ scrollback })}
              />
            </span>
          </Row>
        </div>
      </div>

      <div {...section("terminal.cursor")}>
        <SectionHead title="Cursor" />
        <div className="figy-form">
          <Row label="Shape">
            <Select
              value={settings.cursorStyle}
              onChange={(cursorStyle) => updateSettings({ cursorStyle })}
              ariaLabel="Cursor shape"
              options={[
                { value: "block", label: "Block", hint: "the whole cell" },
                { value: "underline", label: "Underline", hint: "a line beneath it" },
                { value: "bar", label: "Bar", hint: "a beam between cells" },
              ]}
            />
          </Row>
        </div>

        <Toggle
          on={settings.cursorBlink}
          label="Blink the cursor"
          onClick={() => updateSettings({ cursorBlink: !settings.cursorBlink })}
        />
      </div>

      <div {...section("terminal.transparency")}>
        <SectionHead
          title="Over the wallpaper"
          hint="Only while the terminal is the primary — the service filling the window, with the wallpaper behind it. A terminal floating over something else stays solid, because what is behind it then is work and not a picture."
        />

        <Toggle
          on={settings.terminalTransparent}
          label="Let the wallpaper through"
          note={wallpaperUp ? undefined : "no wallpaper yet"}
          hint="The picture is the one on the Background page of the app's settings. With none chosen there is nothing to see through to, and the terminal stays solid."
          onClick={() =>
            updateSettings({ terminalTransparent: !settings.terminalTransparent })
          }
        />

        {settings.terminalTransparent && (
          <div className="figy-form">
            <Row label="How much">
              <Select
                value={settings.terminalSheer}
                onChange={(terminalSheer) => updateSettings({ terminalSheer })}
                ariaLabel="How much of the wallpaper shows through"
                options={[
                  { value: "light", label: "A hint", hint: "the picture is barely there" },
                  { value: "medium", label: "Some", hint: "a tint of it behind the text" },
                  { value: "heavy", label: "A lot", hint: "the picture reads through" },
                ]}
              />
            </Row>
          </div>
        )}
      </div>

      <div {...section("terminal.typing")}>
        <SectionHead title="While you type" />

        <Toggle
          on={settings.showSuggestionPopup}
          label="Suggestions at the prompt"
          note="autocomplete"
          hint="Completions for the command being typed, from the specs on the Specs page. The shell's own completion is untouched either way."
          onClick={() =>
            updateSettings({ showSuggestionPopup: !settings.showSuggestionPopup })
          }
        />

        <Toggle
          on={settings.showSystemStats}
          label="CPU and memory in the status bar"
          onClick={() => updateSettings({ showSystemStats: !settings.showSystemStats })}
        />
      </div>
    </>
  );
}

/* ---------- Prompt ---------- */

function ThemeTab({
  zshTheme,
  availableThemes,
  customThemes,
  loadingThemes,
  customThemePath,
  customThemeError,
  isCustomTheme,
  setCustomThemePath,
  setCustomThemeError,
  applyCustomThemePath,
  changeZshTheme,
  section,
}: {
  zshTheme: string;
  availableThemes: string[];
  customThemes: string[];
  loadingThemes: boolean;
  customThemePath: string;
  customThemeError: string;
  isCustomTheme: boolean;
  setCustomThemePath: (v: string) => void;
  setCustomThemeError: (v: string) => void;
  applyCustomThemePath: () => void;
  changeZshTheme: (theme: string, isCustom?: boolean) => void;
  section: Section;
}) {
  if (!OH_MY_ZSH_SUPPORTED) {
    return (
      <div {...section("theme.prompt", true)}>
        <div className="figy-empty">
          Oh My Zsh themes are a zsh feature, so there is nothing to configure here on
          Windows. PowerShell&rsquo;s equivalent is Oh My Posh, which Figylo does not
          manage yet.
        </div>
      </div>
    );
  }

  return (
    <div {...section("theme.prompt", true)}>
      {loadingThemes ? (
        <div className="figy-empty">Reading ~/.oh-my-zsh…</div>
      ) : availableThemes.length === 0 ? (
        <div className="figy-empty">
          No oh-my-zsh at ~/.oh-my-zsh. Install it and this page fills itself in.
        </div>
      ) : (
        <>
          <div className="figy-dialog-note">
            In use:{" "}
            <strong>
              {isCustomTheme
                ? `custom — ${customThemePath.split("/").pop()}`
                : zshTheme || "unknown"}
            </strong>
            . A change is written to <code>.zshrc</code> and reaches the running shell
            immediately.
          </div>

          <SectionHead title="A theme of your own" />
          <div className="figy-form">
            <Field
              label="Theme file"
              value={customThemePath}
              onChange={(value) => {
                setCustomThemePath(value);
                setCustomThemeError("");
              }}
              onSubmit={applyCustomThemePath}
              placeholder="~/.oh-my-zsh/custom/themes/my-theme.zsh-theme"
              hint="A .zsh-theme file anywhere on disk — powerlevel10k, spaceship, or one you wrote. It is sourced by name, so the file has to stay where you point at it."
              note={customThemeError || undefined}
            />
          </div>

          <div className="figy-rule-add">
            <button
              type="button"
              className={`figy-button ${isCustomTheme ? "" : "primary"}`}
              onClick={applyCustomThemePath}
              disabled={isCustomTheme || !customThemePath.trim()}
            >
              {isCustomTheme ? "In use" : "Use this file"}
            </button>
          </div>

          {customThemes.length > 0 && (
            <>
              <SectionHead title={`Yours (${customThemes.length})`} />
              <PickList
                items={customThemes}
                current={isCustomTheme ? "" : zshTheme}
                badge="custom"
                onPick={(t) => changeZshTheme(t, true)}
              />
            </>
          )}

          <SectionHead title={`Built in (${availableThemes.length})`} />
          <PickList
            items={availableThemes}
            current={isCustomTheme ? "" : zshTheme}
            onPick={(t) => changeZshTheme(t)}
          />
        </>
      )}
    </div>
  );
}

/** Names as a list of rows, one of them the one in use. */
function PickList({
  items,
  current,
  badge,
  onPick,
}: {
  items: string[];
  current: string;
  badge?: string;
  onPick: (item: string) => void;
}) {
  return (
    <div className="theme-list settings-scroll">
      {items.map((item) => (
        <button
          key={item}
          type="button"
          className={`theme-row ${item === current ? "on" : ""}`}
          onClick={() => onPick(item)}
          aria-pressed={item === current}
        >
          <span className="truncate">{item}</span>
          {badge && <span className="figy-suggestion">{badge}</span>}
          {item === current && <Check size={11} className="theme-row-tick" />}
        </button>
      ))}
    </div>
  );
}

/* ---------- Shortcuts Tab ---------- */

interface ShortcutGroup {
  title: string;
  icon: React.ReactNode;
  shortcuts: { keys: string[]; description: string }[];
}

function ShortcutsTab({ section }: { section: Section }) {
  const groups: ShortcutGroup[] = [
    {
      title: "Tabs",
      icon: <TerminalIcon size={13} />,
      shortcuts: [
        { keys: keys(SHORTCUTS.newWindow), description: "New window" },
        { keys: keys(SHORTCUTS.newTab), description: "New tab" },
        { keys: keys(SHORTCUTS.newTabSameDir), description: "New tab (same directory)" },
        { keys: keys(SHORTCUTS.closePane), description: "Close active pane" },
        { keys: [MOD, "1-9"], description: "Switch to tab N" },
        { keys: keys(SHORTCUTS.prevTab), description: "Previous tab" },
        { keys: keys(SHORTCUTS.nextTab), description: "Next tab" },
      ],
    },
    {
      title: "Panes",
      icon: <SplitSquareHorizontal size={13} />,
      shortcuts: [
        { keys: keys(SHORTCUTS.splitRight), description: "Split pane horizontally" },
        { keys: keys(SHORTCUTS.splitDown), description: "Split pane vertically" },
        { keys: keys(SHORTCUTS.closePane), description: "Close active pane" },
      ],
    },
    {
      title: "Terminal",
      icon: <Command size={13} />,
      shortcuts: [
        { keys: keys(SHORTCUTS.find), description: "Find in terminal" },
        { keys: keys(SHORTCUTS.history), description: "Search command history" },
        { keys: keys(SHORTCUTS.monitor), description: "System Monitor" },
        ...(EMBEDDED_BROWSER_SUPPORTED
          ? [{ keys: keys(SHORTCUTS.browser), description: "Browser" }]
          : []),
        { keys: keys(SHORTCUTS.clearTerminal), description: "Clear terminal" },
        { keys: keys(SHORTCUTS.copy), description: "Copy selection" },
        { keys: keys(SHORTCUTS.paste), description: "Paste from clipboard" },
        { keys: ["Ctrl", "C"], description: "Interrupt / cancel process" },
        { keys: ["Ctrl", "D"], description: "End of input (EOF)" },
        { keys: ["Ctrl", "Z"], description: "Suspend process" },
        { keys: ["Ctrl", "L"], description: "Clear screen (shell built-in)" },
      ],
    },
    {
      title: "Application",
      icon: <Keyboard size={13} />,
      shortcuts: [
        { keys: keys(SHORTCUTS.commandPalette), description: "Command palette" },
        { keys: keys(SHORTCUTS.toggleTheme), description: "Toggle light/dark theme" },
        { keys: keys(SHORTCUTS.settings), description: "Open settings" },
        // Quit, minimise and fullscreen are macOS's own app-menu bindings. On
        // other desktops the window manager owns them and the keys vary, so
        // listing any specific one here would be a guess.
        ...(isMac
          ? [
              { keys: ["⌘", "Q"], description: "Quit application" },
              { keys: ["⌘", "M"], description: "Minimize window" },
              { keys: ["⌘", "⇧", "F"], description: "Toggle fullscreen" },
            ]
          : []),
      ],
    },
    {
      title: "Autocomplete",
      icon: <Eye size={13} />,
      shortcuts: [
        { keys: ["↑", "↓"], description: "Navigate suggestions" },
        { keys: ["Tab"], description: "Accept suggestion" },
        { keys: ["Esc"], description: "Dismiss suggestions" },
        { keys: ["Enter"], description: "Execute command / accept" },
      ],
    },
  ];

  return (
    <div {...section("shortcuts.all", true)}>
      {groups.map((group) => (
        <Fragment key={group.title}>
          <SectionHead title={group.title} />
          <div className="shortcut-group">
            {group.shortcuts.map((shortcut, i) => (
              <div
                key={i}
                className={`shortcut-row flex items-center justify-between px-3 py-2 ${
                  i < group.shortcuts.length - 1 ? "shortcut-divider" : ""
                }`}
              >
                <span className="text-[11.5px] shortcut-desc">{shortcut.description}</span>
                <div className="flex items-center gap-1">
                  {shortcut.keys.map((key, j) => (
                    <kbd key={j} className="shortcut-kbd">
                      {key}
                    </kbd>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </Fragment>
      ))}
    </div>
  );
}

/* ---------- Terminal Preview Component ---------- */

interface TerminalPreviewProps {
  fontFamily: string;
  fontSize: number;
  lineHeight: number;
  cursorStyle: "block" | "underline" | "bar";
  cursorBlink: boolean;
  theme: "dark" | "light";
  zshTheme: string;
}

/* ---------- Updates Tab ---------- */

function UpdatesTab({
  settings,
  updateSettings,
  section,
}: {
  settings: SettingsType;
  updateSettings: (partial: Partial<SettingsType>) => void;
  section: Section;
}) {
  const [version, setVersion] = useState<string>("");
  const [checking, setChecking] = useState(false);
  const [result, setResult] = useState<UpdateInfo | null>(null);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    getCurrentVersion()
      .then(setVersion)
      .catch(() => {});
  }, []);

  const runCheck = async () => {
    setChecking(true);
    setError(null);
    try {
      const info = await checkForUpdates(settings.updateChannel, true);
      setResult(info);
      updateSettings({ lastUpdateCheck: info.checkedAt });
    } catch (e) {
      setError(typeof e === "string" ? e : "Something went wrong.");
    } finally {
      setChecking(false);
    }
  };

  return (
    <>
      <div {...section("updates.version", true)}>
        <div className="figy-rule-add">
          <span className="figy-field-hint">
            <strong>Figylo {version || "—"}</strong> · last checked{" "}
            {formatCheckedAt(settings.lastUpdateCheck)}
          </span>
          <button
            type="button"
            className="figy-button"
            onClick={runCheck}
            disabled={checking}
          >
            {checking ? (
              <Loader2 size={12} className="animate-spin" />
            ) : (
              <RefreshCw size={12} />
            )}
            Check now
          </button>
        </div>

        {error && <div className="figy-field-hint warn">{error}</div>}

        {!error && result && (
          <div className="figy-field-hint">
            {result.status === "update-available" &&
              `Figylo ${result.latestVersion} is available.`}
            {result.status === "up-to-date" && "You are running the latest version."}
            {result.status === "dev-build" &&
              `A development build — newer than the latest release (${result.latestVersion}).`}
          </div>
        )}
      </div>

      <div {...section("updates.channel")}>
        <SectionHead title="What you are offered" />

        <div className="figy-form">
          <Row label="Channel">
            <Select
              value={settings.updateChannel}
              onChange={(updateChannel) => updateSettings({ updateChannel })}
              ariaLabel="Update channel"
              options={[
                { value: "stable", label: "Stable", hint: "released versions only" },
                {
                  value: "prerelease",
                  label: "Pre-release",
                  hint: "betas too — may be unstable",
                },
              ]}
            />
          </Row>
        </div>

        <Toggle
          on={settings.autoCheckUpdates}
          label="Look for new versions on your behalf"
          note="once a day"
          hint="A background check against the release feed. Nothing is downloaded and nothing is installed without you — it only decides whether there is anything to tell you about."
          onClick={() => updateSettings({ autoCheckUpdates: !settings.autoCheckUpdates })}
        />

        <button
          type="button"
          className="figy-link"
          onClick={() => openExternal(RELEASES_URL).catch(() => {})}
        >
          <ExternalLink size={11} />
          Every release, on GitHub
        </button>
      </div>
    </>
  );
}

/* ---------- Specs Tab ---------- */

function SpecsTab({ section }: { section: Section }) {
  const [installed, setInstalled] = useState<InstalledSpec[]>([]);
  const [available, setAvailable] = useState<RemoteSpecEntry[]>([]);
  const [loading, setLoading] = useState(false);
  const [installing, setInstalling] = useState<string | null>(null);
  const [removing, setRemoving] = useState<string | null>(null);
  const [searchQuery, setSearchQuery] = useState("");
  const [error, setError] = useState("");

  const builtinSpecs = ["git", "docker", "docker-compose", "npm", "pnpm", "yarn", "uv", "brew"];

  useEffect(() => {
    loadInstalled();
    loadAvailable();
  }, []);

  async function loadInstalled() {
    try {
      const specs = await listInstalledSpecs();
      // Only show root specs, not sub-specs (e.g., hide "aws/s3")
      setInstalled(specs.filter((s) => !s.name.includes("/")));
    } catch {}
  }

  async function loadAvailable() {
    setLoading(true);
    setError("");
    try {
      const registry = await fetchRegistry();
      setAvailable(registry.specs);
    } catch (err) {
      setError("Failed to fetch spec registry. Check your internet connection.");
    }
    setLoading(false);
  }

  async function handleInstall(name: string) {
    setInstalling(name);
    try {
      await installSpec(name);
      await specRegistry.loadUserSpecs();
      await loadInstalled();
    } catch (err) {
      setError(`Failed to install ${name}`);
    }
    setInstalling(null);
  }

  async function handleRemove(name: string) {
    setRemoving(name);
    try {
      await removeSpec(name);
      specRegistry.unregisterSpec(name);
      await loadInstalled();
    } catch (err) {
      setError(`Failed to remove ${name}`);
    }
    setRemoving(null);
  }

  const installedNames = new Set([...builtinSpecs, ...installed.map((s) => s.name)]);

  const filteredAvailable = available.filter(
    (s) => !installedNames.has(s.name) &&
      (searchQuery === "" ||
        s.name.toLowerCase().includes(searchQuery.toLowerCase()) ||
        s.description.toLowerCase().includes(searchQuery.toLowerCase()) ||
        s.category.toLowerCase().includes(searchQuery.toLowerCase()))
  );

  const categories = [...new Set(filteredAvailable.map((s) => s.category))].sort();

  return (
    <div {...section("specs.all", true)}>
      {error && <div className="figy-field-hint warn">{error}</div>}

      <SectionHead
        title={`Built in (${builtinSpecs.length})`}
        hint="Shipped with Figylo and always on. They cannot be removed, and a spec you install under the same name takes over from the one here."
      />
      <div className="spec-list grid grid-cols-2">
        {builtinSpecs.map((name) => (
          <div key={name} className="spec-item flex items-center gap-2 px-3 py-2">
            <img
              src={`/icons/${name}.png`}
              alt=""
              className="w-4 h-4 object-contain"
              onError={(e) => {
                (e.target as HTMLImageElement).style.display = "none";
              }}
            />
            <span className="spec-name">{name}</span>
          </div>
        ))}
      </div>

      {installed.length > 0 && (
        <>
          <SectionHead title={`Installed (${installed.length})`} />
          <div className="spec-list">
            {installed.map((spec, i) => (
              <div
                key={spec.name}
                className={`spec-item flex items-center gap-2 px-3 py-2 ${
                  i < installed.length - 1 ? "spec-divider" : ""
                }`}
              >
                <span className="spec-name">{spec.name}</span>
                <span className="figy-table-sub">{(spec.fileSize / 1024).toFixed(1)} KB</span>
                <button
                  type="button"
                  className="figy-button small ml-auto"
                  onClick={() => handleRemove(spec.name)}
                  disabled={removing === spec.name}
                >
                  {removing === spec.name ? (
                    <Loader2 size={10} className="animate-spin" />
                  ) : (
                    <Trash2 size={10} />
                  )}
                  Remove
                </button>
              </div>
            ))}
          </div>
        </>
      )}

      <SectionHead
        title="From the repository"
        hint="The community spec library. Each one is a file describing a command's flags and arguments; installing it is a download into Figylo's own folder and touches nothing else."
      />

      <div className="figy-rule-add">
        {available.length > 0 && (
          <div className="editor-workspace-find flex items-center gap-1.5 flex-1 min-w-0">
            <Search size={11} className="shrink-0" />
            <input
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder="Filter these specs…"
              spellCheck={false}
              aria-label="Filter specs"
              className="editor-workspace-find-input flex-1 min-w-0"
            />
          </div>
        )}
        <button
          type="button"
          className={`figy-button ${available.length === 0 ? "primary" : ""}`}
          onClick={loadAvailable}
          disabled={loading}
        >
          {loading ? (
            <Loader2 size={11} className="animate-spin" />
          ) : (
            <RefreshCw size={11} />
          )}
          {available.length === 0 ? "Load the list" : "Refresh"}
        </button>
      </div>

      {available.length > 0 ? (
        <div className="spec-list settings-scroll">
          {categories.map((cat) => {
            const catSpecs = filteredAvailable.filter((s) => s.category === cat);
            if (catSpecs.length === 0) return null;
            return (
              <div key={cat}>
                <div className="spec-category-header">{cat}</div>
                {catSpecs.map((spec) => (
                  <div
                    key={spec.name}
                    className="spec-item flex items-center gap-2 px-3 py-2 spec-divider last:border-0"
                  >
                    <div className="flex-1 min-w-0">
                      <span className="spec-name block">{spec.name}</span>
                      <span className="figy-table-sub truncate">{spec.description}</span>
                    </div>
                    <button
                      type="button"
                      className="figy-button small"
                      onClick={() => handleInstall(spec.name)}
                      disabled={installing === spec.name}
                    >
                      {installing === spec.name ? (
                        <Loader2 size={10} className="animate-spin" />
                      ) : (
                        <Download size={10} />
                      )}
                      Install
                    </button>
                  </div>
                ))}
              </div>
            );
          })}
          {filteredAvailable.length === 0 && (
            <div className="figy-empty">
              {searchQuery
                ? "Nothing here matches that."
                : "Everything in the repository is already installed."}
            </div>
          )}
        </div>
      ) : (
        !loading && (
          <div className="figy-empty">
            Nothing fetched yet — load the list to see what the repository has.
          </div>
        )
      )}
    </div>
  );
}

function TerminalPreview({
  fontFamily,
  fontSize,
  lineHeight,
  cursorStyle,
  cursorBlink,
  theme,
  zshTheme,
}: TerminalPreviewProps) {
  const previewScale = useMemo(() => {
    return Math.min(fontSize / 14, 1.2);
  }, [fontSize]);

  const darkColors = {
    bg: "#0d0f14",
    text: "#e4e7ef",
    textMuted: "#5c6175",
    green: "#34d399",
    blue: "#60a5fa",
    cyan: "#67e8f9",
    yellow: "#fbbf24",
    red: "#f87171",
    magenta: "#c084fc",
  };

  const lightColors = {
    bg: "#f8f9fb",
    text: "#1a1d27",
    textMuted: "#7a8094",
    green: "#059669",
    blue: "#2563eb",
    cyan: "#0891b2",
    yellow: "#d97706",
    red: "#dc2626",
    magenta: "#9333ea",
  };

  const c = theme === "dark" ? darkColors : lightColors;

  const cursorEl = (() => {
    const blinkClass = cursorBlink ? "animate-pulse" : "";
    if (cursorStyle === "block")
      return <span className={`inline-block ${blinkClass}`} style={{ background: c.text, color: c.bg, width: "0.6em", textAlign: "center" }}>&nbsp;</span>;
    if (cursorStyle === "underline")
      return <span className={`inline-block ${blinkClass}`} style={{ borderBottom: `2px solid ${c.text}`, width: "0.6em" }}>&nbsp;</span>;
    return <span className={`inline-block ${blinkClass}`} style={{ borderLeft: `2px solid ${c.text}`, height: "1.1em" }}>&nbsp;</span>;
  })();

  return (
    <div
      className="rounded-lg overflow-hidden border border-ft-border-subtle"
      style={{ background: c.bg }}
    >
      <div
        className="flex items-center gap-2 px-3 py-2 border-b"
        style={{ borderColor: theme === "dark" ? "#1e2230" : "#e4e7ec" }}
      >
        <div className="flex gap-1.5">
          <div className="w-2.5 h-2.5 rounded-full" style={{ background: "#f87171" }} />
          <div className="w-2.5 h-2.5 rounded-full" style={{ background: "#fbbf24" }} />
          <div className="w-2.5 h-2.5 rounded-full" style={{ background: "#34d399" }} />
        </div>
        <div className="flex-1 text-center">
          <span style={{ color: c.textMuted, fontSize: "9px", fontFamily }}>
            Figylo — zsh {zshTheme ? `(${zshTheme})` : ""}
          </span>
        </div>
      </div>

      <div
        className="px-3 py-2.5 overflow-hidden"
        style={{
          fontFamily,
          fontSize: `${Math.min(fontSize, 13) * previewScale}px`,
          lineHeight,
          color: c.text,
          minHeight: "72px",
        }}
      >
        <div className="whitespace-pre">
          <span style={{ color: c.green }}>user@mac</span>
          <span style={{ color: c.textMuted }}> in </span>
          <span style={{ color: c.blue }}>~/projects</span>
          <span style={{ color: c.yellow }}> (main)</span>
        </div>
        <div className="whitespace-pre">
          <span style={{ color: c.magenta }}>❯ </span>
          <span style={{ color: c.text }}>git status</span>
        </div>
        <div className="whitespace-pre mt-0.5">
          <span style={{ color: c.textMuted }}>On branch </span>
          <span style={{ color: c.green }}>main</span>
        </div>
        <div className="whitespace-pre">
          <span style={{ color: c.red }}>  modified:  </span>
          <span style={{ color: c.text }}>src/app.tsx</span>
        </div>
        <div className="whitespace-pre mt-1">
          <span style={{ color: c.magenta }}>❯ </span>
          {cursorEl}
        </div>
      </div>

      <div
        className="flex items-center justify-between px-3 py-1.5 border-t text-[9px]"
        style={{ borderColor: theme === "dark" ? "#1e2230" : "#e4e7ec", color: c.textMuted }}
      >
        <span>{fontFamily.split(",")[0].replace(/'/g, "").trim()} • {fontSize}px • {lineHeight}lh</span>
        <span>{theme === "dark" ? "Dark" : "Light"} • {cursorStyle}</span>
      </div>
    </div>
  );
}
