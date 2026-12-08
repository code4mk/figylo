/**
 * The agent, in the column beside the buffer.
 *
 * The same chatbox as the FigyCode window, in a sidebar. Everything
 * between the event stream and the screen — the reducer, `@` and `/`
 * completion, attachments, what Enter means while a permission card is
 * up — comes from `useAgentSurface`, which is the window's own code
 * moved rather than copied. Two chatboxes that are *almost* the same
 * is how the window's `@` grows a fix the panel's never gets.
 *
 * What is different is this file: a 320px column, and screens that fit
 * in one. `/context` is a dialog in the window and seven rows here;
 * `/resume` is a dialog there and a short list here. Same commands,
 * same answers, drawn for the space there is.
 *
 * ## What it still does not have, on purpose
 *
 * No shell. The backend offers this surface read, grep, edit and the
 * three language-server tools — no `bash`, no git, nothing on the
 * network — so a `!` prompt here would be a box that takes a command
 * and then reports that the tool does not exist. When the answer needs
 * one of those, the preamble tells it to say so and point at the
 * window.
 *
 * ## The one thing only this surface knows
 *
 * It is *in* the editor, so it knows what file is open and what is
 * selected, and it hands both over in the message rather than spending
 * a round trip asking. See `services/figycode-panel.ts`.
 */

import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { Bot, MessageSquare, Plus, X } from "lucide-react";

import {
  agentTestRouter,
  settingsFrom,
  type AgentSettings,
  type ProjectRules,
} from "../../services/figycode-agent";
import {
  MODE_LABEL,
  cycleMode,
  formatCost,
  formatElapsed,
  formatTokens,
  planStrip,
} from "../../services/figycode-blocks";
import {
  PANEL_SYSTEM,
  seedContext,
  withContext,
  type EditorContext,
} from "../../services/figycode-panel";
import { EMPTY_TOTALS, screenFor, type Screen } from "../../services/figycode-views";
import { projectLabel } from "../../services/figycode-projects";
import { AGENT_NAME } from "../../services/figycode-prompt";
import { HarnessMark } from "../Shared/HarnessMark";
import { ModelBar, PlanBar, Transcript, useModelChange } from "../FigyCode/FigyBlocks";
import { openTarget } from "../../services/figycode-open";
import { PromptCard, PromptDetails } from "../FigyCode/FigyPrompt";
import { hasDetails } from "../../services/figycode-proposal";
import { escapeMeans } from "../../services/figycode-session";
import {
  Composer,
  CompletionPopup,
  RunningLine,
} from "../FigyCode/FigyComposer";
import { Background } from "../FigyCode/FigyBackground";
import { ModelPicker } from "../FigyCode/FigyModelPicker";
import { useAgentSurface } from "../FigyCode/useAgentSurface";
/*
  The window's dialogs, not a second set of this column's own.

  There was a second set — `AgentPanelSheets.tsx`, six screens and a
  switcher, about a thousand lines — written because a dialog does not
  fit in a 320px column. True, and the wrong conclusion: what does not
  fit is the column, so the dialog leaves it. `FloatingDialogs` is how,
  and the file is gone. If this column ever wants a screen the window
  does not have, the screen belongs in `FigyCode/`, not here.
*/
import { FloatingDialogs } from "../FigyCode/FigyDialog";
import { SettingsDialog } from "../FigyCode/FigySettings";
import { ContextDialog } from "../FigyCode/FigyContext";
import { CompactDialog } from "../FigyCode/FigyCompact";
import { ToolsDialog } from "../FigyCode/FigyTools";
import {
  PermissionsDialog,
  ProjectDialog,
  ResumeDialog,
  UsageDialog,
} from "../FigyCode/FigyScreens";

/** This is the `panel` surface; the FigyCode window is the other. */
const SURFACE = "panel" as const;

