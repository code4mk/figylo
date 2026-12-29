import { useEffect, useMemo, useRef, useState } from "react";
import { Check, Folder, FolderPlus, Search, Star, Trash2, X } from "lucide-react";
import { PickerTab } from "../Shared/PickerTab";
import { ClaudeDialog, KeyHint } from "./ClaudeDialog";
import { ClaudeProject, projectName } from "../../services/claude-project";
import { collapseHome } from "../../services/recent-dirs";
import { fuzzyFilter } from "../../services/fuzzy";
import { scrollIntoViewWithin } from "../../services/scroll";

/**
 * Which project the window is showing.
 *
 * `WorkspacePicker`'s shape, deliberately — two tabs and a filter on one line,
 * the folder in use ticked, a pin and a *Forget* on every row that may have
 * one. It is not the same component because the rows carry different things
 * (live conversations rather than open tabs) and because the editor's picker is
 * inside the lazily-loaded editor bundle, which this must not pull in.
 *
 * Each row is a folder name over its path, which is what makes a project with
 * no name of its own legible: two checkouts of one repository are both called
 * `api`, and the line underneath is how you tell them apart.
 *
 * **Favourites earns its tab here the way it did there.** The pin has existed
 * on these rows since the list was written and did nothing but sort — so once
 * a few months of projects had accumulated, the thing it was for, *get me back
 * to the two I actually work in*, was still a scroll.
 */

interface ProjectPickerProps {
  projects: ClaudeProject[];
  activeProjectId: string | null;
  /** Live conversation counts, by project id. */
  liveCounts: Record<string, number>;
  onOpen: (id: string) => void;
  onNew: () => void;
  onForget: (id: string) => void;
  onTogglePinned: (id: string) => void;
  onClose: () => void;
}

