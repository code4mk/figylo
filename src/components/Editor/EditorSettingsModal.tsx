import { useCallback, useEffect, useRef, useState } from "react";
import { open as openFileDialog } from "@tauri-apps/plugin-dialog";
import {
  Braces,
  Files,
  GitCompare,
  PenLine,
  Plus,
  RefreshCw,
  Search,
  Type,
  X,
} from "lucide-react";
import {
  CustomLspServer,
  DiffLayout,
  DiffStyle,
  EditorSettings,
  SidePanelSide,
} from "../../services/editor-session";
import { lsp, LspServerState } from "../../services/lsp/manager";
import { installHint } from "../../services/lsp/servers";
import {
  Field,
  PageHead,
  Row,
  SectionHead,
  Select,
  SettingsRail,
  Toggle,
  type SettingsEntry,
  type SettingsPage,
} from "../FigyCode/FigyFields";

/**
 * The editor's own settings, in the editor's own window.
 *
 * Not a page in the app's Settings dialog, for two reasons that both come down
 * to where it lives. That dialog is Headless UI's, which makes `#root` inert
 * while it is open — the exact problem `OverlayPortal` exists to work around —
 * so opening it from inside the editor would freeze the editor behind it. And
 * these settings are about a window you are looking at: font size and line
 * height are judged by reading the code next to them, which needs the code
 * still on screen, not covered by a full-window dialog.
 *
 * So it is an overlay inside the editor, as quick open and go-to-line are, and
 * every control applies **immediately**. No Apply button: there is nothing to
 * batch, and a checkbox you have to confirm is a checkbox that lies about what
 * the editor currently looks like. The footer says so, where the harness's
 * footer says what is unwritten.
 *
 * ## The same screen as the harness's settings
 *
 * Everything from the rail inwards — the search over the pages, the breadcrumb,
 * the label column, the switches, the lists — is `FigyFields`, which the agent's
 * Harness Settings draws from too. The two used to be separate designs for the
 * same job, and the only thing the difference recorded was which file somebody
 * had open. What is left here is what is genuinely the editor's: which pages
 * there are, and that they take effect as you touch them.
 *
 * There is no chord for it. `⌘,` belongs to the app's own Settings, and on
 * macOS it is a native menu accelerator — translated before the webview sees
 * the key — so the editor could not claim it even if that were the right call.
 * The gear in the toolbar and the text surface's context menu are the way in.
 */

type Tab = "appearance" | "editing" | "files" | "diff" | "lsp";

const PAGES: SettingsPage<Tab>[] = [
  {
    id: "appearance",
    group: "Editor",
    label: "Appearance",
    icon: Type,
    blurb: "The font, the spacing, and what the editor draws around your code.",
  },
  {
    id: "editing",
    group: "Editor",
    label: "Editing",
    icon: PenLine,
    blurb: "Indentation, wrapping, and what typing finishes for you.",
  },
  {
    id: "files",
    group: "Editor",
    label: "Files",
    icon: Files,
    blurb: "What the tree and quick open are allowed to show.",
  },
  {
    id: "diff",
    group: "Tools",
    label: "Diff",
    icon: GitCompare,
    blurb: "How a change is laid out, and whose conventions it follows.",
  },
  {
    id: "lsp",
    group: "Tools",
    label: "Language Server",
    icon: Braces,
    blurb: "Diagnostics, hover types and go-to-definition, from servers on this machine.",
  },
];

const INDEX: SettingsEntry<Tab>[] = [
  {
    tab: "appearance",
    label: "Font and spacing",
    anchor: "appearance.text",
    words:
      "font family typeface monospace size px zoom line height leading spacing terminal match ligatures text",
  },
  {
    tab: "appearance",
    label: "Around the text",
    anchor: "appearance.chrome",
    words:
      "sidebar side panel left right explorer file tree search source control git column minimap overview " +
      "indent guides indentation lines blame annotate who changed gutter",
  },
  {
    tab: "editing",
    label: "Indentation",
    anchor: "editing.indent",
    words: "tab tabs spaces indent width two four eight detect editorconfig",
  },
  {
    tab: "editing",
    label: "Typing",
    anchor: "editing.typing",
    words:
      "word wrap soft wrap long lines brackets parentheses quotes auto close pairs completion autocomplete " +
      "suggest words document",
  },
  {
    tab: "files",
    label: "Hidden files",
    anchor: "files.hidden",
    words: "hidden dotfiles dot files show git env quick open tree",
  },
  {
    tab: "diff",
    label: "Layout and style",
    anchor: "diff.layout",
    words:
      "diff layout unified split side by side style github gitlab vscode delta git colours conventions",
  },
  {
    tab: "lsp",
    label: "Use language servers",
    anchor: "lsp.enable",
    words:
      "lsp language server enable off diagnostics errors hover types completion go to definition format on save",
  },
  {
    tab: "lsp",
    label: "Servers on this machine",
    anchor: "lsp.servers",
    words:
      "typescript python rust gopls clangd pyright install path program missing not found restart custom add server",
  },
];