export interface AgentPanelProps {
  /** The project. Null means no folder is open, and the panel says so. */
  root: string | null;
  /**
   * What the editor can see *right now*, read fresh on every send.
   *
   * A function rather than a value because the selection changes on
   * every click and a prop would re-render the whole transcript each
   * time. What matters is what was on screen when enter was pressed.
   */
  look: () => EditorContext;
  /**
   * A reference to code, to put in the composer and leave there.
   *
   * From the editor's context menu: right-click a selection, ask the
   * agent about it, and `@path:12-30` is waiting in the box with the
   * caret after it. The `id` changes per click so asking about the
   * same lines twice does something the second time.
   *
   * Written rather than sent, because the question is still theirs.
   * The panel already seeds every message with whatever is selected,
   * so the agent would have seen these lines either way — what this
   * adds is that the *person* meant them, which is what makes "and
   * the one above it" answerable two messages later.
   */
  mention?: { text: string; id: number } | null;
  /**
   * A place in a result, opened in the buffer beside this column.
   *
   * The editor's own `openPath`, handed down. The panel is *inside* an
   * editor, so unlike the FigyCode window it has nothing to ask and
   * nothing to raise: the file opens in the pane one column to the
   * left, which is the whole reason this surface exists.
   *
   * The path arrives as the tool printed it — relative to the project
   * — so it is resolved here against the root this panel was given.
   */
  onOpenFile?: (path: string, line?: number, column?: number) => void;
  onClose: () => void;
}

