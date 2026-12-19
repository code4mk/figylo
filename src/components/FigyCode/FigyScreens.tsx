/**
 * The welcome screen, and the two dialogs that are views rather than
 * settings: what this folder has worked on, and what this session has
 * spent.
 *
 * Both used to take over the body, which was the same mistake the
 * settings screen made. Looking at what a session cost is not leaving
 * the conversation — it is looking at something *about* the
 * conversation — and coming back from it should not be an action. They
 * are dialogs now, over a transcript that stays where it was, and they
 * share the frame in `FigyDialog.tsx` with the settings.
 *
 * There used to be one more, `/rewind`, over an invented list of
 * checkpoints. Rewinding means a snapshot of the working tree per turn and
 * nothing here takes one, so the screen went with the rest of the fiction.
 */

import { useEffect, useMemo, useRef, useState } from "react";
import {
  FolderOpen,
  FolderPlus,
  FolderSearch,
  MessageSquare,
  Pencil,
  Search,
  Trash2,
  X,
} from "lucide-react";
import { collapseHome } from "../../services/recent-dirs";
import { AGENT_NAME } from "../../services/figycode-prompt";
import { HarnessMark } from "../Shared/HarnessMark";
import { Dialog, Hint } from "./FigyDialog";
import { projectLabel, type FigyProject } from "../../services/figycode-projects";
import { formatCost, formatTokens } from "../../services/figycode-blocks";
import { grantInWords } from "../../services/figycode-risk";
import type { Conversation, Lane, ProjectRules, Totals } from "../../services/figycode-agent";
import { RulesEditor } from "./FigyPermissions";
import {
  RESUME_EMPTY,
  RESUME_NOTE,
  USAGE_EMPTY,
  USAGE_TITLE,
  cacheWord,
  conversationRow,
  usageView,
} from "../../services/figycode-views";
import type { DirCount } from "../../services/figycode-files";

/* ─── Start ───────────────────────────────────────────────────────────────── */

/**
 * The first screen, and the only one that has to say two true things at
 * once: which folder this is, and whether there is a model behind the box.
 *
 * Both are facts it can stand behind — the folder was chosen through the OS
 * dialog, and the backend either has a key or does not. Nothing
 * here is decorative, which is a change: it used to greet the user by an
 * invented name and list conversations that had never happened.
 */