/** Which page was open last time, across closes and reopens. Module state,
    because somebody who closes this on Diff is coming back to Diff. */
let lastPage: Tab = "appearance";

const FONT_SIZES = [10, 11, 12, 13, 14, 15, 16, 18, 20];
const LINE_HEIGHTS = [1.2, 1.35, 1.5, 1.55, 1.7, 2];
const INDENT_WIDTHS = [2, 4, 8];

const SIDE_PANEL_SIDES: { value: SidePanelSide; label: string }[] = [
  { value: "left", label: "Left" },
  { value: "right", label: "Right" },
];

const DIFF_LAYOUTS: { value: DiffLayout; label: string }[] = [
  { value: "unified", label: "Unified" },
  { value: "split", label: "Split" },
];

const DIFF_STYLES: { value: DiffStyle; label: string }[] = [
  { value: "github", label: "GitHub" },
  { value: "gitlab", label: "GitLab" },
  { value: "vscode", label: "VS Code" },
  { value: "delta", label: "Delta" },
  { value: "plain", label: "git diff" },
];

interface EditorSettingsModalProps {
  settings: EditorSettings;
  /** The terminal's font, shown as what "Match the terminal" resolves to. */
  terminalFont: { family: string; size: number };
  showHidden: boolean;
  diffLayout: DiffLayout;
  diffStyle: DiffStyle;
  onChange: (patch: Partial<EditorSettings>) => void;
  onSetShowHidden: (show: boolean) => void;
  onSetDiffLayout: (layout: DiffLayout) => void;
  onSetDiffStyle: (style: DiffStyle) => void;
  onReset: () => void;
  onClose: () => void;
}