export function AgentPanel({ root, look, mention, onOpenFile, onClose }: AgentPanelProps) {
  const scroll = useRef<HTMLDivElement>(null);
  /** Which compact screen is over the transcript, if any. */
  const [sheet, setSheet] = useState<Screen | null>(null);
  /**
   * Whether the whole of the proposal is open over the column.
   *
   * Its own flag rather than a seventh `Sheet`, because the sheets are
   * this column's *screens* — context, spend, earlier conversations —
   * and take their content from the session. A proposal is the card's,
   * it lasts exactly as long as the card does, and threading it
   * through `PanelSheet` would mean every screen carrying a prop that
   * only one of them could ever use.
   */
  const [details, setDetails] = useState(false);

  /*
    The commands that open one of this column's screens.

    Through a ref because they reach for the hook's loaders and the
    hook is constructed below them. They cannot live in the hook
    itself: what each one opens is a surface's own, and the window
    opens dialogs where this opens a sheet eight rows tall.
  */
  const commandRef = useRef<(name: string) => boolean>(() => false);

  const {
    session,
    shell,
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
    saveSettings,
    inputRef,
    text,
    setText,
    setCaret,
    attachments,
    addFiles,
    removeFile,
    queued,
    unqueue,
    completion,
    index,
    rules,
    setPopupIndex,
    complete,
    insert,
    enter,
    jobs,
    stopJob,
    openJob,
    setOpenJob,
    log,
    send,
    answer,
    interrupt,
    newConversation,
    resume,
    forgetConversation,
    renameConversation,
  } = useAgentSurface({
    surface: SURFACE,
    system: PANEL_SYSTEM,
    root,
    // The panel is only mounted while the column is in agent mode, so
    // being mounted *is* being on screen.
    active: true,
    // It has `bash` now, so it has a `!` prompt.
    shell: true,
    onCommand: useCallback((name: string) => commandRef.current(name), []),
    commandHint:
      "Try /model, /project, /permissions, /context, /compact, /usage, /tools, /resume or /clear.",
    noFolder: {
      short: "No folder open",
      long: "Open a folder in the editor first — every tool resolves against one.",
    },
  });

  /**
   * What the last message already told the model.
   *
   * Null until the first one is sent, which is what makes that message
   * the one carrying the whole context. A ref rather than state:
   * nothing on screen depends on it, and a re-render per send would be
   * a re-render of the transcript.
   */
  const told = useRef<EditorContext | null>(null);

  /**
   * Opens a view, having loaded what it needs.
   *
   * One function for both ways in — the `/` commands and the switcher
   * — because otherwise a tab would show the last answer it happened
   * to have while the command showed a fresh one, and the two would
   * disagree about the same number.
   *
   * `context` is loaded for the tools view as well as its own: the two
   * halves of that screen come from different calls, and the tool
   * picker's narrowing is only in the breakdown.
   */
  const show = useCallback(
    (screen: Screen) => {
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
      // Shown either way: a view that fails to load says so in its own
      // empty state, which is better than a command that does nothing.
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
          setSheet(screen);
        });
    },
    [loadCompaction, loadContext, loadGrants, loadPast, loadTools, loadUsage]
  );

  /*
    A new conversation forgets what the panel has told the model, so
    the next message seeds the whole context again — a fresh
    conversation knows nothing about the open file, whatever this
    component remembers.
  */
  const clear = useCallback(() => {
    told.current = null;
    newConversation();
    setSheet(null);
  }, [newConversation]);

  /*
    Which command opens which screen is `COMMAND_SCREEN`, shared with
    the FigyCode window — this used to be a switch of its own, and the
    one entry it was missing was `/project`: offered by the composer's
    popup here exactly as it is there, completed from the list, and
    then answered "No command /project".
  */
  useEffect(() => {
    commandRef.current = (name: string) => {
      const screen = screenFor(name);
      if (screen === null) return false;
      /*
        Intercepted rather than left to the hook, which would end the
        conversation without forgetting what this component has already
        told the model — so the next message would seed nothing and the
        new conversation would never learn which file is open.
      */
      if (screen === "clear") {
        clear();
        return true;
      }
      show(screen);
      return true;
    };
  });

  /* ─── Sending ──────────────────────────────────────────────────────────── */

  /**
   * Sends, with what the editor can see in front of it.
   *
   * The context goes to the *model* and not to the transcript: showing
   * somebody four lines of their own selection quoted back at them is
   * noise in a column this narrow. `decorate` is the hook's hook for
   * exactly this.
   */
  const ask = useCallback(
    (value: string) => {
      /*
        A command or a shell line is not a message, and must not drag
        the open file into the conversation ahead of one. `shell` is
        checked as well as `/` now that the panel has a `!` prompt:
        `!npm test` runs one tool with no model at all, so there is
        nothing for a context seed to be read by.
      */
      if (shell || value.trim().startsWith("/")) {
        send(value);
        return;
      }
      const now = look();
      const context = seedContext(now, told.current);
      told.current = now;
      send(value, (prompt) => withContext(prompt, context));
    },
    [look, send, shell]
  );

  /* ─── Keys ─────────────────────────────────────────────────────────────── */

  /*
    On this subtree only, which is the difference from the window.

    The window binds its keys to the whole modal because nothing else
    is in it. Here CodeMirror is one tab away and has a keymap of its
    own, so everything below is bound to the panel's own element and
    nothing globally — a sidebar that claimed the arrow keys would be
    breaking the buffer to run itself.

    `stopPropagation` as well as `preventDefault`: the editor modal is
    an ancestor and claims Escape for closing, which would shut the
    whole editor on the keystroke meant to stop a turn.
  */
  /*
    The evidence outlives nothing.

    Answer from the window while the panel's dialog is open — same
    session, two surfaces — and the card goes. What is left is a dialog
    about a decision already made, and an Escape spent closing it.
  */
  useEffect(() => {
    if (!session.live) setDetails(false);
  }, [session.live]);


  /*
    Relative in, absolute out. See `openTarget`.

    `undefined` when there is no folder or no editor to open into, so
    the views draw plain text — a line number that looks like a
    control and does nothing is worse than one that looks like a
    number.
  */
  const openInEditor = useMemo(() => {
    if (!root || !onOpenFile) return undefined;
    return (path: string, line?: number, column?: number) => {
      const target = openTarget(root, path, line, column);
      if (target) onOpenFile(target.path, target.line, target.column);
    };
  }, [root, onOpenFile]);

  /* The plan, and whether it is open. Shut by default. */
  const [planOpen, setPlanOpen] = useState(false);
  /* The finished plan that was put away, by id. See the window, which
     carries the reasoning; at 320px a strip saying `all done` is a
     larger share of what there is to look at. */
  const [planAway, setPlanAway] = useState<number | null>(null);
  /* The window's five-second strip, in the column too: the picker is
     further out of the way here than it is there. */
  const modelChange = useModelChange(status.model);
  const plan = useMemo(
    () => planStrip(session.blocks, session.planAge),
    [session.blocks, session.planAge]
  );
  const planShown = plan && plan.id !== planAway ? plan : null;

  const onKeyDown = useCallback(
    (e: React.KeyboardEvent) => {
      const stop = () => {
        e.preventDefault();
        e.stopPropagation();
      };
      const bare = !e.metaKey && !e.ctrlKey && !e.altKey;
      const options = session.live?.prompt.options ?? [];
      const items = completion.items;

      // A text field owns its own keys — the sheets have one, and
      // Enter in it meant "send" until this was here.
      const target = e.target as HTMLElement | null;
      if (target instanceof HTMLInputElement && e.key !== "Escape") return;

      if (e.key === "Escape") {
        /*
          The closest thing first, and Escape only stays ours while
          there is one. With nothing open and nothing running it
          belongs to the editor, which is what this is inside.
        */
        if (details) {
          // Back to the card, and not an answer. The one way out of
          // the evidence that decides nothing must stay that way.
          stop();
          setDetails(false);
        } else if (sheet) {
          stop();
          setSheet(null);
        } else if (items.length || completion.empty) {
          stop();
          setText((t) => `${t} `);
        } else if (session.live) {
          stop();
          answer(session.live.prompt.denyIndex);
        } else if (session.running) {
          stop();
          interrupt();
        }
        return;
      }

      /* ⌘D: the evidence, at the length it actually is. The window's
         key, on the window's condition — at 320px the three-line cap
         bites more often, so this is needed more here, not less. */
      if (e.key === "d" && (e.metaKey || e.ctrlKey) && !e.altKey) {
        if (session.live && hasDetails(session.live.prompt)) {
          stop();
          setDetails(true);
        }
        return;
      }

      /* ctrl+t: the plan, the same key as the window's — including
         being the way back from the ✕. */
      if (e.key === "t" && e.ctrlKey && !e.metaKey && !e.altKey) {
        if (plan) {
          stop();
          if (planAway !== null) setPlanAway(null);
          else setPlanOpen((on) => !on);
        }
        return;
      }

      if (e.key === "Tab" && e.shiftKey && bare) {
        stop();
        const chord = options.findIndex((o) => o.chord === "shift+tab");
        if (session.live && chord >= 0) answer(chord);
        // All three modes, because the panel has the `plan` tool now.
        else setMode(cycleMode);
        return;
      }

      if (e.key === "Tab" && bare && items.length) {
        stop();
        complete(completion.at);
        return;
      }

      if ((e.key === "ArrowDown" || e.key === "ArrowUp") && bare) {
        const delta = e.key === "ArrowDown" ? 1 : -1;
        if (items.length) {
          stop();
          setPopupIndex((i) => (items.length + Math.min(i, items.length - 1) + delta) % items.length);
          return;
        }
        if (options.length) {
          stop();
          setChoice((i) => (options.length + i + delta) % options.length);
        }
        return;
      }

      /*
        The same four meanings as the window's, from the same place.

        These were two copies that agreed on a bug: with a card up,
        Enter confirmed the selected option — `Yes` — however much had
        been typed into the box underneath it.
      */
      if (e.key === "Enter" && !e.shiftKey && bare) {
        stop();
        enter(ask);
        return;
      }

      // The numbered options, as the card draws them. Only with
      // nothing typed: "1" is a digit in a sentence long before it is
      // a choice.
      if (session.live && !text && bare && /^[1-9]$/.test(e.key)) {
        const option = Number(e.key) - 1;
        if (option < options.length) {
          stop();
          answer(option);
        }
      }
    },
    [
      answer,
      ask,
      choice,
      complete,
      completion.at,
      completion.empty,
      completion.items,
      details,
      plan,
      planAway,
      enter,
      interrupt,
      session.live,
      session.running,
      setChoice,
      setMode,
      setPopupIndex,
      setText,
      sheet,
      text,
    ]
  );

  /* ─── Following the tail ───────────────────────────────────────────────── */

  /*
    Follow the answer down, but only if the reader is at it.

    Pinning unconditionally is the bug every streaming transcript
    ships with: scroll up to read what a tool returned and the next
    token drags you back. A narrow column fills fast, which makes this
    matter more here than in the window.
  */
  const [atBottom, setAtBottom] = useState(true);

  useEffect(() => {
    const el = scroll.current;
    if (el && atBottom) el.scrollTop = el.scrollHeight;
  }, [atBottom, session.blocks, session.live, session.running, session.status]);

  const toBottom = useCallback(() => {
    const el = scroll.current;
    if (!el) return;
    el.scrollTo({ top: el.scrollHeight, behavior: "smooth" });
    setAtBottom(true);
  }, []);

  /*
    A reference from the editor's context menu, landing in the box.

    Appended rather than replacing: somebody who has half a question
    typed and then goes to point at the code should come back to
    their half-question with the reference on the end of it.

    Keyed on the mention's id rather than its text, so asking about
    the same lines twice works — and `told` keeps the last one, which
    is what stops a re-render from pasting it again.
  */
  const toldMention = useRef<number | null>(null);
  useEffect(() => {
    if (!mention || toldMention.current === mention.id) return;
    toldMention.current = mention.id;
    setText((was) => {
      const before = was.trimEnd();
      return before ? `${before} ${mention.text}` : mention.text;
    });
    inputRef.current?.focus();
  }, [mention, setText, inputRef]);

  /* ─── Render ───────────────────────────────────────────────────────────── */

  /* The same ladder the window uses, in fewer words — the box is a
     third of the width and a sentence would not fit in it. */
  const placeholder = shell
    ? "Run a command — shown here, not sent to the model"
    : !root
      ? "Open a folder first"
      : !configured
        ? "No model set up"
        : session.live
          ? // Typing is saying no, and the box says which key does it.
            "Answer above — or type and ↵ to say no"
          : "Ask about this file";

  return (
    <div className="figy-panel" onKeyDown={onKeyDown}>
      <div className="figy-panel-head">
        <Bot size={12} className="shrink-0" />
        <span className="figy-panel-title">Agent</span>
        <span className="figy-panel-spacer" />
        {/*
          What this turn cost, where the window puts it in a status bar.

          A column this narrow has no room for a bar, and the number
          worth watching is the one that climbs — so it rides in the
          header and opens the same breakdown the window's does.
        */}
        {session.spent > 0 && (
          <button
            type="button"
            className="figy-panel-spend"
            onClick={() => show("usage")}
            title="This session's tokens and spend"
          >
            {formatCost(session.spent)}
          </button>
        )}
        {session.usage?.contextPercent != null && (
          <button
            type="button"
            className="figy-panel-spend"
            onClick={() => show("context")}
            title="What is filling the context window"
          >
            {session.usage.contextPercent}%
          </button>
        )}
        {session.blocks.length > 0 && (
          <button
            type="button"
            className="figy-panel-act"
            onClick={clear}
            title="Start a new conversation"
            aria-label="Start a new conversation"
          >
            {/*
              The same plus as everywhere else in the editor.

              It was an eraser, which draws the wrong half of what this
              does: nobody clicks it to be rid of the conversation
              behind them, they click it to start the next one — and
              rubbing out, next to a transcript somebody has been
              reading, reads as destroy. A pen was worse. In an IDE a
              pen means editing a file, which is the one thing this
              button does not do.

              A plus, because this window has already said what a plus
              means: a new editor tab in `EditorTabs`, a new terminal
              in `EditorTerminals`, a new one of whatever you are
              looking at. A glyph the surface has already taught needs
              no tooltip, and it is the quietest shape of the three
              beside a bare ✕.
            */}
            <Plus size={12} />
          </button>
        )}
        <button
          type="button"
          className="figy-panel-act"
          onClick={onClose}
          title="Close the agent panel"
          aria-label="Close the agent panel"
        >
          <X size={12} />
        </button>
      </div>

      {/* One line, no count — at 320px the step is worth more than
          the arithmetic. It opens over the transcript rather than
          pushing it, which is the column's own idiom for a screen. */}
      {modelChange && <ModelBar from={modelChange.from} to={modelChange.to} />}

      {planShown && (
        <PlanBar
          strip={planShown}
          open={planOpen}
          onToggle={() => setPlanOpen((on) => !on)}
          onUnpin={() => setPlanAway(planShown.id)}
          compact
        />
      )}

      <div
        className="figy-panel-scroll"
        ref={scroll}
        onScroll={(e) => {
          const el = e.currentTarget;
          setAtBottom(el.scrollHeight - el.scrollTop - el.clientHeight < 60);
        }}
      >
        {session.blocks.length === 0 ? (
          <PanelWelcome
            root={root}
            model={status.model}
            configured={configured}
            rules={rules}
            earlier={past.length}
            onConfigure={() => show("settings")}
            onResume={() => show("resume")}
          />
        ) : (
          <div className="figy-transcript figy-panel-transcript">
            {/* A notice's chip is a sentence the user is sending, so
                it goes through `ask` like any other. */}
            <Transcript
              blocks={session.blocks}
              running={session.running}
              at={openInEditor}
              onAction={ask}
              onPermissions={() => show("permissions")}
            />
            {/* The card was here, at the end of the scroll. It is by
                the composer now, as in the window and for the same
                reason — see `FigyCodeModal`, which carries the long
                version. */}
          </div>
        )}
      </div>

      {/*
        The window's dialogs, floated over the app.

        These were six screens of this column's own — `PanelSheet`, a
        switcher and about a thousand lines — built on the reasoning
        that a dialog cannot fit in 320px. That was true and the
        conclusion was wrong: what does not fit is the *column*, so the
        dialog should leave it. `FloatingDialogs` lifts them to the
        viewport, where they have the same room the window's have.

        What that buys is not tidiness. It is that there was one agent
        with two designs for every screen it has — two spend views, two
        context breakdowns, two model pickers — and every improvement
        to one of them was a thing that silently failed to happen to
        the other. `contextView` and `usageView` exist because those
        two had already drifted on the numbers; this is the same fix
        applied one level up, to the pixels.
      */}
      <FloatingDialogs>
        {sheet === "settings" && (
          <SettingsDialog
            /* Remounted when what is stored changes, so the draft
               starts from the saved state rather than from whatever
               was on screen last time. */
            key={`${status.models.length}|${status.active ?? ""}|${status.model}`}
            status={status}
            surface={SURFACE}
            onSave={(next: AgentSettings) => saveSettings(next, true)}
            onTest={() => agentTestRouter(SURFACE)}
            onClose={() => setSheet(null)}
          />
        )}

        {sheet === "context" && (
          <ContextDialog context={context} onClose={() => setSheet(null)} />
        )}

        {/*
          The same dialog the window opens, not a narrow copy of it.
          `compactView` holds every word and figure, and this column
          is 320px of the same thing — a second component here is how
          the two surfaces came to disagree about `/context`.
        */}
        {sheet === "compact" && (
          <CompactDialog
            preview={compaction}
            busy={session.running}
            onCompact={(focus) => {
              setSheet(null);
              void compact(focus);
            }}
            onClose={() => setSheet(null)}
          />
        )}

        {sheet === "usage" && (
          <UsageDialog totals={totals ?? EMPTY_TOTALS} onClose={() => setSheet(null)} />
        )}

        {sheet === "tools" && (
          <ToolsDialog tools={tools} context={context} onClose={() => setSheet(null)} />
        )}

        {sheet === "resume" && (
          <ResumeDialog
            conversations={past}
            onResume={(id) => void resume(id).then(() => setSheet(null))}
            onRename={renameConversation}
            onForget={forgetConversation}
            onClose={() => setSheet(null)}
          />
        )}

        {sheet === "permissions" && (
          <PermissionsDialog
            root={root}
            grants={grants}
            surface={SURFACE}
            onRevoke={revokeGrant}
            onClose={() => setSheet(null)}
          />
        )}

        {sheet === "project" && (
          <ProjectDialog
            root={root}
            index={index}
            model={status.model}
            configured={configured}
            rules={rules}
            /*
              No folder switching from here, which is why those props
              are optional now. This column works on whatever the
              editor has open — changing it from a dialog would move
              the editor out from under the buffers somebody is in.
            */
            others={[]}
            earlier={past.length}
            extraDirs={[]}
            counts={{}}
            onConfigure={() => show("settings")}
            onResume={() => show("resume")}
            onClose={() => setSheet(null)}
          />
        )}
      </FloatingDialogs>

      {/* The same dialog the window opens, and it fits: `.figy-dialog`
          is `min(560px, 100%)`, so at 320px it is the column. */}
      {details && session.live && (
        <PromptDetails
          prompt={session.live.prompt}
          selected={choice}
          onSelect={setChoice}
          onChoose={(option) => {
            setDetails(false);
            answer(option);
          }}
          onClose={() => setDetails(false)}
        />
      )}

      <div className="figy-panel-bottom">
        {/* First in the bar, directly above the composer. At 320px
            this matters more than it does in the window: a card in
            the scroll is most of the column, and scrolled past it is
            a turn that has quietly stopped. */}
        {session.live && (
          <div className="figy-prompt-in-flow">
            <PromptCard
              prompt={session.live.prompt}
              selected={choice}
              onSelect={setChoice}
              onChoose={answer}
              onDetails={() => setDetails(true)}
            />
          </div>
        )}

        {!atBottom && session.blocks.length > 0 && (
          <button type="button" className="figy-to-bottom" onClick={toBottom}>
            {/* The window's three cases, which this column never had.
                The card is in the bar, so a waiting question is never
                off screen; what is off screen is the call it is about. */}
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

        {/* Not while it is waiting on you: nothing is running, and the
            seconds would be counting the time spent reading the card. */}
        {(session.running || session.compacting) && !session.live && (
          <RunningLine
            label={session.status}
            /* A compaction has neither: see `RunningLine`. */
            elapsed={session.running ? formatElapsed(elapsed) : undefined}
            tokens={
              session.running
                ? formatTokens(session.usage?.output ?? session.streamed / 4)
                : undefined
            }
          />
        )}

        <CompletionPopup
          items={completion.items}
          selected={completion.at}
          hint={completion.slashing ? "a command" : "a file"}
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
          /*
            The column's Escape is a shorter ladder than the window's.
            It has no shell rung, and its bottom rung is the editor's
            rather than its own — so with nothing to take back there
            is no hint, because there is nothing this surface would
            do with the key.
          */
          escapeHint={escapeMeans({
            live: Boolean(session.live),
            leavesShell: false,
            running: session.running,
            closes: false,
          })}
          modelPicker={
            <ModelPicker
              models={status.models}
              active={status.active}
              onPick={(id) => void saveSettings(settingsFrom(status, { active: id }), true)}
              /*
                Models are *set up* in the window: the form is a table
                of providers, prices and keys, and it does not go in a
                column. This picks between ones that already exist,
                which is what a picker is for.
              */
              onManage={() => show("settings")}
            />
          }
          /*
            The same chip the window has, and the column needs it
            more: there is no room here for a row per job, and the
            panel it opens is the same width as everything else in a
            320px column.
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
          attachments={attachments}
          onFiles={addFiles}
          onRemoveFile={removeFile}
          onChange={(value) => {
            setText(value);
            setCaret(inputRef.current?.caret() ?? value.length);
            setPopupIndex(0);
          }}
          onCaret={() => setCaret(inputRef.current?.caret() ?? 0)}
          onInsert={insert}
          onCycleMode={() => setMode(cycleMode)}
          onSend={() => ask(text)}
          onStop={interrupt}
        />
      </div>

      {/*
        How full the window is — the one thing the window's status bar
        shows that this column had no room for.

        It used to be the model's name, directly under a composer with
        a model picker in it showing the same name. Two rows apart,
        the same string twice, and the one below was the one you could
        not click. The picker is the place that both names it and
        changes it, so this says the thing nothing else here says.

        Absent until a turn has been costed: a context meter reading
        nothing is worse than no meter.
      */}
      {session.usage?.contextPercent != null && (
        <button
          type="button"
          className="figy-panel-foot"
          onClick={() => show("context")}
          title="What is filling the context window"
        >
          <span className="figy-panel-model">
            ctx {Math.round(session.usage.contextPercent)}%
          </span>
          <span className="figy-panel-foot-dim">what is in it…</span>
        </button>
      )}
    </div>
  );
}

