/**
 * One project's conversation, inside the harness window.
 *
 * This is everything the window used to be below its title bar: the
 * transcript, the plan strip, the card you answer, the composer, the
 * status bar, and the eight dialogs that are about this conversation
 * rather than about the window holding it.
 *
 * It is a component rather than a section of `FigyCodeModal` for one
 * reason, and it is the whole feature: **every open project stays
 * mounted.** `useAgentSurface` is a hook, so a second conversation means
 * a second component — and a lane that is not on screen keeps its event
 * subscription, keeps applying events, and keeps the turn it is running.
 * Switching project is hiding a `div`. The alternative, one surface
 * re-rooted on every switch, is a window that can only ever work on the
 * project you are looking at, which is the thing this replaced.
 *
 * Hidden rather than unmounted, for the same reason `ClaudeSurface` is:
 * unmounting is what *ends* a conversation, and it happens when the
 * project is closed and at no other time.
 *
 * What is not in here is anything about being a window — dragging,
 * fullscreen, the overlay stack, the project list, the navigator. Keys
 * are the one place the two meet: the window owns the handler, because
 * only one lane is on screen to receive them, and forwards them here
 * through the handle below.
 */

import {
  forwardRef,
  useCallback,
  useEffect,
  useImperativeHandle,
  useMemo,
  useRef,
  useState,
} from "react";
import { open as openFolderDialog } from "@tauri-apps/plugin-dialog";
import type { ResizeEdge } from "../../hooks/useDraggableModal";
import { FolderOpen, FolderPlus, Settings2 } from "lucide-react";

import { collapseHome } from "../../services/recent-dirs";
import { countDir, setExtraDirs, type DirCount } from "../../services/figycode-files";
import type { FigyProject } from "../../services/figycode-projects";
import type { Lane } from "../../services/figycode-agent";
import {
  MODE_LABEL,
  cycleMode,
  formatCost,
  formatElapsed,
  formatTokens,
  planStrip,
  type Block,
} from "../../services/figycode-blocks";
import { agentTestRouter, settingsFrom, type AgentSettings } from "../../services/figycode-agent";
import { ModelBar, PlanBar, Transcript, useModelChange } from "./FigyBlocks";
import { openTarget } from "../../services/figycode-open";
import { emitToSelf } from "../../services/windows";
import { PromptCard, PromptDetails } from "./FigyPrompt";
import { escapeMeans, messageHitRate } from "../../services/figycode-session";
import { hasDetails } from "../../services/figycode-proposal";
import { Composer, CompletionPopup, RunningLine } from "./FigyComposer";
import { Background } from "./FigyBackground";
import {
  PermissionsDialog,
  ProjectDialog,
  ResumeDialog,
  UsageDialog,
  Welcome,
} from "./FigyScreens";
import { SettingsDialog } from "./FigySettings";
import { ModelPicker, modelName } from "./FigyModelPicker";
import { AGENT_NAME, SYSTEM_PROMPT } from "../../services/figycode-prompt";
import { ContextDialog } from "./FigyContext";
import { CompactDialog } from "./FigyCompact";
import { ToolsDialog } from "./FigyTools";
import { useAgentSurface } from "./useAgentSurface";
import { EMPTY_TOTALS, screenFor, type Screen } from "../../services/figycode-views";

/**
 * Which dialog is over the transcript, if any.
 *
 * One at a time, by construction. They were a mixture of a dialog and
 * two body screens, which meant two different ways to be somewhere
 * else and two different ways back.
 */
type Dialog =
  | "settings"
  | "resume"
  | "usage"
  | "context"
  | "project"
  | "tools"
  | "permissions"
  | "compact"
  /**
   * The whole of a proposal the card only had room to summarise.
   *
   * In this union rather than a flag of its own so that Escape treats
   * it as what it is — a dialog, which closes and puts you back on the
   * card rather than answering it.
   */
  | "details"
  | null;

/**
 * What a lane tells the window about itself.
 *
 * The narrowest thing that serves both readers: the title bar, which
 * names the conversation you are in, and the navigator, which has to
 * say what the projects you are *not* looking at are doing. Anything
 * more and the window would be holding a second copy of a transcript it
 * has no business reading.
 */
export interface LaneReport {
  /** The conversation's name — the first thing asked of it. */
  title: string | null;
  running: boolean;
  /** A card is up and the turn has stopped on it. */
  waiting: boolean;
}

export const QUIET_LANE: LaneReport = { title: null, running: false, waiting: false };

/** The keys the window hands down, and the focus it restores on a switch. */
export interface FigyLaneHandle {
  keyDown: (event: React.KeyboardEvent) => void;
  /** Escape, from a document listener when focus is outside the lane. */
  escape: () => void;
  focus: () => void;
}

