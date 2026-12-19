/**
 * The transcript, as a function of the events that produced it.
 *
 * `(state, event) => state`, and nothing else. No `invoke`, no timers, no
 * React — which is what makes the awkward parts testable: text arriving in
 * forty pieces that must become one paragraph, a tool row that is created
 * when the call starts and filled in when it ends, a permission question
 * that has to find its own answer again two seconds later.
 *
 * The window used to hold a scripted version of all of this. The scripts
 * are gone; the rendering is the same, which is the useful half of having
 * built the prototype first.
 */

import type { PastMessage, Spend, TurnEvent } from "./figycode-agent";
import type {
  Block,
  DiffLine,
  Prompt,
  Severity,
  TodoItem,
  ToolClass,
  ToolRow,
  ToolView,
} from "./figycode-blocks";
import { changedFile, formatElapsed, partialString, todosFromText } from "./figycode-blocks";
import { addedLines, lineDiff, unifiedDiff } from "./figycode-diff";
import { approvalKey, commandOf, riskOf } from "./figycode-risk";
/*
  What to call this service on a card the person has to answer.

  One string for the whole app — see `figycode-prompt.ts`. A card
  headed with a different name than the window it is inside is the app
  disagreeing with itself in front of somebody mid-decision.
*/
import { AGENT_NAME } from "./figycode-prompt";

/**
 * What marks a summary left behind by compacting.
 *
 * A resumed conversation arrives as plain messages: the summary is an
 * assistant message like any other, and without this prefix it is drawn
 * as something the agent said. Copied from `SUMMARY_MARKER` in
 * session.rs, which cannot be imported here; a Rust test holds the two
 * spellings together.
 */
const SUMMARY_MARKER = "[Earlier turns, summarised]";

/** A question the run has stopped on, waiting for the user. */
export interface LivePrompt {
  /**
   * Which way the answer goes back.
   *
   * Two things stop a run and they look identical on screen, which is
   * deliberate — but one is answered with yes or no to `agent_approve`
   * and the other with a sentence to `agent_answer`, and a window that
   * guessed from the shape of the card would eventually guess wrong.
   */
  kind: "approval" | "question";
  /** The tool call's id, which the answer must quote back. */
  id: string;
  /** What "don't ask again" would remember, or null when it cannot. */
  rememberKey: string | null;
  prompt: Prompt;
}

/**
 * The way out of a question the model asked.
 *
 * Always offered, always last, so Escape has something to mean. A model
 * that has imagined three answers has usually imagined three of the
 * four, and the card must not be a trap when the real answer is the one
 * it did not think of.
 */
export const NONE_OF_THESE = "None of these — I'll say what I want";

export interface SessionState {
  blocks: Block[];
  live: LivePrompt | null;
  running: boolean;
  /**
   * What the spinner says *instead of* a verb.
   *
   * Empty almost always, and that is the normal case: the running
   * line shows a rotating verb, because the row for whatever is
   * happening is on screen directly above it with a spinner of its
   * own, and `Grep…` under `◇ Grep src/…` is the same word twice.
   *
   * Non-empty only when the session has something to say that
   * nothing else on screen is saying — a retry, a compaction. Those
   * take the line, because a whimsical verb over a rate limit is the
   * window hiding the one fact somebody needs.
   */
  status: string;
  /**
   * A summary is being written right now.
   *
   * Apart from `running`, which belongs to a turn. A compaction asked
   * for from the modal is not a turn: nothing streams, no tools run,
   * and Escape does not stop it — so the pieces hung on `running`,
   * the token meter and the interrupt hint, would all be lies. What
   * it does need is the one thing `running` was carrying by accident:
   * a line on screen saying what the pause is. Pressed, the button
   * closed the modal and the window sat there looking finished.
   */
  compacting: boolean;
  /** The last turn's accounting, for the status bar. */
  usage: {
    input: number;
    /** `null` where the endpoint said something about a cache that the
     *  parser does not read. Not zero — see `hitRate`. */
    cached: number | null;
    output: number;
    costUsd: number;
    /**
     * `null` means *nobody could tell*, and is drawn as `—`.
     *
     * `0` means *measured, and nothing cached*, which is the signature of
     * a prefix being invalidated every turn and is worth acting on. The
     * two must not render the same, or the one that matters is lost in
     * the one that does not.
     */
    hitRate: number | null;
    /** The endpoint reported no usage, so these were worked out. */
    estimated: boolean;
    contextPercent: number | null;
    /**
     * The same figures for the whole message, across every round trip.
     *
     * What anybody watching a turn is actually asking about. The fields
     * above describe the step that just ended, which on a twelve-step
     * message is a twelfth of the answer.
     */
    message: Spend;
  } | null;
  /** Dollars so far, which is the number worth watching while it climbs. */
  spent: number;
  /**
   * Characters streamed since the last measurement landed.
   *
   * The true count arrives with the provider's usage block at the *end*
   * of a round trip, so a counter wired only to that reads nothing for
   * the forty seconds anybody is watching it. This is the rough one
   * that moves in between, and it goes back to zero each time a real
   * figure arrives to replace it — otherwise the two would be added
   * together and the same text counted twice.
   */
  streamed: number;
  /**
   * Output tokens for this message, as a meter rather than a record:
   * measured where it has been measured, estimated for whatever has
   * streamed since, and never going backwards.
   *
   * Never backwards because it is a count of work already done, and
   * work already done does not become undone. The estimate it replaces
   * was of the same text, so the honest move where a measurement comes
   * in lower is to keep the larger figure rather than to take a visible
   * step back.
   */
  liveTokens: number;
  /**
   * What each running sub-agent has written, by the call it runs in.
   *
   * Kept per call rather than as one number because the figures are
   * running totals: the latest from a call replaces that call's last,
   * and adding them up instead would count every round trip again.
   */
  delegated: Record<string, number>;
  /**
   * Tool calls since the model last said anything about the plan.
   *
   * The honest half of "is this list current". The window cannot know
   * that a step was finished — only the model can say that, and the
   * whole trouble is that it sometimes does not. What the window *can*
   * count is how much has happened since it last heard, and a list
   * last touched fifteen calls ago is a list to read with suspicion.
   *
   * Staleness made visible rather than left silent. `0` means the plan
   * was the last thing written, and there is nothing to say.
   */
  planAge: number;
  /** The id of the next block, so ids are stable and unique. */
  nextId: number;
}

export function emptySession(): SessionState {
  return {
    blocks: [],
    live: null,
    running: false,
    status: "",
    compacting: false,
    usage: null,
    spent: 0,
    streamed: 0,
    liveTokens: 0,
    delegated: {},
    planAge: 0,
    nextId: 1,
  };
}

/** The user's own turn, which the window adds rather than the backend. */
export function pushUser(
  state: SessionState,
  text: string,
  images: { id: string; url: string; name: string }[] = [],
  /**
   * Whether to draw the message at all.
   *
   * A background job finishing sends the agent a line asking it to
   * report — nobody typed that, and drawing it as a user turn would
   * put words in their mouth. The *notice* above it is the visible
   * record of what happened; this is the plumbing that makes the
   * agent answer it. The turn still starts, so the spinner and
   * Escape work exactly as they do for a typed message.
   */
  shown = true
): SessionState {
  /*
    A turn starts whether or not anybody typed it.

    The block is pushed either way — `shown` only decides whether the
    header carries a request, and an unshown one carries none. It used
    to decide whether a block existed at all, which was right when the
    block was the message and wrong now it is the turn: a background
    job's report is still work with a cost and a length, and a turn
    with no header would be rows belonging to nothing.
  */
  return {
    ...state,
    blocks: [
      ...state.blocks,
      {
        id: state.nextId,
        kind: "turn",
        text: shown ? text : "",
        // Kept as the data URLs they already are: the picture is
        // in the conversation either way, and a second copy
        // fetched from disk would be a second thing to keep in
        // step.
        images: shown ? images.map((one) => ({ url: one.url, name: one.name })) : undefined,
        startedAt: Date.now(),
        costUsd: 0,
        steps: 0,
        files: [],
      },
    ],
    nextId: state.nextId + 1,
    running: true,
    status: "",
    streamed: 0,
    liveTokens: 0,
    delegated: {},
    live: null,
  };
}

/**
 * How well the message being worked on is hitting the cache.
 *
 * `null` where nothing reported a cache count, which is drawn as `—`
 * and never as `0%`: `cache 0%` is a claim that the prefix is being
 * invalidated every turn, and making it falsely costs somebody an
 * afternoon looking for a fault that is not there.
 */
export function messageHitRate(state: SessionState): number | null {
  const message = state.usage?.message;
  if (!message || message.cached === null) return null;
  if (message.input === 0) return 0;
  return Math.min(100, Math.round((message.cached / message.input) * 100));
}

/**
 * Four characters a token — the estimate used everywhere in this app
 * that has to say something before a real count arrives.
 */
const CHARS_A_TOKEN = 4;

/**
 * Moves the meter by what just streamed.
 *
 * The measured part comes from the last usage block, the rest is this
 * estimate, and the result never goes below where it already stood.
 * Both streams feed it — prose and tool arguments are both output, and
 * the model is never more expensive than while it is writing a file
 * into an argument.
 */
function meter(state: SessionState, characters: number): Pick<SessionState, "streamed" | "liveTokens"> {
  const streamed = state.streamed + characters;
  return {
    streamed,
    liveTokens: Math.max(state.liveTokens, written(state) + Math.round(streamed / CHARS_A_TOKEN)),
  };
}

/**
 * Output measured so far: the message's own, plus whatever its
 * sub-agents have written.
 *
 * Added rather than folded in, because a sub-agent's tokens never
 * reach the parent's `message` — only its price does, as the tool's
 * charge. The parent is paying for both, so the meter shows both.
 */
