/**
 * Everything that can appear in the Figy Code transcript, drawn.
 *
 * Five kinds — a turn from each side, a tool call, a notice, and the plan —
 * down from ten. The rest drew a scripted transcript: command output cards,
 * a task summary, a plan card. They were good and they are in the history;
 * each comes back with the tool that produces it, as the list just did with
 * `todo_write`. A renderer with nothing on the other end of it is a state
 * nobody can reason about and the first thing to rot.
 *
 * The transcript is monospaced throughout. Not decoration: almost
 * everything in it is a path, a diff, a command or a count, and the one
 * prose line per turn reads perfectly well in the same face.
 */

import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
/*
  Seven icons, where there were twenty-eight.

  Twenty-two of them were the per-tool table on the tool row, which is
  a dot now — the transcript draws pictures only where there are no
  words for the thing, and a tool row's words are the whole row.
*/
import {
  AlertCircle,
  AlertTriangle,
  ChevronRight,
  Info,
  Scissors,
  Sparkles,
  Square,
  type LucideIcon,
} from "lucide-react";
import { Markdown } from "../Updates/Markdown";
import { CopyButton, CopyHost } from "../Shared/CopyButton";
import { Coloured, useHighlight, Writing } from "./Coloured";
import { splitReasoning, gist } from "../../services/figycode-reasoning";
import { ToolViewBody, viewAsText, type OpenAt } from "./FigyToolViews";
import { groupRuns, type Rendered } from "../../services/figycode-session";
import {
  formatCost,
  formatElapsed,
  formatTokens,
  groupTurns,
  PLAN_CARRY_ON,
  rowScale,
  shouldOpen,
  turnEnd,
  turnSummary,
  type Block,
  type DiffLine,
  type PlanStrip,
  type Notice,
  type TodoItem,
  type ToolRow,
  type ToolView,
} from "../../services/figycode-blocks";

/**
 * How much of a result a row shows before it has to be asked twice.
 *
 * Opening a row is a cheap act and it should stay one: a
 * four-hundred-line file between the question above and the answer
 * below is not an expansion, it is losing your place.
 */
const CAPPED_LINES = 18;

/**
 * A clock that only runs while the row does.
 *
 * On the row rather than passed down from the turn, because a turn
 * that has been going two minutes says nothing about whether *this*
 * call is stuck — which is the question somebody has when a row has
 * been spinning and nothing else has happened.
 *
 * A second is the right resolution: this is read, not raced.
 */
function useElapsed(since: number | undefined, running: boolean | undefined): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!running || !since) return;
    setNow(Date.now());
    const tick = window.setInterval(() => setNow(Date.now()), 1000);
    return () => window.clearInterval(tick);
  }, [running, since]);
  return since && running ? Math.max(0, Math.round((now - since) / 1000)) : 0;
}

/** The last `n` lines, which are the ones still moving. */
function tail(text: string, n: number): string {
  const lines = text.split("\n");
  return lines.length <= n ? text : lines.slice(-n).join("\n");
}

/* ─── Diffs ───────────────────────────────────────────────────────────────── */

export function Diff({
  lines,
  /**
   * Put `+n −m` above the hunk.
   *
   * Off in the transcript, where the row immediately above already
   * says it — a 24px bar holding a number that is four pixels higher
   * up is a bar holding nothing. On in the approval card, which has
   * no row above it and where the scale of a change is most of what
   * is being approved.
   */
  counts = false,
  /**
   * The file this is a change to, for syntax colour.
   *
   * Only the extension is used, and only to pick a grammar — absent,
   * the diff draws the way it always has. It is optional because one
   * caller genuinely does not know: `git_diff` hands back a unified
   * diff of several files at once, and there is no single path to
   * name.
   */
  path,
}: {
  lines: DiffLine[];
  counts?: boolean;
  path?: string;
}) {
  const added = lines.filter((line) => line.sign === "+").length;
  const removed = lines.filter((line) => line.sign === "-").length;
  const shown = lines.filter((line) => line.sign !== "…");
  const text = shown
    .map((line) => `${line.sign === " " ? " " : line.sign}${line.text}`)
    .join("\n");

  /*
    The displayed lines, parsed as one piece of source.

    Which is a compromise, and worth naming: a hunk with removals in
    it is not valid source — the old line and the new one are both
    there, one after the other — so a parser reading straight through
    can be wrong about what follows a change. Highlighting each side
    separately and stitching the result back together is the correct
    version and is what a dedicated review tool does.

    It is the compromise every inline diff makes, because the failure
    is local and self-correcting: lezer resynchronises within a line
    or two, so the worst case is a few tokens the wrong colour in the
    middle of a hunk, against every line being grey.

    The elided `…` rows are dropped first. They are not source, and a
    gap standing for forty lines would otherwise read to the parser
    as one empty line — closing braces it never saw opened.
  */
  const colours = useHighlight(shown.map((line) => line.text).join("\n"), path);

  return (
    <div className="figy-copy-host figy-diff">
      {/*
        The copy button floats, the way it does over an output block.

        It used to need a 24px bar of its own, which also carried
        `+n −m` — and in the transcript that bar sat directly under a
        row that had just said the same two numbers. A strip of chrome
        per diff, to repeat the line above it.
      */}
      <CopyButton text={text} label="Copy this change" />
      {counts && (added > 0 || removed > 0) && (
        <div className="figy-diff-head">
          {added > 0 && <span className="figy-add">+{added}</span>}
          {removed > 0 && <span className="figy-del">-{removed}</span>}
        </div>
      )}
      {/* `at` walks the shown lines, so a gap row does not consume a
          line of colour — `colours` was parsed without them. */}
      {(() => {
        let at = 0;
        return lines.map((line, i) =>
          line.sign === "…" ? (
            <div key={i} className="figy-diff-gap">
              …
            </div>
          ) : (
            <div
              key={i}
              className={`figy-diff-line ${
                line.sign === "+" ? "add" : line.sign === "-" ? "del" : ""
              }`}
            >
              <span className="figy-diff-no">{line.no ?? ""}</span>
              <span className="figy-diff-sign">{line.sign === " " ? "" : line.sign}</span>
              <span className="figy-diff-text">
                <Coloured spans={colours?.[at++]} text={line.text} />
              </span>
            </div>
          )
        );
      })()}
    </div>
  );
}