export function ProjectPicker({
  projects,
  activeProjectId,
  liveCounts,
  onOpen,
  onNew,
  onForget,
  onTogglePinned,
  onClose,
}: ProjectPickerProps) {
  const [filter, setFilter] = useState("");
  const [tab, setTab] = useState<"all" | "favorites">("all");
  const [selected, setSelected] = useState(0);
  const listRef = useRef<HTMLDivElement>(null);

  const pinnedCount = projects.filter((project) => project.pinned).length;

  const rows = useMemo(() => {
    const ordered = [...projects].sort(
      (a, b) => Number(b.pinned) - Number(a.pinned) || b.lastUsedAt - a.lastUsedAt
    );
    const scoped = tab === "favorites" ? ordered.filter((p) => p.pinned) : ordered;
    const query = filter.trim();
    if (!query) return scoped;
    // Matched against the whole path, not just the folder name: `src/api` and
    // `web/api` are told apart by what is in front of them. Ranked rather than
    // ordered, because once you have typed something the best match is the one
    // you want at the top, pinned or not.
    return fuzzyFilter(scoped, query, (project) => project.root, scoped.length).map(
      (hit) => hit.item
    );
  }, [projects, filter, tab]);

  useEffect(() => setSelected(0), [filter, tab]);

  useEffect(() => {
    const row = listRef.current?.querySelector<HTMLElement>(`[data-row="${selected}"]`);
    scrollIntoViewWithin(listRef.current, row);
  }, [selected]);

  const choose = (project: ClaudeProject) => {
    if (project.id !== activeProjectId) onOpen(project.id);
    onClose();
  };

  const onKeyDown = (e: React.KeyboardEvent) => {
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
        if (rows[selected]) choose(rows[selected]);
        break;
      case "Backspace":
      case "Delete": {
        /*
          Only with a modifier — plain Backspace belongs to the filter field —
          and never a project with a conversation running in it, which is the
          one thing that protects a project anywhere in this window.
        */
        const row = rows[selected];
        if ((e.metaKey || e.ctrlKey) && row && !liveCounts[row.id]) {
          e.preventDefault();
          onForget(row.id);
        }
        break;
      }
    }
  };

  return (
    <ClaudeDialog
      title="Projects"
      shape="list"
      onClose={onClose}
      onKeyDown={onKeyDown}
      footer={
        <>
          <KeyHint keys={["⌘", "⌫"]}>forget</KeyHint>
          <div className="flex-1 min-w-[8px]" />
          <KeyHint keys={["↑", "↓"]}>choose</KeyHint>
          <KeyHint keys={["↵"]}>open</KeyHint>
          <button
            className="editor-dialog-btn primary flex items-center gap-1.5 px-3 py-1.5 rounded-md text-[11px] font-medium shrink-0"
            onClick={() => {
              onNew();
              onClose();
            }}
          >
            <FolderPlus size={12} />
            New project…
          </button>
        </>
      }
    >
      {/* The two tabs and the filter on one line, as the editor's Workspaces
          has them: they are the same kind of thing — both narrow the list —
          so they share a line, and the rows start where the eye already is. */}
      <div className="editor-workspace-bar flex items-center gap-1.5 px-3.5 py-2.5 shrink-0">
        <PickerTab
          active={tab === "all"}
          onClick={() => setTab("all")}
          label="All"
          count={projects.length}
        />
        <PickerTab
          active={tab === "favorites"}
          onClick={() => setTab("favorites")}
          label="Favourites"
          count={pinnedCount}
          icon={<Star size={11} className={tab === "favorites" ? "fill-current" : ""} />}
        />

        {/*
          The filter keeps focus the whole time the dialog is open — the arrow
          keys are handled above it — which is what makes `aria-activedescendant`
          right here: focus never moves, so a reader is told which row is
          current rather than left to infer it.
        */}
        <div className="editor-workspace-find flex items-center gap-1.5 flex-1 min-w-0">
          <Search size={11} className="shrink-0" />
          <input
            autoFocus
            value={filter}
            onChange={(e) => setFilter(e.target.value)}
            onPaste={(e) => e.stopPropagation()}
            placeholder="Filter projects…"
            spellCheck={false}
            role="combobox"
            aria-expanded
            aria-controls="claude-project-list"
            aria-activedescendant={rows[selected] ? `claude-project-row-${selected}` : undefined}
            aria-label="Filter projects"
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
        id="claude-project-list"
        role="listbox"
        aria-label="Projects"
        className="flex-1 min-h-0 overflow-y-auto py-1"
      >
        {rows.map((project, index) => {
          const live = liveCounts[project.id] ?? 0;
          const isCurrent = project.id === activeProjectId;
          return (
            <div
              key={project.id}
              id={`claude-project-row-${index}`}
              data-row={index}
              role="option"
              aria-selected={index === selected}
              className={`editor-workspace-item group flex items-center gap-2.5 px-3.5 py-2 ${
                index === selected ? "selected" : ""
              } ${isCurrent ? "current" : ""}`}
              onMouseEnter={() => setSelected(index)}
            >
              <button
                className="flex items-center gap-2.5 flex-1 min-w-0 text-left"
                onClick={() => choose(project)}
                /* What opening one does, where it is about to be done: a
                   project that is not on the bench is put there, which is the
                   fact the old footer spent its only line on. */
                title={`${project.root}\n${
                  isCurrent ? "On screen now" : "Opens it, and adds it to Working on"
                }`}
              >
                {/* A folder for every row, a tick on the one on screen: the
                    gutter held the tick alone, so every other row opened with
                    a hole the width of an icon. */}
                <span className="w-3.5 shrink-0 flex items-center">
                  {isCurrent ? (
                    <Check size={12} className="editor-workspace-check" />
                  ) : (
                    <Folder size={12} className="editor-workspace-icon" />
                  )}
                </span>
                <span className="flex flex-col min-w-0">
                  <span className="text-[12px] truncate">{projectName(project)}</span>
                  <span className="editor-workspace-path text-[10px] truncate">
                    {collapseHome(project.root)}
                  </span>
                </span>
              </button>

              {/* Fixed slots rather than a cluster that packs itself: the
                  count is absent on a quiet project and Forget is absent on a
                  busy one, so without them the stars sat in a different place
                  on every row. */}
              <span className="editor-workspace-slot tabs">
                {live > 0 ? (
                  <span
                    className="claude-live-count text-[10px]"
                    title={`${live} running ${live === 1 ? "conversation" : "conversations"}`}
                  >
                    <span className="claude-dot live" />
                    {live}
                  </span>
                ) : null}
              </span>

              <button
                className={`editor-workspace-star p-1 rounded shrink-0 ${
                  project.pinned ? "on" : ""
                }`}
                onClick={() => onTogglePinned(project.id)}
                title={project.pinned ? "Remove from favourites" : "Add to favourites"}
                aria-pressed={project.pinned ?? false}
                aria-label={
                  project.pinned
                    ? `Unpin ${projectName(project)}`
                    : `Pin ${projectName(project)}`
                }
              >
                <Star size={12} className={project.pinned ? "fill-current" : ""} />
              </button>

              {/*
                Forgetting is the permanent one, and the only one on this list:
                the project record goes, and with it the folder set and the
                conversations Figylo was tracking. The folders and every
                transcript stay on disk, so the work survives — but the project
                as a thing you can reopen does not. *Closing* a project is the
                other action entirely, and lives in the navigator.

                A running conversation is what protects a project here:
                forgetting one whose process is still alive would leave a pty
                nothing can reach.
              */}
              <span className="editor-workspace-slot forget">
                {live === 0 && (
                  <button
                    className="editor-workspace-remove p-1 rounded"
                    onClick={() => onForget(project.id)}
                    title="Forget this project for good — the folders and transcripts are not touched"
                    aria-label={`Forget ${projectName(project)}`}
                  >
                    {/* The word before the icon: the slot is right-aligned, so
                        this is what keeps the bin in the same place whether
                        the row is in play or not. */}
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
              ? "No projects match that."
              : tab === "favorites"
                ? "No favourites yet — star a project to pin it here."
                : "No projects yet."}
          </div>
        )}
      </div>
    </ClaudeDialog>
  );
}