function written(state: SessionState): number {
  const own = state.usage?.message.output ?? 0;
  return Object.values(state.delegated).reduce((sum, output) => sum + output, own);
}

/**
 * Changes the turn being worked on, which is the last one.
 *
 * Everything a turn accumulates — its cost, its steps, the files it
 * touched — arrives as an event about something else, so this is how
 * each of them finds the turn it belongs to. Nothing happens when
 * there is no turn, which is the state a transcript is in before the
 * first message and after a `/clear`.
 */
function patchTurn(
  state: SessionState,
  change: (turn: Extract<Block, { kind: "turn" }>) => Extract<Block, { kind: "turn" }>
): SessionState {
  for (let i = state.blocks.length - 1; i >= 0; i--) {
    const block = state.blocks[i];
    if (block?.kind !== "turn") continue;
    const blocks = [...state.blocks];
    blocks[i] = change(block);
    return { ...state, blocks };
  }
  return state;
}

/* ─── A conversation picked back up ───────────────────────────────────────── */

/**
 * The transcript, rebuilt from the messages rather than from the events.
 *
 * Everything else in this file is `(state, event) => state`, and a resumed
 * conversation is the one case with no events to replay: what was stored is
 * the conversation, because the conversation is the thing that survives.
 *
 * So some of the screen does not come back, and it is worth being plain
 * about which. A tool's `detail` — the structured half that never entered
 * the conversation and only ever existed so the window could draw a diff —
 * is not stored, so a resumed edit shows the result it reported rather
 * than the tinted before-and-after. Storing `detail` would mean keeping a
 * second copy of every file the agent touched, for a view of work that is
 * already done.
 */
export function resumeSession(messages: PastMessage[], spentUsd: number): SessionState {
  const blocks: Block[] = [];
  let nextId = 1;
  /** Where each call's row landed, so its result can find it. */
  const rowOf = new Map<string, number>();
  /**
   * What the tool was actually called, which the row no longer says.
   *
   * The row carries the *written* name — `To-dos`, `Git log` — and how a
   * result is read depends on the registry name underneath it. Comparing
   * against `title("todo_write")`, which is what this used to do, broke
   * the moment a tool's written name stopped being a function of its
   * registry name.
   */
  const nameOf = new Map<string, string>();

  /**
   * Where the plan was first written, and how much has happened since
   * it was last written.
   *
   * Both recovered rather than reset, so a conversation picked back up
   * says the same thing about its plan as it did before it was closed.
   * Starting the counter at zero would claim a freshness the window
   * cannot vouch for: the list may well be fifteen calls stale, and a
   * resume is not news about it.
   */
  let planAt: number | null = null;
  let sincePlan = 0;

  /**
   * The turn being rebuilt, so the work below it can be counted onto it.
   *
   * What was stored is the messages, and the messages carry no clock and
   * no price — so a resumed turn says only what they say: the request,
   * how many steps it took, which files it changed. `startedAt: 0` is
   * this file's word for *that was not kept*, and a header draws no
   * elapsed time and no cost for a turn that has it. It is the same
   * omission as a tool's missing `detail`, one row up.
   */
  let turn: Extract<Block, { kind: "turn" }> | null = null;

  for (const message of messages) {
    if (message.role === "system") continue;

    if (message.role === "user") {
      turn = {
        id: nextId++,
        kind: "turn",
        text: message.content,
        startedAt: 0,
        costUsd: 0,
        steps: 0,
        files: [],
      };
      blocks.push(turn);
      continue;
    }

    if (message.role === "assistant") {
      if (message.content.startsWith(SUMMARY_MARKER)) {
        blocks.push({
          id: nextId++,
          kind: "summary",
          text: message.content.slice(SUMMARY_MARKER.length).trim(),
        });
      } else if (message.content.trim()) {
        blocks.push({ id: nextId++, kind: "assistant", text: message.content });
      }
      for (const call of message.calls) {
        rowOf.set(call.id, blocks.length);
        nameOf.set(call.id, call.name);
        sincePlan++;
        const target = subjectOf(call.name, call.arguments);
        if (turn) {
          turn.steps++;
          /*
            Counted from the call, not from its result.

            Live, a file is counted when the edit comes back, because
            an edit that failed changed nothing. A stored conversation
            has the result too, but matching it back up here would mean
            a second pass — and a resumed turn is already saying less
            than a live one. The over-count is one failed edit, in a
            line about work that is finished.
          */
          const file = changedFile(call.name, target);
          if (file && !turn.files.includes(file)) turn.files.push(file);
        }
        blocks.push({
          id: nextId++,
          kind: "tool",
          callId: call.id,
          tool: {
            tool: call.name,
            cls: classOf(call.name),
            name: title(call.name),
            target,
          },
        });
      }
      continue;
    }

    // A tool result, which belongs to a row that is already there.
    const at = message.answers != null ? rowOf.get(message.answers) : undefined;
    const block = at != null ? blocks[at] : undefined;
    if (!block || block.kind !== "tool") continue;
    const called = (message.answers != null ? nameOf.get(message.answers) : "") ?? "";

    /*
      The plan, recovered from the only copy that was kept.

      `detail` is not stored, but this tool writes its list into the text
      the model reads — so the list survives in the conversation itself.
      The row it was going to be becomes the list, and the earlier copy
      goes, exactly as it would have live.
    */
    if (called === "todo_write") {
      const items = todosFromText(message.content);
      if (items.length > 0) {
        /*
          The last list, at the first list's place.

          Which copy survives is unchanged — the items are the last
          ones the model wrote, because that is what the tool means.
          Where it sits is what changed, to agree with the live
          reducer: the block stays where the planning happened, and
          the pinned strip is what follows the work.

          Every later copy is emptied and dropped below, so a resumed
          transcript has exactly one plan, as a live one does.
        */
        if (planAt === null) planAt = at as number;
        else blocks[at as number] = { id: block.id, kind: "todos", items: [] };

        const first = blocks[planAt];
        blocks[planAt] = { id: first?.id ?? block.id, kind: "todos", items };
        // Anything since the last write is what the freshness counter
        // is about, and a write is the thing that resets it.
        sincePlan = 0;
        continue;
      }
    }

    blocks[at as number] = {
      ...block,
      /*
        A stored result says where its headline ends, the same as a
        live one.

        It is stored beside the text rather than derived from it, and
        it does not go to the provider — `as_openai` never writes it,
        so the conversation the model re-reads is unchanged. Without
        it a resumed transcript had to guess that line 1 was the
        summary, which is the guess this whole change removed: a
        `git_log` of ten commits opened to nine, again, on every
        conversation anybody picked back up.

        A conversation stored before the field existed has no headline
        and falls back to the first line, which is what the window did
        for everything until now.
      */
      tool: {
        ...block.tool,
        meta: message.headline ?? firstLine(message.content),
        // The *whole* first line as the fallback, not the shortened
        // one the row shows: `body` strips the headline by matching
        // it, and a summary cut at 120 characters would match nothing
        // and leave the line in twice.
        ...body(
          message.content,
          null,
          message.headline ?? message.content.split("\n")[0] ?? ""
        ),
      },
    };
  }

  return {
    ...emptySession(),
    // A plan that was superseded leaves an empty shell behind, which is
    // not a card anybody wants to look at.
    blocks: blocks.filter((block) => block.kind !== "todos" || block.items.length > 0),
    planAge: sincePlan,
    nextId,
    spent: spentUsd,
  };
}

/* ─── Tools ───────────────────────────────────────────────────────────────── */

/**
 * Which glyph a tool row wears: hollow for the ones that only look, filled
 * for the ones that change something. The distinction is what a reader
 * scans for, so it is carried by the shape rather than by the verb.
 *
 * **Every tool in the registry is named here**, and that is the point of
 * the table. It was a `switch` with eleven cases and a `default` of
 * `"bash"`, so the fifteen it did not name all came out filled and amber —
 * the mark that means *this changed something* — and twelve of them change
 * nothing at all. Every git read, all three language-server tools, both
 * web tools and the two that look at a background job were drawn exactly
 * like `git_commit`.
 *
 * A default cannot be right for both halves of a registry, so there is a
 * table instead and `tools/mod.rs` has a test that fails when a tool is
 * added without a row in it.
 *
 * The two `net` tools are hollow: the glyph's question is whether the
 * project changed, and fetching a page does not change it. Leaving the
 * machine is a different fact and it gets its own colour in phase 4 of
 * `docs/figy-harness-plan/TOOL-TASKS.md`; until then the permission card is
 * where that is said, which is where it matters.
 */
export const TOOL_CLASS: Record<string, ToolClass> = {
  read: "read",
  grep: "read",
  glob: "read",
  ls: "read",
  // A sub-agent reads, reports, and changes nothing.
  task: "read",
  ask_user: "read",
  plan: "read",
  todo_write: "read",
  definition: "read",
  references: "read",
  diagnostics: "read",
  // Reads a local index. It can start one building, but the project is
  // never written to.
  atlas_symbol: "read",
  // Reads too, though it is the one atlas tool that costs money — the
  // asking for that happened once, in the settings dialog, with a price on
  // it. A `net` glyph here would ask again on every call.
  atlas_search: "read",
  // A glance at a job, and a wait on one. Neither starts anything.
  bash_output: "read",
  bash_wait: "read",
  git_status: "read",
  git_diff: "read",
  git_log: "read",
  git_blame: "read",
  git_show: "read",
  edit: "write",
  write: "write",
  move: "write",
  delete: "write",
  git_commit: "write",
  bash: "exec",
  bash_kill: "exec",
  search_web: "net",
  fetch_url: "net",
};