export function EditorSettingsModal({
  settings,
  terminalFont,
  showHidden,
  diffLayout,
  diffStyle,
  onChange,
  onSetShowHidden,
  onSetDiffLayout,
  onSetDiffStyle,
  onReset,
  onClose,
}: EditorSettingsModalProps) {
  const panelRef = useRef<HTMLDivElement>(null);
  const bodyRef = useRef<HTMLDivElement>(null);
  const searchRef = useRef<HTMLInputElement>(null);

  const [tab, setTabState] = useState<Tab>(lastPage);
  const setTab = useCallback((next: Tab) => {
    lastPage = next;
    setTabState(next);
  }, []);

  /** What is typed in the rail's search box. */
  const [query, setQuery] = useState("");
  /** The anchor a search result asked for, until it has been shown. */
  const [flash, setFlash] = useState<string | null>(null);

  // Focused on open so Escape and Tab work without a click first — the same
  // reason the editor itself takes focus when it opens.
  useEffect(() => {
    panelRef.current?.focus();
  }, []);

  /** Take the page to the setting a search result named — as an effect,
      because the element is on a page the click has only just opened. */
  useEffect(() => {
    if (!flash) return;
    bodyRef.current
      ?.querySelector(`[data-setting="${flash}"]`)
      ?.scrollIntoView({ block: "center", behavior: "smooth" });
    const timer = window.setTimeout(() => setFlash(null), 1800);
    return () => window.clearTimeout(timer);
  }, [flash, tab]);

  const onKeyDown = (e: React.KeyboardEvent) => {
    // Nothing in here is one of the editor's chords, and a keystroke reaching
    // the document behind would edit a file the user cannot see.
    e.stopPropagation();
    if (e.key === "Escape") {
      e.preventDefault();
      // The search first: a box with something in it is what Escape is for
      // before it is for the dialog.
      if (query) setQuery("");
      else onClose();
    } else if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === "f") {
      e.preventDefault();
      searchRef.current?.focus();
      searchRef.current?.select();
    }
  };

  const section = (anchor: string, first?: boolean) => ({
    className: `figy-dialog-section${first ? " first" : ""}${flash === anchor ? " hit" : ""}`,
    "data-setting": anchor,
  });

  const page = PAGES.find((one) => one.id === tab) ?? PAGES[0];

  const appearancePanel = (
    <>
      <div {...section("appearance.text", true)}>
        <div className="figy-form">
          <Field
            label="Font"
            value={settings.fontFamily}
            onChange={(fontFamily) => onChange({ fontFamily })}
            placeholder="Match the terminal"
            hint="A CSS font stack, as the terminal takes. Left blank it follows the terminal's own font, so one change covers both."
            note={
              settings.fontFamily
                ? undefined
                : `Matching the terminal — ${firstFamily(terminalFont.family)}`
            }
          />

          <Row
            label="Size"
            note={settings.fontSize ? undefined : `Matching the terminal — ${terminalFont.size}px`}
          >
            <Select
              value={String(settings.fontSize)}
              onChange={(value) => onChange({ fontSize: Number(value) })}
              ariaLabel="Font size"
              options={[
                { value: "0", label: "Match the terminal" },
                ...FONT_SIZES.map((size) => ({ value: String(size), label: `${size}px` })),
              ]}
            />
          </Row>

          <Row label="Line height" hint="How far apart the lines sit, as a multiple of the font size.">
            <Select
              value={String(settings.lineHeight)}
              onChange={(value) => onChange({ lineHeight: Number(value) })}
              ariaLabel="Line height"
              options={LINE_HEIGHTS.map((height) => ({
                value: String(height),
                label: height.toFixed(2).replace(/0$/, ""),
              }))}
            />
          </Row>
        </div>
      </div>

      <div {...section("appearance.chrome")}>
        <SectionHead title="Around the text" />
        <div className="figy-form">
          <Row
            label="File tree and source control"
            hint="Which side of the editor the explorer, search and git column sits on."
          >
            <Select
              value={settings.sidePanelSide}
              onChange={(value) => onChange({ sidePanelSide: value as SidePanelSide })}
              ariaLabel="Which side the panel sits on"
              options={SIDE_PANEL_SIDES}
            />
          </Row>

          <Toggle
            on={settings.indentGuides}
            label="Indentation guides"
            hint="Faint lines down each level, with the block the cursor is in brighter than the rest."
            onClick={() => onChange({ indentGuides: !settings.indentGuides })}
          />

          <Toggle
            on={settings.minimap}
            label="Minimap"
            hint="The whole file as marks down the right edge. Click or drag it to move."
            onClick={() => onChange({ minimap: !settings.minimap })}
          />

          <Toggle
            on={settings.gitBlame}
            label="Blame on the current line"
            note={settings.gitBlame ? "inside a repository" : undefined}
            hint="Who last changed the line the cursor is on, at the end of it. Only inside a git repository."
            onClick={() => onChange({ gitBlame: !settings.gitBlame })}
          />
        </div>
      </div>
    </>
  );

  const editingPanel = (
    <>
      <div {...section("editing.indent", true)}>
        <div className="figy-form">
          <Row
            label="Indentation"
            hint="Used when a file's own indentation cannot be detected — an existing file keeps whatever it already uses."
          >
            <span className="figy-field-group">
              <Select
                value={settings.useTabs ? "tabs" : "spaces"}
                onChange={(value) => onChange({ useTabs: value === "tabs" })}
                ariaLabel="Tabs or spaces"
                options={[
                  { value: "spaces", label: "Spaces" },
                  { value: "tabs", label: "Tabs" },
                ]}
              />
              <Select
                value={String(settings.indentWidth)}
                onChange={(value) => onChange({ indentWidth: Number(value) })}
                ariaLabel="How wide one level is"
                options={INDENT_WIDTHS.map((width) => ({
                  value: String(width),
                  label: `${width} wide`,
                }))}
              />
            </span>
          </Row>
        </div>
      </div>

      <div {...section("editing.typing")}>
        <SectionHead title="Typing" />
        <div className="figy-form">
          <Toggle
            on={settings.wordWrap}
            label="Word wrap"
            hint="Where a newly opened file starts. The status bar still turns it on and off for one file at a time."
            onClick={() => onChange({ wordWrap: !settings.wordWrap })}
          />
          <Toggle
            on={settings.autoCloseBrackets}
            label="Close brackets automatically"
            onClick={() => onChange({ autoCloseBrackets: !settings.autoCloseBrackets })}
          />
          <Toggle
            on={settings.wordCompletion}
            label="Complete words from the document"
            hint="Words already in the file, offered as you type. With no language server running, this is what stands in for one."
            onClick={() => onChange({ wordCompletion: !settings.wordCompletion })}
          />
        </div>
      </div>
    </>
  );

  const filesPanel = (
    <div {...section("files.hidden", true)}>
      <div className="figy-form">
        <Toggle
          on={showHidden}
          label="Show hidden files"
          hint="Dotfiles in the tree and in quick open — .env, .gitignore, everything under .git."
          onClick={() => onSetShowHidden(!showHidden)}
        />
      </div>
    </div>
  );

  const diffPanel = (
    <div {...section("diff.layout", true)}>
      <div className="figy-form">
        <Row
          label="Layout"
          hint="Unified puts the old and new lines in one column; split puts them side by side."
        >
          <Select
            value={diffLayout}
            onChange={onSetDiffLayout}
            ariaLabel="Diff layout"
            options={DIFF_LAYOUTS}
          />
        </Row>
        <Row label="Style" hint="Whose diff conventions to follow — the colours, the gutter marks and the headers.">
          <Select
            value={diffStyle}
            onChange={onSetDiffStyle}
            ariaLabel="Diff style"
            options={DIFF_STYLES}
          />
        </Row>
      </div>
    </div>
  );

  const lspPanel = (
    <>
      <div {...section("lsp.enable", true)}>
        <div className="figy-form">
          <Toggle
            on={settings.lsp}
            label="Use language servers"
            note={settings.lsp ? "on" : "off — nothing is started"}
            hint="Off by default: a language server is a heavyweight process, and this is a terminal that starts fast. Nothing is bundled and nothing is downloaded — these are the programs already on this machine."
            onClick={() => onChange({ lsp: !settings.lsp })}
          />
          {settings.lsp && (
            <Toggle
              on={settings.lspFormatOnSave}
              label="Format on save"
              hint="Where the server has a formatter. Applied as one undoable edit, so a single undo puts the file back."
              onClick={() => onChange({ lspFormatOnSave: !settings.lspFormatOnSave })}
            />
          )}
        </div>
      </div>

      {settings.lsp && (
        <div {...section("lsp.servers")}>
          <LanguageServers settings={settings} onChange={onChange} />
        </div>
      )}
    </>
  );

  return (
    /*
      The card is the harness's; the layer it sits on is the editor's.

      `Dialog` in `FigyDialog` would have brought its own backdrop, and with it
      the z-index the FigyCode window paints at — which inside the editor is
      under the status popup and the context menu. Editor overlays have a band
      of their own, so this one states it and reuses the card alone.
    */
    <div
      className="editor-overlay-backdrop absolute inset-0 z-[260] flex items-center justify-center p-5"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div
        ref={panelRef}
        tabIndex={-1}
        role="dialog"
        aria-label="Editor settings"
        className="figy-dialog wide"
        onMouseDown={(e) => e.stopPropagation()}
        onKeyDown={onKeyDown}
        onKeyUp={(e) => e.stopPropagation()}
      >
        <header className="figy-dialog-head">
          <span className="figy-dialog-title">Editor Settings</span>
          <button
            type="button"
            className="figy-iconbtn"
            onClick={onClose}
            title="Close (Esc)"
            aria-label="Close settings"
          >
            <X size={12} />
          </button>
        </header>

        <div className="figy-dialog-split">
          <SettingsRail
            label="Editor settings"
            pages={PAGES}
            index={INDEX}
            tab={tab}
            onTab={setTab}
            onPick={(entry) => {
              setTab(entry.tab);
              setFlash(entry.anchor);
            }}
            query={query}
            onQuery={setQuery}
            searchRef={searchRef}
          />

          <div className="figy-dialog-body" role="tabpanel" ref={bodyRef}>
            <PageHead page={page} />
            {tab === "appearance" && appearancePanel}
            {tab === "editing" && editingPanel}
            {tab === "files" && filesPanel}
            {tab === "diff" && diffPanel}
            {tab === "lsp" && lspPanel}
          </div>
        </div>

        <footer className="figy-dialog-foot">
          <button
            type="button"
            className="figy-button ghost"
            onClick={onReset}
            title="Put every editor setting back to its default"
          >
            Reset
          </button>
          {/* Where the harness says what it is holding back. This one holds
              nothing back, and saying so is what makes the missing Apply
              button read as a decision rather than an omission. */}
          <span className="figy-foot-note">
            Every change here is already in effect — there is nothing to apply.
          </span>
          <div className="figy-foot-actions">
            <button type="button" className="figy-button primary" onClick={onClose}>
              Done
            </button>
          </div>
        </footer>
      </div>
    </div>
  );
}