export function Welcome({
  root,
  index,
  model,
  configured,
  rules,
  others,
  earlier,
  onPick,
  inDialog,
  onBrowse,
  onConfigure,
  onResume,
}: {
  root: string | null;
  index: { files: number; folders: number; truncated: boolean } | null;
  model: string;
  configured: boolean;
  /** What this project tells the agent, and what it costs to tell it. */
  rules: ProjectRules | null;
  others: FigyProject[];
  /** How many conversations this folder has had, for the one line about them. */
  earlier: number;
  /**
   * Inside the project dialog rather than on the empty transcript.
   *
   * The card is the same — that is the point of `/project`, which is
   * "show me what the window said when it opened" — but the keyboard
   * hints under it are not. They teach the composer, and in a dialog
   * the composer is behind you.
   */
  inDialog?: boolean;
  /**
   * Switching folder, where the surface owns its folder at all.
   *
   * Absent in the editor's agent column, which works on whatever the
   * editor has open: "choose one…" there would either do nothing or
   * move the editor out from under the buffers somebody is editing.
   * The controls are left out rather than disabled — one that can
   * never be used here is not a state, it is clutter.
   */
  onPick?: (root: string) => void;
  onBrowse?: () => void;
  onConfigure: () => void;
  onResume: () => void;
}) {
  return (
    <div className={`figy-welcome ${inDialog ? "in-dialog" : ""}`}>
      <div className="figy-card figy-welcome-card">
        <div className="figy-welcome-left">
          {/*
            The service's own mark, not a letter in a tinted box.

            This was an italic `ƒ` on an accent gradient, which is the
            placeholder you draw before there is a logo — and there is one
            now. It is the same mark the header, the dock and the welcome
            grid draw, from the same file, so the window opens with the
            thing the rest of the app has been calling it by.
          */}
          <div className="figy-welcome-mark">
            <HarnessMark size={36} />
          </div>
          {/*
            The name comes from the catalogue, not from here.

            This said `FigyCode` — the name of the folder these files
            live in — while the menu that opens this window, the window's
            own `aria-label` and Settings all said **Figy Harness**,
            which is the name the catalogue has carried all along. One
            service under two names, and the one a new person met first
            was the one nothing else in the app agreed with.

            `ServiceTitle` was written for exactly this and its comment
            says so. The welcome card is not a header, so it takes the
            name rather than the component — but from the same place, so
            a rename stays one edit.
          */}
          <div className="figy-welcome-name">{AGENT_NAME}</div>
          <div className="figy-welcome-version">0.1</div>
          <p className="figy-welcome-copy">
            Ask for a change, a fix, or an explanation. {AGENT_NAME} reads the folder, edits
            files and runs commands — and asks before anything that changes or runs.
          </p>
        </div>

        <div className="figy-welcome-right">
          <div className="figy-welcome-check">
            <span className="figy-welcome-check-label">folder</span>
            {root ? (
              <span className="figy-welcome-check-detail truncate" title={root}>
                {collapseHome(root)}
              </span>
            ) : onBrowse ? (
              <button type="button" className="figy-link" onClick={onBrowse}>
                choose one…
              </button>
            ) : (
              <span className="figy-welcome-check-detail dim">none open</span>
            )}
          </div>

          <div className="figy-welcome-check">
            <span className="figy-welcome-check-label">files</span>
            <span className="figy-welcome-check-detail">
              {index ? (
                <>
                  {index.files.toLocaleString()} files · {index.folders.toLocaleString()} folders
                  {index.truncated && " · indexed to the limit"}
                  <span className="figy-sub"> · mention them with @</span>
                </>
              ) : (
                <span className="dim">indexing…</span>
              )}
            </span>
          </div>

          {/*
            The one thing that stops the window working, said where it will
            be read rather than discovered on the first message.
          */}
          <div className="figy-welcome-check">
            <span className="figy-welcome-check-label">model</span>
            <span className="figy-welcome-check-detail">
              {configured ? (
                model
              ) : (
                <button type="button" className="figy-link" onClick={onConfigure}>
                  not set up yet — add a provider
                </button>
              )}
            </span>
          </div>

          {/*
            Rules the project wrote down, said out loud.

            The whole argument for reading them from a file rather than
            letting the agent keep notes to itself is that behaviour
            should be reviewable — which means the window has to admit
            when there are some, name the file, and say what carrying
            them costs on every turn.
          */}
          <div className="figy-welcome-check">
            <span className="figy-welcome-check-label">rules</span>
            <span className="figy-welcome-check-detail">
              {rules ? (
                <>
                  {rules.name}
                  <span className="figy-sub">
                    {" "}
                    · ~{formatTokens(rules.tokens)} tokens on every turn
                    {rules.truncated && " · cut at the limit"}
                  </span>
                </>
              ) : (
                <span className="dim">
                  none — add a FIGY.md and it is read into every conversation
                </span>
              )}
            </span>
          </div>

          {/*
            A restart used to end a conversation, so there was nothing to
            say here. Now there is, and it is said on the screen somebody
            is already looking at rather than left behind a slash command.
          */}
          {earlier > 0 && (
            <>
              <div className="figy-welcome-resume-head">earlier here</div>
              <button type="button" className="figy-welcome-resume" onClick={onResume}>
                <MessageSquare size={11} className="figy-welcome-resume-icon" />
                <span className="figy-welcome-resume-title">
                  {earlier} {earlier === 1 ? "conversation" : "conversations"}
                </span>
                <span className="figy-welcome-resume-when">carry one on…</span>
              </button>
            </>
          )}

          {onPick && others.length > 0 && (
            <>
              <div className="figy-welcome-resume-head">switch to</div>
              {others.map((other) => (
                <button
                  key={other.root}
                  type="button"
                  className="figy-welcome-resume"
                  onClick={() => onPick(other.root)}
                  title={other.root}
                >
                  <FolderOpen size={11} className="figy-welcome-resume-icon" />
                  <span className="figy-welcome-resume-title">{projectLabel(other.root)}</span>
                  <span className="figy-welcome-resume-when truncate">
                    {collapseHome(other.root)}
                  </span>
                </button>
              ))}
            </>
          )}

          {onBrowse && (
            <button type="button" className="figy-welcome-resume" onClick={onBrowse}>
              <FolderSearch size={11} className="figy-welcome-resume-icon" />
              <span className="figy-welcome-resume-title">Open another folder…</span>
            </button>
          )}
        </div>
      </div>

      {!inDialog && (
      <div className="figy-welcome-hints">
        <span className="figy-key">@</span> mention files
        <span className="figy-sub">·</span>
        <span className="figy-key accent">/</span> commands
        <span className="figy-sub">·</span>
        <span className="figy-key accent">shift+tab</span> plan mode
        <span className="figy-sub">·</span>
        <span className="figy-key accent">esc</span> interrupt
      </div>
      )}
    </div>
  );
}