/**
 * What a call does to the world, when nothing told us.
 *
 * A live turn is sent the class with the call — `ToolSpec` is where it
 * is declared and the loop reads it there. This table is for the
 * other case: a conversation picked back up, which has the tool's
 * name and nothing else.
 *
 * `undefined` rather than a guess for a name that is in neither. That
 * is a model inventing a tool, and a row that says so is better than
 * a row that quietly picks a colour.
 */
function classOf(tool: string): ToolClass | undefined {
  return TOOL_CLASS[tool];
}

/**
 * What the row calls a tool.
 *
 * It was `tool.replace(/_/g, " ")` with the first letter upper-cased,
 * which is how a transcript comes to say **Fetch url**, **Todo write** and
 * **Search web**. The names are read by a person, several times a turn, in
 * the one part of this window nobody can avoid looking at — so they are
 * written out rather than derived.
 *
 * Short where a short word is unambiguous. The subject beside it carries
 * the rest: `Wait job-3`, `Fetch example.com/docs`.
 */
export const TOOL_NAME: Record<string, string> = {
  read: "Read",
  grep: "Grep",
  glob: "Glob",
  ls: "List",
  edit: "Edit",
  write: "Write",
  move: "Move",
  delete: "Delete",
  bash: "Bash",
  bash_output: "Output",
  bash_wait: "Wait",
  bash_kill: "Stop",
  definition: "Definition",
  references: "References",
  diagnostics: "Diagnostics",
  // Not "Atlas symbol". The row says what the call is for, and what this is
  // for is finding where something is declared.
  atlas_symbol: "Find symbol",
  // Its sibling finds a name; this finds the code. "Search code" rather
  // than "Atlas search", for the same reason as the line above.
  atlas_search: "Search code",
  search_web: "Web search",
  fetch_url: "Fetch",
  git_status: "Git status",
  git_diff: "Git diff",
  git_log: "Git log",
  git_blame: "Git blame",
  git_show: "Git show",
  git_commit: "Git commit",
  // `plan` is the one the model proposes and this is the list it keeps,
  // so they must not both be called "Plan".
  todo_write: "To-dos",
  ask_user: "Ask",
  plan: "Plan",
  task: "Task",
};

/** `read` → `Read`. An unknown name falls back to what it is called. */
function title(tool: string): string {
  const written = TOOL_NAME[tool];
  if (written) return written;
  const words = tool.replace(/_/g, " ");
  return words.charAt(0).toUpperCase() + words.slice(1);
}

/**
 * The one argument worth putting on the row beside the verb.
 *
 * A row reading `Edit` and nothing else is a row that says only that
 * something happened. The path, the pattern or the command is the thing
 * anybody scanning the transcript is actually looking for.
 */
export function subjectOf(tool: string, args: Record<string, unknown>): string {
  const first = (...keys: string[]): string | null => {
    for (const key of keys) {
      const value = args[key];
      if (typeof value === "string" && value.trim()) return value;
    }
    return null;
  };
  switch (tool) {
    case "grep":
      return first("pattern") ?? "";
    case "bash":
    case "bash_output":
    case "bash_wait":
    case "bash_kill":
      // Both spellings: `bash.rs` takes either, so a row that read only
      // `cmd` said `Bash` with nothing beside it.
      return first("cmd", "command", "id") ?? "";
    case "move":
      return `${first("from") ?? ""} → ${first("to") ?? ""}`;
    case "search_web":
      return first("query") ?? "";
    case "task":
      return first("prompt") ?? "";
    case "ask_user":
      return first("question") ?? "";
    case "fetch_url":
      return first("url") ?? "";
    default:
      return first("path", "cmd", "command", "pattern", "url", "query", "id") ?? "";
  }
}

/* ─── The reducer ─────────────────────────────────────────────────────────── */