/* ─── A tool call ─────────────────────────────────────────────────────────── */

/**
 * The mark every tool row leads with: one dot, the same on all of them.
 *
 * There was a table here mapping thirty tools to thirty lucide icons,
 * and four permission classes to four colours — a `FileText` in grey
 * for a read, a `PenLine` in teal for an edit, a `Terminal` in amber
 * for a command. It was built to say *what kind of work* and *what it
 * does to the world* without reading the row, and what it actually
 * produced was a column of small coloured pictures down the left of
 * the transcript, every one of them competing with the sentence
 * beside it that says the same thing in words.
 *
 * The words win. `Edit  fixing the path check` does not need a pen
 * drawn next to it, and a reader scanning for the call that failed
 * was scanning past teal, amber and violet to find the red one.
 *
 * So: a dot. It marks where a row starts, it is the same shape in
 * every state so nothing is ever swapped out mid-call, and the only
 * colour it takes is one that means something — a failure, or a
 * question waiting on you. It breathes while the call runs and goes
 * still when it ends, which is the whole of what the spinner was for.
 */

/**
 * Views that print their own subject, so a headline above them is a
 * second copy of it.
 *
 * `terminal` leads with `$ the command`, `file` with the path and the
 * range, `page` with the title and the host. The rest are lists of
 * things found, and what they were found in is the headline's job.
 */
function namesItself(view: ToolView | undefined): boolean {
  return view?.kind === "terminal" || view?.kind === "file" || view?.kind === "page";
}