interface FigyLaneProps {
  /** How the backend is addressed about this conversation. */
  lane: Lane;
  root: string;
  /** Folders outside the root this project may also reach. */
  extraDirs: string[];
  /** On screen: this is the project showing, and the window is up. */
  shown: boolean;
  /** The window is open at all — a hidden lane still runs its turn. */
  live: boolean;
  /** Other projects, for the welcome card's shortcuts into them. */
  others: FigyProject[];
  onOpenProject: (root: string) => void;
  onBrowse: () => void;
  onAddDir: (root: string, dir: string) => void;
  onRemoveDir: (root: string, dir: string) => void;
  onReport: (lane: Lane, report: LaneReport) => void;
  /** The last thing Escape means, once nothing nearer answers to it. */
  onCloseWindow: () => void;
  /** The window's grip, drawn in the corner this lane owns. */
  onResizeStart?: (event: React.PointerEvent, edge?: ResizeEdge) => void;
  docked: boolean;
}

/** The conversation's name: the first thing asked of it. */
function conversationTitle(blocks: Block[]): string | null {
  const first = blocks.find((b) => b.kind === "turn" && b.text.trim() !== "");
  if (!first || first.kind !== "turn") return null;
  const line = first.text.replace(/\s+/g, " ").trim();
  return line.length > 54 ? `${line.slice(0, 53)}…` : line;
}