export function applyEvent(
  state: SessionState,
  event: TurnEvent,
  /**
   * What the window knows that the event does not carry.
   *
   * The project root and the running jobs: a `delete` outside the root
   * can only be seen to be outside it by something that knows where it
   * is, and a `bash_kill` card can only name the job it means by
   * looking the id up. Optional, and the reducer is the same function
   * without it — every test but the ones about those two cards passes
   * nothing.
   *
   * **Not `arr.reduce(applyEvent, state)`.** A third parameter and
   * `reduce` do not mix: `reduce` passes the index there, so the
   * shorthand quietly hands this a number. Wrap it —
   * `reduce((s, e) => applyEvent(s, e), state)`.
   */
  context: PromptContext = {}
): SessionState {
  switch (event.kind) {
    /*
      Text arrives in fragments and has to become one paragraph.

      Appending to the last block when it is already an assistant turn is
      the whole of it — a block per fragment would render as forty lines of
      two words, and re-joining them afterwards would mean the window held
      the stream twice.
    */
    case "text": {
      const metered = meter(state, event.text.length);
      const last = state.blocks[state.blocks.length - 1];
      if (last && last.kind === "assistant") {
        const blocks = [...state.blocks];
        blocks[blocks.length - 1] = { ...last, text: last.text + event.text };
        return { ...state, ...metered, blocks };
      }
      return {
        ...state,
        ...metered,
        blocks: [...state.blocks, { id: state.nextId, kind: "assistant", text: event.text }],
        nextId: state.nextId + 1,
      };
    }

    /*
      A tool row appears when the call starts, not when it finishes.

      The arguments are still streaming at this point, so there is nothing
      to put beside the verb yet — but a row that appears immediately is
      how the window says "it is doing something" during the two seconds a
      grep takes.
    */
    case "toolStarted":
      // One more step in this turn, counted where the plan's own
      // staleness is counted and for the same reason: a step is a step
      // from the moment it starts.
      return patchTurn({
        ...state,
        /*
          No status. The row this event just created says `Grep` with
          a spinner on it, and repeating that under the composer was
          a label that flickered through six tool names in four
          seconds while saying nothing the transcript did not.
        */
        status: "",
        /*
          One more thing has happened since the plan was last written.

          Counted on the call *starting* rather than finishing, so a
          long build is counted while it runs — the whole point is to
          say how much has gone by, and a list that is fifteen calls
          stale is stale from the moment the fifteenth begins.

          `todo_write` counts too, and then resets this to zero when
          its result lands. Excluding it would be the same number by a
          longer route.
        */
        planAge: state.planAge + 1,
        blocks: [
          ...state.blocks,
          {
            id: state.nextId,
            kind: "tool",
            callId: event.id,
            tool: {
              tool: event.name,
              // Sent with the call. The window used to work it out
              // from a table of its own and default anything it did
              // not know to "this changed something".
              cls: event.class ?? classOf(event.name),
              name: title(event.name),
              target: "",
              running: true,
              startedAt: Date.now(),
            },
          },
        ],
        nextId: state.nextId + 1,
      }, (turn) => ({ ...turn, steps: turn.steps + 1 }));

    /*
      The plan is a block of its own, not a tool row.

      `todo_write` is the one tool whose result is not a thing that
      happened but a thing that *is*: the current list. So the row that
      was drawn when the call started is replaced by the list, any
      earlier copy of the list is dropped, and the new one lands at the
      end — where the work is, and where somebody scrolled to the bottom
      will see it change.

      A failed or refused call keeps its row, which is the only way an
      error here is visible at all.
    */
    case "toolFinished": {
      if (event.name === "todo_write") {
        const items = itemsOf(event.detail);
        if (items.length > 0) {
          const without = state.blocks.filter(
            (block) => !(block.kind === "tool" && block.callId === event.id)
          );
          const at = without.findIndex((block) => block.kind === "todos");

          /*
            Updated where it is, not re-appended.

            It used to be dropped and pushed onto the end on every
            write, which put the list wherever the work had got to —
            so it drifted up the scroll and was off screen exactly
            when it was wanted, and the transcript lost the one thing
            it should have recorded: *when the planning happened*.

            The block now stays where the plan was first written, and
            the strip under the turn header is what follows the work.
            One plan, two places to see it, and only the pinned one
            moves.
          */
          if (at >= 0) {
            const blocks = [...without];
            const earlier = blocks[at];
            if (earlier?.kind === "todos") {
              blocks[at] = { ...earlier, items, openAtEnd: undefined };
            }
            return { ...state, blocks, planAge: 0 };
          }

          return {
            ...state,
            blocks: [...without, { id: state.nextId, kind: "todos", items }],
            nextId: state.nextId + 1,
            planAge: 0,
          };
        }
      }
      /*
        A file this turn changed, if this call changed one.

        Read off the row rather than off the event, because the path
        is what the row already worked out from the arguments — and
        it is the path a person saw go by. Counted here rather than
        on `toolStarted` because an edit that failed arrives as
        `toolFailed` instead, and never reaches this line.
      */
      const row = state.blocks.find(
        (block) => block.kind === "tool" && block.callId === event.id
      );
      const file =
        row?.kind === "tool" ? changedFile(row.tool.tool ?? event.name, row.tool.target) : null;
      const counted = file
        ? patchTurn(state, (turn) =>
            turn.files.includes(file) ? turn : { ...turn, files: [...turn.files, file] }
          )
        : state;

      return patchTool(counted, event.id, (tool) => ({
        ...tool,
        running: false,
        // The finished output supersedes what was streaming, both
        // the command's and the call's own.
        live: undefined,
        writing: undefined,
        args: undefined,
        /*
          The summary the tool wrote, not the one the window guessed.

          A result that arrives without one is a backend older than
          this field, which is a case worth surviving rather than
          crashing on: fall back to what the window always did.
        */
        meta: event.headline ?? firstLine(event.text),
        tokens: event.tokens,
        /*
          The body, so every row can be opened.

          A transcript of one-line summaries is a transcript you have to
          take on trust. The result is already in the conversation and
          already paid for; showing it costs nothing further and is the
          difference between watching an agent work and watching it claim
          to have worked.
        */
        // Same fallback as the row's: with no headline to go by, the
        // body starts after line 1, which is what it always did.
        ...body(event.text, event.detail, event.headline ?? event.text.split("\n")[0] ?? ""),
        ...fromDetail(event.detail),
      }));
    }

    /*
      What it is about to do, now the arguments have arrived.

      The row has been on screen since the model said "bash", with a
      verb and nothing beside it. This is the half that makes it
      worth looking at: what it is acting on, and — for the two
      tools whose row says least — why.
    */
    case "toolRunning": {
      /*
        The row may not exist: a backend that sends this without a
        `toolStarted` first, which is every older one. Made here
        rather than assumed, because what it needs is exactly what
        this event carries.

        It used to be the normal path for an approved call, whose row
        was deleted while the card was up. The row stays now, so an
        allowed call arrives here with one already waiting.
      */
      if (!state.blocks.some((b) => b.kind === "tool" && b.callId === event.id)) {
        return {
          ...state,
          blocks: [
            ...state.blocks,
            {
              id: state.nextId,
              kind: "tool",
              callId: event.id,
              tool: {
                tool: event.name,
                cls: classOf(event.name),
                name: title(event.name),
                target: event.target,
                why: event.why || undefined,
                allowedBy: event.allowedBy,
                running: true,
                startedAt: Date.now(),
              },
            },
          ],
          nextId: state.nextId + 1,
        };
      }
      return patchTool(state, event.id, (tool) => ({
        ...tool,
        target: event.target || tool.target,
        why: event.why || tool.why,
        allowedBy: event.allowedBy ?? tool.allowedBy,
        /*
          This is where a row that was asked about starts.

          It used to be true already — `toolStarted` set it, and a row
          waiting on a card did not exist to need it. A row that was
          waiting has `running: false`, so without these two a call
          you had just approved would sit there looking like it was
          still waiting for you.
        */
        running: true,
        waiting: false,
        /*
          And its clock starts here too, if it had been waiting.

          `toolStarted` set `startedAt` when the call was announced,
          which for an approved call is before the card went up. Left
          alone, a row you took a minute to think about would come
          back reading `1m` the instant it began — the elapsed time of
          your own deliberation, drawn as the tool's.
        */
        startedAt: tool.waiting ? Date.now() : tool.startedAt ?? Date.now(),
      }));
    }

    /*
      The call being written, before it is made.

      `write` and `edit` carry the interesting part in their
      arguments rather than in their result: the file is produced
      token by token over half a minute and then written in a
      moment. The row shows it arriving, out of JSON that is not
      valid yet and will not be until the last character.

      Only those two. A `grep` pattern or a path is a few characters
      and watching them appear is noise.
    */
    /*
      Arguments are output too, and the model is never more expensive
      than while it writes them.

      A step that rewrites a file streams the whole new file as a JSON
      string and not one character of prose. Counting only `text` left
      the meter frozen through exactly the steps that cost the most,
      which is the opposite of what a meter is for.
    */
    case "toolArguments": {
      const metered = meter(state, event.delta.length);
      return patchTool({ ...state, ...metered }, event.id, (tool) => {
        const json = (tool.args ?? "") + event.delta;
        const writing = partialString(json, "content") ?? partialString(json, "new");
        return { ...tool, args: json, writing: writing ?? tool.writing };
      });
    }

    /*
      A line from a build that is still going.

      Kept in `live` rather than appended to `output`: `output` is
      the finished result, and these are replaced wholesale by it.
      Capped at the tail, because the point is what is happening now
      — the first forty lines of a webpack build are not the ones
      anybody is waiting to read, and a row that grows without limit
      pushes the composer off the screen.
    */
    case "toolProgress":
      return patchTool(state, event.id, (tool) => ({
        ...tool,
        live: [...(tool.live ?? []), event.line].slice(-LIVE_LINES),
      }));

    /*
      A sub-agent spending the parent's money, a round trip at a time.

      Taken, not added: the figures are running totals of a
      conversation the window cannot see, so the latest is the whole
      of it. They go into the meter as well as onto the row, because
      the pause they fill used to be the longest one in a turn with
      nothing on screen moving but the clock.
    */
    case "delegated": {
      const counted = { ...state, delegated: { ...state.delegated, [event.id]: event.output } };
      return patchTool(
        { ...counted, ...meter(counted, 0) },
        event.id,
        (tool) => ({ ...tool, rounds: event.steps, wrote: event.output })
      );
    }

    case "toolFailed":
      return patchTool(state, event.id, (tool) => ({
        ...tool,
        running: false,
        failed: true,
        meta: event.error,
      }));

    /*
      A refusal is not a failure, and must not look like one.

      Plan mode declining an edit is the mode working. Rendering it in red
      beside a crash would teach people that plan mode is broken.
    */
    case "toolRefused":
      return patchTool(state, event.id, (tool) => ({
        ...tool,
        running: false,
        refused: true,
        meta: event.reason,
      }));

    /*
      The row stays, and the card stops repeating it.

      The row used to be deleted here. The reason was real: `Bash`
      with nothing beside it, under a card naming the same command,
      is one call said twice — and the row had nothing beside it
      because the command arrives on `toolRunning`, which only fires
      after a yes.

      `NeedsApproval` carries the subject now, so the row can name
      the call while the question is still open. That is the division
      the card was missing: the row says *what* is being proposed, in
      the same words it will use once it has run, and the card says
      only what the row cannot — the risk, any flags, the diff, and
      the question itself. Before this the card had to be both, which
      is why it read as a second copy of a row sitting underneath one.

      `waiting`, not `running`: nothing is happening yet. A spinner
      here would be the window claiming work it has not been allowed
      to start.
    */
    case "needsApproval":
      return {
        ...state,
        live: promptFor(event.id, event.name, event.arguments, context),
        blocks: patchTool(state, event.id, (tool) => ({
          ...tool,
          running: false,
          waiting: true,
          target: event.target,
        })).blocks,
      };

    /*
      A question of the model's own, drawn as the card a permission
      question uses. One interaction, one component: what is being asked
      differs, what you do about it does not.
    */
    case "askingUser":
      return {
        ...state,
        live: questionFrom(event.id, event.question, event.options, event.steps),
      };

    /*
      A wait, not a failure.

      It goes in the spinner's label rather than the transcript: a
      notice per attempt would be four notices for one hiccup, and what
      the reader needs is "it is still going, here is why it is quiet".
    */
    case "retrying":
      return {
        ...state,
        status: `${event.reason.split(":")[0]} — trying again in ${event.seconds}s (${event.attempt} of ${event.total})`,
      };

    case "turn":
      /*
        Taken, not summed.

        This event fires once per model round trip, so a message with
        twelve tool steps sends a dozen. Adding them up here worked
        only as long as every one arrived: the session already does
        this arithmetic to check its budget, and two accumulators for
        one quantity is an invitation for them to disagree where it is
        least noticed.

        `streamed` goes back to zero because the real count for that
        text has just landed. Keeping it would add the guess to the
        measurement and count the same words twice.
      */
      return patchTurn({
        ...state,
        usage: {
          input: event.input,
          cached: event.cached,
          output: event.output,
          costUsd: event.costUsd,
          hitRate: event.hitRate,
          estimated: event.estimated,
          contextPercent: event.contextPercent,
          message: event.message,
        },
        spent: event.spent,
        streamed: 0,
        liveTokens: Math.max(
          state.liveTokens,
          event.message.output + written({ ...state, usage: null })
        ),
      }, (turn) => ({ ...turn, costUsd: event.message.costUsd }));

    /*
      Summarising is a model call with nothing streaming, so the spinner
      says what the pause is. The result is one line in the transcript,
      because a conversation quietly losing its middle is the kind of
      thing somebody should be able to see happened.
    */
    case "compacting":
      return { ...state, compacting: true, status: "Summarising the conversation so far…" };

    /*
      The summary itself, not a sentence saying there was one.

      This was a notice: "earlier turns were summarised, N messages
      remain". True, and it leaves unanswered the only question
      anybody actually has — *what does it say now?* Compaction is the
      one thing in this window that throws something away, and what
      replaced it is the only evidence of whether the decision made an
      hour ago survived. A line claiming the middle is gone is not
      something a person can check. The replacement is.

      Shut, because the headline is wanted every time and the notes
      occasionally — the same arrangement a thought and a tool run
      already have.
    */
    case "compacted":
      return {
        ...state,
        compacting: false,
        /* Cleared with it: mid-turn the verb goes back to rotating,
           and after a compaction of its own there is no line left to
           label. */
        status: "",
        blocks: [
          ...state.blocks,
          {
            id: state.nextId,
            kind: "summary",
            text: event.summary,
            reclaimed: event.reclaimed,
            messages: event.messages,
          },
        ],
        nextId: state.nextId + 1,
      };

    /*
      The turn has stopped and the plan has not.

      Marked on the list rather than announced as a notice. It is a
      state the plan is in, and the plan is the thing already on screen
      that is wrong about it — a notice underneath would be a second
      place to read the same fact, and one of the two would go stale.

      Nothing is marked done or undone here. The window does not know
      what the model finished; it knows the work stopped, and that is
      all it says.
    */
    case "planOpen":
      return {
        ...state,
        blocks: state.blocks.map((block) =>
          block.kind === "todos" ? { ...block, openAtEnd: event.open } : block
        ),
      };

    case "finished": {
      /*
        The turn is closed, and says how it closed.

        `stop` is the model having finished saying what it had to say
        — the only ending that earns the quiet `done · 2m 14s · 3 files
        changed` line. `budget` and `step_limit` are the run being cut
        off, and each already has its own notice underneath; a second
        line calling that *done* would be the window agreeing with
        itself about something that did not happen.

        `reason` is the provider's `finish_reason` passed through, so
        anything other than `stop` — `length`, `content_filter`, a word
        no provider has invented yet — lands in the same honest bucket.
      */
      const ended = event.reason === "stop" ? "stop" : "other";
      const base = patchTurn(
        { ...state, running: false, live: null, blocks: settle(state.blocks) },
        (turn) => ({ ...turn, endedAt: Date.now(), ended })
      );
      /*
        The `step_limit` notice has gone with the limit.

        It said `Stopped after 40 steps — the work so far is kept, say
        what to do next`, and a session nobody capped cannot reach it:
        `session.rs` only counts steps for a sub-agent now, where the
        answer goes back to the model that asked rather than onto the
        screen. The reason is still on the wire so an older backend
        does not produce an unexplained stop — it simply ends the turn
        like any other ending.
      */
      return base;
    }

    /*
      An interruption is not an error.

      It is the one "failure" the user caused on purpose, and the window
      has a quieter card for it — the alternative is a red box every time
      somebody presses Escape.
    */
    case "failed": {
      const interrupted = event.error === "Interrupted";
      // Closed, but not `done`: a turn that crashed or was stopped has
      // its own card below it, and the quiet end line stays away.
      const stopped = patchTurn(state, (turn) => ({
        ...turn,
        endedAt: Date.now(),
        ended: "other",
      }));
      return {
        ...stopped,
        running: false,
        compacting: false,
        live: null,
        blocks: [
          /*
            A stopped turn leaves nothing in flight, and the plan is
            the last thing still saying otherwise. `settle` does this
            for tool rows — a spinner that never stops is a window
            claiming work is happening after it stopped — and the
            step marked `running` is the same lie in the same
            transcript, told by the one list somebody reads to find
            out where things got to.
          */
          ...pause(settle(stopped.blocks), interrupted),
          {
            id: state.nextId,
            kind: "notice",
            notice: interrupted
              ? {
                  tone: "stop",
                  title: "Interrupted by you",
                  body: "Stopped where it was. The work so far is kept.",
                  // Picking it back up is one word, and typing that word
                  // is the thing anybody does next.
                  actions: [{ label: "Carry on", primary: true }],
                }
              : { tone: "error", title: "The turn failed", body: event.error },
          },
        ],
        nextId: state.nextId + 1,
      };
    }
  }
}