export function ToolCall({
  tool,
  /**
   * Opening the list of grants, from a row one of them allowed.
   *
   * The badge is the only place a grant is visible while it is doing
   * something, so it is also the shortest way to the screen that can
   * take it back. Not a revoke button: one click, no confirmation, on
   * a target the size of a tooltip is the wrong shape for undoing a
   * permission — and this window has no row menus to put it in.
   */
  onPermissions,
  /**
   * Going to a place the result names. See `OpenAt`.
   *
   * Threaded from the surface rather than read from a context,
   * because the two surfaces reach an editor by different routes and
   * one of them may have no editor at all — so this is sometimes
   * genuinely absent, and the views draw plain text when it is.
   */
  at,
}: {
  tool: ToolRow;
  onPermissions?: () => void;
  at?: OpenAt;
}) {
  /*
    `null` until somebody clicks: a diff opens itself and output does not.

    What changed is the answer to the question an edit was asked, so
    hiding it behind a triangle makes the reader click every row. A
    command's four hundred lines of build log is the opposite — it is
    there to be opened when something went wrong.

    It cannot be a plain `useState(shouldOpen(tool))`, because the row
    exists before its result does: the initial value would be read while
    the call was still running, and the result would arrive to find the
    row shut.
  */
  const [toggled, setToggled] = useState<boolean | null>(null);
  /*
    A second limit inside the first.

    Opening a row should not mean a four-hundred-line file between
    the question above it and the answer below. The body is capped
    and scrolls; "show all" takes the lid off for the one row where
    somebody wants the whole thing.
  */
  const [whole, setWhole] = useState(false);
  const seconds = useElapsed(tool.startedAt, tool.running);
  const body = tool.diff ?? tool.output;

  /*
    How far it has got, while it is getting there.

    A spinner says a thing is happening. It does not say whether it
    is happening *to* anything, which is the question after the
    first ten seconds — and with a file being written or a build
    running, the answer is a number that goes up.
  */
  const progress = tool.writing
    ? `${tool.writing.split("\n").length} lines`
    : tool.live
      ? `${tool.live.length} lines`
      : /*
          A sub-agent is a whole conversation behind one row, and the
          only thing it can honestly show is how far through it is.
          Without this, a `task` that ran for a minute looked exactly
          like one that had hung.
        */
        tool.rounds
          ? [
              tool.rounds === 1 ? "1 round" : `${tool.rounds} rounds`,
              tool.wrote ? formatTokens(tool.wrote) : "",
            ]
              .filter(Boolean)
              .join(" · ")
          : "";
  const expandable = !!tool.view || (!!body && body.length > 0);
  // What was toggled by hand wins; `shouldOpen` decides the rest, and
  // has the reasoning for each case.
  const open = toggled ?? shouldOpen(tool);

  /**
   * What opening would show, so the triangle is worth pressing.
   *
   * From the result's own counts where the tool reported them, and
   * from the lines on screen otherwise. `12 matches` and `3 problems`
   * are what decide whether to open a row; `18 lines` is a fact about
   * the box rather than about the work.
   */
  const size = rowScale(tool);

  /*
    Which of the six a row is in, said once.

    Running, waiting, failed, refused, empty, done. They were a
    handful of booleans read in four places, and `empty` was not one
    of them at all — a call that found nothing looked exactly like a
    call whose result nobody had drawn yet.

    `waiting` is newest and arrived for the same reason: the row for
    a call the card is asking about has no result and is not running,
    so it fell through to `empty` and wore the finished mark. A row
    that says `Bash  rm -rf build` with a tick on it, above a card
    asking whether to run it, is the window answering its own
    question.
  */
  const state = tool.running
    ? "running"
    : tool.waiting
      ? "waiting"
      : tool.failed
        ? "failed"
        : tool.refused
          ? "refused"
          : !expandable
            ? "empty"
            : "done";

  return (
    <div className={`figy-tool ${state}`}>
      <button
        type="button"
        className={`figy-tool-row ${state} ${tool.cls ?? "unknown"} ${
          expandable ? "expandable" : ""
        }`}
        onClick={expandable ? () => setToggled(!open) : undefined}
        tabIndex={expandable ? 0 : -1}
        aria-expanded={expandable ? open : undefined}
      >
        {/*
          Column one: a dot, and nothing is ever swapped into it.

          It used to be column one *and* the state — a ring while the
          call ran, then a dashed circle, an alert, a shield or the
          tool's own glyph when it ended — so the leftmost mark on
          every row changed shape and colour at the moment the work
          finished. A dozen rows doing that is a column that twitches
          while you read the one above it.

          One element now, in every state. The call starting does not
          replace it, the call ending does not replace it: it breathes
          while the work is happening and is still when it is not, and
          that is the only difference between a row mid-flight and a
          row that is done.
        */}
        <span className={`figy-tool-dot ${state}`} aria-hidden />

        {/* Column two: the verb, in a column of its own so twenty
            rows start their subject in the same place. */}
        <span className="figy-tool-name">{tool.name}</span>

        {/*
          Column three: what it is doing. One thing, in words.

          It used to be three — the result's headline, or failing that
          the target, and then the reason after it — and on a `bash`
          row the target is the command, so a row read `npm run build
          -- --filter=web --no-cache · building the web bundle` and
          then ran out of width and cut both. Three facts competing
          for one line, and the one that reads like a sentence lost.

          So: the reason, which is the model saying what it is up to,
          and nothing else. The command, the path, the headline and
          the counts are all in the body, which is one click away and
          — for anything running or being edited — already open.

          The target is the fallback rather than the preference: an
          older backend sends no reason, and a row with an empty
          middle is worse than a row showing a path.

          ## Both are in the DOM, and only one is ever on screen

          The fallback used to be a `?:`, so a row with a reason had
          no target in it at all. That is fine until the column gets
          narrow — and at 520px the stylesheet hides the reason,
          because prose is the first thing a cramped row should give
          up. Together those two rules met in the middle: in the
          editor's panel, every `Bash` row with a reason rendered its
          verb, its counts, and nothing between them. The command was
          not truncated, it was never there to truncate.

          So both are rendered and CSS picks. Wide rows show the
          reason and hide `.spare`; narrow rows do the reverse and
          fall back to the fact, which is the trade the container
          query was always describing.
        */}
        <span className="figy-tool-what">
          {tool.target && (
            <span className={`figy-tool-target ${tool.why ? "spare" : ""}`}>{tool.target}</span>
          )}
          {tool.why && <span className="figy-tool-why">{tool.why}</span>}

          {/*
            Allowed by something you said earlier.

            Quiet on purpose: it is not a warning, it is the answer to
            "why was I not asked about this". A call nobody was ever
            asked about and a call a grant let through looked
            identical, and this is the only place the difference can
            be seen — the rule is in the tooltip, and revoking it is
            one click away in `/permissions`.
          */}
          {tool.allowedBy && (
            <button
              type="button"
              className="figy-tool-allowed"
              onClick={onPermissions}
              title={`Allowed by your rule: ${tool.allowedBy} — open what you have allowed`}
            >
              allowed by you
            </button>
          )}
        </span>

        {/*
          Column four: the numbers, right-aligned and tabular, so the
          carets line up down the edge of a run of calls.

          The state glyphs that briefly lived here — a spinner, a
          dashed circle, an alert, a shield — have gone back to being
          one thing in column one. Four marks for four states is four
          shapes to learn for facts the row is already carrying: the
          clock below says it is running, the error line below says it
          failed, the card below says it is asking. The dot only has
          to say *which* of those is going on, and a colour does that
          without adding a picture to every row.
        */}
        <span className="figy-tool-scale">
          {tool.added !== undefined && <span className="figy-add">+{tool.added}</span>}
          {tool.removed !== undefined && <span className="figy-del">-{tool.removed}</span>}
          {state === "running" && progress && <span>{progress}</span>}
          {state === "running" && seconds > 0 && (
            <span className="figy-tool-seconds">{formatElapsed(seconds * 1000)}</span>
          )}
          {/*
            What this result will cost on every turn from here on.

            A tool result is not paid for once. It sits in the history
            and is re-sent with every later request, so a single 20k
            read is the most expensive thing in a long session — and
            the backend had always measured it and thrown the figure
            away. On the row it went by, where somebody can connect
            the price to the call that caused it.
          */}
          {tool.tokens !== undefined && tool.tokens > 0 && (
            <span className="figy-tool-tokens" title="Added to the conversation, and re-sent with every later turn">
              {formatTokens(tool.tokens)}
            </span>
          )}
          {expandable && (
            <>
              {size && <span className="figy-tool-size">{size}</span>}
              <span className="figy-caret">{open ? "▾" : "▸"}</span>
            </>
          )}
        </span>
      </button>

      {/*
        The way out of a long command, said where somebody is waiting.

        The key exists whether or not this is on screen, and a key
        nobody knows about is a key nobody presses — so it is offered
        at the moment the question arises, which is a few seconds into
        a command rather than at the start of one. Before that it is
        an answer to a question nobody has asked yet, flickering on
        every `ls`.

        `bash` only. The other long tools cannot be let go of: there
        is no process to hand anywhere.
      */}
      {state === "running" && tool.tool === "bash" && seconds >= 4 && (
        <div className="figy-tool-escape">ctrl+b to leave it running in the background</div>
      )}

      {/*
        The one row with nothing to do about it, given something.

        A failed call is what somebody looks at longest, and until now
        it offered a red line and no way to act on it. The error is
        copyable because the next thing anybody does with it is paste
        it somewhere.

        There is deliberately no "retry" beside it. A failed tool
        result goes straight back to the model, which reads it and
        decides what to do next inside the same turn — usually before
        anybody has finished reading the row. A button that ran the
        call again would either duplicate that or put work into the
        window that the conversation has no record of.
      */}
      {state === "failed" && tool.meta && (
        <div className="figy-tool-failed">
          <span className="figy-tool-failed-text">{tool.meta}</span>
          <CopyButton text={tool.meta} label="Copy this error" />
        </div>
      )}

      {/*
        The file, as it is written.

        `write` is instant and its *content* takes half a minute to
        arrive, so this is the only part of creating a file anybody
        can watch. The tail rather than the head, because the line
        being written is the one that is moving.
      */}
      {tool.running && tool.writing && (
        /* 14 lines, which is what `.figy-tool-live.code`'s fixed
           230px holds at this size — the box does not grow, so a
           count larger than it fits would scroll and a smaller one
           would leave a gap at the top. */
        <Writing text={tail(tool.writing, 14)} path={tool.target} />
      )}

      {/*
        What it is saying while it says it.

        The last few lines only: what somebody watching a build wants
        is the line it is on, and the forty before it are scrollback
        they can read in full the second it finishes. Replaced by the
        real output when the tool returns, which is why this is a
        separate field and not an early `output`.
      */}
      {tool.running && tool.live && tool.live.length > 0 && (
        <pre className="figy-tool-live">{tool.live.join("\n")}</pre>
      )}

      {expandable && open && (
        <>
          {/*
            The result's own one-line summary, where the row used to
            carry it.

            `dummy-data.md — 1 replacement at line 1`, `README.md — 36
            lines`. It is a fact about the result, so it belongs with
            the result — and it is the only thing in the body that
            names the file or the count, now that the row says only
            what the model was trying to do.

            Not drawn when the body is a `terminal` or a `file` view,
            which print their own subject at the top: the command on
            its prompt line, the path on its header. Two copies of a
            path three pixels apart is what moving this here was
            meant to stop.
          */}
          {tool.meta && !namesItself(tool.view) && (
            <div className="figy-tool-headline">{tool.meta}</div>
          )}
          <div className={`figy-tool-body ${whole ? "whole" : ""}`}>
            {tool.diff ? (
              <Diff lines={tool.diff} path={tool.target} />
            ) : tool.view ? (
              /*
                The result drawn as what it is. Keeps the copy button
                the blob has, because a view that cannot be copied out
                is a view people would rather was a blob.
              */
              <CopyHost text={viewAsText(tool.view)} label="Copy this result">
                <ToolViewBody view={tool.view} at={at} />
              </CopyHost>
            ) : (
              <CopyHost text={tool.output!.join("\n")} label="Copy this output">
                <pre className="figy-output">{tool.output!.join("\n")}</pre>
              </CopyHost>
            )}
          </div>
          {/*
            Offered only when there is more than the box is showing.
            A button that says "show all 6 lines" over six lines is
            a button that teaches people to ignore buttons.
          */}
          {(body?.length ?? 0) > CAPPED_LINES && (
            <button type="button" className="figy-tool-more" onClick={() => setWhole(!whole)}>
              {whole ? "Collapse" : `Show all ${body!.length} lines`}
            </button>
          )}
        </>
      )}
    </div>
  );
}