/**
 * The language-server table, with what was found on `PATH`.
 *
 * **A missing server is a first-class state, not a silent no-op.** Without this
 * list the feature would appear broken to everyone who hasn't already installed
 * the right program — they would turn it on, see nothing happen, and have no
 * way to find out why. So each row says whether it is there, and the ones that
 * aren't show the one command that installs them.
 */
function LanguageServers({
  settings,
  onChange,
}: {
  settings: EditorSettings;
  onChange: (patch: Partial<EditorSettings>) => void;
}) {
  const [states, setStates] = useState<LspServerState[]>(() => lsp.states());
  const [checking, setChecking] = useState(false);
  const [query, setQuery] = useState("");
  /** The server whose path is being typed, and what has been typed so far. */
  const [editing, setEditing] = useState<{ id: string; value: string } | null>(null);

  const refresh = useCallback(() => setStates(lsp.states()), []);

  useEffect(() => {
    // The first check can take a moment — it may have to run a login shell to
    // find out what the user's real PATH is.
    setChecking(true);
    void lsp
      .detect()
      .then(refresh)
      .finally(() => setChecking(false));
    // Servers start, index and stop while this panel is open.
    return lsp.onStatusChange(refresh);
  }, [refresh]);

  const recheck = () => {
    setChecking(true);
    void lsp
      .detect(true)
      .then(refresh)
      .finally(() => setChecking(false));
  };

  const setEnabled = (id: string, enabled: boolean) => {
    const next = { ...settings.lspServers, [id]: { ...settings.lspServers[id], enabled } };
    onChange({ lspServers: next });
  };

  /**
   * Points one server at a program of the user's choosing.
   *
   * An empty value removes the override rather than storing one, so "cleared"
   * and "never set" are the same state — otherwise a blank string would be
   * resolved as a program name and nothing would ever start again.
   *
   * The re-check afterwards is what makes the row answer for itself: detection
   * is cached, and without it a path that is right still reads as missing until
   * something else happens to refresh.
   */
  const setProgram = (id: string, value: string) => {
    // Quotes come along when a path is copied out of a terminal, and on
    // Windows they are how anything under `Program Files` gets copied at all.
    const program = value.trim().replace(/^["']|["']$/g, "").trim();
    const current = settings.lspServers[id];
    const next = { ...settings.lspServers };

    if (program) {
      next[id] = { ...current, program };
    } else if (current) {
      // Only the path goes. Anything else the user decided about this server —
      // that it is switched off, what arguments it takes — is theirs and is
      // not collateral of clearing a field.
      const { program: _cleared, ...rest } = current;
      if (Object.keys(rest).length === 0) delete next[id];
      else next[id] = rest;
    }

    onChange({ lspServers: next });
    setEditing(null);
    recheck();
  };

  /** Forgets a server the user added, and its override along with it. */
  const removeCustom = (id: string) => {
    const servers = { ...settings.lspServers };
    delete servers[id];
    onChange({
      lspCustom: settings.lspCustom.filter((server) => server.id !== id),
      lspServers: servers,
    });
    recheck();
  };

  /** Opens the file picker at the folder the current path lives in. */
  const browse = async (state: LspServerState) => {
    const current = settings.lspServers[state.def.id]?.program ?? state.path ?? "";
    const cut = Math.max(current.lastIndexOf("/"), current.lastIndexOf("\\"));
    const picked = await openFileDialog({
      multiple: false,
      directory: false,
      title: `Choose the program for ${state.def.label}`,
      defaultPath: cut > 0 ? current.slice(0, cut) : undefined,
    });
    if (typeof picked === "string") setProgram(state.def.id, picked);
  };

  const installed = states.filter((state) => state.path).length;
  const shown = states.filter((state) => matchesQuery(state, query));

  return (
    <>
      {/*
        The count is the answer to the question people actually open this page
        with — "is anything going to happen?" — so it goes beside the heading
        rather than under the last of twenty-four rows.
      */}
      <SectionHead
        title="Servers"
        hint="Detection looks for each program on your PATH, through a login shell, so it finds what your terminal would find. A server you installed somewhere else is a path you can set on its row."
      />

      {/*
        Twenty-four rows is past the point where scanning beats searching, and
        the thing people arrive knowing is usually the *file* — "what handles
        .tsx" — rather than the server's name. So the query matches extensions
        too; see `matchesQuery`.
      */}
      <div className="figy-search">
        <Search size={11} className="figy-search-icon" aria-hidden />
        <input
          className="figy-input"
          placeholder="Search by language, program or extension…"
          spellCheck={false}
          value={query}
          onChange={(e) => setQuery(e.target.value)}
          onKeyDown={(e) => {
            /*
              Escape clears the box, but only while there is something in it —
              otherwise it falls through to the dialog and closes it, which is
              what Escape does everywhere else in the editor. A search field
              that swallows Escape is a field you have to click out of.
            */
            if (e.key === "Escape" && query) {
              e.preventDefault();
              e.stopPropagation();
              setQuery("");
            }
          }}
          aria-label="Search language servers"
        />
        {query && (
          <button
            type="button"
            className="figy-search-clear"
            onClick={() => setQuery("")}
            title="Clear (Esc)"
            aria-label="Clear search"
          >
            <X size={10} />
          </button>
        )}
      </div>

      <div className="figy-lsp-list">
        {shown.map((state) => {
          /** The path this user set, if any — it overrides detection entirely. */
          const custom = settings.lspServers[state.def.id]?.program;
          return (
            <div
              key={state.def.id}
              className={`figy-lsp-row${state.phase === "missing" ? " missing" : ""}`}
            >
              <div className="figy-lsp-head">
                <input
                  type="checkbox"
                  className="editor-scm-checkbox shrink-0"
                  checked={settings.lspServers[state.def.id]?.enabled !== false}
                  onChange={(e) => setEnabled(state.def.id, e.target.checked)}
                  aria-label={`Use ${state.def.label}`}
                />
                <span
                  className="figy-lsp-name truncate"
                  /* What this server claims, without spending a row on it. */
                  title={claims(state)}
                >
                  {state.def.label}
                </span>
                {/*
                  Says why this one does not appear in the status bar and does not
                  answer go-to-definition: it runs *alongside* whatever else claims
                  the file rather than instead of it.
                */}
                {state.def.companion && (
                  <span
                    className="editor-lsp-chip text-[9px] px-1 rounded shrink-0"
                    title="Runs alongside the other server for these files, rather than replacing it"
                  >
                    companion
                  </span>
                )}
                {state.def.custom && (
                  <span
                    className="editor-lsp-chip text-[9px] px-1 rounded shrink-0"
                    title="You added this server"
                  >
                    yours
                  </span>
                )}
                <span className="flex-1" />
                <StatusChip state={state} />
                {/*
                  Only where a process exists (or died). "Restart" against a server
                  that has never started does nothing, and a button that does
                  nothing is worse than no button.
                */}
                {RESTARTABLE.has(state.phase) && (
                  <button
                    type="button"
                    className="figy-button small"
                    onClick={() => void lsp.restart(state.def.id)}
                    title={`Restart ${state.def.program}`}
                  >
                    Restart
                  </button>
                )}
                {state.def.custom && (
                  <button
                    type="button"
                    className="figy-button small"
                    onClick={() => removeCustom(state.def.id)}
                    title={`Remove ${state.def.label} from this list`}
                    aria-label={`Remove ${state.def.label}`}
                  >
                    <X size={10} />
                  </button>
                )}
              </div>

              {/*
                The path row, which is the answer for every installation this
                table cannot guess at: a server in `~/dev/tools`, a wrapper script,
                a pinned version, a Windows install nobody put on `PATH`. Optional
                by design — it is empty until somebody needs it, and clearing it
                hands the row back to detection.
              */}
              {editing?.id === state.def.id ? (
                <div className="figy-lsp-path">
                  <input
                    autoFocus
                    className="figy-input"
                    value={editing.value}
                    placeholder={state.path ?? state.def.program}
                    spellCheck={false}
                    onChange={(e) => setEditing({ id: state.def.id, value: e.target.value })}
                    onKeyDown={(e) => {
                      e.stopPropagation();
                      if (e.key === "Enter") {
                        e.preventDefault();
                        setProgram(state.def.id, editing.value);
                      } else if (e.key === "Escape") {
                        e.preventDefault();
                        setEditing(null);
                      }
                    }}
                    onKeyUp={(e) => e.stopPropagation()}
                    aria-label={`Path to ${state.def.label}'s program`}
                  />
                  <button
                    type="button"
                    className="figy-button small"
                    onClick={() => void browse(state)}
                    title="Find the program on disk"
                  >
                    Browse…
                  </button>
                  <button
                    type="button"
                    className="figy-button small"
                    onClick={() => setProgram(state.def.id, editing.value)}
                  >
                    Save
                  </button>
                  <button
                    type="button"
                    className="figy-button small"
                    onClick={() => setEditing(null)}
                  >
                    Cancel
                  </button>
                </div>
              ) : null}

              <div className="figy-lsp-where">
                <span className="figy-field-hint">
                  {custom ? (
                    <>
                      <code>{custom}</code>{" "}
                      <span
                        className="editor-lsp-chip is-custom text-[9px] px-1 rounded"
                        title="You set this path — detection is not used for this server"
                      >
                        custom
                      </span>
                      {state.phase === "missing" && " — nothing is there"}
                    </>
                  ) : state.phase === "missing" ? (
                    state.def.custom ? (
                      // Nothing to suggest: this is the user's own program, and
                      // only they know how it is installed.
                      <>
                        <code>{state.def.program}</code> was not found — check the name, or
                        set the full path
                      </>
                    ) : (
                      <>
                        <code>{state.def.program}</code> is not on your PATH — install it
                        with <code>{installHint(state.def)}</code>, or set the path yourself
                      </>
                    )
                  ) : state.error ? (
                    /*
                      The install line goes with the error, not instead of it.

                      A program can be on `PATH` and still not be installed:
                      `~/.cargo/bin/rust-analyzer` is a rustup shim that exists whether
                      or not the component does, and it fails at startup with "Unknown
                      binary 'rust-analyzer' in official toolchain". Detection cannot
                      see that — the file is there and it is executable — so the
                      server's own words are the diagnosis and this is the cure.
                    */
                    <>
                      {state.error}
                      <br />
                      Try <code>{installHint(state.def)}</code>
                    </>
                  ) : (
                    <code>{state.path ?? state.def.program}</code>
                  )}
                </span>
                {/*
                  Hidden while the field is open — the row already has a Cancel —
                  and named for what it does rather than pencil-iconned, because at
                  this size an icon among twenty-four rows is a guess.
                */}
                {editing?.id !== state.def.id && (
                  /* Tinted rather than plain, and amber once a path has been
                     set: as a plain button it was indistinguishable from
                     Restart beside it and from the hint it sits on, so the one
                     control that rescues a server the editor cannot find was
                     the least visible thing in the row. */
                  <button
                    type="button"
                    className={`figy-button small tint ${custom ? "set" : ""}`}
                    onClick={() =>
                      setEditing({ id: state.def.id, value: custom ?? state.path ?? "" })
                    }
                    title={
                      custom
                        ? "Change or clear the path you set"
                        : `Point ${state.def.label} at a program of your own`
                    }
                  >
                    <PenLine size={9} />
                    {custom ? "Change path" : "Set path"}
                  </button>
                )}
              </div>
            </div>
          );
        })}
      </div>

      {!shown.length && (
        <div className="figy-empty">
          Nothing matches “{query}”.
          <button type="button" className="figy-button small" onClick={() => setQuery("")}>
            Clear
          </button>
        </div>
      )}

      <div className="figy-dialog-row">
        <button
          type="button"
          className="figy-button"
          onClick={recheck}
          disabled={checking}
          title="Look again for installed language servers"
        >
          <RefreshCw size={11} className={checking ? "animate-spin" : undefined} />
          Check again
        </button>
        <span className="figy-field-hint">
          {checking
            ? "checking…"
            : query
              ? `${shown.length} of ${states.length} shown`
              : `${installed} of ${states.length} installed`}
        </span>
      </div>

      <AddServer
        existing={settings.lspCustom}
        onAdd={(server) => {
          onChange({ lspCustom: [...settings.lspCustom, server] });
          recheck();
        }}
      />
    </>
  );
}

/**
 * The form for a server the table doesn't have.
 *
 * Four fields, because those are the four a person can answer about a program
 * they just installed: what to call it, which files it handles, what to run,
 * and anything to pass it. Everything else a table entry carries is either
 * derived — the language id is the first extension — or is about servers that
 * needed special handling to ship at all.
 *
 * Removing one is on its row in the table above, next to its path, since that
 * is where somebody looking at it will be.
 */
function AddServer({
  existing,
  onAdd,
}: {
  existing: CustomLspServer[];
  onAdd: (server: CustomLspServer) => void;
}) {
  const [open, setOpen] = useState(false);
  const [label, setLabel] = useState("");
  const [extensions, setExtensions] = useState("");
  const [program, setProgram] = useState("");
  const [args, setArgs] = useState("");

  const clean = (value: string) => value.trim().replace(/^["']|["']$/g, "").trim();

  const parsedExtensions = [
    ...new Set(
      extensions
        .split(/[\s,]+/)
        .map((ext) => ext.trim().replace(/^[.*]+/, "").toLowerCase())
        .filter(Boolean)
    ),
  ];

  const ready = !!clean(label) && !!clean(program) && parsedExtensions.length > 0;

  const reset = () => {
    setLabel("");
    setExtensions("");
    setProgram("");
    setArgs("");
    setOpen(false);
  };

  const add = () => {
    if (!ready) return;

    /*
      The id is derived from the name and prefixed, so it cannot collide with a
      built-in entry however the server is named — somebody adding their own
      "typescript" must not silently take over the row for ours — and a
      suffix keeps two servers with the same name apart.
    */
    const slug = clean(label).toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "");
    const base = `custom:${slug || "server"}`;
    let id = base;
    for (let n = 2; existing.some((server) => server.id === id); n++) id = `${base}-${n}`;

    onAdd({
      id,
      label: clean(label),
      extensions: parsedExtensions,
      program: clean(program),
      // Split on whitespace: these are the flags from an install page, and
      // nobody pastes a quoted argument list into a four-field form.
      args: args.trim() ? args.trim().split(/\s+/) : [],
    });
    reset();
  };

  if (!open) {
    return (
      <div className="figy-dialog-row">
        <button type="button" className="figy-add-model" onClick={() => setOpen(true)}>
          <Plus size={12} />
          Working in a language that isn&rsquo;t here? Add its server.
        </button>
      </div>
    );
  }

  return (
    <div className="figy-lsp-add">
      <SectionHead title="Add a language server" />
      <div className="figy-form">
        <Field
          label="Name"
          value={label}
          onChange={setLabel}
          placeholder="Elixir"
          hint="What to call it in this list."
        />
        <Field
          label="Files"
          value={extensions}
          onChange={setExtensions}
          placeholder="ex, exs"
          hint="The extensions it handles, separated by commas. The first one is also the language id the server is told."
        />
        <Field
          label="Program"
          value={program}
          onChange={setProgram}
          placeholder="elixir-ls"
          hint="On your PATH, or a full path to it."
        />
        <Field
          label="Arguments"
          value={args}
          onChange={setArgs}
          placeholder="--stdio"
          hint="Optional — most servers need --stdio."
          onSubmit={add}
        />
      </div>

      <div className="figy-dialog-row">
        <button type="button" className="figy-button" onClick={reset}>
          Cancel
        </button>
        <button
          type="button"
          className="figy-button primary"
          onClick={add}
          disabled={!ready}
          title={ready ? undefined : "A name, at least one extension and a program"}
        >
          Add
        </button>
      </div>
    </div>
  );
}

/** The files a server claims, for the row's tooltip. */
function claims(state: LspServerState): string {
  const extensions = Object.keys(state.def.extensions).map((ext) => `.${ext}`);
  const names = Object.keys(state.def.filenames ?? {});
  return [...extensions, ...names].join("  ");
}

/**
 * Whether a server matches what was typed.
 *
 * Matches the label, the program, the id **and the files it claims**, because
 * the thing people know is often the file rather than the server: "what handles
 * `.tsx`" is a far more common question than "is `typescript-language-server`
 * installed". A leading dot is ignored so both `.py` and `py` work.
 *
 * Every term must match something, so `type script` narrows rather than
 * widening — which is what a space between words means everywhere else.
 */
function matchesQuery(state: LspServerState, query: string): boolean {
  const terms = query.toLowerCase().split(/\s+/).filter(Boolean);
  if (!terms.length) return true;

  const haystack = [
    state.def.label,
    state.def.program,
    state.def.id,
    ...Object.keys(state.def.extensions),
    ...Object.keys(state.def.filenames ?? {}),
  ]
    .join(" ")
    .toLowerCase();

  return terms.every((term) => haystack.includes(term.replace(/^\./, "")));
}

/** Phases where a Restart button has something to act on. */
const RESTARTABLE = new Set<LspServerState["phase"]>([
  "starting",
  "indexing",
  "ready",
  "failed",
]);

/** One word for what a server is doing, colour-coded by how good the news is. */
function StatusChip({ state }: { state: LspServerState }) {
  const label =
    state.phase === "off"
      ? "off"
      : state.phase === "missing"
        ? "not installed"
        : state.phase === "indexing"
          ? state.detail ?? "indexing"
          : state.phase === "ready"
            ? "running"
            : state.phase === "starting"
              ? "starting"
              : state.phase === "failed"
                ? "failed"
                : "idle";

  return (
    <span className={`editor-lsp-chip is-${state.phase} text-[9px] px-1 rounded shrink-0`}>
      {label}
    </span>
  );
}

/**
 * The first family out of a CSS font stack.
 *
 * The stored value is a whole stack — `Menlo, Monaco, 'Courier New',
 * monospace` — and showing all of it as the answer to "what am I looking at"
 * is showing the fallbacks as though they were the choice.
 */
function firstFamily(stack: string): string {
  return (stack.split(",")[0] ?? stack).trim().replace(/^['"]|['"]$/g, "");
}