/**
 * The card for an `ask_user` question.
 *
 * The model's options, then the way out. No "don't ask again": there is
 * nothing to remember — the next question will be a different question.
 */
export function questionFrom(
  id: string,
  question: string,
  options: string[],
  steps: string[] = []
): LivePrompt {
  const offered = options.filter((option) => option.trim());

  /*
    A plan already has its own way out — the third option the tool
    offers is "no" — so it does not get the escape hatch an ordinary
    question gets. Adding one would mean two kinds of no, and the tool
    can only act on the one it wrote.
  */
  if (steps.length > 0) {
    return {
      kind: "question",
      id,
      rememberKey: null,
      prompt: {
        variant: "plan",
        title: "The plan",
        steps,
        question,
        options: offered.map((label, i) => ({
          label,
          chord: i === offered.length - 1 ? "esc" : undefined,
        })),
        footer: "↑↓ select · ↵ confirm · esc to say no",
        denyIndex: offered.length - 1,
      },
    };
  }

  return {
    kind: "question",
    id,
    rememberKey: null,
    prompt: {
      variant: "question",
      title: `${AGENT_NAME} is asking`,
      question,
      options: [...offered.map((label) => ({ label })), { label: NONE_OF_THESE, chord: "esc" }],
      footer: "↑↓ select · ↵ answer · 1–9 to pick one",
      denyIndex: offered.length,
    },
  };
}

/**
 * Stops any spinner left running when a turn ends.
 *
 * A tool that was in flight when the turn was interrupted usually
 * reports what became of it, and then this changes nothing. The case
 * it is here for is the one where nothing reports: a provider that
 * dropped, a window that missed an event. A row that spins for ever is
 * a window claiming work is still happening after it has stopped,
 * which is worse than a row with no result.
 */
/**
 * Marks the step that was in flight as no longer in flight.
 *
 * Only on an interruption, and only on `running`. A turn that ends on
 * its own may well carry on down the list next turn, and `PlanOpen`
 * already says what is left of it; a turn somebody stopped will not.
 *
 * Nothing is marked done or undone. The window does not know how far
 * into the step the work got — only that it is not continuing — so
 * `paused` says that and no more. It is drawn, never sent: the model's
 * copy of the list is the one it wrote, and the next `todo_write`
 * replaces it whole.
 */
function pause(blocks: Block[], interrupted: boolean): Block[] {
  if (!interrupted) return blocks;
  return blocks.map((block) =>
    block.kind === "todos"
      ? {
          ...block,
          items: block.items.map((item) =>
            item.status === "running" ? { ...item, status: "paused" as const } : item
          ),
        }
      : block
  );
}

function settle(blocks: Block[]): Block[] {
  if (!blocks.some((block) => block.kind === "tool" && block.tool.running)) return blocks;
  return blocks.map((block) =>
    block.kind === "tool" && block.tool.running
      ? { ...block, tool: { ...block.tool, running: false } }
      : block
  );
}

/** Updates the row belonging to a call, by the id the backend gave it. */
function patchTool(
  state: SessionState,
  callId: string,
  change: (tool: ToolRow) => ToolRow
): SessionState {
  const index = state.blocks.findIndex((b) => b.kind === "tool" && b.callId === callId);
  if (index < 0) return state;
  const block = state.blocks[index];
  if (block.kind !== "tool") return state;

  const blocks = [...state.blocks];
  blocks[index] = { ...block, tool: change(block.tool) };
  return { ...state, blocks };
}

/** How many lines of a tool's output the window keeps. */
const MAX_BODY_LINES = 400;

/**
 * How many lines of a *running* tool are shown.
 *
 * The tail, and a short one. What somebody watching a build wants is
 * the line it is on, and the forty before it are scrollback they can
 * read in full the moment it finishes.
 */
const LIVE_LINES = 8;

/**
 * What a row shows when it is opened: a diff where there is one, the
 * result's own text otherwise.
 *
 * An edit and a write get a diff because the question they answer is
 * "what changed", and a wall of before-and-after is a worse answer than
 * four lines with two of them tinted. Everything else — a grep's matches,
 * a command's output, a page's text — is already laid out the way it
 * should be read.
 */
function body(text: string, detail: unknown, headline: string): Partial<ToolRow> {
  const d = (detail && typeof detail === "object" ? detail : {}) as Record<string, unknown>;

  if (typeof d.old === "string" && typeof d.new === "string") {
    const at = typeof d.line === "number" ? d.line : 1;
    return { diff: lineDiff(d.old, d.new, at) };
  }
  if (typeof d.content === "string" && d.content) {
    const diff: DiffLine[] = addedLines(d.content);
    if (d.contentTruncated) diff.push({ no: null, sign: "…", text: "" });
    return { diff };
  }

  // A unified diff, coloured by the same component an edit uses, so
  // `git_diff` and `edit` answer "what changed" the same way.
  if (d.view === "diff" && typeof d.diff === "string" && d.diff.trim()) {
    const diff = unifiedDiff(d.diff);
    if (diff.length > 0) return { diff };
  }

  // Everything the tool said it was. Falls through to the plain text
  // below when there is no view, which is what makes these shippable
  // one tool at a time.
  const view = viewOf(detail);
  if (view) return { view };

  /*
    Everything under the headline.

    The tool said where that line ends, so this takes the text after
    it rather than guessing that it was line 1. The guess was right
    for twenty-one tools and a silent deletion for the five that
    opened with content — `git_log` of ten commits opened to nine.

    A result with no headline at all is a stored conversation from
    before the field existed: the whole text is the body, and the row
    keeps the old first-line summary. Losing a line on a transcript
    somebody is re-reading is better than hiding one on every new
    turn, and this is the only place the old shape survives.
  */
  const rest = (headline && text.startsWith(headline) ? text.slice(headline.length) : text)
    .split("\n")
    .filter((line) => line.trim().length > 0);

  if (rest.length === 0) return {};
  return {
    output:
      rest.length > MAX_BODY_LINES
        ? [...rest.slice(0, MAX_BODY_LINES), `… ${rest.length - MAX_BODY_LINES} more lines`]
        : rest,
  };
}

/**
 * The row's summary, for a result that did not bring one.
 *
 * Only `resumeSession` needs this now. A live turn is told the
 * headline by the tool that wrote it; a conversation stored before
 * that field existed has nothing but the text, and its first line is
 * the best guess available — which is exactly what the window used to
 * do for everything.
 */
function firstLine(text: string): string {
  const first = text.split("\n").find((line) => line.trim()) ?? "";
  return first.length > 120 ? `${first.slice(0, 119)}…` : first;
}

/** The plan out of a `todo_write` result's `detail`, or nothing. */
function itemsOf(detail: unknown): TodoItem[] {
  if (!detail || typeof detail !== "object") return [];
  const raw = (detail as { items?: unknown }).items;
  if (!Array.isArray(raw)) return [];
  const items: TodoItem[] = [];
  for (const one of raw) {
    if (!one || typeof one !== "object") continue;
    const { text, status } = one as { text?: unknown; status?: unknown };
    if (typeof text !== "string" || !text.trim()) continue;
    if (status !== "pending" && status !== "running" && status !== "done") continue;
    items.push({ text, status });
  }
  return items;
}

/**
 * What the tool told the window but not the model.
 *
 * `detail` never enters the conversation — it is the half of a tool's
 * answer that exists so the window can draw something better than the
 * sentence the model is reading.
 */
