/**
 * Which folder Figy Code is pointed at.
 *
 * `ProjectPicker`'s shape, deliberately — a filterable list, the current row
 * checked, a way to forget one, and a primary action at the bottom that opens
 * the real folder dialog. It is a separate component because its rows carry
 * different things: there are no conversations to count, and half the list is
 * a *suggestion* — a folder the terminal has been in — rather than a project
 * anyone has opened here.
 *
 * Suggestions are marked rather than merged. "You have worked in this folder"
 * and "you pointed Figy Code at this folder" are different claims, and a list
 * that made them look alike would quietly grow to thirty rows of noise.
 *
 * Two tabs, as the editor's Workspaces has: **All** is everything, pinned
 * first, and **Favourites** is the pinned set alone — which is what you want
 * once the terminal's history has made this list long. A pin outlives the
 * project it was put on, so a favourite can be here without being a project;
 * opening it makes it one.
 *
 * A row can be open *and* not be the one on screen, now that the window keeps
 * several projects running. The tick stays on the one you are looking at and
 * the others wear a quieter mark: both are facts about where a click lands —
 * one switches to a conversation that already exists, the other starts one.
 */

import { useEffect, useMemo, useRef, useState } from "react";
import { open as openFolderDialog } from "@tauri-apps/plugin-dialog";
import { Check, Clock, Folder, FolderOpen, Search, Star, Trash2, X } from "lucide-react";
import { PickerTab } from "../Shared/PickerTab";
import { collapseHome, normalizeDir } from "../../services/recent-dirs";
import { scrollIntoViewWithin } from "../../services/scroll";
import {
  filterRows,
  pickerRows,
  projectLabel,
  type FigyProject,
} from "../../services/figycode-projects";

interface FigyProjectsProps {
  projects: FigyProject[];
  /** Folders the terminal has been in, most recent first. */
  recent: string[];
  /** Pinned folder paths. */
  favorites: string[];
  /** The focused pane's working directory — the likeliest answer. */
  cwd?: string;
  activeRoot: string | null;
  /** Every folder with a conversation open, the one on screen included. */
  openRoots: string[];
  /** The bench is full, so a folder that is not already on it cannot be
   *  opened. Said on the row rather than by ignoring the click. */
  full: boolean;
  onOpen: (root: string) => void;
  onForget: (root: string) => void;
  onToggleFavorite: (root: string) => void;
  onClose: () => void;
}