export const FigyLane = forwardRef<FigyLaneHandle, FigyLaneProps>(function FigyLane(
  {
    lane,
    root,
    extraDirs,
    shown,
    live,
    others,
    onOpenProject,
    onBrowse,
    onAddDir,
    onRemoveDir,
    onReport,
    onCloseWindow,
    onResizeStart,
    docked,
  },
  ref
) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const [dialog, setDialog] = useState<Dialog>(null);

  /* ─── The agent ────────────────────────────────────────────────────────── */

  /*
    The chatbox, shared with the editor's panel.

    Everything in `useAgentSurface` was written in this window first and
    moved there when the panel needed the same behaviour — the reducer,
    the completion, the attachments, what Enter means while a card is
    up. What stays here is what it means to be *one project in a
    window*: the dialogs, the status bar, the transcript's chrome.
  */
  const commandRef = useRef<(name: string) => boolean>(() => false);
  const agent = useAgentSurface({
    lane,
    system: SYSTEM_PROMPT,
    root,
    /*
      Live, not shown. A lane behind another one is still running a
      turn, still watching the background jobs it started and still
      reloading what its project has been allowed — which is the whole
      claim this feature makes. Only closing the window quiets it.
    */
    active: live,
    // The window has `bash`, so the window has a `!` prompt.
    shell: true,
    onCommand: useCallback((name: string) => commandRef.current(name), []),
    commandHint:
      "Try /model, /project, /permissions, /context, /compact, /usage, /tools, /resume or /clear.",
    noFolder: {
      short: "No folder open — choose one from the sidebar",
      long: "Choose one from the sidebar first — every tool resolves against it.",
    },
  });
  const {
    session,
    choice,
    setChoice,
    elapsed,
    mode,
    setMode,
    status,
    configured,
    totals,
    context,
    past,
    rules,
    tools,
    loadContext,
    loadUsage,
    loadPast,
    loadTools,
    compaction,
    loadCompaction,
    compact,
    grants,
    loadGrants,
    revokeGrant,
    saveSettings: persist,
    inputRef,
    text,
    setText,
    setCaret,
    shell,
    setShell,
    attachments,
    addFiles,
    removeFile,
    queued,
    unqueue,
    completion,
    setPopupIndex,
    complete,
    insert,
    enter,
    index,
    notice,
    jobs,
    stopJob,
    openJob,
    setOpenJob,
    log,
    command,
    send,
    answer,
    interrupt,
    closePlan,
    backgroundRunning,
    newConversation: clearConversation,
    resume: resumeConversation,
    forgetConversation,
    renameConversation,
  } = agent;

  /*
    What the window is told about this conversation.

    Three facts, sent when they change rather than on every token: the
    title bar names the one you are in and the navigator marks the ones
    you are not, and neither of them should re-render while text
    streams.
  */
  const title = conversationTitle(session.blocks);
  const running = session.running;
  const waiting = Boolean(session.live);
  useEffect(() => {
    onReport(lane, { title, running, waiting });
  }, [lane, onReport, running, title, waiting]);

  /*
    A place in the transcript, opened in the editor.

    This window has no editor and may never have had one, so it cannot
    call `openPath`: it asks for one. `editor://open-path` is the
    channel the shell already listens on — it opens the editor, mounts
    it if this is the first time, and hands the request down — and it
    is the same channel a clicked path in terminal output uses. To
    *this* window only: `emit` reaches them all, and every one of them
    would open an editor onto a file that, for most of them, is in a
    folder they do not have open.
  */
  const openInEditor = useMemo(
    () => (path: string, line?: number, column?: number) => {
      const target = openTarget(root, path, line, column);
      if (target) void emitToSelf("editor://open-path", target);
    },
    [root]
  );

  /*
    The grant itself, sent whenever the list changes.

    The window owns these — they are in `localStorage` and edited in
    `/project` — and for a while that was the only place they existed.
    The backend enforces against what it has been told, so a folder it
    has not been told about is a folder the settings claim and every
    tool refuses. Sent on open and on every change, including the
    change to none, and under this lane's key so one project's extra
    folders are not another's.
  */
  useEffect(() => {
    void setExtraDirs(lane, extraDirs).catch(() => {});
  }, [extraDirs, lane]);

  /*
    How much is in each extra folder, counted when `/project` opens.

    Not on adoption: walking a folder is a second or two and these are
    only ever looked at in one dialog. `null` is a folder that would
    not read — renamed, unmounted, gone — which is worth showing
    rather than hiding, because the agent has been granted it.
  */
  const [dirCounts, setDirCounts] = useState<Record<string, DirCount | null>>({});

  useEffect(() => {
    if (dialog !== "project") return;
    let alive = true;
    for (const dir of extraDirs) {
      if (dir in dirCounts) continue;
      countDir(dir)
        .then((count) => alive && setDirCounts((all) => ({ ...all, [dir]: count })))
        .catch(() => alive && setDirCounts((all) => ({ ...all, [dir]: null })));
    }
    return () => {
      alive = false;
    };
    // `dirCounts` is read to skip what is already counted, and writing
    // to it must not start the effect again.
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [dialog, extraDirs]);

  /* ─── Commands ─────────────────────────────────────────────────────────── */

  /**
   * Starting fresh, and closing whatever asked for it.
   *
   * The hook ends the conversation; the dialog it was asked from is
   * this lane's and it has to be dismissed here, or `/clear` typed
   * into the settings dialog leaves the dialog sitting over an empty
   * transcript.
   */
  const newConversation = useCallback(() => {
    clearConversation();
    setDialog(null);
  }, [clearConversation]);

  const resume = useCallback(
    (sessionId: string) => void resumeConversation(sessionId).then(() => setDialog(null)),
    [resumeConversation]
  );

  /** Saving closes the dialog it was saved from. */
  const saveSettings = useCallback(
    (next: AgentSettings, quiet?: boolean) => void persist(next, quiet).then(() => setDialog(null)),
    [persist]
  );

  /**
   * Opens a screen, having loaded what it needs.
   *
   * One function for every way in — a command, the status bar's two
   * figures, the composer's "manage models" — because otherwise a
   * button would show the last answer it happened to have while the
   * command showed a fresh one, and the two would disagree about the
   * same number.
   */
  const show = useCallback(
    (screen: Screen) => {
      /*
        `/tools` needs two calls, because the two halves of that screen
        come from different places: the registry says what the tools
        *are* and the breakdown says how many of them the last message
        actually offered. Without the second, the one fact about the
        tool picker that cannot be seen anywhere else is missing from
        the screen that is about tools.
      */
      const ready =
        screen === "tools"
          ? Promise.all([loadTools(), loadContext().catch(() => null)])
          : screen === "context"
            ? loadContext()
            : screen === "usage"
              ? loadUsage()
              : screen === "resume"
                ? loadPast()
                : screen === "permissions"
                  ? Promise.resolve(loadGrants())
                  : screen === "compact"
                    ? loadCompaction()
                    : Promise.resolve(null);
      // Shown either way: a screen that fails to load says so in its
      // own empty state, which beats a command that does nothing.
      void Promise.resolve(ready)
        .catch(() => null)
        /*
          `/compact` is the one screen that can be refused rather than
          merely empty: the backend declines a preview while a turn is
          running, and `loadCompaction` has already said so in the
          transcript. Opening a dialog on top of that would make the
          window invent a second, wrong explanation.
        */
        .then((ok) => {
          if (screen === "compact" && ok === false) return;
          setDialog(screen);
        });
    },
    [loadCompaction, loadContext, loadPast, loadTools, loadUsage]
  );

  /*
    Which command opens which screen is `COMMAND_SCREEN`, shared with
    the editor panel — `/project` was offered by the composer on both
    surfaces and handled on only one, so typing it there completed from
    the popup and then answered "No command /project".

    Through a ref because these reach for the loaders above them, and
    they cannot move into the hook: *how* a screen is shown is the
    surface's own, a dialog here and a tab in a sheet there.
  */
  useEffect(() => {
    commandRef.current = (name: string) => {
      const screen = screenFor(name);
      if (screen === null) return false;
      /*
        Intercepted rather than left to the hook, which ends the
        conversation but knows nothing about the dialog that may be
        over it — `/clear` typed with one open would empty the
        transcript behind a screen still describing it.
      */
      if (screen === "clear") {
        newConversation();
        return true;
      }
      show(screen);
      return true;
    };
  });

  /* ─── The folders this project may also reach ──────────────────────────── */

  const addFolder = useCallback(async () => {
    const picked = await openFolderDialog({
      directory: true,
      multiple: false,
      defaultPath: root,
    });
    if (typeof picked !== "string") return;
    onAddDir(root, picked);

    /*
      Said once, because half of it is immediate and half is not.

      The tools read the workspace per turn, so the folder is
      readable from the next message. The *prompt* that names the
      folders is frozen with the conversation, like the rules file —
      so a model mid-conversation can use the folder when told about
      it and will not volunteer that it exists.
    */
    if (session.blocks.length > 0) {
      notice({
        tone: "info",
        title: `${collapseHome(picked)} is reachable now`,
        body: "Tools can read and edit there from your next message. It is named in the prompt from the next conversation, so say so if you want it looked at.",
      });
    }
  }, [notice, onAddDir, root, session.blocks.length]);

  /* ─── Keyboard ─────────────────────────────────────────────────────────── */

  /*
    The details outlive nothing.

    The card can go without being answered here — the panel is the same
    session, and a turn can be interrupted — and what is left is a
    dialog about a decision already made. Only `details`, because every
    other dialog is about the session rather than about one card.
  */
  useEffect(() => {
    if (!session.live) setDialog((open) => (open === "details" ? null : open));
  }, [session.live]);

  /**
   * What Escape means, in order: the closest thing first.
   *
   * The last step closes the window rather than this project. Closing
   * one of several open projects ends a conversation, and Escape is not
   * how anything in this app ends work — that is the ✕ in the
   * navigator, which says what it will stop.
   */
  const escape = useCallback(() => {
    if (dialog) {
      setDialog(null);
      return;
    }
    if ((completion.items.length || completion.empty) && (completion.slashing || completion.mention)) {
      setText((t) => `${t} `);
      return;
    }
    if (session.live) {
      answer(session.live.prompt.denyIndex);
      return;
    }
    if (shell) {
      setShell(false);
      setText("");
      return;
    }
    if (session.running) {
      interrupt();
      return;
    }
    onCloseWindow();
  }, [
    answer,
    dialog,
    interrupt,
    completion.mention,
    onCloseWindow,
    completion.items.length,
    completion.empty,
    session.live,
    session.running,
    setShell,
    setText,
    shell,
    completion.slashing,
  ]);

  /**
   * Whether a shell command is in flight right now.
   *
   * The same condition the row's `ctrl+b` hint is drawn on, so the key
   * works exactly when the window says it does — the alternative being
   * a hint that appears a second before or after the key starts
   * working, which is how a shortcut earns a reputation for being
   * unreliable.
   */
  const commandRunning = session.blocks.some(
    (block) => block.kind === "tool" && block.tool.running && block.tool.tool === "bash"
  );

  /*
    The plan, and whether it is open.

    Shut by default: the strip's one line answers the question most of
    the time, and a list that opens itself would take four rows of the
    transcript on every session that has a plan at all.
  */
  const [planOpen, setPlanOpen] = useState(false);
  /*
    The finished plan that was put away, by id.

    An id rather than a boolean, so that putting *this* plan away is
    not the same as deciding never to see a plan again. `todo_write`
    lands a new block every time it is called, so the next plan — or
    the next update to this one — has a different id and the bar comes
    back on its own.
  */
  const [planAway, setPlanAway] = useState<number | null>(null);
  /* Five seconds of "you changed model", then gone. See `useModelChange`. */
  const modelChange = useModelChange(status.model);
  const plan = useMemo(
    () => planStrip(session.blocks, session.planAge),
    [session.blocks, session.planAge]
  );
  const planShown = plan && plan.id !== planAway ? plan : null;

  const keyDown = useCallback(
    (e: React.KeyboardEvent) => {
      const stop = () => {
        e.preventDefault();
        e.stopPropagation();
      };
      const bare = !e.metaKey && !e.ctrlKey && !e.altKey;

      /*
        A text field owns its own keys.

        This handler claims Enter, Tab, the arrows and `!` on behalf of the
        composer, and the event reaches it by bubbling — so without this,
        typing an API key containing `!` flipped the window into shell
        mode, and Enter in the settings form did nothing at all. Escape
        still gets through, because leaving the screen is the window's
        business rather than the field's.
      */
      const target = e.target as HTMLElement | null;
      if (target instanceof HTMLInputElement && e.key !== "Escape") return;

      if (e.key === "Escape") {
        stop();
        escape();
        return;
      }

      /* ctrl+t: the plan, as the design notes have said all along.
         It is also the way back from the ✕ — a finished plan that was
         put away is still a plan, and this is the key that asks for
         one. Pressing it when the bar is hidden brings it back rather
         than toggling a strip nobody can see. */
      if (e.key === "t" && e.ctrlKey && !e.metaKey && !e.altKey) {
        if (plan) {
          stop();
          if (planAway !== null) setPlanAway(null);
          else setPlanOpen((on) => !on);
        }
        return;
      }

      /*
        Ctrl-B: let go of the running command, keep the turn.

        Beside Escape because it is the other answer to the same
        moment — a command taking longer than it is worth watching.
        Escape stops everything; this stops only the waiting.

        **Only while a `bash` is actually running**, and that
        condition is doing real work rather than being tidy. On macOS
        Ctrl-B is the emacs binding for "back one character" in every
        text field, including this composer. Claiming it whenever the
        backend might have something to detach would take the cursor
        key away from somebody typing, to do nothing, for the whole
        session.
      */
      if (e.key === "b" && e.ctrlKey && !e.metaKey && !e.altKey && commandRunning) {
        stop();
        backgroundRunning();
        return;
      }

      /*
        ⌘D: the evidence, at the length it actually is.

        Only where there is something to open — a card showing its
        proposal whole has nothing more to show, and a key that opens
        a dialog identical to what is already on screen is a key
        nobody presses twice. `hasDetails` is the same test the footer
        draws itself from, so the line and the key agree by
        construction.
      */
      if (e.key === "d" && (e.metaKey || e.ctrlKey) && !e.altKey) {
        if (session.live && hasDetails(session.live.prompt)) {
          stop();
          setDialog("details");
        }
        return;
      }

      if (e.key === "Tab" && e.shiftKey && bare) {
        stop();
        const chord = session.live?.prompt.options.findIndex((o) => o.chord === "shift+tab") ?? -1;
        if (session.live && chord >= 0) answer(chord);
        else setMode(cycleMode);
        return;
      }

      if (e.key === "Tab" && bare && completion.items.length) {
        stop();
        complete(completion.at);
        return;
      }

      if ((e.key === "ArrowDown" || e.key === "ArrowUp") && bare) {
        const delta = e.key === "ArrowDown" ? 1 : -1;
        if (completion.items.length) {
          stop();
          setPopupIndex(
            (i) =>
              (completion.items.length +
                Math.min(i, completion.items.length - 1) +
                delta) %
              completion.items.length
          );
          return;
        }
        const count = session.live?.prompt.options.length ?? 0;
        if (count) {
          stop();
          setChoice((i) => (count + i + delta) % count);
        }
        return;
      }

      /*
        One key, four meanings, and the one that matters is the fourth.

        This used to confirm the selected option whenever a card was up
        — and the selected option is `Yes`. So the placeholder invited
        you to type while the composer said "answer above, or tell
        FigyCode something else", and Enter ran the command you were
        typing an objection to. `enterMeans` is where that is decided
        now, and it is decided for the panel at the same time.
      */
      if (e.key === "Enter" && !e.shiftKey && bare) {
        stop();
        enter((value) => send(value));
        return;
      }

      if (session.live && !text && bare && /^[1-9]$/.test(e.key)) {
        const option = Number(e.key) - 1;
        if (option < session.live.prompt.options.length) {
          stop();
          answer(option);
        }
        return;
      }

      if (e.key === "!" && !shell && !text) {
        stop();
        setShell(true);
      }
    },
    [
      answer,
      backgroundRunning,
      commandRunning,
      complete,
      completion.at,
      completion.items.length,
      enter,
      escape,
      plan,
      planAway,
      send,
      session.live,
      setChoice,
      setMode,
      setPopupIndex,
      setShell,
      shell,
      text,
    ]
  );

  useImperativeHandle(
    ref,
    () => ({
      keyDown,
      escape,
      focus: () => inputRef.current?.focus(),
    }),
    [escape, inputRef, keyDown]
  );

  /*
    The caret comes back to the lane you switched to.

    Without this the composer you are looking at is not the one typing
    goes into: focus stays in the lane that was hidden, which is still
    mounted and still has a perfectly good text box.
  */
  useEffect(() => {
    if (shown) window.requestAnimationFrame(() => inputRef.current?.focus());
  }, [inputRef, shown]);

  /*
    Follow the tail — but only if the reader is at it.

    Pinning unconditionally is the bug every streaming transcript ships
    with: scroll up to read what a tool returned and the next token drags
    you back to the bottom. So the window follows while you are within a
    few lines of the end, and offers to catch up when you are not.
  */
  const [atBottom, setAtBottom] = useState(true);

  useEffect(() => {
    const el = scrollRef.current;
    if (el && atBottom) el.scrollTop = el.scrollHeight;
  }, [atBottom, session.blocks, session.live, session.running, session.status]);

  const toBottom = useCallback(() => {
    const el = scrollRef.current;
    if (!el) return;
    el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
    setAtBottom(true);
  }, []);

  /* ─── Strings the chrome needs ─────────────────────────────────────────── */

  const hint = completion.mention
    ? "↑↓ choose · tab insert · esc close"
    : "↑↓ choose · ↵ or tab to complete · esc close";

  const placeholder = shell
    ? "Run a command — shown here, not sent to the model"
    : session.live
      ? /*
          What the key actually does, now that it does the right thing.

          The old line — "answer above, or type to tell FigyCode
          something else" — described two things and the key only did
          one of them. Typing is saying no, and the box says so.
        */
        "Answer above — or type and press ↵ to say no and give a reason"
      : configured
        ? `Ask ${AGENT_NAME} to change something, or explain it`
        : "Add a model in /model first";

  return (
    /*
      Hidden, never unmounted. See the header: unmounting is what ends a
      conversation, and switching project is not that.
    */
    <div className="figy-lane flex-1 min-w-0 min-h-0 overflow-hidden" hidden={!shown}>
      {/* Above the plan bar, because it is newer news. Both are
          outside the scroll for the same reason: a strip that scrolls
          away with the transcript is not a strip. */}
      {modelChange && <ModelBar from={modelChange.from} to={modelChange.to} />}

      {/*
        The plan, under the header and above the scroll.

        Outside the body on purpose: inside it the strip would scroll
        away with everything else, which is the bug it exists to fix.
        The inline block stays where the planning happened and this
        follows the work.
      */}
      {planShown && (
        <PlanBar
          strip={planShown}
          open={planOpen}
          onToggle={() => setPlanOpen((on) => !on)}
          onUnpin={() => setPlanAway(planShown.id)}
        />
      )}

      <div
        ref={scrollRef}
        className="figy-body flex-1 min-h-0"
        onScroll={(e) => {
          const el = e.currentTarget;
          // A few lines of slack: "at the bottom" should survive the
          // half-line a new paragraph adds under the cursor.
          const gap = el.scrollHeight - el.scrollTop - el.clientHeight;
          setAtBottom(gap < 72);
        }}
      >
        {session.blocks.length === 0 ? (
          <Welcome
            root={root}
            index={index}
            model={status.model}
            configured={configured}
            rules={rules}
            others={others}
            earlier={past.length}
            onPick={onOpenProject}
            onBrowse={onBrowse}
            onConfigure={() => show("settings")}
            onResume={() => command("/resume")}
          />
        ) : (
          <div className="figy-transcript">
            {/*
              A notice's chip is a sentence the user is sending, so it
              goes through `send` like any other — "Carry on" is a
              message, not a special path through the loop.
            */}
            <Transcript
              blocks={session.blocks}
              running={session.running}
              at={openInEditor}
              onAction={send}
              onClosePlan={closePlan}
              onPermissions={() => show("permissions")}
            />
          </div>
        )}
      </div>

      <div className="figy-bottom">
        {/*
          The question, where the answer is typed.

          First in the bar, so it is directly above the composer and
          directly under the transcript it came from — in the flow,
          not over it. The bar grows by the height of the card and
          the transcript gives up exactly that much; nothing is
          covered, and when the answer is given the bar goes back to
          the height it was.

          The tool row up in the transcript still names the call and
          wears its waiting mark, so the two are findable from each
          other. The card repeats the command because it has to: it
          is a transcript away from that row.
        */}
        {session.live && (
          <div className="figy-prompt-in-flow">
            <PromptCard
              prompt={session.live.prompt}
              selected={choice}
              onSelect={setChoice}
              onChoose={answer}
              onDetails={() => setDialog("details")}
            />
          </div>
        )}

        {/*
          Only while there is something to catch up with. A button that is
          always there is a button nobody reads.
        */}
        {!atBottom && session.blocks.length > 0 && (
          <button type="button" className="figy-to-bottom" onClick={toBottom}>
            {/*
              Where the question came from, not that there is one.

              While the card lived at the end of the transcript this
              said `A decision is waiting`, because scrolled away
              there was no other sign of it. The card is in the bar
              now, under this pill and impossible to miss, so saying
              so here would be a notice about something already on
              screen. What is off screen is the call — so the offer
              is to go to it.
            */}
            {session.live
              ? "Jump to the call in question"
              : session.running
                ? "Jump to the live answer"
                : "Jump to the end"}{" "}
            ↓
          </button>
        )}

        {/*
          What is waiting for the turn to end.

          Shown, because a message that was typed and did not appear is
          a message somebody thinks was lost — they will type it again,
          and then both go. The ✕ is there because the commonest reason
          to type ahead is to change your mind.
        */}
        {queued && (
          <div className="figy-queued">
            <span className="figy-queued-mark">↵</span>
            <span className="figy-queued-text">{queued.text}</span>
            <span className="figy-queued-note">sends when this finishes</span>
            <button
              type="button"
              className="figy-queued-drop"
              onClick={unqueue}
              title="Don't send this"
              aria-label="Don't send this"
            >
              ✕
            </button>
          </div>
        )}

        {/*
          Not while it is waiting on you.

          The line said "Bash… 45s · 327 tokens · esc to interrupt"
          under a card asking whether Bash may run at all. Nothing
          was running, the seconds were counting the time somebody
          spent reading, and the one key the line offered meant
          something different from the key the card offered.
        */}
        {(session.running || session.compacting) && !session.live && (
          <RunningLine
            label={session.status}
            /* A compaction has neither: see `RunningLine`. The two
               together are what makes this a turn. */
            elapsed={session.running ? formatElapsed(elapsed) : undefined}
            /* Measured where it has been measured, estimated for
               whatever has streamed since, and for the whole message
               rather than its last step. `??` used to make the last
               step's figure stick the moment one arrived, so the meter
               froze at the end of step one and never moved again. */
            tokens={session.running ? formatTokens(session.liveTokens) : undefined}
          />
        )}

        <CompletionPopup
          items={completion.items}
          selected={completion.at}
          hint={hint}
          empty={completion.empty}
          onSelect={setPopupIndex}
          onChoose={complete}
        />

        <Composer
          ref={inputRef}
          value={text}
          shell={shell}
          placeholder={placeholder}
          running={session.running}
          modeLabel={MODE_LABEL[mode]}
          modeTone={mode === "acceptEdits" ? "accept" : mode}
          /* The hint under the box names what Escape does from here,
             which is `interrupt` for the two minutes it matters. */
          escapeHint={escapeMeans({
            live: Boolean(session.live),
            leavesShell: shell,
            running: session.running,
            closes: true,
          })}
          attachments={attachments}
          onFiles={addFiles}
          onRemoveFile={removeFile}
          /*
            Which model answers, beside the send button.

            It belongs here rather than in the status bar: it is part
            of composing a message — which model is about to read this
            — and the bar is where the window reports on itself.
            Setting a model *up* is still the dialog's job; this is for
            choosing between ones that are.
          */
          modelPicker={
            <ModelPicker
              models={status.models}
              active={status.active}
              onPick={(id) => {
                /*
                  Said once, and only mid-conversation.

                  A cache is keyed to the model that filled it, so the
                  prefix this conversation has been paying a tenth for
                  does not come with it: the next message buys the
                  whole thing again at the new model's price. Worth a
                  line, because the switch looks free and the bill for
                  it arrives one message later.
                */
                const was = status.models.find((m) => m.id === status.active);
                const now = status.models.find((m) => m.id === id);
                if (session.blocks.length > 0 && was && now && was.id !== now.id) {
                  notice({
                    tone: "info",
                    title: `${modelName(now)} takes over from ${modelName(was)}`,
                    body: "This conversation's cached prefix stays with the old model, so your next message pays for the whole conversation again. A new conversation starts clean either way.",
                  });
                }
                saveSettings(settingsFrom(status, { active: id }), true);
              }}
              onManage={() => show("settings")}
            />
          }
          /*
            What is running in the background, whether or not a turn
            is. In the bar rather than above it: a build you started
            is a fact about the machine, and the bar is where the
            window reports on itself.
          */
          background={
            <Background
              jobs={jobs}
              detail={openJob}
              log={log}
              onDetail={setOpenJob}
              onStop={stopJob}
            />
          }
          onChange={(value) => {
            setText(value);
            setCaret(inputRef.current?.caret() ?? value.length);
            setPopupIndex(0);
          }}
          onCaret={() => setCaret(inputRef.current?.caret() ?? 0)}
          onInsert={insert}
          onCycleMode={() => setMode(cycleMode)}
          onSend={() => send(text)}
          onStop={interrupt}
        />
      </div>

      <div className="figy-statusbar flex items-center gap-2 px-3 shrink-0">
        <button
          className="figy-folder-button min-w-0"
          onClick={() => show("project")}
          title={`${root}\nWhat this project is, and what else it can reach`}
        >
          <FolderOpen size={10} className="figy-folder-icon shrink-0" />
          <span className="figy-folder-primary truncate">{collapseHome(root)}</span>
        </button>

        {/*
          The paths themselves are not here any more.

          A row of grey folder names was most of the bar's width,
          said nothing about what they were for, and could not be
          acted on. The count is in `/project`, beside everything
          else about the folder, where taking one back is possible.
        */}
        <button
          className="figy-chip-sm add shrink-0"
          onClick={() => void addFolder()}
          title="Add a folder the agent may also read and edit"
        >
          <FolderPlus size={10} />
          Add folder
        </button>

        <div className="flex-1" />

        {/*
          Spend and cache hit rate, while they are being spent. The advantage
          of a window over a CLI, and the reason `agent/ledger.rs` exists:
          a hit rate reading zero across a long conversation is a bug you can
          see rather than one you find on the bill.

          Two buttons, because they answer two questions. How full the
          window is leads to *what is filling it*; what the session has
          spent leads to the ledger. They used to be one button that
          went to the second, so the number people clicked and the
          thing they got were about different subjects.
        */}
        {session.usage?.contextPercent != null && (
          <button
            className="figy-status-right shrink-0"
            onClick={() => show("context")}
            title="What is filling the context window"
          >
            ctx {session.usage.contextPercent}%
          </button>
        )}

        <button
          className="figy-status-right shrink-0"
          onClick={() => show("usage")}
          title={
            session.usage?.estimated
              ? "This endpoint reported no usage — these figures were worked out"
              : "This session's tokens and spend"
          }
        >
          {/*
            `—`, not `0%`, when nothing could be read.

            `cache 0%` is a claim: the prefix is being invalidated every
            turn, go and find what is rewriting it. An endpoint that
            reports its cache under a name the parser does not know
            would make that claim falsely, and it is an afternoon's
            search for a fault that is not there.
          */}
          {/*
            And the message's rate, not the last step's. A single step
            is a sample of one: the first round trip of a message has
            little to hit and reads low, every one after it reads high,
            and a chip that flickered between them said nothing about
            either.
          */}
          {session.usage ? `cache ${messageHitRate(session) ?? "—"}${
            messageHitRate(session) === null ? "" : "%"
          } · ` : ""}
          {session.usage?.estimated ? "~" : ""}
          {formatCost(session.spent)}
        </button>

        {/*
          And the way in to everything else that is configured. Named,
          not just an icon: the gear alone is a guess, and the one
          thing a new window needs is the screen that makes it work.
        */}
        <button
          className={`figy-status-right figy-status-settings ${
            dialog === "settings" ? "on" : ""
          } shrink-0`}
          onClick={() => show("settings")}
          /* Not the app's Settings, which is a different window off the
             native menu. This one is the harness: models, keys, tools
             and what a conversation may spend. */
          title="The harness: models, keys, tools and limits"
          aria-haspopup="dialog"
          aria-expanded={dialog === "settings"}
        >
          <Settings2 size={11} className="shrink-0" />
          <span>Settings</span>
        </button>

        {/*
          The grip is a window's, and the primary is not a window: it is the
          size of the slot and there is nothing to resize it against.
        */}
        {!docked && onResizeStart && (
          <div
            className="editor-resize-handle"
            onPointerDown={(e) => onResizeStart(e, "se")}
            title="Resize"
            role="separator"
            aria-orientation="horizontal"
          >
            <svg width="10" height="10" viewBox="0 0 10 10" className="editor-resize-icon">
              <path
                d="M9 1L1 9M9 5L5 9"
                stroke="currentColor"
                strokeWidth="1.2"
                strokeLinecap="round"
              />
            </svg>
          </div>
        )}
      </div>

      {/*
        The evidence, at the length it actually is.

        Carries the same options at its foot, because reading the diff
        is what forms the opinion — being sent back to the card to act
        on what you have just read is a step that exists only because
        a viewer was easier to build than a decision. Escape closes it
        and returns to the card: `escape` reaches `dialog` before
        `session.live`, so leaving without deciding stays a way of not
        deciding.

        Falls away with the card. If the turn is answered from
        underneath — a second surface, a `/`-command — the dialog has
        nothing left to be about.
      */}
      {dialog === "details" && session.live && (
        <PromptDetails
          prompt={session.live.prompt}
          selected={choice}
          onSelect={setChoice}
          onChoose={(option) => {
            setDialog(null);
            answer(option);
          }}
          onClose={() => setDialog(null)}
        />
      )}

      {dialog === "permissions" && (
        <PermissionsDialog
          root={root}
          grants={grants}
          lane={lane}
          onRevoke={revokeGrant}
          onClose={() => setDialog(null)}
        />
      )}

      {dialog === "settings" && (
        <SettingsDialog
          /* Remounted when what is stored changes, so the draft starts
             from the saved state rather than from whatever was on
             screen the last time it was opened. */
          key={`${status.models.length}|${status.active ?? ""}|${status.model}`}
          status={status}
          lane={lane}
          onSave={saveSettings}
          onTest={() => agentTestRouter(lane)}
          onClose={() => setDialog(null)}
        />
      )}

      {dialog === "resume" && (
        <ResumeDialog
          conversations={past}
          onResume={resume}
          onRename={renameConversation}
          onForget={forgetConversation}
          onClose={() => setDialog(null)}
        />
      )}

      {dialog === "usage" && (
        <UsageDialog totals={totals ?? EMPTY_TOTALS} onClose={() => setDialog(null)} />
      )}

      {dialog === "context" && <ContextDialog context={context} onClose={() => setDialog(null)} />}

      {dialog === "compact" && (
        <CompactDialog
          preview={compaction}
          busy={session.running}
          onCompact={(focus) => {
            /*
              Closed on the way out, not when the summary comes back.
              The transcript is where this happens — a spinner saying
              what the pause is, then a line saying what was freed —
              and a modal sitting over it would hide the one thing
              worth watching.
            */
            setDialog(null);
            void compact(focus);
          }}
          onClose={() => setDialog(null)}
        />
      )}

      {dialog === "tools" && (
        <ToolsDialog
          tools={tools}
          /*
            The breakdown, for what the picker did on the last message
            — the one thing about it that cannot be seen anywhere
            else. `toolsView` is what reads it, so the window and the
            panel draw the same conclusion from it.
          */
          context={context}
          onClose={() => setDialog(null)}
        />
      )}

      {dialog === "project" && (
        <ProjectDialog
          root={root}
          index={index}
          model={status.model}
          configured={configured}
          rules={rules}
          others={others}
          earlier={past.length}
          extraDirs={extraDirs}
          counts={dirCounts}
          onPick={onOpenProject}
          onBrowse={onBrowse}
          onConfigure={() => show("settings")}
          onResume={() => command("/resume")}
          onAddDir={() => void addFolder()}
          onRemoveDir={(dir) => onRemoveDir(root, dir)}
          onClose={() => setDialog(null)}
        />
      )}
    </div>
  );
});