function fromDetail(detail: unknown): Partial<ToolRow> {
  if (!detail || typeof detail !== "object") return {};
  const d = detail as Record<string, unknown>;
  const out: Partial<ToolRow> = {};
  if (typeof d.path === "string") out.target = d.path;
  if (typeof d.cmd === "string") out.target = d.cmd;
  if (typeof d.why === "string" && d.why.trim()) out.why = d.why.trim();
  if (typeof d.pattern === "string") out.target = d.pattern;
  if (typeof d.added === "number") out.added = d.added;
  if (typeof d.removed === "number") out.removed = d.removed;
  const scale = scaleOf(d);
  if (scale) out.scale = scale;
  return out;
}

/* ─── Runs of the same call ───────────────────────────────────────────────── */

/**
 * How many of the same call in a row before they become one line.
 *
 * Three is the threshold because three is still a list somebody can
 * take in, and because the fourth is where a run stops being work and
 * starts being scrollback: an agent finding its way around a project
 * reads eight files, and eight rows of `Read` push the answer under
 * them off the screen.
 */
export const RUN_FROM = 4;

/** A block to draw, or a run of them drawn as one. */
export type Rendered =
  | { kind: "block"; block: Block }
  | {
      kind: "run";
      /** The first row's id, so the run is keyed stably. */
      id: number;
      /** The registry name they share, for the icon. */
      tool: string;
      /** The written name they share. */
      name: string;
      rows: ToolRow[];
    };

/**
 * Consecutive calls to the same tool, folded into one row.
 *
 * The single biggest reduction in transcript noise available, and it
 * is only possible now: before the rows lined up, a run of them did
 * not read as a run of anything, so there was nothing to fold.
 *
 * **A run is never allowed to hide something.** A call that failed,
 * one that was refused, and one still going all break the run — those
 * are the rows somebody is looking for, and burying the one red row in
 * a run of eight greys is worse than the eight greys.
 *
 * **And nothing folds in the turn you are watching.** The rule above
 * used to be the whole of it — a *running* row could not be folded —
 * which left the case that actually bites: three `Read` rows on
 * screen, the fourth lands and finishes, and all four vanish into one
 * line. Three rows of height gone from the middle of the transcript
 * in the time it takes to land, with everything below jumping up to
 * meet it, while you were reading one of them.
 *
 * So `live` holds the whole turn open. When it ends the turn folds in
 * one go, at the moment the surface is scrolling to the bottom
 * anyway — one movement, at the point where movement is expected,
 * instead of one per fourth call.
 */
export function groupRuns(blocks: Block[], live = false): Rendered[] {
  if (live) return blocks.map((block) => ({ kind: "block", block }));

  const out: Rendered[] = [];
  let run: { id: number; tool: string; name: string; rows: ToolRow[] } | null = null;

  const flush = () => {
    if (!run) return;
    // Under the threshold it goes back to being ordinary rows: a
    // "show 2 calls" control is more work to read than two calls.
    if (run.rows.length >= RUN_FROM) out.push({ kind: "run", ...run });
    else {
      for (const row of run.rows) {
        out.push({ kind: "block", block: blockOf(row) });
      }
    }
    run = null;
  };

  /** The block a collected row came from, kept so ids survive. */
  const sources = new Map<ToolRow, Block>();
  const blockOf = (row: ToolRow): Block => sources.get(row)!;

  for (const block of blocks) {
    const foldable =
      block.kind === "tool" &&
      !block.tool.running &&
      !block.tool.failed &&
      !block.tool.refused;

    if (!foldable || block.kind !== "tool") {
      flush();
      out.push({ kind: "block", block });
      continue;
    }

    sources.set(block.tool, block);
    if (run && run.tool === block.tool.tool) {
      run.rows.push(block.tool);
      continue;
    }
    flush();
    run = {
      id: block.id,
      tool: block.tool.tool,
      name: block.tool.name,
      rows: [block.tool],
    };
  }
  flush();

  return out;
}

/* ─── The structured half of a result ─────────────────────────────────────── */

/**
 * `detail`, read as something to draw — or `null`, which means the
 * `<pre>` draws it.
 *
 * Everything here is validated rather than cast. `detail` crosses an
 * IPC boundary from a backend that may be a different version from
 * this window, so a field that is missing or the wrong type has to
 * mean "fall back" and never "throw inside a reducer" — a render that
 * crashes takes the whole transcript with it, including the rows that
 * were fine.
 *
 * That is also what makes the views shippable one tool at a time: a
 * result with no `view`, or a `view` this window has not heard of,
 * renders exactly as it did before.
 */
export function viewOf(detail: unknown): ToolView | null {
  if (!detail || typeof detail !== "object") return null;
  const d = detail as Record<string, unknown>;

  switch (d.view) {
    case "matches": {
      const hits = rows(d.hits, (row) => {
        const path = str(row.path);
        const line = num(row.line);
        if (path === null || line === null) return null;
        return { path, line, text: str(row.text) ?? "" };
      });
      return hits.length > 0 ? { kind: "matches", hits, more: num(d.more) ?? 0 } : null;
    }

    case "problems": {
      const items = rows(d.items, (row) => {
        const line = num(row.line);
        if (line === null) return null;
        const raw = str(row.severity);
        const severity: Severity =
          raw === "error" || raw === "warning" || raw === "note" ? raw : "hint";
        return { line, severity, message: str(row.message) ?? "" };
      });
      return items.length > 0
        ? { kind: "problems", path: str(d.path) ?? "", items }
        : null;
    }

    case "terminal": {
      const lines = Array.isArray(d.lines)
        ? d.lines.filter((line): line is string => typeof line === "string")
        : [];
      return {
        kind: "terminal",
        cmd: str(d.cmd) ?? "",
        status: num(d.status),
        lines,
        more: num(d.more) ?? 0,
      };
    }

    case "files": {
      const items = rows(d.items, (row) => {
        const path = str(row.path);
        if (path === null) return null;
        return {
          path,
          // Two spaces is `git status --short` for "nothing here",
          // and a blank badge is better than two blank cells.
          status: (str(row.status) ?? "").trim() || undefined,
          added: num(row.added) ?? undefined,
          removed: num(row.removed) ?? undefined,
        };
      });
      return items.length > 0 ? { kind: "files", items } : null;
    }

    case "commits": {
      const items = rows(d.items, (row) => {
        const sha = str(row.sha);
        if (sha === null) return null;
        return {
          sha,
          date: str(row.date) ?? "",
          author: str(row.author) ?? "",
          subject: str(row.subject) ?? "",
          unpushed: row.unpushed === true,
        };
      });
      return items.length > 0 ? { kind: "commits", items } : null;
    }

    case "tree": {
      const entries = rows(d.entries, (row) => {
        const name = str(row.name);
        if (name === null) return null;
        return { name, dir: row.dir === true, size: str(row.size) ?? "" };
      });
      return entries.length > 0 ? { kind: "tree", entries } : null;
    }

    case "results": {
      const items = rows(d.items, (row) => {
        const url = str(row.url);
        if (url === null) return null;
        return {
          title: str(row.title) ?? url,
          url,
          snippet: str(row.snippet) ?? "",
          published: str(row.published) ?? "",
        };
      });
      return items.length > 0 ? { kind: "results", items } : null;
    }

    case "file": {
      const path = str(d.path);
      const from = num(d.from);
      if (path === null || from === null) return null;
      const lines = Array.isArray(d.lines)
        ? d.lines.filter((line): line is string => typeof line === "string")
        : [];
      /*
        No lines is the blob's case, not an empty source block.

        An empty file read, or a backend that sends the range without
        the text, has nothing to draw in a gutter — and the row's own
        summary already says `0 lines`.
      */
      if (lines.length === 0) return null;
      return {
        kind: "file",
        path,
        from,
        to: num(d.to) ?? from + lines.length - 1,
        total: num(d.total) ?? lines.length,
        lines,
      };
    }

    case "page": {
      const url = str(d.url);
      if (url === null) return null;
      const body = Array.isArray(d.body)
        ? d.body.filter((line): line is string => typeof line === "string")
        : [];
      return {
        kind: "page",
        url,
        // A page with no `<title>` is a real page. The address is what
        // identifies it then, and it is already on the row.
        title: (str(d.title) ?? "").trim(),
        body,
        more: num(d.more) ?? 0,
      };
    }

    case "locations": {
      const items = rows(d.items, (row) => {
        const path = str(row.path);
        const line = num(row.line);
        if (path === null || line === null) return null;
        return { path, line, column: num(row.column) ?? 0 };
      });
      return items.length > 0 ? { kind: "locations", items, more: num(d.more) ?? 0 } : null;
    }

    case "task": {
      const answer = str(d.answer);
      // The answer is the view. Without it there is nothing here the
      // blob does not already draw.
      if (answer === null || answer.trim() === "") return null;
      return {
        kind: "task",
        prompt: str(d.prompt) ?? "",
        answer,
        costUsd: num(d.costUsd) ?? 0,
      };
    }

    default:
      return null;
  }
}

/** A string field, or `null` when it is missing or something else. */
function str(value: unknown): string | null {
  return typeof value === "string" ? value : null;
}

/** A number field, or `null`. */
function num(value: unknown): number | null {
  return typeof value === "number" && Number.isFinite(value) ? value : null;
}

/**
 * An array of objects, mapped, with anything unreadable dropped.
 *
 * One bad row loses that row rather than the view. A result of twenty
 * matches where the nineteenth arrived malformed is still nineteen
 * matches worth drawing.
 */
function rows<T>(value: unknown, read: (row: Record<string, unknown>) => T | null): T[] {
  if (!Array.isArray(value)) return [];
  const out: T[] = [];
  for (const row of value) {
    if (!row || typeof row !== "object") continue;
    const one = read(row as Record<string, unknown>);
    if (one) out.push(one);
  }
  return out;
}