/* ─── /project ────────────────────────────────────────────────────────────── */

/**
 * Everything about the folder, on demand.
 *
 * It is the first screen, reopened. That window said four true things
 * — which folder, how much of it is indexed, which model, what rules
 * it carries — and then the first message replaced it for ever. They
 * do not stop being the things you need to check; they stop being
 * visible.
 *
 * And one thing the first screen cannot say, because it is about a
 * decision made later: the folders this project may **also** reach.
 * Those were chips in the status bar, which is a bar for reporting
 * and not for granting — nine grey pixels to say "the agent may write
 * here too", with no room to explain it and no way to take it back.
 */
export function ProjectDialog({
  root,
  index,
  model,
  configured,
  rules,
  others,
  earlier,
  extraDirs,
  counts,
  onPick,
  onBrowse,
  onConfigure,
  onResume,
  onAddDir,
  onRemoveDir,
  onClose,
}: {
  root: string | null;
  index: { files: number; folders: number; truncated: boolean } | null;
  model: string;
  configured: boolean;
  rules: ProjectRules | null;
  others: FigyProject[];
  earlier: number;
  /** Folders this project may also reach. */
  extraDirs: string[];
  /**
   * How much is in each, by path. Absent while it is being counted,
   * which a large folder takes a second or two to do.
   */
  counts: Record<string, DirCount | null>;
  /**
   * Switching folder, and widening what this one reaches.
   *
   * Absent when the surface does not own its folder — the editor's
   * agent column works on whatever is open in the editor, and a
   * "Choose a folder" button there would either do nothing or move the
   * editor out from under the buffers somebody has open. The whole
   * group is left out rather than shown disabled: a control that is
   * never going to be usable here is not a state, it is clutter.
   */
  onPick?: (root: string) => void;
  onBrowse?: () => void;
  onConfigure: () => void;
  onResume: () => void;
  onAddDir?: () => void;
  onRemoveDir?: (dir: string) => void;
  onClose: () => void;
}) {
  /*
    Which folder is being asked about, if any.

    Removing one is not dangerous and it is not nothing: it takes away
    an access the agent currently has, and the row it lives on is two
    pixels from a count that changes under it. One click is how you
    revoke the wrong folder and only find out when the next turn says
    it cannot read something.

    Asked inline rather than in a dialog of its own. A modal inside a
    modal is two Escape keys deep, and this window already has a rule
    about Escape that somebody has just learned.
  */
  const [confirming, setConfirming] = useState<string | null>(null);

  return (
    <Dialog title="Project" onClose={onClose}>
      <div className="figy-dialog-body">
        <Welcome
          inDialog
          root={root}
          index={index}
          model={model}
          configured={configured}
          rules={rules}
          others={others}
          earlier={earlier}
          onPick={
            onPick &&
            ((picked) => {
              onClose();
              onPick(picked);
            })
          }
          onBrowse={
            onBrowse &&
            (() => {
              onClose();
              onBrowse();
            })
          }
          onConfigure={() => {
            onClose();
            onConfigure();
          }}
          onResume={() => {
            onClose();
            onResume();
          }}
        />

        {/* Only where the folder set is this surface's to change. The
            editor's column reads it and cannot add to it. */}
        {root && onAddDir && onRemoveDir && (
          <div className="figy-extra">
            <div className="figy-extra-head">
              <span>Also reachable</span>
              <button className="figy-extra-add" onClick={onAddDir}>
                <FolderPlus size={11} />
                Add a folder
              </button>
            </div>

            {extraDirs.length === 0 ? (
              <div className="figy-extra-empty">
                Only this folder. The agent cannot read or write outside it.
              </div>
            ) : (
              extraDirs.map((dir) => {
                const count = counts[dir];
                if (confirming === dir) {
                  return (
                    <div className="figy-extra-row confirming" key={dir}>
                      <span className="figy-extra-ask truncate">
                        {/*
                          What it does, and — just as important —
                          what it does not. "Remove folder" reads as
                          "delete folder" to anybody who has not
                          written this code.
                        */}
                        Stop the agent reading and writing{" "}
                        <strong>{collapseHome(dir)}</strong>? Nothing on disk is touched.
                      </span>
                      <button
                        type="button"
                        className="figy-extra-no"
                        onClick={() => setConfirming(null)}
                      >
                        Keep
                      </button>
                      <button
                        type="button"
                        className="figy-extra-yes"
                        onClick={() => {
                          setConfirming(null);
                          onRemoveDir(dir);
                        }}
                      >
                        Remove
                      </button>
                    </div>
                  );
                }
                return (
                  <div className="figy-extra-row" key={dir}>
                    <FolderOpen size={11} className="figy-extra-icon" />
                    <span className="figy-extra-path truncate" title={dir}>
                      {collapseHome(dir)}
                    </span>
                    {/*
                      The same two numbers the project itself shows.
                      "The agent may also reach here" is a different
                      sentence when here is four files and when it is
                      forty thousand.
                    */}
                    <span className="figy-extra-count">
                      {count === undefined ? (
                        <span className="dim">counting…</span>
                      ) : count === null ? (
                        <span className="dim">unreadable</span>
                      ) : (
                        <>
                          {count.files.toLocaleString()} files ·{" "}
                          {count.folders.toLocaleString()} folders
                          {count.truncated && "+"}
                        </>
                      )}
                    </span>
                    <button
                      className="figy-iconbtn"
                      onClick={() => setConfirming(dir)}
                      title="Stop the agent reaching this folder"
                      aria-label={`Remove ${collapseHome(dir)}`}
                    >
                      <Trash2 size={11} />
                    </button>
                  </div>
                );
              })
            )}
          </div>
        )}
      </div>
    </Dialog>
  );
}