/**
 * The empty state, which is the first thing anybody sees of this panel.
 *
 * It was an icon and three grey paragraphs. Prose is the wrong shape
 * for the job: somebody opening this column is checking whether it is
 * ready — which folder, which model, what it will carry — and those
 * are four facts, not an essay. They read as an essay because they
 * were written as one.
 *
 * So it says the same things the window's welcome says, in the same
 * order and the same label-and-detail shape, narrowed to a column.
 * The two screens are the same product and should answer the same
 * questions the same way; the window has the room for projects and a
 * conversation list, and this has the room for the four lines that
 * decide whether you can start.
 *
 * **Two of those lines were dead ends.** "Open the FigyCode window and
 * add one in Settings" sent somebody to another window for a sheet
 * this panel has, and `{n} earlier here, under /resume` named a
 * command rather than offering the thing. Both are buttons now, which
 * is the same bug `ls` had when it recommended a tool that did not
 * exist: advice is cheap to write and expensive to follow.
 */
function PanelWelcome({
  root,
  model,
  configured,
  rules,
  earlier,
  onConfigure,
  onResume,
}: {
  root: string | null;
  model: string;
  configured: boolean;
  rules: ProjectRules | null;
  earlier: number;
  onConfigure: () => void;
  onResume: () => void;
}) {
  if (!root) {
    return (
      <div className="figy-panel-welcome">
        <HarnessMark size={20} />
        <p>Open a folder and this will answer questions about the files in it.</p>
      </div>
    );
  }

  return (
    <div className="figy-panel-welcome">
      {/*
        The service's mark and the service's name.

        This said `Figy` beside a generic robot, which is a third name for
        something the menu, the window's `aria-label`, Settings and the
        window's own welcome card all call **Figy Harness** — the same bug
        the window's card had, in the one surface that was missed. The name
        comes from the catalogue now, like everywhere else, and the robot is
        the mark the rest of the app draws for it.

        `in the editor` stays. It is not part of the name: it says which of
        the two surfaces this is, which is the one thing this column has to
        tell somebody who also has the window open.
      */}
      <div className="figy-panel-welcome-head">
        <HarnessMark size={16} />
        <span className="figy-panel-welcome-name">{AGENT_NAME}</span>
        <span className="figy-panel-welcome-where">in the editor</span>
      </div>

      <p className="figy-panel-welcome-copy">
        Ask about the code in front of you — a change, a fix, or an explanation.
      </p>

      <div className="figy-panel-facts">
        <div className="figy-panel-fact">
          <span className="figy-panel-fact-label">folder</span>
          <span className="figy-panel-fact-detail truncate" title={root}>
            {projectLabel(root)}
          </span>
        </div>

        {/*
          The one thing that stops the column working, said where it
          will be read rather than discovered on the first message —
          and with the way to fix it attached, because this panel has
          the sheet that fixes it.
        */}
        <div className="figy-panel-fact">
          <span className="figy-panel-fact-label">model</span>
          <span className="figy-panel-fact-detail">
            {configured ? (
              model
            ) : (
              <button type="button" className="figy-link" onClick={onConfigure}>
                not set up yet — add one…
              </button>
            )}
          </span>
        </div>

        <div className="figy-panel-fact">
          <span className="figy-panel-fact-label">rules</span>
          <span className="figy-panel-fact-detail">
            {rules ? (
              <>
                {rules.name}
                <span className="figy-sub"> · ~{formatTokens(rules.tokens)} a turn</span>
              </>
            ) : (
              <span className="dim">none</span>
            )}
          </span>
        </div>
      </div>

      {/*
        Why this is not just the window in a narrower box.

        It is the panel's whole reason to exist and it was the third
        paragraph of three. The open file is deliberately *not* named:
        `look()` is a function rather than a prop precisely so the
        selection does not re-render this column, so a filename here
        would be a fact the screen does not subscribe to and would
        eventually be wrong about.
      */}
      <p className="figy-panel-welcome-note">
        The file you have open and whatever is selected go with every question. The
        FigyCode window has to go looking for them.
      </p>

      {earlier > 0 && (
        <button type="button" className="figy-panel-welcome-resume" onClick={onResume}>
          <MessageSquare size={11} />
          <span>
            {earlier} earlier {earlier === 1 ? "conversation" : "conversations"} here
          </span>
          <span className="figy-panel-welcome-go">carry one on…</span>
        </button>
      )}

      <div className="figy-panel-welcome-keys">
        <span className="figy-key">@</span> a file
        <span className="figy-sub">·</span>
        <span className="figy-key accent">/</span> a command
        <span className="figy-sub">·</span>
        <span className="figy-key accent">shift+tab</span> plan
      </div>
    </div>
  );
}