/**
 * How much is in a result, in the tool's own units.
 *
 * The row said `18 lines` for everything, counted off the text it had
 * been handed — a fact about the box, not about the work. These are
 * the counts the tools already report and the window already
 * discarded: `12 matches`, `3 problems`, `10 commits`.
 *
 * Ordered by how specific each is, because several tools report more
 * than one. `grep` sends `matches` and `files`; the matches are what
 * somebody opens the row for.
 */
function scaleOf(d: Record<string, unknown>): string | null {
  const n = (key: string): number | null =>
    typeof d[key] === "number" ? (d[key] as number) : null;
  const plural = (count: number, one: string, many = `${one}s`) =>
    `${count} ${count === 1 ? one : many}`;

  const matches = n("matches");
  if (matches !== null) return plural(matches, "match", "matches");
  const count = n("count");
  // `references` and `diagnostics` both send `count`, and they are
  // counting different things — the `problems` key tells them apart.
  if (count !== null) return plural(count, d.errors !== undefined ? "problem" : "reference");
  const commits = n("commits");
  if (commits !== null) return plural(commits, "commit");
  const files = n("files");
  if (files !== null) return plural(files, "file");
  const changed = n("changed");
  if (changed !== null) return plural(changed, "file");
  const total = n("total");
  if (total !== null) return plural(total, "line");
  const lines = n("lines");
  if (lines !== null) return plural(lines, "line");
  return null;
}

/* ─── Permission questions ────────────────────────────────────────────────── */

/**
 * The kinds of consent this window asks for.
 *
 * Nine, where there were four branches covering nine situations — so
 * `delete` wore the `edit` card and trashing a file was drawn like
 * inserting three lines, and `git_commit` fell through to the card that
 * offers to stop asking, which on the one write other people read is
 * the worst place in the window to offer it.
 *
 * Exported because the tests walk it: every type must have a written
 * sentence, and the two types that can never be remembered must never
 * offer an option that remembers.
 */
export type ConsentType =
  | "edit"
  | "destructive"
  | "command"
  | "background"
  | "job"
  | "network"
  | "history"
  | "question"
  | "plan";

/** Which consent a call asks for. The table, as a function. */
export function consentFor(tool: string, args: Record<string, unknown> = {}): ConsentType {
  switch (tool) {
    case "edit":
    case "write":
      return "edit";
    case "delete":
    case "move":
      return "destructive";
    case "bash":
      return args.background ? "background" : "command";
    case "bash_kill":
      return "job";
    case "search_web":
    case "fetch_url":
      return "network";
    case "git_commit":
      return "history";
    case "plan":
      return "plan";
    default:
      return "question";
  }
}

/** A background job, as much of one as a card needs to name it. */
export interface JobFact {
  id: string;
  command: string;
  /** How long it has been going. */
  ms: number;
}

/** What the window knows that the call itself does not carry. */
export interface PromptContext {
  /** The project root, so a write outside it can be seen to be. */
  root?: string;
  /** The jobs running now, so `bash_kill` can name the one it means. */
  jobs?: JobFact[];
}

/**
 * The card for a tool that needs an answer.
 *
 * One shape per consent type, and the differences between them are the
 * content of the decision rather than decoration: what a `delete` card
 * shows is what disappears, what a `bash` card shows is the command and
 * the facts computed from it, and what neither shows is an offer to
 * stop asking — because deleting and committing are each one decision,
 * every time.
 */
export function promptFor(
  id: string,
  tool: string,
  args: Record<string, unknown>,
  context: PromptContext = {}
): LivePrompt {
  const text = (key: string): string => {
    const value = args[key];
    return typeof value === "string" ? value : "";
  };


  const { facts, flags } = riskOf(tool, args, context.root);
  const type = consentFor(tool, args);

  /*
    "No" is the whole of the last option, on every card.

    It used to carry what happens next — `No, tell FigyCode what to
    do instead`, `No, tell FigyCode what to change`, `No, leave it
    running`, `No, leave it alone` — four phrasings of the same
    answer, each one longer than the question above it.

    They were also a half-truth dressed as an instruction. Declining
    does not oblige anybody to say anything: the turn stops, the card
    goes, and the composer is there if there is something to add,
    which the composer's own line already says. A button that reads
    like a commitment is a button people hesitate over, and
    hesitating over *no* is the wrong thing to make expensive.
  */

  /*
    A flagged call does not offer to stop asking.

    Two reasons, and the second is the one that matters. A grant is
    keyed on the command without its flags — it has to be, or
    approving `rm -rf build` grants every `rm -rf` there is — so an
    option to remember a flagged command would quietly cover the
    unflagged one and the other way round. And a call worth a red edge
    is worth being asked about twice.
  */
  const sharp = flags.length > 0;

  /** The card, with the two things every flagged card gets. */
  const card = (prompt: Prompt, rememberKey: string | null = null): LivePrompt => ({
    kind: "approval",
    id,
    rememberKey,
    prompt: {
      ...prompt,
      flags: sharp ? flags : undefined,
      // The one place in this window where a keystroke made without
      // reading should not be consent.
      defaultOption: sharp ? prompt.denyIndex : 0,
    },
  });

  const keys = "↑↓ select · ↵ confirm · esc to say no";

  switch (type) {
    /*
      Stopping a job is not running a command.

      `bash_kill` shared `bash`'s card, so it showed a job id under
      "Bash command" and asked "Run this command?" about stopping
      something — the one card in the window that described the
      opposite of what the button did. It now names the job the way
      somebody would: by what it is running and how long it has been.
    */
    case "job": {
      const jobId = text("id");
      const job = context.jobs?.find((one) => one.id === jobId);
      return card({
        variant: "bash",
        tool,
        title: "Stop a background job",
        question: questionFor(tool, job?.command || jobId),
        subtitle: jobId,
        command: job?.command,
        facts: job ? `running for ${formatElapsed(job.ms)}` : undefined,
        options: [
          { label: "Yes, stop it", effect: "once" },
          { label: "No", chord: "esc" },
        ],
        footer: keys,
        denyIndex: 1,
      });
    }

    case "command":
    case "background": {
      const command = commandOf(args);
      const key = command ? approvalKey(tool, command) : null;
      /* Shown exactly as it will be stored. An option that promises
         one scope and stores another is the quietest way to grant
         something nobody agreed to. */
      const scope = key?.slice(tool.length + 1) ?? "";
      return card(
        {
          variant: "bash",
          tool,
          title: type === "background" ? "Background command" : "Bash command",
          question:
            type === "background" ? "Start this in the background?" : "Run this command?",
          command,
          facts,
          options: [
            { label: "Yes", effect: "once" },
            ...(key && !sharp
              ? [{ label: `Yes, and don't ask again for ${scope}`, effect: "remember" as const }]
              : []),
            { label: "No", chord: "esc" },
          ],
          footer: keys,
          denyIndex: key && !sharp ? 2 : 1,
        },
        sharp ? null : key
      );
    }

    case "edit": {
      const path = text("path");
      const old = text("old");
      const replacement = text("new");
      return card({
        variant: "edit",
        tool,
        title: `${title(tool)} ${path}`,
        question: questionFor(tool, path),
        facts: facts || undefined,
        // The same view the row will show once it has run, so saying yes
        // does not change what you were looking at.
        diff: old || replacement ? lineDiff(old, replacement) : undefined,
        // And in the row's colours too: the grammar is picked off
        // this, so the code you approve looks like the code you get.
        path,
        options: [
          { label: "Yes", effect: "once" },
          {
            label: "Yes, allow all edits this session",
            chord: "shift+tab",
            effect: "acceptEdits",
          },
          { label: "No", chord: "esc" },
        ],
        footer: "↑↓ select · ↵ confirm",
        denyIndex: 2,
      });
    }

    /*
      A card of its own, because this is not an edit.

      `delete` shared the `edit` card, so trashing a file was drawn
      exactly like inserting three lines — same glyph, same weights,
      same three options, one of which offered to allow every edit for
      the session. What it shows now is what disappears and how much
      of it there is, and what it does not show is any way to stop
      being asked.
    */
    case "destructive": {
      const moving = tool === "move";
      const path = text("path") || text("from");
      const size = sizeOf(args);
      return card({
        variant: "edit",
        tool,
        title: `${title(tool)} ${path}`,
        question: questionFor(tool, moving ? `${text("from")} → ${text("to")}` : path),
        subtitle: moving ? `→ ${text("to")}` : undefined,
        facts: size || undefined,
        options: [
          { label: moving ? "Yes, move it" : "Yes, move it to the trash", effect: "once" },
          { label: "No", chord: "esc" },
        ],
        footer: keys,
        denyIndex: 1,
      });
    }

    /*
      Keyed on the host, not on the tool.

      `fetch_url` as a key is "may reach the whole internet", which is
      not a thing anybody means to agree to by approving one request
      to one documentation site. A search has no host to scope to, and
      says so by keeping the tool.
    */
    case "network": {
      const url = text("url");
      const host = hostOf(url);
      const subject = tool === "search_web" ? text("query") : url;
      const key = host ? `${tool}:${host}` : tool;
      const scope = host ?? "web searches";
      return card(
        {
          variant: "question",
          tool,
          title: title(tool),
          question: questionFor(tool, subject),
          subtitle: subject,
          facts: facts || undefined,
          options: [
            { label: "Yes", effect: "once" },
            ...(sharp
              ? []
              : [{ label: `Yes, and don't ask again for ${scope}`, effect: "remember" as const }]),
            { label: "No", chord: "esc" },
          ],
          footer: keys,
          denyIndex: sharp ? 1 : 2,
        },
        sharp ? null : key
      );
    }

    /*
      Never remembered.

      This used to offer *"don't ask again for Git commit"* — a
      session-long blanket grant on the one write other people read,
      made from a card showing a single commit message. The history is
      the shared record; each entry in it is one decision.
    */
    case "history": {
      const message = text("message");
      return card({
        variant: "question",
        tool,
        title: title(tool),
        question: questionFor(tool, message),
        subtitle: text("branch") || undefined,
        command: message || undefined,
        facts: facts || undefined,
        options: [
          { label: "Yes, commit it", effect: "once" },
          { label: "No", chord: "esc" },
        ],
        footer: keys,
        denyIndex: 1,
      });
    }

    case "plan":
    case "question":
    default: {
      const subject = subjectOf(tool, args);
      return card(
        {
          variant: "question",
          tool,
          title: title(tool),
          question: questionFor(tool, subject),
          subtitle: subject,
          facts: facts || undefined,
          options: [
            { label: "Yes", effect: "once" },
            ...(sharp
              ? []
              : [
                  {
                    label: `Yes, and don't ask again for ${title(tool)}`,
                    effect: "remember" as const,
                  },
                ]),
            { label: "No", chord: "esc" },
          ],
          footer: keys,
          denyIndex: sharp ? 1 : 2,
        },
        sharp ? null : tool
      );
    }
  }
}