export function FigyProjects({
  projects,
  recent,
  favorites,
  cwd,
  activeRoot,
  openRoots,
  full,
  onOpen,
  onForget,
  onToggleFavorite,
  onClose,
}: FigyProjectsProps) {
  const [filter, setFilter] = useState("");
  const [tab, setTab] = useState<"all" | "favorites">("all");
  const [selected, setSelected] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);

  const pinned = useMemo(() => new Set(favorites), [favorites]);
  const open = useMemo(() => new Set(openRoots), [openRoots]);

  const all = useMemo(
    () => pickerRows(projects, recent, cwd, favorites),
    [cwd, favorites, projects, recent]
  );

  const rows = useMemo(() => {
    // Pinned first, and otherwise in the order the rows arrive: projects by
    // how recently they were used, then the terminal's folders. A stable sort
    // is all that takes.
    const ordered = [...all].sort(
      (a, b) => Number(pinned.has(b.root)) - Number(pinned.has(a.root))
    );
    const scoped = tab === "favorites" ? ordered.filter((r) => pinned.has(r.root)) : ordered;
    return filterRows(scoped, filter);
  }, [all, filter, pinned, tab]);

  useEffect(() => setSelected(0), [filter, tab]);

  useEffect(() => {
    const row = listRef.current?.querySelector<HTMLElement>(`[data-row="${selected}"]`);
    scrollIntoViewWithin(listRef.current, row);
  }, [selected]);

  const choose = (root: string) => {
    // A folder already on the bench is a switch, so the ceiling does not
    // apply to it — see `canOpen`, which the window asks the same question.
    if (full && !open.has(normalizeDir(root.trim()))) return;
    onOpen(root);
    onClose();
  };

  /** The OS dialog, which is the only way to reach a folder nothing knows. */
  const browse = async () => {
    if (full) return;
    const picked = await openFolderDialog({
      directory: true,
      multiple: false,
      defaultPath: activeRoot ?? cwd ?? undefined,
    });
    if (typeof picked !== "string") return;
    choose(picked);
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
    e.stopPropagation();
    switch (e.key) {
      case "ArrowDown":
        e.preventDefault();
        setSelected((i) => Math.min(i + 1, rows.length - 1));
        break;
      case "ArrowUp":
        e.preventDefault();
        setSelected((i) => Math.max(i - 1, 0));
        break;
      case "Enter":
        e.preventDefault();
        if (rows[selected]) choose(rows[selected].root);
        break;
      case "Escape":
        e.preventDefault();
        onClose();
        break;
    }
  };

  return (
    /*
      Over the whole app, like the editor's Workspaces — not inside the window.

      It was `absolute` within the Figy Code window while being measured in
      `vh`, so the card was sized against the display and clipped by whatever
      the window happened to be: a long list ran out through the bottom of it.
      Choosing a folder also changes what this whole window is about, which is
      not a question to ask inside a corner of it.

      `fixed` rather than `absolute` is what takes it out: nothing above it
      transforms, so the viewport is the containing block, and the window's
      `overflow: hidden` does not clip it. The z stays inside the layer this
      window paints in, so other windows keep their order over it.
    */
    <div
      className="editor-dialog-backdrop fixed inset-0 z-[300] flex items-start justify-center px-5 pb-5 pt-[10vh]"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
      onKeyDown={onKeyDown}
      onKeyUp={(e) => e.stopPropagation()}
    >
      <div
        className="editor-workspace-modal w-[520px] max-w-full max-h-[70vh] rounded-xl flex flex-col overflow-hidden"
        role="dialog"
        aria-modal="true"
        aria-label="FigyCode projects"
        onMouseDown={(e) => e.stopPropagation()}
      >
        <div className="editor-workspace-header flex items-center gap-2 px-3.5 py-2.5 shrink-0">
          <span className="editor-dialog-title text-[13px] font-semibold flex-1">Project</span>
          <button
            className="editor-icon-btn p-1 rounded"
            onClick={onClose}
            title="Close"
            aria-label="Close"
          >
            <X size={13} />
          </button>
        </div>

        {/* The editor's Workspaces bar: the two tabs and the filter on one
            line, the filter drawn as a field because it has chips beside it. */}
        <div className="editor-workspace-bar flex items-center gap-1.5 px-3.5 py-2.5 shrink-0">
          <PickerTab
            active={tab === "all"}
            onClick={() => setTab("all")}
            label="All"
            count={all.length}
          />
          <PickerTab
            active={tab === "favorites"}
            onClick={() => setTab("favorites")}
            label="Favourites"
            count={favorites.length}
            icon={<Star size={11} className={tab === "favorites" ? "fill-current" : ""} />}
          />

          <div className="editor-workspace-find flex items-center gap-1.5 flex-1 min-w-0">
            <Search size={11} className="shrink-0" />
            <input
              autoFocus
              value={filter}
              onChange={(e) => setFilter(e.target.value)}
              onPaste={(e) => e.stopPropagation()}
              placeholder="Filter folders…"
              spellCheck={false}
              role="combobox"
              aria-expanded
              aria-controls="figy-project-list"
              aria-activedescendant={rows[selected] ? `figy-project-row-${selected}` : undefined}
              aria-label="Filter folders"
              className="editor-workspace-find-input flex-1 min-w-0"
            />
            {filter && (
              <button
                className="editor-workspace-find-clear shrink-0"
                onClick={() => setFilter("")}
                title="Clear the filter"
                aria-label="Clear the filter"
              >
                <X size={10} />
              </button>
            )}
          </div>
        </div>

        <div
          ref={listRef}
          id="figy-project-list"
          role="listbox"
          aria-label="Folders"
          className="flex-1 min-h-0 overflow-y-auto py-1"
        >
          {rows.map((row, index) => {
            const isCurrent = row.root === activeRoot;
            const isOpen = open.has(row.root);
            const blocked = full && !isOpen;
            return (
              <div
                key={row.root}
                id={`figy-project-row-${index}`}
                data-row={index}
                role="option"
                aria-selected={index === selected}
                className={`editor-workspace-item group flex items-center gap-2.5 px-3.5 py-2 ${
                  index === selected ? "selected" : ""
                } ${isCurrent ? "current" : ""} ${blocked ? "blocked" : ""}`}
                onMouseEnter={() => setSelected(index)}
              >
                <button
                  className="flex items-center gap-2.5 flex-1 min-w-0 text-left"
                  onClick={() => choose(row.root)}
                  title={
                    blocked
                      ? `${row.root}\nAs many projects are open as can be — close one first`
                      : isOpen && !isCurrent
                        ? `${row.root}\nAlready open — this switches to it`
                        : row.root
                  }
                >
                  {/* A folder for every row, a tick on the one in use: the
                      gutter held the tick alone, so every other row opened
                      with a hole the width of an icon. */}
                  <span
                    className="w-3.5 shrink-0 flex items-center"
                    title={
                      isCurrent
                        ? "The folder on screen — it cannot be forgotten while it is open"
                        : undefined
                    }
                  >
                    {isCurrent ? (
                      <Check size={12} className="editor-workspace-check" />
                    ) : (
                      <Folder size={12} className="editor-workspace-icon" />
                    )}
                  </span>
                  <span className="flex flex-col min-w-0">
                    <span className="text-[12px] truncate flex items-center gap-1.5">
                      {projectLabel(row.root)}
                      {/* A suggestion says so once, quietly, and only here. A
                          pin whose project has been forgotten is not one: the
                          terminal never offered it, somebody kept it. */}
                      {isOpen && !isCurrent && (
                        <span className="figy-suggestion" title="Already open in this window">
                          open
                        </span>
                      )}
                      {row.suggested && (
                        <span
                          className="figy-suggestion"
                          title="A folder the terminal has been in — nothing is stored here yet, so there is nothing to forget"
                        >
                          <Clock size={9} />
                          recent
                        </span>
                      )}
                    </span>
                    <span className="editor-workspace-path text-[10px] truncate">
                      {collapseHome(row.root)}
                    </span>
                  </span>
                </button>

                {/* Pinning is offered on every row, the folder in use
                    included — that is usually the one worth keeping. */}
                <button
                  className={`editor-workspace-star p-1 rounded shrink-0 ${
                    pinned.has(row.root) ? "on" : ""
                  }`}
                  onClick={() => onToggleFavorite(row.root)}
                  title={
                    pinned.has(row.root) ? "Remove from favourites" : "Add to favourites"
                  }
                  aria-pressed={pinned.has(row.root)}
                  aria-label={
                    pinned.has(row.root)
                      ? `Unpin ${projectLabel(row.root)}`
                      : `Pin ${projectLabel(row.root)}`
                  }
                >
                  <Star size={12} className={pinned.has(row.root) ? "fill-current" : ""} />
                </button>

                {/* A slot, so the rows that cannot be forgotten — the one in
                    use, and every suggestion — end where the others do. */}
                <span className="editor-workspace-slot forget">
                  {row.known && !isOpen && (
                    <button
                      className="editor-workspace-remove p-1 rounded"
                      onClick={() => onForget(row.root)}
                      title="Forget this folder — nothing on disk is touched"
                      aria-label={`Forget ${projectLabel(row.root)}`}
                    >
                      <span className="editor-workspace-remove-label text-[10px]">Forget</span>
                      <Trash2 size={12} />
                    </button>
                  )}
                </span>
              </div>
            );
          })}

          {rows.length === 0 && (
            <div className="editor-workspace-empty px-3.5 py-6 text-center text-[11px]">
              {filter.trim()
                ? "No folders match that."
                : tab === "favorites"
                  ? "No favourites yet — star a folder to pin it here."
                  : "No folders yet — browse for one."}
            </div>
          )}
        </div>

        <div className="editor-workspace-footer flex items-center gap-2 px-3.5 py-2.5 shrink-0">
          <button
            className="editor-dialog-btn primary flex items-center gap-1.5 px-3 py-1.5 rounded-md text-[11px] font-medium"
            onClick={() => void browse()}
            disabled={full}
            title={full ? "As many projects are open as can be — close one first" : undefined}
          >
            <FolderOpen size={12} />
            Browse…
          </button>
          <div className="flex-1" />
          {/* Keys drawn as keys, as the editor's own picker draws them. */}
          <span className="editor-workspace-hint flex items-center gap-1.5 text-[10px]">
            <span className="flex items-center gap-1">
              <kbd className="editor-workspace-kbd">↑</kbd>
              <kbd className="editor-workspace-kbd">↓</kbd>
            </span>
            choose
            <span className="flex items-center gap-1 ml-1">
              <kbd className="editor-workspace-kbd">↵</kbd>
            </span>
            open
          </span>
        </div>
      </div>
    </div>
  );
}