/* ─── Something went wrong, or nearly did ─────────────────────────────────── */

const NOTICE_GLYPH: Record<Notice["tone"], LucideIcon> = {
  stop: Square,
  warn: AlertTriangle,
  info: Info,
  error: AlertCircle,
};

/**
 * Something the window has to say, said the way the transcript says
 * everything else.
 *
 * This was a card: a tinted panel with a two-pixel coloured edge, one
 * of four backgrounds, a glyph and a bold title. Four of them down a
 * session — a model swap, a background job, a compaction, a failed
 * turn — and the transcript stopped being a record of work and became
 * a stack of alarms, each one the loudest thing on screen regardless
 * of whether it mattered. The model changing is not an incident. A
 * `npm run dev` exiting is not an incident. Panels taught people to
 * skim past the one that was.
 *
 * So: no panel, no fill, no bar. A glyph in the same 16px column the
 * tool rows use, a title, and the sentence under it — the shape of a
 * tool row, because that is what these are. Tone is one small glyph's
 * colour and nothing else, which leaves a real failure the only red
 * thing in a quiet column and gives it back the weight the tinting
 * had spent.
 *
 * The actions stay as they were. They are the only part of this that
 * was ever a control, and "Carry on" after an interruption is the one
 * thing somebody wants to click.
 */
export function NoticeBlock({
  notice,
  onAction,
}: {
  notice: Notice;
  onAction: (label: string) => void;
}) {
  const Glyph = NOTICE_GLYPH[notice.tone];

  return (
    <div
      className={`figy-notice ${notice.tone}`}
      /* A failure is worth interrupting a screen reader for; a model
         swap is not, and `status` waits for a pause. */
      role={notice.tone === "error" ? "alert" : "status"}
    >
      <span className="figy-notice-glyph" aria-hidden>
        <Glyph size={12} strokeWidth={1.75} />
      </span>
      <div className="figy-notice-main">
        <div className="figy-notice-title">{notice.title}</div>
        <div className="figy-notice-body">{notice.body}</div>
      </div>
      {notice.actions && (
        <div className="figy-notice-actions">
          {notice.actions.map((action) => (
            <button
              key={action.label}
              type="button"
              className={`figy-chip ${action.primary ? "primary" : ""}`}
              onClick={() => onAction(action.label)}
            >
              {action.label}
            </button>
          ))}
        </div>
      )}
    </div>
  );
}

/* ─── The plan ────────────────────────────────────────────────────────────── */

/**
 * The to-do list, which is the one block that is a *state* rather than
 * something that happened.
 *
 * So there is only ever one of it, and a new `todo_write` moves it to the
 * end of the transcript instead of adding a second. Ten copies of a list
 * down the scroll would bury the work between them, and the question this
 * answers — *where is it up to* — is only ever about the latest.
 *
 * Memoised for the same reason the assistant turn is: it sits above a
 * streaming answer and has not changed.
 */
/**
 * The plan, pinned where it can be seen.
 *
 * The inline block records *when* the planning happened and stays
 * there; this follows the work. One line shut — `Plan 3 of 5 · wiring
 * the stash list` — because the count on its own is a progress bar and
 * the step is the answer to "what is it doing".
 *
 * It opens to the full list rather than linking to the block, since the
 * block may be forty rows up: the thing somebody wants when they ask
 * about the plan is the plan, not a journey to it.
 */
/**
 * A model swap, noticed for five seconds and then gone.
 *
 * Changing model changed nothing you could see. The picker's own
 * label updated — at the far bottom-right of the window, which is
 * not where anybody is looking after they pick something — and the
 * next answer simply came from somewhere else. Two models with
 * similar names and a mis-click is a session you spend wondering why
 * the answers got worse.
 *
 * `null` until there is one, and `null` again after `ms`. Never on
 * first load: the model arriving from settings is not a change
 * anybody made, and a strip announcing `→ gpt-5` every time the
 * window opens is a strip people learn to look past.
 */
export function useModelChange(model: string, ms = 5000): { from: string; to: string } | null {
  const seen = useRef<string | null>(null);
  const [change, setChange] = useState<{ from: string; to: string } | null>(null);

  useEffect(() => {
    const was = seen.current;
    seen.current = model;
    // `!was` covers both the first run and the empty string settings
    // start out with, which are the same case: nothing changed, a
    // value arrived.
    if (!was || !model || was === model) return;

    setChange({ from: was, to: model });
    const timer = window.setTimeout(() => setChange(null), ms);
    return () => window.clearTimeout(timer);
  }, [model, ms]);

  return change;
}