/* ─── /resume ─────────────────────────────────────────────────────────────── */

/** `just now`, `14m ago`, `yesterday`, then the date. */
/**
 * The conversations this folder has had, to pick one back up.
 *
 * Two things each line has to say, because they are the two things the
 * choice turns on: what it was about, and how big it is. The second is not
 * trivia — resuming re-sends the whole conversation at full price, since
 * the provider's cache is keyed on a prefix it saw days ago.
 *
 * Filtered to this folder by the backend. A conversation about another
 * repository would be forty turns of confident, wrong context, and is
 * refused rather than listed.
 */
export function ResumeDialog({
  conversations,
  onResume,
  onRename,
  onForget,
  onClose,
}: {
  conversations: Conversation[];
  onResume: (sessionId: string) => void;
  onRename: (sessionId: string, title: string) => void;
  onForget: (sessionId: string) => void;
  onClose: () => void;
}) {
  /* Which row is being renamed, by id. One at a time: two open boxes
     is two things that could be half-typed when the dialog closes. */
  const [editing, setEditing] = useState<string | null>(null);
  /* Which row is being asked about before it is forgotten. */
  const [confirming, setConfirming] = useState<string | null>(null);
  const [query, setQuery] = useState("");
  /** The row the keyboard is on. Highlight only — it opens nothing. */
  const [picked, setPicked] = useState<string | null>(null);

  const searchRef = useRef<HTMLInputElement | null>(null);

  /**
   * The list, narrowed to what was typed.
   *
   * It searches the title, which in this list *is* the message: a
   * conversation's name is its first user message, unless somebody has
   * renamed it — in which case the name they chose is the thing they
   * will look for. The model goes in too, because "the one I ran on
   * the local Qwen" is how half of these get remembered.
   */
  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase();
    if (!needle) return conversations;
    return conversations.filter((one) =>
      `${one.title} ${one.model}`.toLowerCase().includes(needle)
    );
  }, [conversations, query]);

  /*
    Arrow keys walk the list and Enter picks it up.

    On the document and in the capture phase, like the settings dialog's
    own handler and for the same reason: the window closes whatever
    dialog is open on Escape from a listener of its own, and a list you
    are typing in has its own answer for some of these keys first.
  */
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape" && query) {
        e.stopPropagation();
        e.preventDefault();
        setQuery("");
        return;
      }
      if (editing) return;
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        if (shown.length === 0) return;
        e.preventDefault();
        const at = shown.findIndex((one) => one.sessionId === picked);
        const next =
          e.key === "ArrowDown"
            ? Math.min(at + 1, shown.length - 1)
            : Math.max(at < 0 ? 0 : at - 1, 0);
        setPicked(shown[next].sessionId);
        return;
      }
      if (e.key === "Enter" && picked && shown.some((one) => one.sessionId === picked)) {
        e.preventDefault();
        onResume(picked);
      }
    };
    document.addEventListener("keydown", onKey, true);
    return () => document.removeEventListener("keydown", onKey, true);
  }, [editing, onResume, picked, query, shown]);

  return (
    <Dialog
      /*
        Named for what you came to do, not for where the rows came from.

        "Earlier in this folder" is a true sentence about the list and a
        useless one as a title: it is an adverb and a place, so it names
        no object and promises no action. Everything in this window is in
        this folder — that is the window's own scope, and the footer
        says so with a number. What this dialog is *for* is picking a
        conversation back up, and the command that opens it is `/resume`,
        so the title and the command now say the same word.
      */
      title="Resume a conversation"
      size="list"
      onClose={onClose}
      footer={
        <>
          <span className="figy-foot-note">
            {conversations.length === 0
              ? RESUME_EMPTY
              : query.trim()
                ? `${shown.length} of ${conversations.length} shown`
                : `${conversations.length} conversation${
                    conversations.length === 1 ? "" : "s"
                  } in this folder`}
          </span>
          <div className="figy-foot-actions">
            <button type="button" className="figy-button" onClick={onClose}>
              Close
            </button>
          </div>
        </>
      }
    >
      {/*
        The search box above the list rather than inside the scroll.

        It is the first thing a folder with forty conversations in it
        needs, and the last thing a folder with two needs to see move —
        so it stays put while the rows under it come and go.
      */}
      <div className="figy-list-head">
        <div className="figy-tab-search">
          <Search size={12} className="figy-tab-search-icon" />
          <input
            ref={searchRef}
            className="figy-tab-search-input"
            value={query}
            placeholder="Search these conversations"
            spellCheck={false}
            autoFocus
            aria-label="Search these conversations"
            onChange={(e) => setQuery(e.target.value)}
            onPaste={(e) => e.stopPropagation()}
          />
          {query && (
            <button
              type="button"
              className="figy-tab-search-clear"
              onClick={() => {
                setQuery("");
                searchRef.current?.focus();
              }}
              aria-label="Clear the search"
            >
              <X size={11} />
            </button>
          )}
        </div>
        {/* The warning that used to be three lines of prose above the
            list, in the one place it is still true and none of the
            places it was in the way. */}
        <span className="figy-list-head-note">
          Resuming is not free
          <Hint>{RESUME_NOTE}</Hint>
        </span>
      </div>

      <div className="figy-dialog-body">
        {conversations.length === 0 ? (
          <div className="figy-empty">{RESUME_EMPTY}</div>
        ) : shown.length === 0 ? (
          <div className="figy-empty">Nothing here matches &ldquo;{query.trim()}&rdquo;.</div>
        ) : (
          <div className="figy-resume-list">
            {shown.map((conversation) => {
              /* The same title and the same meta line the editor
                 panel's list shows — it said "turns" where this said
                 "messages", about the same number. */
              const row = conversationRow(conversation);
              const id = conversation.sessionId;

              if (editing === id) {
                return (
                  <RenameRow
                    key={id}
                    title={row.title}
                    onDone={(title) => {
                      setEditing(null);
                      if (title && title !== row.title) onRename(id, title);
                    }}
                  />
                );
              }

              return (
                <div
                  className={`figy-resume-row ${picked === id ? "on" : ""}`}
                  key={id}
                  onDoubleClick={() => onResume(id)}
                >
                  {/*
                    Selects. It does not open.

                    It used to: the whole row was one button and a click
                    anywhere on it re-sent the conversation, which costs
                    real money on the first message. A list you cannot
                    read without buying something is a list people stop
                    opening — so picking a row now only highlights it,
                    and the one thing that spends is a button that says
                    what it does. Double-click still resumes, for whoever
                    had learned the old gesture.
                  */}
                  <button
                    type="button"
                    className="figy-resume-open"
                    onClick={() => setPicked(id)}
                    aria-pressed={picked === id}
                    title={row.title}
                  >
                    <MessageSquare size={12} className="figy-resume-icon" />
                    <span className="figy-resume-text">
                      <span className="figy-resume-title truncate">{row.title}</span>
                      <span className="figy-resume-meta">
                        {row.meta}
                        {conversation.model && ` · ${conversation.model}`}
                      </span>
                    </span>
                  </button>

                  {confirming === id ? (
                    /* Asked on the row, not in a window of its own: the
                       thing being forgotten is the line you are looking
                       at, and a dialog over a dialog would hide it. */
                    <div className="figy-resume-actions">
                      <span className="figy-resume-ask">Forget it?</span>
                      <button
                        type="button"
                        className="figy-button"
                        onClick={() => setConfirming(null)}
                      >
                        Keep
                      </button>
                      <button
                        type="button"
                        className="figy-button danger"
                        onClick={() => {
                          setConfirming(null);
                          onForget(id);
                        }}
                      >
                        Forget
                      </button>
                    </div>
                  ) : (
                    <div className="figy-resume-actions">
                      <button
                        type="button"
                        className="figy-button"
                        onClick={() => onResume(id)}
                        title="Pick this conversation up — the first message re-sends all of it"
                      >
                        Resume
                      </button>
                      {/*
                        Renaming, for the conversation whose name the
                        model got wrong — or the one somebody thinks of
                        by a name nothing in its first turn would have
                        produced.
                      */}
                      <button
                        type="button"
                        className="figy-iconbtn"
                        onClick={() => setEditing(id)}
                        title="Rename this conversation"
                        aria-label={`Rename ${row.title}`}
                      >
                        <Pencil size={11} />
                      </button>
                      <button
                        type="button"
                        className="figy-iconbtn danger"
                        onClick={() => setConfirming(id)}
                        title="Forget this conversation"
                        aria-label={`Forget ${row.title}`}
                      >
                        <Trash2 size={11} />
                      </button>
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </Dialog>
  );
}

/**
 * One row, while its name is being typed.
 *
 * Its own component so the text is its own state: held in the dialog it
 * would be one `editing` value doing two jobs, and every keystroke
 * would redraw every other row in the list.
 *
 * Enter keeps it, Escape and clicking away drop it — the three gestures
 * everything else in this window uses, so nothing has to be learned
 * here. Blur commits rather than cancels, because the commonest way to
 * finish typing in a box is to click somewhere else, and a rename that
 * vanished when you did that would be a rename you had to do twice.
 */
function RenameRow({ title, onDone }: { title: string; onDone: (title: string) => void }) {
  const [text, setText] = useState(title);
  /* So Escape's answer is not undone by the blur that follows it. */
  const [done, setDone] = useState(false);

  const finish = (keep: boolean) => {
    if (done) return;
    setDone(true);
    onDone(keep ? text.trim() : "");
  };

  return (
    <div className="figy-resume-row editing">
      <input
        className="figy-resume-input"
        value={text}
        autoFocus
        onChange={(e) => setText(e.target.value)}
        onBlur={() => finish(true)}
        onKeyDown={(e) => {
          if (e.key === "Enter") {
            e.preventDefault();
            finish(true);
          } else if (e.key === "Escape") {
            e.preventDefault();
            /* Stopped here, or the dialog takes it as "close me" and
               the list goes away under the thing being renamed. */
            e.stopPropagation();
            finish(false);
          }
        }}
        aria-label="Conversation name"
      />
    </div>
  );
}

/* ─── /usage ──────────────────────────────────────────────────────────────── */

/**
 * What the session has spent, and the one number that says whether the
 * caching is working.
 *
 * A hit rate below ~70% over a long session is a bug to go and find, not a
 * figure to tune — so it is given a sentence rather than left as a
 * percentage nobody knows how to read.
 */
export function UsageDialog({ totals, onClose }: { totals: Totals; onClose: () => void }) {
  /*
    Every figure, label, order and footnote comes from `usageView`,
    which the editor panel's spend view renders too. They used to
    compute their own and leave out different things — this one had the
    turn count and the spend total, that one did not, so the two
    screens about one session added up differently.
  */
  const view = usageView(totals);

  if (view.turns === 0) {
    return (
      <Dialog title={USAGE_TITLE} size="list" onClose={onClose}>
        <div className="figy-dialog-body">
          <div className="figy-empty">{USAGE_EMPTY}</div>
        </div>
      </Dialog>
    );
  }

  return (
    <Dialog
      /*
        Named for the number it leads with.

        "Tokens and spend" put two things on an equal footing and led
        with neither: the headline figure was the dollar total and the
        token count was a footnote under the turn counter, three tiles
        along. Tokens are what somebody opens this to see — the bill
        follows from them, and on a local model there is no bill at
        all and the screen was headed by `$0.00`.
      */
      title={USAGE_TITLE}
      size="list"
      onClose={onClose}
      footer={
        <>
          <span className="figy-foot-note">
            This conversation only. {view.turns} turn{view.turns === 1 ? "" : "s"} ·{" "}
            {formatTokens(view.tokens.perTurn)} tokens a turn
          </span>
          <div className="figy-foot-actions">
            <button type="button" className="figy-button" onClick={onClose}>
              Close
            </button>
          </div>
        </>
      }
    >
      <div className="figy-dialog-body">
        {/*
          The number somebody opened this for, at the size of the
          question. Everything below it is that number taken apart:
          first how it splits, then what it cost.
        */}
        <div className="figy-usage-hero">
          <span className="figy-usage-total">{formatTokens(view.tokens.all)}</span>
          <span className="figy-usage-unit">
            tokens
            <Hint>
              Everything that crossed the wire this conversation: what was sent up each
              turn plus what came back. Input dominates, because every turn re-sends the
              whole conversation — which is why the cached share below is where nearly all
              of the saving is.
            </Hint>
          </span>
          <span className="figy-usage-split">
            {formatTokens(view.tokens.input)} in · {formatTokens(view.tokens.output)} out
          </span>
        </div>

        {/*
          Input against output, to scale. The point it makes in one
          glance is the one the note used to make in a sentence: output
          is a rounding error, and almost all of what you pay for is the
          conversation being re-sent.
        */}
        <div className="figy-context-bar" role="img" aria-label="Where the tokens went">
          {view.flow
            .filter((one) => one.tokens > 0)
            .map((one) => (
              <span
                key={one.key}
                className={`figy-context-slice ${one.key}`}
                style={{ flexGrow: one.share }}
                title={`${formatTokens(one.tokens)} ${one.label.toLowerCase()}`}
              />
            ))}
        </div>

        <table className="figy-table figy-table-plain">
          <tbody>
            {view.flow.map((one) => (
              <tr key={one.key}>
                <td>
                  <span className={`figy-context-key ${one.key}`} /> {one.label}
                </td>
                <td className="num">{formatTokens(one.tokens)}</td>
                <td className="num figy-table-dim">{Math.round(one.share * 100)}%</td>
              </tr>
            ))}
          </tbody>
        </table>

        {/*
          The three supporting figures, under the headline rather than
          beside it: the cache rate is a verdict on the split above, and
          the money is a consequence of the count.
        */}
        <div className="figy-figures">
          {/*
            Neither good nor warn when there is nothing to judge. A tint
            is a verdict, and "the endpoint did not say" is not one.
          */}
          <div
            className={`figy-figure ${
              view.hitRate === null ? "" : view.healthy ? "good" : "warn"
            }`}
          >
            <span className="figy-figure-value">
              {view.hitRate === null ? "—" : `${view.hitRate}%`}
            </span>
            <span className="figy-figure-label">read from cache</span>
            <span className="figy-figure-note">{cacheWord(totals)}</span>
          </div>
          <div className="figy-figure">
            <span className="figy-figure-value">{formatTokens(view.tokens.fresh)}</span>
            <span className="figy-figure-label">sent fresh</span>
            <span className="figy-figure-note">paid for at full price</span>
          </div>
          <div className="figy-figure">
            <span className="figy-figure-value">{formatCost(view.total)}</span>
            <span className="figy-figure-label">spent</span>
            <span className="figy-figure-note">{formatCost(view.perTurn)} a turn</span>
          </div>
        </div>

        <div className="figy-dialog-section">
          <div className="figy-dialog-section-head">Spend</div>
          <table className="figy-table figy-table-plain">
            <tbody>
              {view.spend.map((one) => (
                <tr key={one.key} className={one.total ? "figy-table-total" : ""}>
                  <td>
                    {one.label}
                    {one.note && <span className="figy-table-sub">{one.note}</span>}
                  </td>
                  <td className="num">{formatCost(one.cost)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>

        {view.largest && (
          <div className="figy-dialog-note muted">
            Largest single tool result: <strong>{formatTokens(view.largest.tokens)}</strong> tokens
            — {view.largest.note}.
          </div>
        )}

        {view.verdict && (
          /*
            The title said "39% read from cache — too low" and the body
            then opened with "read from cache. Below about 70%…" — the
            same four words twice, two lines apart, because the body was
            written back when the title was only the figure.

            The figure is already the tile above and the card is already
            about the cache, so this names the band and explains it.
            Three bands rather than two: 68% is a prefix that shifts now
            and again, 4% is the conversation being re-sent whole, and
            the thing to go and look at is different.

            Its own card, not the transcript's `figy-notice`. That one
            is a three-column grid — a 16px glyph gutter, the text, and
            a trailing slot — drawn for *one line the window said*
            between two tool rows. This borrowed the class but nested
            the glyph inside the text block, so `figy-notice-main`
            landed in the 16px column and the whole paragraph wrapped
            one character to a line, several hundred lines of it. A
            card three sentences tall was never that row and should not
            have been wearing its clothes.
          */
          <div className={`figy-verdict ${view.verdict.band}`}>
            <span className="figy-verdict-glyph">
              {view.verdict.band === "good" ? "◔" : "!"}
            </span>
            <div className="figy-verdict-main">
              <div className="figy-verdict-title">
                {view.verdict.headline}
                <span className="figy-verdict-at">{view.verdict.value} cached</span>
              </div>
              <p className="figy-verdict-text">{view.verdict.text}</p>
            </div>
          </div>
        )}
      </div>
    </Dialog>
  );
}

/**
 * What this project has been allowed, and taking it back.
 *
 * The screen exists because a grant used to be invisible the moment it
 * was made. You said "don't ask again for `npm run tauri`" once, twenty
 * minutes ago, and from then on nothing in the window mentioned it
 * again — not the rows it let through, not any screen, nothing. The
 * only way to undo it was to restart the application, and the only way
 * to find out how broad it was, was to watch something happen that you
 * did not expect.
 *
 * Per project, which the heading says out loud: these grants do not
 * follow you into another folder, and the same command in a repository
 * you have just opened will ask again.
 */
export function PermissionsDialog({
  root,
  grants,
  lane,
  onRevoke,
  onClose,
}: {
  root: string | null;
  grants: string[];
  lane: Lane;
  onRevoke: (grant: string) => void;
  onClose: () => void;
}) {
  return (
    <Dialog title="What you have allowed" onClose={onClose}>
      <div className="figy-dialog-body">
        {/*
          Rules first, grants second, which is the order they apply in.

          A grant is this session saying yes to one command; a rule is
          written down and outlives the window. Putting the durable list
          above the ephemeral one is the only arrangement where reading
          the screen top to bottom tells you what will happen.
        */}
        <RulesEditor
          heading="Rules for this project"
          scope={{ global: false, lane }}
          where={
            root
              ? `Applied in ${collapseHome(root)}, and kept after the window closes.`
              : "No folder is open, so there is no project to write a rule for yet."
          }
        />

        <div className="figy-dialog-section">
          <div className="figy-dialog-section-head">Allowed this session</div>
          <div className="figy-dialog-note">
            {root ? (
              <>
                Granted in <code>{collapseHome(root)}</code>, for this session. Another
                folder asks again, and so does this one once the window is closed.
              </>
            ) : (
              <>Grants belong to a project, and no folder is open.</>
            )}
          </div>

          {grants.length === 0 ? (
            <div className="figy-empty">
              Nothing yet. Every call is being asked about — which is what the{" "}
              <em>don&rsquo;t ask again</em> option on a card changes, one command at a
              time.
            </div>
          ) : (
            <ul className="figy-grants">
              {grants.map((grant) => {
                /* Shown in words, because `bash:npm run tauri` is the
                   shape the lookup needs rather than an answer to "what
                   did I agree to" — and a row nobody can read is a row
                   nobody revokes. */
                const { what, covers } = grantInWords(grant);
                return (
                  <li className="figy-grant" key={grant}>
                    <div className="figy-grant-what">
                      <span className="figy-grant-name">{what}</span>
                      <span className="figy-grant-covers">{covers}</span>
                    </div>
                    <button
                      type="button"
                      className="figy-iconbtn"
                      onClick={() => onRevoke(grant)}
                      title={`Ask me about ${what} again`}
                      aria-label={`Revoke: ${covers}`}
                    >
                      <X size={12} />
                    </button>
                  </li>
                );
              })}
            </ul>
          )}
        </div>
      </div>
    </Dialog>
  );
}
