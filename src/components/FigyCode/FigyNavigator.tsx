import { useMemo } from "react";
import { ChevronRight, FolderOpen, Plus, X } from "lucide-react";

import { projectLabel } from "../../services/figycode-projects";
import { laneOf, MAX_LANES, type OpenLane } from "../../services/figycode-lanes";
/*
  The two naming helpers, from the window that needed them first.

  `parentSegment` and `ambiguousNames` take a path and a list of things with
  a `root`, which is what an open lane is — nothing about either of them is
  about Claude Code. Importing beats a second copy that would answer "which
  of these two `api` rows is which" slightly differently in each window.
*/
import { ambiguousNames, parentSegment } from "../../services/claude-project";
import type { Lane } from "../../services/figycode-agent";
import type { LaneReport } from "./FigyLane";

/**
 * The bench: every project the harness has open, and what each is doing.
 *
 * This is the window's answer to "where am I, and what else is running", and
 * the whole point of the feature it belongs to. Before it there was one
 * project, chosen from a folder button on the title bar, and opening another
 * ended the conversation you were in — so the window could show you one thing
 * at a time, and the question this column answers could not be asked.
 *
 * A row is a project and a conversation at once, because in this window they
 * are the same thing: one lane, one session, one transcript. That is what
 * makes this flatter than `ClaudeNavigator`, which hangs conversations under
 * their project — there, a project is a folder you start conversations in;
 * here, opening a folder *is* starting one. Earlier conversations in the
 * folder are still reachable, from `/resume` inside the lane, where the list
 * is already per project.
 *
 * Nothing here holds state. What is open, which is on screen and what happens
 * on a click all belong to `FigyCodeModal`, which owns the lanes; this draws
 * what it is handed and reports clicks back.
 */

interface FigyNavigatorProps {
  width: number;
  lanes: OpenLane[];
  activeSlot: number | null;
  /** What each lane is doing, by its address. Absent until it reports. */
  reports: Partial<Record<Lane, LaneReport>>;
  onShow: (slot: number) => void;
  onClose: (slot: number) => void;
  /** The picker, which is the only way to a folder nothing knows about. */
  onBrowse: () => void;
  /** How this platform spells the chord that opens it. */
  browseChord: string;
}

export function FigyNavigator({
  width,
  lanes,
  activeSlot,
  reports,
  onShow,
  onClose,
  onBrowse,
  browseChord,
}: FigyNavigatorProps) {
  /** The names that need the folder above them to be told apart. */
  const ambiguous = useMemo(() => ambiguousNames(lanes), [lanes]);
  const full = lanes.length >= MAX_LANES;

  return (
    <nav className="figy-nav flex flex-col shrink-0 min-h-0" style={{ width }} aria-label="Projects">
      <div className="figy-nav-head flex items-center shrink-0">
        {/*
          A heading, not a disclosure. `ClaudeNavigator` lets you collapse its
          list because that list grows — a project there holds conversations
          and history under it. This one is as tall as the number of projects
          open, and a control that hides eight rows at most is a control that
          hides the thing you are looking at.
        */}
        <span className="figy-nav-heading flex-1 min-w-0 truncate px-1.5">Working on</span>
        <button
          className="editor-icon-btn p-1 rounded"
          onClick={onBrowse}
          disabled={full}
          title={
            full
              ? `${MAX_LANES} projects is the most that can be open at once — close one first`
              : `Open a project (${browseChord})`
          }
          aria-label="Open a project"
        >
          <Plus size={12} />
        </button>
      </div>

      {/*
        Plain buttons, deliberately.

        The obvious markup is `role="tree"`, and it would be a lie: ARIA's tree
        contract is a single tab stop with arrow keys moving a roving focus,
        and this column does not do that. A labelled `nav` of ordinary buttons
        is what it is — every row a real tab stop, `aria-current` saying which
        project you are in.
      */}
      <div className="figy-nav-scroll flex-1 min-h-0 overflow-y-auto">
        {lanes.length === 0 && (
          <div className="figy-nav-note">
            No project open. Open one to start a conversation in it.
          </div>
        )}

        {lanes.map((lane) => {
          const isActive = lane.slot === activeSlot;
          const report = reports[laneOf(lane.slot)];
          const name = projectLabel(lane.root);
          const running = report?.running === true;
          const waiting = report?.waiting === true;

          return (
            <div
              key={lane.slot}
              className={`figy-proj group flex items-center ${isActive ? "active" : ""}`}
            >
              {/*
                A mark, not a control. There is nothing under a row here to
                open, and the column holds it so that every name starts at the
                same pixel as the ones in the window next door.
              */}
              <span
                className={`figy-proj-twisty shrink-0 ${isActive ? "open" : ""}`}
                aria-hidden="true"
              >
                <ChevronRight size={11} />
              </span>

              <button
                className="figy-proj-main flex items-center gap-1.5 flex-1 min-w-0 text-left"
                onClick={() => onShow(lane.slot)}
                aria-current={isActive}
                /*
                  Everything the row cannot say in one line: where the folder
                  is, what the conversation is called, and what it is doing.
                  A second line under every name is 9px of truncated path on
                  the heaviest row in the column, which is the treatment this
                  tooltip exists to avoid.
                */
                title={[
                  lane.root,
                  report?.title ?? "New conversation",
                  waiting ? "Waiting for your answer" : running ? "Running" : null,
                ]
                  .filter(Boolean)
                  .join("\n")}
              >
                <span className="figy-proj-name truncate">{name}</span>
                {ambiguous.has(name) && (
                  <span className="figy-proj-where truncate">{parentSegment(lane.root)}</span>
                )}
              </button>

              {/*
                A slot, so the right edge holds still. The dot comes and goes
                as turns start and stop, and without a width of its own every
                name would re-truncate each time one did.
              */}
              <span className="figy-proj-slot">
                {waiting ? (
                  <span className="figy-dot wants-you" title="Waiting for your answer" />
                ) : running ? (
                  <span className="figy-dot live" title="A turn is in progress" />
                ) : null}
              </span>

              <button
                className="figy-proj-close shrink-0"
                onClick={() => onClose(lane.slot)}
                title={
                  running
                    ? "Close — stops the turn and ends this conversation. The folder is kept."
                    : "Close — ends this conversation. The folder is kept in your projects."
                }
                aria-label={`Close ${name}`}
              >
                <X size={11} />
              </button>
            </div>
          );
        })}
      </div>

      <button
        className="figy-nav-foot flex items-center gap-2 shrink-0 w-full text-left"
        onClick={onBrowse}
        title={`All projects (${browseChord})`}
      >
        <FolderOpen size={11} className="opacity-70 shrink-0" />
        <span className="flex-1 truncate">All projects…</span>
        <span className="figy-kbd shrink-0">{browseChord}</span>
      </button>
    </nav>
  );
}