/**
 * The strip that says it, in the plan bar's slot and its shape.
 *
 * Deliberately the same furniture: a thin bar under the header, above
 * the scroll, for a fact about the session rather than about the
 * conversation. The plan bar stays until the plan is done; this one
 * is gone in five seconds, because what it reports is finished the
 * moment it happens and a permanent bar saying which model is
 * answering is what the picker already is.
 */
export function ModelBar({ from, to }: { from: string; to: string }) {
  return (
    <div className="figy-model-bar" role="status">
      <span className="figy-model-bar-label">Model</span>
      <span className="figy-model-bar-from">{from}</span>
      <span className="figy-model-bar-arrow" aria-hidden>
        →
      </span>
      <span className="figy-model-bar-to">{to}</span>
    </div>
  );
}

export const PlanBar = memo(function PlanBar({
  strip,
  open,
  onToggle,
  /** The panel has no room for the count. See `compact`. */
  compact,
  /**
   * Putting a finished plan away.
   *
   * Offered only when every step is done, which is the whole point:
   * the bar exists to answer *where is it up to*, and once the answer
   * is "all of it" the bar is a line across the top of the window
   * saying nothing that will change again. Not offered mid-plan — a
   * strip you can dismiss halfway is a strip people dismiss halfway
   * and then wonder what happened to the plan.
   *
   * It hides a strip; it does not throw away a list. The block stays
   * in the transcript where the planning happened, and `ctrl+t` opens
   * the bar again.
   */
  onUnpin,
}: {
  strip: PlanStrip;
  open: boolean;
  onToggle: () => void;
  compact?: boolean;
  onUnpin?: () => void;
}) {
  const finished = strip.done === strip.total;

  return (
    <div className={`figy-plan-bar${open ? " open" : ""}`}>
      {/* The head and the ✕ are siblings rather than nested, because a
          button inside a button is one click target, and which of the
          two it is depends on the browser. */}
      <div className="figy-plan-top">
        <button
          type="button"
          className="figy-plan-head"
          onClick={onToggle}
          aria-expanded={open}
          title={open ? "Hide the plan (ctrl+t)" : "Show the plan (ctrl+t)"}
        >
          <span className="figy-plan-caret" aria-hidden>
            {open ? "⌄" : "›"}
          </span>
          <span className="figy-plan-title">Plan</span>
          {!compact && (
            <span className="figy-plan-count">
              {strip.done} of {strip.total}
            </span>
          )}
          {/* The step, which is what the line is for. A finished plan
              says so instead, because naming no step reads as a strip
              that has lost track of itself. */}
          <span className="figy-plan-current">{finished ? "all done" : strip.current}</span>
          {/*
            Staleness, made visible rather than left silent.

            The window cannot know a step was finished — only the model
            can say that, and the trouble is that it sometimes does not.
            What it can say is how long the model has been quiet about a
            list it is supposedly working down.
          */}
          {strip.freshness && <span className="figy-plan-stale">{strip.freshness}</span>}
        </button>

        {finished && onUnpin && (
          <button
            type="button"
            className="figy-plan-unpin"
            onClick={onUnpin}
            title="Put the finished plan away — ctrl+t brings it back"
            aria-label="Put the finished plan away"
          >
            ✕
          </button>
        )}
      </div>

      {open && (
        <div className="figy-plan-list">
          {strip.items.map((item, i) => (
            <div className={`figy-todo ${item.status}`} key={`${i}-${item.text}`}>
              <span className="figy-todo-mark" aria-hidden>
                {item.status === "done"
                  ? "✓"
                  : item.status === "running"
                    ? "▸"
                    : item.status === "paused"
                      ? "▹"
                      : "○"}
              </span>
              <span className="figy-todo-text">{item.text}</span>
            </div>
          ))}
        </div>
      )}
    </div>
  );
});

export const Todos = memo(function Todos({
  items,
  /**
   * How many steps were open when the turn stopped, if one has.
   *
   * The whole of the to-do fix that the window can see. Until now a
   * plan that the model stopped updating sat there saying `2 of 5`
   * under an answer that said the work was done, and nothing on either
   * side noticed the two disagreed.
   */
  openAtEnd,
  onAction,
  onClose,
}: {
  items: TodoItem[];
  openAtEnd?: number;
  onAction?: (label: string) => void;
  onClose?: () => void;
}) {
  const done = items.filter((item) => item.status === "done").length;
  const open = items.length - done;
  /*
    Only while it is still true. The mark rides on the block, and the
    block survives the person ticking the list off by hand — at which
    point there is nothing open and nothing to say about it.
  */
  const stopped = !!openAtEnd && open > 0;

  return (
    <div className={`figy-todos${stopped ? " stopped" : ""}`}>
      <div className="figy-todos-head">
        <span className="figy-todos-title">Plan</span>
        <span className="figy-todos-count">
          {done} of {items.length} done
        </span>
      </div>
      {items.map((item, i) => (
        <div className={`figy-todo ${item.status}`} key={`${i}-${item.text}`}>
          {/*
            The glyph carries the state, because that is what gets
            scanned — the colour is a second signal for the one line
            that matters and not the only one, which keeps the list
            readable for anybody who cannot tell the two greens apart.
          */}
          <span className="figy-todo-mark" aria-hidden>
            {item.status === "done"
              ? "✓"
              : item.status === "running"
                ? "▸"
                : /*
                    The same arrow, hollowed. A step somebody stopped is
                    the step that was running — it keeps its shape so the
                    eye lands in the same place, and loses its fill so it
                    is plainly not still going.
                  */
                  item.status === "paused"
                  ? "▹"
                  : "○"}
          </span>
          <span className="figy-todo-text">{item.text}</span>
        </div>
      ))}

      {/*
        The turn stopped; the list did not finish.

        Said as a line on the list rather than as a notice, because it
        is a state the list is in and the list is already on screen.
        Deliberately not worded as a failure: a turn that stops to ask
        a question leaves steps open too, and the window cannot tell
        the two apart — what it can tell you is what is left, and offer
        the two things anybody does about it.

        Neither chip happens by itself. Carrying on is a message and
        costs a turn, and spending one without being asked is the one
        thing this window does not do.
      */}
      {stopped && (
        <div className="figy-todos-open">
          <span className="figy-todos-open-text">
            {open === 1 ? "1 step is still open" : `${open} steps are still open`}
          </span>
          {onAction && (
            <button
              type="button"
              className="figy-chip primary"
              onClick={() => onAction(PLAN_CARRY_ON)}
            >
              Carry on
            </button>
          )}
          {onClose && (
            <button type="button" className="figy-chip" onClick={onClose}>
              Looks done
            </button>
          )}
        </div>
      )}
    </div>
  );
});