/**
 * How much disappears, where the tool says.
 *
 * Only what the call carries. A delete card that guesses at a size is
 * worse than one that does not mention it: the number is the whole
 * reason to look twice, and a wrong one is read just as readily.
 */
function sizeOf(args: Record<string, unknown>): string {
  const count = typeof args.count === "number" ? args.count : null;
  const bytes = typeof args.bytes === "number" ? args.bytes : null;
  const parts: string[] = [];
  if (count !== null) parts.push(count === 1 ? "1 file" : `${count} files`);
  if (bytes !== null) parts.push(formatBytes(bytes));
  return parts.join(" · ");
}

/** A size, in the units somebody would say it in. */
function formatBytes(bytes: number): string {
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
}

/** The host of a URL, or null when it is not one. */
function hostOf(url: string): string | null {
  if (!url) return null;
  try {
    return new URL(url).host || null;
  } catch {
    return null;
  }
}

/**
 * The sentence above the options.
 *
 * Named after the thing rather than the tool — "Make this edit to
 * Dockerfile?" rather than "Run edit?" — because what is being approved is
 * a change to a file, and the tool that makes it is an implementation
 * detail of the agent, not of the decision.
 */
function questionFor(tool: string, subject: string): string {
  const name = subject.split("/").filter(Boolean).pop() ?? subject;
  switch (tool) {
    case "edit":
      return `Make this edit to ${name}?`;
    case "write":
      return `Create ${name}?`;
    case "move":
      return `Move ${subject}?`;
    case "delete":
      return `Move ${name} to the trash?`;
    case "search_web":
      return `Search the web for “${subject}”?`;
    case "fetch_url":
      return `Fetch ${name}?`;
    /*
      The two that used to fall through.

      `git_commit` showed `Run git_commit on …?` — the registry name,
      raw, to the person being asked. And it is the one write whose
      subject is not a file, so naming the thing rather than the tool
      means naming what it writes to: the history.
    */
    case "git_commit":
      return "Commit this to the repository's history?";
    case "bash_kill":
      return `Stop ${subject || "this job"}?`;
    /*
      The two that are normally built by `questionFrom` rather than
      here — the model's own question, and the end of plan mode. They
      have sentences anyway, so that `questionFor` is total over the
      nine consent types and the fallback stays what it is: the branch
      for a tool somebody added without writing one.
    */
    case "ask_user":
      return subject || "What would you like to do?";
    case "plan":
      return "Go ahead with this plan?";
    default:
      /*
        A tool the window has no sentence for, which is a tool added
        without one. It gets the written name rather than the
        registry name — `Run Git commit on …?` reads as unfinished,
        where `Run git_commit on …?` reads as a leak.
      */
      return `Run ${title(tool)}${subject ? ` on ${name}` : ""}?`;
  }
}

/**
 * Every tool that can stop and ask, and the sentence it asks with.
 *
 * Exported for the test that walks it: the question for a tool that
 * can ask must not be the fallback, because the fallback is the one
 * that shows somebody a registry name.
 */
export const ASKING_TOOLS = [
  "edit",
  "write",
  "move",
  "delete",
  "git_commit",
  "bash",
  "bash_kill",
  "search_web",
  "fetch_url",
] as const;

/**
 * The two consents that can never be remembered.
 *
 * Deleting and committing are each one decision, every time. Exported
 * so the rule is asserted rather than left to whoever edits the table
 * next: the test walks every type and fails if either of these grows an
 * option that remembers.
 */
export const NEVER_REMEMBERED: ConsentType[] = ["destructive", "history"];

/**
 * What an answer means: whether to run it, what to remember, and
 * whether it changes the mode.
 *
 * All three now come off the option itself. This used to infer them:
 * the memory from the answer being *index 1*, and the mode change
 * from `/allow all edits/i` over the button's text. Both were true
 * and both were one copy-edit away from silently not being — reword
 * a button and the mode stops changing, add an option and the wrong
 * one starts remembering, and neither failure says anything out
 * loud.
 */
export function answerOf(
  live: LivePrompt,
  index: number
): { allow: boolean; remember?: string; acceptEdits: boolean } {
  if (index === live.prompt.denyIndex) return { allow: false, acceptEdits: false };
  const effect = live.prompt.options[index]?.effect ?? "once";
  return {
    allow: true,
    remember: effect === "remember" ? live.rememberKey ?? undefined : undefined,
    // A mode rather than a memory: "all edits this session" is
    // exactly what acceptEdits means.
    acceptEdits: effect === "acceptEdits",
  };
}

/* ─── What Enter means ────────────────────────────────────────────────────── */

/**
 * The four things Enter can do, as a value rather than as a branch.
 *
 * - `complete` — a `/` or `@` list is open and this takes the highlighted one.
 * - `confirm` — a card is up and the box is empty: the selected option.
 * - `deny` — a card is up and **something has been typed**: say no, and then
 *   send what was typed.
 * - `send` — the ordinary meaning.
 */
export type EnterMeans =
  | { kind: "complete" }
  | { kind: "confirm"; option: number }
  | { kind: "deny"; option: number }
  | { kind: "send" };

/**
 * Enter, decided once for both surfaces.
 *
 * It had two copies — `FigyCodeModal.tsx` and `AgentPanel.tsx` — and they
 * agreed on something that was wrong in both: with a permission card up,
 * Enter confirmed the selected option and never looked at the composer.
 * The selected option is index 0, which is `Yes` on every approval card.
 *
 * So typing *"no, use the staging config"* and pressing Enter ran the
 * command. The placeholder under the card invites you to type, which is
 * what makes this a trap rather than a slip: the window asks for a
 * sentence and reads the key as consent.
 *
 * **Something typed is never consent.** It is the one state where the two
 * possible readings — "confirm the highlighted option" and "send what I
 * wrote" — do not resolve to the same thing, and only one of them can be
 * undone. So text in the box means no: deny the card, and the sentence
 * goes as the next message, which is what the person meant by writing it.
 *
 * Confirming still takes one key with an empty box, which is how it is
 * answered forty times a session.
 */
export function enterMeans(state: {
  /** A completion popup is open with something in it. */
  completing: boolean;
  live: LivePrompt | null;
  /** What is in the composer right now. */
  text: string;
  /** Which option the arrows are on. */
  choice: number;
}): EnterMeans {
  if (state.completing) return { kind: "complete" };
  if (!state.live) return { kind: "send" };
  /*
    A question of the model's own denies to its own last option —
    "none of these", or a plan's "not yet" — so this one rule covers
    both kinds of card without either needing to know about it.
  */
  if (state.text.trim()) return { kind: "deny", option: state.live.prompt.denyIndex };
  return { kind: "confirm", option: state.choice };
}

/**
 * Escape, in the three words the hint line has room for.
 *
 * Escape is a ladder — a dialog, then a completion, then the card,
 * then shell mode, then the running turn, and only at the bottom of
 * it the window itself — and a hint that said "close" at every rung
 * would be a lie five sixths of the time. The one that matters is the
 * turn: somebody watching a model work for two minutes needs to know
 * that this key stops it, and a line reading "esc close" while the
 * agent is mid-edit says the opposite of the truth.
 *
 * The ladder above the turn is not named here. Those rungs last a
 * keystroke or two and all of them mean *back*, which is what the
 * word already on screen will be read as anyway; spelling out "esc
 * dismiss the completion" is a hint flickering in the corner of the
 * eye while somebody types a filename.
 *
 * The order below is the same order `escape()` walks, so this and the
 * key cannot drift apart without the drift showing in a test.
 */
export function escapeMeans(state: {
  /** A permission card is waiting on an answer. */
  live: boolean;
  /**
   * This surface's Escape leaves `!` shell mode.
   *
   * A boolean rather than `shell`, because the two ladders differ
   * here: the window's has that rung and the editor column's does
   * not — down there the key falls through to the editor instead.
   * Naming the rung rather than the state is what keeps the panel
   * from having to lie about being in shell mode to get an honest
   * hint.
   */
  leavesShell: boolean;
  /** A turn is in flight. */
  running: boolean;
  /**
   * The bottom rung belongs to this surface.
   *
   * The window's does: Escape with nothing left to take back closes
   * it. The editor column's does not — it hands the key up to the
   * editor it lives in, and a hint claiming otherwise would be the
   * panel taking credit for a key it only lets through. That is the
   * `null`: no rung, no hint, and the line is one item shorter in
   * the surface that has least room for it.
   */
  closes: boolean;
}): string | null {
  if (state.live) return "say no";
  if (state.leavesShell) return "leave shell";
  if (state.running) return "interrupt";
  return state.closes ? "close" : null;
}