/* ─── The two plain ones ──────────────────────────────────────────────────── */

/**
 * What the model said, as Markdown.
 *
 * Models write Markdown — headings, lists, tables, fenced code — and this
 * window used to render one thing from it, `**bold**`, with everything
 * else arriving as the characters the model typed. A numbered list came
 * out as `1. 2. 3.` run together in one paragraph, and a fenced block was
 * three backticks and its content as prose.
 *
 * The renderer is the repository's own, the one the release notes and the
 * editor's `.md` preview already use. It builds React elements and never
 * touches `dangerouslySetInnerHTML`, which matters more here than
 * anywhere else in the app: this is a language model's output, going
 * straight onto a page, and "we sanitised it correctly" is a weaker claim
 * than "there is no HTML path at all".
 *
 * `compact` rather than `document`: these are a few sentences between
 * tool calls, not a file being read. It is also the variant without
 * Mermaid, which is right — a diagram in a one-line answer is not a thing
 * to render, and the component behind it is a megabyte.
 *
 * **Memoised**, because the last block of a streaming turn re-renders on
 * every token and the ones above it have not changed. Without this, a
 * long answer re-parses the whole transcript per token.
 */
/**
 * A thought, shut.
 *
 * Shut by default, like a tool run and for the same reason: it is the
 * working, not the answer. Somebody reading the transcript wants to
 * know what the agent *did*; the thinking matters on the turn where it
 * did something strange, and then they open it.
 *
 * The row carries the opening clause rather than just the word
 * "Thought", because a column of identical shut rows makes somebody
 * open every one to find the interesting one.
 *
 * While it is still arriving there is nothing to summarise and nothing
 * to open — a caret that appears, then moves as the text grows, is a
 * control that cannot be hit. So it says it is thinking, and becomes a
 * button when the thought is complete.
 */
function Thought({ text, open: streaming }: { text: string; open: boolean }) {
  const [open, setOpen] = useState(false);

  if (streaming) {
    return (
      <div className="figy-thought thinking">
        <span className="figy-thought-icon" aria-hidden>
          <Sparkles size={12} strokeWidth={1.75} />
        </span>
        <span className="figy-thought-gist">Thinking…</span>
      </div>
    );
  }

  return (
    <div className={`figy-thought${open ? " open" : ""}`}>
      <button
        type="button"
        className="figy-thought-head"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
      >
        <span className="figy-thought-icon" aria-hidden>
          <Sparkles size={12} strokeWidth={1.75} />
        </span>
        <span className="figy-thought-gist">{open ? "Thought" : gist(text)}</span>
        <span className="figy-caret">{open ? "▾" : "▸"}</span>
      </button>
      {open && <div className="figy-thought-body">{text}</div>}
    </div>
  );
}

/**
 * What a compaction left behind, shut.
 *
 * The headline is the part worth seeing every time — what the window
 * got back, and how much conversation is left — and it is the figure
 * that makes the *next* `/compact` a decision rather than a guess.
 * The summary under it is what somebody opens when they want to know
 * whether the thing they settled an hour ago came through.
 *
 * Opened, it is read rather than scanned, so it gets the markdown it
 * was written in: the prompt asks for headings — Asked, Learned,
 * Changed, Decided, Outstanding — and a wall of text with `-` in it
 * is a worse version of the thing the model actually produced.
 *
 * Copyable, because the one time somebody wants this badly is when a
 * summary dropped something and they are writing the next message to
 * put it back.
 */
function SummaryBlock({
  text,
  reclaimed,
  messages,
}: {
  text: string;
  reclaimed?: number;
  messages?: number;
}) {
  const [open, setOpen] = useState(false);

  return (
    <div className={`figy-summary${open ? " open" : ""}`}>
      <button
        type="button"
        className="figy-summary-head"
        onClick={() => setOpen(!open)}
        aria-expanded={open}
      >
        <span className="figy-summary-icon" aria-hidden>
          <Scissors size={12} strokeWidth={1.75} />
        </span>
        {/*
          A resumed conversation kept the summary and not the figures
          around it, so the row says what it knows. An invented number
          on a line somebody reads to decide whether to compact again
          is worse than a missing one.
        */}
        <span className="figy-summary-gist">
          Earlier turns summarised
          {reclaimed != null && ` · ${formatTokens(reclaimed)} tokens freed`}
          {messages != null && ` · ${messages} ${messages === 1 ? "message" : "messages"} left`}
        </span>
        <span className="figy-caret">{open ? "▾" : "▸"}</span>
      </button>
      {open && (
        <div className="figy-copy-host figy-summary-body">
          <CopyButton text={text} label="Copy this summary" />
          <Markdown source={text} variant="compact" />
        </div>
      )}
    </div>
  );
}

export const AssistantTurn = memo(function AssistantTurn({ text }: { text: string }) {
  /*
    A reasoning model writes its working into the same stream as its
    prose, fenced in `<reasoning>`. Nothing used to know that, so the
    tags arrived in the transcript as literal text wrapped around
    half-sentences. `figycode-reasoning.ts` has the splitting and the
    edge cases; this draws what it returns.

    The overwhelmingly common case is one prose segment and no tags at
    all — 110 of 115 conversations in the ledger — and that path is
    exactly what it was before.
  */
  const segments = splitReasoning(text);
  if (segments.length > 1 || segments[0]?.kind === "reasoning") {
    /*
      The prose, without the working.

      Copying an answer should give you the answer. A reasoning model
      writes its thinking into the same stream, and a paste that
      carries three paragraphs of the model talking itself through a
      decision is a paste nobody wanted — the thought is on screen,
      behind a caret, for the turn where it matters.
    */
    const prose = segments
      .filter((seg) => seg.kind !== "reasoning")
      .map((seg) => seg.text)
      .join("\n\n")
      .trim();
    return (
      <div className="figy-copy-host figy-assistant">
        {prose && <CopyButton text={prose} label="Copy this answer" />}
        {segments.map((seg, i) =>
          seg.kind === "reasoning" ? (
            <Thought key={i} text={seg.text} open={seg.open} />
          ) : (
            <div className="figy-assistant-text" key={i}>
              <Markdown source={seg.text} variant="compact" />
            </div>
          )
        )}
      </div>
    );
  }

  return (
    /*
      No mark at all.

      It had a dot, in the same gutter as the user's `›` and a tool
      row's glyph — four different symbols in one narrow column,
      three of them trying to say "a new thing starts here". The
      agent's prose does not need to say it: everything in this
      transcript that is not marked *is* the agent. The gutter is for
      the things that have to be told apart, and the plain text is
      the default voice.

      It keeps the indent, so the column holds whether a line is
      marked or not.
    */
    <div className="figy-copy-host figy-assistant">
      <CopyButton text={text} label="Copy this answer" />
      <div className="figy-assistant-text">
        <Markdown source={text} variant="compact" />
      </div>
    </div>
  );
});

/* ─── A run of the same call ──────────────────────────────────────────────── */

/**
 * Four or more calls to the same tool, as one line that opens.
 *
 * An agent finding its way around a project reads eight files, and
 * eight rows of `Read` push the answer under them off the screen.
 * They are one act of reading and they are drawn as one — until
 * somebody wants the detail, which is a click.
 *
 * Shut by default. The run exists because the individual rows were
 * noise; opening it by default would be the same noise with an extra
 * control above it.
 */
function ToolRun({
  run,
  onPermissions,
  at,
}: {
  run: Extract<Rendered, { kind: "run" }>;
  onPermissions?: () => void;
  at?: OpenAt;
}) {
  const [open, setOpen] = useState(false);

  if (open) {
    return (
      <>
        <button
          type="button"
          className="figy-run-head open"
          onClick={() => setOpen(false)}
          aria-expanded
        >
          <span className="figy-caret">▾</span>
          {run.rows.length} {run.name} calls
        </button>
        {run.rows.map((row, i) => (
          <ToolCall tool={row} onPermissions={onPermissions} at={at} key={`${run.id}-${i}`} />
        ))}
      </>
    );
  }

  const cls = run.rows[0]?.cls ?? "unknown";

  return (
    <div className="figy-tool">
      <button
        type="button"
        className={`figy-tool-row expandable ${cls}`}
        onClick={() => setOpen(true)}
        aria-expanded={false}
      >
        {/* The same dot the rows inside it have, at rest: a folded run
            is four finished calls, whatever they were. */}
        <span className="figy-tool-dot done" aria-hidden />
        <span className="figy-tool-name">{run.name}</span>
        {/*
          What they were, not how many there were. Four paths is the
          fact somebody wants from a run of four reads; "4 calls" is
          the fact they would have counted for themselves.
        */}
        <span className="figy-tool-what">
          <span className="figy-tool-target">{subjects(run.rows)}</span>
        </span>
        <span className="figy-tool-scale">
          <span className="figy-tool-size">{run.rows.length} calls</span>
          <span className="figy-caret">▸</span>
        </span>
      </button>
    </div>
  );
}

/**
 * What a run touched, in the width of one row.
 *
 * The tails of the paths, because the tail is what identifies a file
 * and the head is what every path in a project has in common.
 */
function subjects(rows: ToolRow[]): string {
  const names = rows
    .map((row) => row.target.split("/").filter(Boolean).pop() ?? row.target)
    .filter(Boolean);
  const shown = names.slice(0, 3).join(", ");
  return names.length > 3 ? `${shown} and ${names.length - 3} more` : shown;
}

/* ─── A turn ─────────────────────────────────────────────────────── */

/**
 * What the person asked, and what it has cost so far.
 *
 * It used to be `UserTurn`: the question, drawn once, and then forty
 * rows of work under it with nothing holding them together. Scroll
 * eight tool calls down a long turn and the screen says nothing about
 * which question you are inside, how long it has been going or what it
 * is spending — all three were in the header bar, which is about the
 * session, not about this.
 *
 * So it stays. `position: sticky` keeps it at the top of the scroll for
 * exactly as long as its own work is on screen, and it is the thing you
 * click to put that work away.
 *
 * It wears the composer's own `›`. That is the glyph in the box they
 * typed it into, so the line reads as the thing they typed rather than
 * as something the window is telling them — and the assistant's prose
 * keeps no mark at all, so the two sides of the conversation are told
 * apart by their marks rather than by one of them being in a box.
 */
export function TurnHeader({
  turn,
  running,
  shut,
  onToggle,
}: {
  turn: Extract<Block, { kind: "turn" }>;
  /** This is the turn being worked on: the clock runs and the cost moves. */
  running: boolean;
  shut: boolean;
  onToggle: () => void;
}) {
  const ticking = useElapsed(turn.startedAt || undefined, running);
  /*
    Running: from the clock, once a second. Finished: from the two
    stamps, which do not move. Resumed: neither, because the timing was
    never stored — see `startedAt: 0` in `resumeSession`.
  */
  const ms = running
    ? ticking * 1000
    : turn.startedAt > 0 && turn.endedAt !== undefined
      ? Math.max(0, turn.endedAt - turn.startedAt)
      : 0;

  return (
    <div className={`figy-turn-head ${shut ? "shut" : ""}`}>
      {/*
        The whole line is the control, not a caret at one end of it.

        A turn header is a wide, mostly empty strip, and a 12px target
        in the corner of it is a worse button than the strip itself.
      */}
      <button
        type="button"
        className="figy-turn-grip"
        onClick={onToggle}
        aria-expanded={!shut}
        title={shut ? "Show this turn’s work" : "Hide this turn’s work"}
      >
        <span className="figy-user-mark" aria-hidden>
          {shut ? <ChevronRight size={11} /> : "›"}
        </span>
        <span className="figy-turn-said">
          {turn.text.trim() ? (
            <span className="figy-user-text">{turn.text}</span>
          ) : (
            /*
              A turn whose message was not shown — a `/command`, a
              resumed tool answer. It is still a turn and still has
              work under it, so it is still a header; it just has
              nothing of the person's to quote.
            */
            <span className="figy-turn-unsaid">Continued</span>
          )}
        </span>
      </button>

      <span className="figy-turn-facts">
        {/*
          Open, the clock is the fact worth having — the rows below
          say what it did far better than a count of them does. Shut,
          they are gone, and the summary stands in for all of them.
        */}
        {shut ? (
          <span className="figy-turn-fact">{turnSummary(turn, running)}</span>
        ) : (
          <>
            {ms > 0 && <span className="figy-turn-fact">{formatElapsed(ms)}</span>}
            {turn.steps > 0 && (
              <span className="figy-turn-fact">
                {turn.steps} {turn.steps === 1 ? "step" : "steps"}
              </span>
            )}
            {turn.costUsd > 0 && (
              <span className="figy-turn-fact">{formatCost(turn.costUsd)}</span>
            )}
          </>
        )}
        {turn.text.trim() && <CopyButton text={turn.text} label="Copy this message" />}
      </span>

      {/*
        What was sent with it, at the size of a thumbnail.

        Shown at all because a transcript that does not include the
        picture is a transcript where half the question is missing —
        scroll back to "why is this misaligned?" and there is nothing
        to see. Outside the grip, because a row of images inside a
        button is a button nobody can tell the bounds of.
      */}
      {!shut && turn.images && turn.images.length > 0 && (
        <div className="figy-turn-images">
          {turn.images.map((one, i) => (
            <img
              className="figy-turn-image"
              key={`${i}-${one.name}`}
              src={one.url}
              alt={one.name}
              title={one.name}
            />
          ))}
        </div>
      )}
    </div>
  );
}

/**
 * The quiet line that closes a turn.
 *
 * Only for a turn that ended the way turns are meant to — `turnEnd`
 * has the reasoning, and returns `null` for every other ending. The
 * point is the full stop: a long turn used to end with whatever its
 * last tool row happened to be, and there was no way to tell *it is
 * done* from *it is still going and this one is slow* without looking
 * up at the composer.
 */
function TurnEnd({ turn }: { turn: Extract<Block, { kind: "turn" }> }) {
  const line = turnEnd(turn);
  if (!line) return null;
  return <div className="figy-turn-end">{line}</div>;
}

/**
 * The transcript, grouped.
 *
 * A component rather than a loop in each surface, because there were
 * two identical loops — the window's and the editor panel's — and the
 * grouping would have had to be written into both.
 *
 * Two groupings, one inside the other. `groupTurns` cuts the blocks
 * into turns, which is what the sticky header and collapse are about;
 * `groupRuns` folds four reads in a row into one line, which is about
 * the work inside a turn. They are separate functions because they
 * answer separate questions, and both are pure and tested.
 *
 * Which turns are shut is kept here rather than in the session. It is
 * about looking, not about what happened, and a reducer that has to
 * remember what you had folded up is a reducer with a second job.
 */
export function Transcript({
  blocks,
  /** The turn at the end is still being worked on. */
  running = false,
  onAction,
  /** The person marking an unfinished plan finished. See `Todos`. */
  onClosePlan,
  /** Opening what this project has allowed. See `ToolCall`. */
  onPermissions,
  /** Going to a place a result names. See `OpenAt`. */
  at,
  /*
    There was a `children` here, briefly, for the consent card while
    it lived at the end of the transcript. The card is by the
    composer now, which both surfaces own directly, so a transcript
    that takes something to put last has nothing left to put there.
  */
}: {
  blocks: Block[];
  running?: boolean;
  onAction: (label: string) => void;
  onClosePlan?: () => void;
  onPermissions?: () => void;
  at?: OpenAt;
}) {
  const [shut, setShut] = useState<ReadonlySet<number>>(() => new Set<number>());
  const groups = useMemo(() => groupTurns(blocks), [blocks]);

  const toggle = useCallback((id: number) => {
    setShut((were) => {
      const now = new Set(were);
      if (!now.delete(id)) now.add(id);
      return now;
    });
  }, []);

  return (
    <>
      {groups.map((group, i) => {
        const head = group.head;
        const folded = head !== null && shut.has(head.id);
        /*
          Only the last turn can be the one running, and only while the
          session is. A turn in the middle of the transcript is over
          whatever the session is doing now.
        */
        const live = running && head !== null && i === groups.length - 1;
        return (
          <section className="figy-turn" key={head ? `turn-${head.id}` : "turn-head"}>
            {head && (
              <TurnHeader
                turn={head}
                running={live}
                shut={folded}
                onToggle={() => toggle(head.id)}
              />
            )}
            {!folded &&
              /* `live` keeps this turn's rows apart while it runs. See
                 `groupRuns`: folding four reads into one line the
                 moment the fourth lands takes three rows of height out
                 of the middle of what somebody is reading. */
              groupRuns(group.body, live).map((item) =>
                item.kind === "run" ? (
                  <ToolRun
                    run={item}
                    onPermissions={onPermissions}
                    at={at}
                    key={`run-${item.id}`}
                  />
                ) : (
                  <BlockView
                    block={item.block}
                    onAction={onAction}
                    onClosePlan={onClosePlan}
                    onPermissions={onPermissions}
                    at={at}
                    key={item.block.id}
                  />
                )
              )}
            {head && !folded && <TurnEnd turn={head} />}
          </section>
        );
      })}
    </>
  );
}

/** The union, dispatched. Keeps the switch out of the window itself. */
export function BlockView({
  block,
  onAction,
  onClosePlan,
  onPermissions,
  at,
}: {
  block: Block;
  onAction: (label: string) => void;
  onClosePlan?: () => void;
  onPermissions?: () => void;
  at?: OpenAt;
}) {
  switch (block.kind) {
    /*
      A turn's header is drawn by `Transcript`, which is the only place
      that knows whether the turn is shut and whether it is the one
      running. A `turn` block reaching here would be a header without
      either fact — so it is not drawn twice, it is drawn once, there.
    */
    case "turn":
      return null;
    case "assistant":
      return <AssistantTurn text={block.text} />;
    case "tool":
      return <ToolCall tool={block.tool} onPermissions={onPermissions} at={at} />;
    case "notice":
      return <NoticeBlock notice={block.notice} onAction={onAction} />;
    case "summary":
      return (
        <SummaryBlock
          text={block.text}
          reclaimed={block.reclaimed}
          messages={block.messages}
        />
      );
    case "todos":
      return (
        <Todos
          items={block.items}
          openAtEnd={block.openAtEnd}
          onAction={onAction}
          onClose={onClosePlan}
        />
      );
  }
}
