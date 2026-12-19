/**
 * What the Figy Code window draws, and the few decisions it makes for
 * itself.
 *
 * This was `figycode-demo.ts`, which held an invented transcript as well as
 * these types. The transcript is gone: the window is wired to the real loop
 * in `src-tauri/src/agent/` and everything in it now happened. What is left
 * here is the shape of a block, the slash commands, and three small
 * functions about text.
 *
 * **Nothing in this file is unreachable.** A block kind with nothing
 * producing it was deleted rather than kept for later — the renderers for
 * plans and to-do lists are in the history, and will come back with the
 * `plan` and `todo_write` tools that produce them. A window full of states
 * that cannot happen is a window nobody can reason about.
 */

/* ─── Slash commands ──────────────────────────────────────────────────────── */

export interface Command {
  name: string;
  summary: string;
}

export const COMMANDS: Command[] = [
  { name: "/model", summary: "model, keys, limits and prices" },
  { name: "/tools", summary: "what the agent can do, and what it costs to offer" },
  { name: "/project", summary: "the folder, the index, and what else it can reach" },
  {
    name: "/permissions",
    summary: "this project's rules, what you have allowed, and taking either back",
  },
  { name: "/context", summary: "what is filling the context window" },
  { name: "/compact", summary: "summarise the middle of this conversation and get the window back" },
  { name: "/usage", summary: "tokens, cache hit rate and spend this session" },
  { name: "/resume", summary: "pick up a conversation from this folder" },
  { name: "/clear", summary: "start a new conversation in this folder" },
];

/**
 * Which commands to offer for what has been typed.
 *
 * Prefix first, then anything containing it, because `/u` should put
 * `/usage` above a command that merely has a `u` in the middle of a word
 * nobody is thinking of.
 */
export function filterCommands(query: string): Command[] {
  const q = query.replace(/^\//, "").trim().toLowerCase();
  if (!q) return COMMANDS;
  const starts = COMMANDS.filter((c) => c.name.slice(1).toLowerCase().startsWith(q));
  const contains = COMMANDS.filter(
    (c) => !starts.includes(c) && c.name.slice(1).toLowerCase().includes(q)
  );
  return [...starts, ...contains];
}

/**
 * The `@word` being typed at the caret, if there is one.
 *
 * Returns the query without its `@`, or `null` when the caret is not inside
 * a mention — which is most of the time, and is why this is a function
 * rather than a regex repeated at three call sites. A mention ends at
 * whitespace, so `@src/services/` is one and `@file and then` is not.
 */
export function mentionAt(text: string, caret: number): { query: string; start: number } | null {
  const before = text.slice(0, caret);
  const at = before.lastIndexOf("@");
  if (at === -1) return null;
  // An `@` only opens a mention at the start of a word.
  if (at > 0 && !/\s/.test(before[at - 1])) return null;
  const query = before.slice(at + 1);
  if (/\s/.test(query)) return null;
  return { query, start: at };
}

/**
 * What a tool does to the world, as `agent/tools/mod.rs` spells it.
 *
 * Re-declared here rather than imported from `figycode-agent` because
 * this file is the shape of what is drawn and that one is the shape of
 * what crosses the wire; they agree, and a test says so.
 */
export type ToolClass = "read" | "write" | "exec" | "net";

/* ─── What a result looks like when it is not just text ───────────────────── */

/**
 * The structured half of a tool's answer, as something to draw.
 *
 * `detail` has always carried this — every tool fills it, and it never
 * enters the conversation, which is the whole reason it exists. The
 * window read six keys of it and printed everything else as a
 * monospace blob, so a grep's matches, a build's exit code and a
 * commit list all arrived looking identical.
 *
 * Tagged by the tool rather than guessed at here, and **narrow on
 * purpose**: a result whose `view` is missing or unknown falls back to
 * the blob, which is what makes this shippable one tool at a time and
 * safe against a backend that is newer than the window.
 */
export type ToolView =
  /** `grep` — where something is, grouped by file. */
  | { kind: "matches"; hits: Hit[]; more: number }
  /**
   * `diagnostics` — errors before warnings.
   *
   * The path is on the view rather than on each item because every
   * problem in one result is in one file: the tool is asked about a
   * file. It is here at all so a problem can be clicked, which needs
   * somewhere to go, and the row's own target is not reachable from
   * inside the view.
   */
  | { kind: "problems"; path: string; items: Problem[] }
  /** The `bash` family — a shell block with its exit code. */
  | { kind: "terminal"; cmd: string; status: number | null; lines: string[]; more: number }
  /** `git_status`, `git_show`, `git_commit`. */
  | { kind: "files"; items: ChangedFile[] }
  /** `git_log`. */
  | { kind: "commits"; items: Commit[] }
  /** `ls`. */
  | { kind: "tree"; entries: Entry[] }
  /** `search_web`. */
  | { kind: "results"; items: WebResult[] }
  /** `read` — the lines, numbered from where the range starts. */
  | { kind: "file"; path: string; from: number; to: number; total: number; lines: string[] }
  /** `fetch_url` — the title and the host apart from the prose. */
  | { kind: "page"; url: string; title: string; body: string[]; more: number }
  /** `definition`, `references` — places, which have no line of code. */
  | { kind: "locations"; items: Location[]; more: number }
  /** `task` — what the sub-agent answered, and what it cost. */
  | { kind: "task"; prompt: string; answer: string; costUsd: number };

export interface Hit {
  path: string;
  line: number;
  text: string;
}

/**
 * A place, with no text to go with it.
 *
 * What a language server answers `definition` and `references` with.
 * It is not a `Hit`, and the difference is the whole reason this type
 * exists: a hit has a line of code and is drawn as one, and a
 * reference drawn that way came out as a line number beside the words
 * "column 8".
 */
export interface Location {
  path: string;
  line: number;
  column: number;
}

export type Severity = "error" | "warning" | "note" | "hint";

export interface Problem {
  line: number;
  severity: Severity;
  message: string;
}

export interface ChangedFile {
  path: string;
  /** `git status --short`'s two letters, where there are any. */
  status?: string;
  added?: number;
  removed?: number;
}

export interface Commit {
  sha: string;
  date: string;
  author: string;
  subject: string;
  unpushed: boolean;
}

export interface Entry {
  name: string;
  dir: boolean;
  size: string;
}

export interface WebResult {
  title: string;
  url: string;
  snippet: string;
  published: string;
}

/* ─── Permission modes ────────────────────────────────────────────────────── */

/**
 * The three the window cycles with shift+tab, spelled as
 * `agent/policy.rs` spells them — these strings go to the backend.
 */
export type PermissionMode = "ask" | "acceptEdits" | "plan";

export const MODE_LABEL: Record<PermissionMode, string> = {
  ask: "ask before edits",
  acceptEdits: "accept edits on",
  plan: "plan mode on",
};

export const MODE_NOTE: Record<PermissionMode, string> = {
  ask: "shift+tab to cycle",
  acceptEdits: "shift+tab to cycle",
  plan: "nothing will be changed · shift+tab to cycle",
};

export function cycleMode(mode: PermissionMode): PermissionMode {
  return mode === "ask" ? "acceptEdits" : mode === "acceptEdits" ? "plan" : "ask";
}

/* ─── The pieces a transcript is made of ──────────────────────────────────── */

/** A line in a rendered hunk. `…` is the gap between two of them. */
export interface DiffLine {
  no: number | null;
  sign: "+" | "-" | " " | "…";
  text: string;
}

export interface ToolRow {
  /**
   * The registry name — `read`, `git_log`, `bash_wait`.
   *
   * Carried as well as the written name because it is what picks the
   * row's icon, and because a written name is for reading rather than
   * for switching on.
   */
  tool: string;
  /**
   * What the call does to the world, which is the row's one colour.
   *
   * This was `kind`, a five-value shape the window invented and
   * defaulted to "changes something" — wrong for twelve of
   * twenty-six tools. It is the backend's `Class` now: the thing the
   * permission model already runs on, sent with the call.
   *
   * Undefined for a tool nothing recognises, which is a model
   * inventing one.
   */
  cls?: ToolClass;
  /** `Read`, `Edit`, `Bash` — the verb, as the row writes it. */
  name: string;
  /** The path, pattern or command it applies to. Empty while it streams. */
  target: string;
  /**
   * What the model said it was doing, in its own words.
   *
   * `bash` and `task` ask for it, because those are the two whose
   * row says least: `Bash npm run build` is a fact and "checking the
   * change compiles" is the reason, and over two minutes of watching
   * it is the reason somebody wants.
   */
  why?: string;
  /**
   * The grant that let this run without being asked about.
   *
   * The whole of the badge. A call nobody was ever asked about and a
   * call allowed by something said twenty minutes ago looked
   * identical — and the second is the one worth knowing about,
   * because it is how you find out you granted something broader than
   * you meant. Absent on a call that would have been allowed anyway,
   * which is nearly all of them.
   */
  allowedBy?: string;
  /**
   * The call's arguments as they arrive, before it has run.
   *
   * Half-finished JSON. The row reads the one field worth watching
   * out of it — the content of a `write`, the replacement of an
   * `edit` — so a file being written appears line by line instead
   * of all at once when it is already on disk.
   */
  writing?: string;
  /** The raw argument text so far, which `writing` is read out of. */
  args?: string;
  /**
   * Output arriving while the tool is still running.
   *
   * Kept apart from `output`, which is the finished result. These are
   * the last few lines of a build, shown live and replaced by the
   * real thing when it lands.
   */
  live?: string[];
  /** The first line of the result, or the error. */
  meta?: string;
  /**
   * What is inside, in the tool's own units.
   *
   * `12 matches`, `3 problems`, `4 files`. The row used to count the
   * lines it had been handed and say `18 lines`, which is a fact
   * about the box rather than about the work — and the question
   * somebody has before opening a row is how much work is in it.
   *
   * From `detail`, so only the tools that report a count have one.
   */
  scale?: string;
  /**
   * Round trips a sub-agent has made inside this call.
   *
   * Only `task` has these: it is a whole conversation behind one row,
   * and without them a minute-long call looked identical to a hung
   * one.
   */
  rounds?: number;
  /**
   * Tokens a sub-agent has written so far, while it is writing them.
   *
   * Apart from `tokens`, which is what the *result* costs the
   * conversation from here on. These two answer different questions
   * and one of them stops being true the moment the call returns.
   */
  wrote?: number;
  /**
   * What this result put into the conversation, in tokens.
   *
   * The backend has always worked this out — it is what the cap on
   * tool output is enforced against — and then dropped it on the
   * floor. It is the single most useful number for finding why a
   * session is expensive, because a tool result is paid for again on
   * every turn that follows it for the rest of the conversation.
   */
  tokens?: number;
  added?: number;
  removed?: number;
  diff?: DiffLine[];
  /**
   * The result drawn as what it is, where the tool said what it is.
   *
   * Takes precedence over `output`, which stays as the fallback for
   * every tool that has not been given a view and for a backend older
   * than this field.
   */
  view?: ToolView;
  output?: string[];
  /** Still going: the row is drawn with a spinner rather than a glyph. */
  running?: boolean;
  /**
   * Asked about, and not yet answered.
   *
   * Distinct from `running`, which it is the opposite of: nothing is
   * happening, and a spinner here would be the window claiming work
   * it has not been allowed to start. The row names the call and
   * waits; the card under it asks.
   *
   * The row used to be deleted for the duration instead — see the
   * reducer's `needsApproval` — which was the right call while the
   * card was pinned somewhere else and had to carry the command
   * itself.
   */
  waiting?: boolean;
  /**
   * When it started, so a row can say how long it has been going.
   *
   * On the row rather than on the turn, because the turn's clock
   * answers a different question. Four tool calls into a long task,
   * "the turn has been running two minutes" says nothing about
   * whether *this* one is stuck.
   */
  startedAt?: number;
  failed?: boolean;
  /** Declined by the mode or by the user. Not a failure, and not red. */
  refused?: boolean;
}

/* ─── The plan ────────────────────────────────────────────────────────────── */

/**
 * The three answers to a plan, spelled as `agent/tools/plan.rs` spells
 * them.
 *
 * The strings go back to the tool, which compares them against the
 * labels it offered — it is the only way the backend can know what the
 * answer *meant*. They are here so the window can map the same strings
 * to the mode each one leaves behind, and a change on one side without
 * the other makes an approved plan read as a refused one.
 */
export const PLAN_GO_AHEAD = "Go ahead with this plan";
export const PLAN_GO_AHEAD_NO_ASKING = "Go ahead, and don't ask about edits";
export const PLAN_NOT_YET = "No — I'll say what to change";

/** Which mode an answer to a plan leaves the session in, if it changes it. */
export function modeAfterPlan(answer: string): PermissionMode | null {
  if (answer === PLAN_GO_AHEAD) return "ask";
  if (answer === PLAN_GO_AHEAD_NO_ASKING) return "acceptEdits";
  return null;
}

/**
 * What a step is doing, as the model says it — and one the window says.
 *
 * `pending`, `running` and `done` are the tool's own three, and the only
 * three it can send: `itemsOf` drops anything else, so they are the only
 * ones that ever arrive from the backend.
 *
 * `paused` is the window's, and it exists because the other three cannot
 * say what is true after somebody presses Escape. A step marked
 * `running` means work is in flight; once the turn is stopped no work is
 * in flight, and nothing was ever going to come back and say so. The row
 * would have gone on claiming it for the rest of the session.
 *
 * It is not a claim about the step, which may be half done or barely
 * begun — only about the turn, which stopped. The model never sees it,
 * and the next `todo_write` replaces the whole list anyway.
 */
export type TodoStatus = "pending" | "running" | "done" | "paused";

export interface TodoItem {
  text: string;
  status: TodoStatus;
}

/**
 * Reads a `todo_write` result back out of its own text.
 *
 * For a resumed conversation. The structured half of a tool's answer is
 * not stored — it never entered the conversation — but this tool writes
 * its list into the result the model reads, so the list can be recovered
 * from the one copy that *is* kept. The glyphs are the ones
 * `tools/todo.rs` writes.
 */
export function todosFromText(text: string): TodoItem[] {
  const items: TodoItem[] = [];
  for (const line of text.split("\n")) {
    const trimmed = line.trim();
    const status: TodoStatus | null = trimmed.startsWith("✓")
      ? "done"
      : trimmed.startsWith("▸")
        ? "running"
        : trimmed.startsWith("○")
          ? "pending"
          : null;
    if (!status) continue;
    const body = trimmed.slice(1).trim();
    if (body) items.push({ text: body, status });
  }
  return items;
}

/** The chip on an unfinished plan, which is an ordinary message. */
export const PLAN_CARRY_ON = "Carry on with the plan.";

/** The plan, as the pinned strip draws it. */
export interface PlanStrip {
  /**
   * Which plan this is — the block's own id.
   *
   * Carried so a surface can remember that *this* plan was unpinned
   * and not merely that some plan once was. `todo_write` lands a new
   * block every time it is called, so a new or updated plan has a new
   * id and comes back on its own; a finished one that has been put
   * away stays away, because a finished plan gets no further writes.
   */
  id: number;
  items: TodoItem[];
  done: number;
  total: number;
  /**
   * The step being worked on, or the next one waiting.
   *
   * What the strip says when it is shut, because `Plan 3 of 5` on its
   * own is a progress bar and `wiring the stash list` is an answer to
   * "what is it doing". Empty when the plan is finished.
   */
  current: string;
  /**
   * How stale the list is, in words, or empty while it is fresh.
   *
   * The window cannot know that a step was finished — only the model
   * can say so, and the whole trouble is that it sometimes does not.
   * It can say how much has happened since it last heard, which turns
   * silent staleness into something readable.
   */
  freshness: string;
}

/** Below this, nobody is wondering whether the list is current. */
const STALE_AFTER = 3;

/**
 * The strip's view of the plan, or null when there is no plan.
 *
 * A function rather than a component's own reckoning so both surfaces
 * say the same thing — the window has room for the count and the panel
 * does not, but which step is current must not be worked out twice.
 */
export function planStrip(blocks: Block[], age = 0): PlanStrip | null {
  const plan = blocks.find((block) => block.kind === "todos");
  if (!plan || plan.kind !== "todos" || plan.items.length === 0) return null;

  const done = plan.items.filter((item) => item.status === "done").length;
  /*
    The running step, or failing that the first one not done. A plan
    the model has not marked anything `running` in still has a next
    step, and that is the one worth naming.
  */
  const current =
    plan.items.find((item) => item.status === "running") ??
    plan.items.find((item) => item.status !== "done");

  return {
    id: plan.id,
    items: plan.items,
    done,
    total: plan.items.length,
    current: current?.text ?? "",
    freshness: age > STALE_AFTER ? `updated ${age} steps ago` : "",
  };
}

/**
 * The plan's open steps, from the transcript.
 *
 * There is at most one plan block, so this is the plan — the same thing
 * the model is reading, drawn.
 */
export function openSteps(blocks: Block[]): string[] {
  const plan = blocks.find((block) => block.kind === "todos");
  if (!plan || plan.kind !== "todos") return [];
  return plan.items.filter((item) => item.status !== "done").map((item) => item.text);
}

/** How many steps a reminder names before it stops being one line. */
const NAMED = 3;

/**
 * A message, with one line saying what the plan still has open.
 *
 * The cheap half of the to-do fix, and the half that actually keeps the
 * model honest. The expensive version is an extra model call at the end
 * of every turn to tidy the list; this is a dozen tokens on a message
 * that was being sent anyway, and it puts the open steps back in front
 * of a model whose context is by then forty thousand tokens of file
 * contents since it last saw them.
 *
 * It rides on the message rather than in the system prompt for the
 * reason the prompt itself gives: the prefix is frozen, and a line that
 * changed every turn would rewrite the cache every turn.
 *
 * Nothing is added when there is no plan, or when it is finished —
 * which is the common case, and which is why this is safe to do on
 * every message.
 */
export function withOpenPlan(prompt: string, blocks: Block[]): string {
  const open = openSteps(blocks);
  if (open.length === 0) return prompt;
  const named = open.slice(0, NAMED).join(", ");
  const rest = open.length > NAMED ? `, and ${open.length - NAMED} more` : "";
  return `${prompt}\n\n(the plan still has ${open.length} open: ${named}${rest})`;
}

/**
 * The person saying the plan is finished when the model did not say so.
 *
 * One of the two answers to a turn that stopped with steps open. The
 * other is "carry on", which is a message and costs a turn; this one
 * costs nothing, because it corrects what the window is showing rather
 * than asking for anything.
 *
 * It does not tell the model, and does not need to: the list the model
 * reads is the one it wrote, and the next `todo_write` replaces it
 * wholesale. The worst this can do is leave the model briefly believing
 * in a step the person has crossed off — better than a round trip
 * nobody asked for.
 *
 * A function rather than a line inside the hook so that what it means
 * to close a plan is written once and can be tested without a surface.
 */
export function closedPlan(blocks: Block[]): Block[] {
  return blocks.map((block) =>
    block.kind === "todos"
      ? {
          ...block,
          openAtEnd: undefined,
          items: block.items.map((item) => ({ ...item, status: "done" as const })),
        }
      : block
  );
}

export type NoticeTone = "stop" | "warn" | "info" | "error";

export interface NoticeAction {
  label: string;
  primary?: boolean;
}

export interface Notice {
  tone: NoticeTone;
  title: string;
  body: string;
  actions?: NoticeAction[];
}

/**
 * What saying yes to an option actually does, beyond this one call.
 *
 * - `once` — allow it, remember nothing. The default.
 * - `remember` — allow it, and stop asking about this command or tool,
 *   which is what `LivePrompt.rememberKey` names.
 * - `acceptEdits` — allow it, and turn the session's mode to
 *   accept-edits. Not a memory: a mode.
 */
export type OptionEffect = "once" | "remember" | "acceptEdits";

export interface PromptOption {
  label: string;
  /** The quiet half of the line. */
  hint?: string;
  /** A chord that picks this option without arrowing to it. */
  chord?: string;
  /**
   * What this option means, declared rather than inferred.
   *
   * `answerOf` used to work it out by running `/allow all edits/i`
   * over the label and by assuming option 1 was always the one that
   * remembered. Both were true and both were one copy-edit from
   * silently not being: rewording a button is the kind of change
   * nobody tests, and the failure is quiet — a mode that does not
   * change, or a permission remembered that should not have been.
   *
   * Absent on the options of a *question*, which are answers rather
   * than permissions and never reach `answerOf`.
   */
  effect?: OptionEffect;
}

/**
 * A question the run has stopped on.
 *
 * Two things, not one: **what is about to happen** and **what you want to
 * do about it**. They were a single card and should not have been — the
 * proposal is the same object the transcript will show once it has run,
 * and a decision is a short list with a keyboard line under it. Welding
 * them together made the diff part of the dialog, which is why a
 * four-line edit produced a dialog nobody could take in at a glance.
 *
 * So `title`, `command` and `diff` describe the proposal, and `question`
 * is the sentence above the options. They are rendered as separate cards.
 */
export interface Prompt {
  variant: "edit" | "bash" | "question" | "plan";
  /**
   * The registry name of the call being approved, where there is one.
   *
   * Only so the card can wear that tool's icon — the same one the row
   * will wear once it has run, so what you approved and what happened
   * are visibly the same object. Absent on a question or a plan,
   * which are not about a tool.
   */
  tool?: string;
  /** For `plan`: the steps being proposed, drawn above the decision. */
  steps?: string[];
  /** The proposal's heading: `Edit Dockerfile`, `Bash command`. */
  title: string;
  /** The decision, as a sentence: `Make this edit to Dockerfile?` */
  question: string;
  subtitle?: string;
  /** For `bash`: the command, shown as a shell line. */
  command?: string;
  /** For `bash`: what it will touch, in one muted line. */
  facts?: string;
  diff?: DiffLine[];
  /**
   * For an edit: the file, so the diff can be coloured.
   *
   * Only the extension is read, and only to pick a grammar. Carried
   * separately from `title` — which is `Edit src/a.rs` and reads as a
   * heading — because parsing a path back out of a sentence is the
   * kind of thing that works until a file is called `Edit`.
   */
  path?: string;
  options: PromptOption[];
  footer: string;
  /** Which option means no, so Escape can pick it. */
  denyIndex: number;
  /**
   * Named reasons to look twice, from `figycode-risk.ts`.
   *
   * Empty or absent on an ordinary call, which is nearly all of them.
   * A card with any of these draws a red edge, and `defaultOption`
   * moves the selection off `Yes`.
   */
  flags?: string[];
  /**
   * Which option the card starts on.
   *
   * Almost always `0`, which is `Yes` — the card is answered forty
   * times a session and the agreeable answer is the common one. On a
   * flagged call it is `denyIndex` instead: the one place in this
   * window where a keystroke made without reading should not be
   * consent.
   *
   * Declared on the prompt rather than worked out at the keyboard, for
   * the reason `effect` is: a rule that lives in a component is a rule
   * the other surface does not have.
   */
  defaultOption?: number;
}

/** Everything that can appear in the scroll. */
export type Block =
  /**
   * A turn, which is both the request and everything it caused.
   *
   * This was a `user` block — the message, and nothing that knew the
   * message was the start of anything. After forty rows there was no
   * way to answer "what is it working on", because the only thing that
   * said so had scrolled off the top half an hour ago.
   *
   * So the request *is* the header. One block rather than a marker
   * beside the message: the message already starts the turn and is
   * already drawn at the top of it, and two blocks would mean the text
   * living in one and being drawn by the other.
   *
   * `text` is empty for a turn nobody typed — a background job
   * finishing asks the agent to report, and drawing that as something
   * somebody said would put words in their mouth.
   */
  | {
      id: number;
      kind: "turn";
      text: string;
      /** Pictures sent with it, for the transcript's own record. */
      images?: { url: string; name: string }[];
      /** When the request went, so the header can count up. */
      startedAt: number;
      /** When it stopped, once it has. Absent while it runs. */
      endedAt?: number;
      /**
       * What the turn has cost so far.
       *
       * Summed rather than taken: `TurnEvent::Turn` fires once per
       * model round trip, not once per turn — `record` is called from
       * three places inside the step loop — so a turn with twelve tool
       * steps sends a dozen of them. The session total was already
       * accumulating them; this accumulates the turn's share.
       */
      costUsd: number;
      /** Tool calls in this turn, which is what "12 steps" counts. */
      steps: number;
      /**
       * The files this turn changed, each once.
       *
       * Distinct paths, so a file edited three times is one file —
       * `3 files changed` is a claim about the working tree, not about
       * how many times a tool ran.
       */
      files: string[];
      /**
       * Whether the turn ended, and tidily.
       *
       * Only `stop` draws the quiet end line. `budget` and
       * `step_limit` keep the notice they already get, which says more
       * than a line could.
       */
      ended?: "stop" | "other";
    }
  | { id: number; kind: "assistant"; text: string }
  | { id: number; kind: "tool"; callId: string; tool: ToolRow }
  | { id: number; kind: "notice"; notice: Notice }
  /**
   * What a compaction left in place of the part it replaced.
   *
   * A block of its own rather than a notice, because a notice is a
   * sentence and this is a document: the summary is what the model
   * will be reading for the rest of the session, and it is the only
   * evidence of whether anything was lost. "18 messages were
   * summarised" is a claim nobody can check. The summary is the thing
   * that can be.
   *
   * Shut by default, like a thought and a tool run: the headline —
   * what was freed, what is left — is the part worth seeing every
   * time, and the notes underneath are what somebody opens when they
   * want to know whether the decision they made an hour ago survived.
   */
  | {
      id: number;
      kind: "summary";
      text: string;
      /**
       * Tokens the window got back, and what was left — both absent
       * for a conversation resumed from disk.
       *
       * The history keeps the summary and not the arithmetic around
       * it, and an invented figure on a row somebody is reading to
       * decide whether to compact again would be worse than no figure.
       */
      reclaimed?: number;
      messages?: number;
    }
  /**
   * The plan, of which there is at most one.
   *
   * A new `todo_write` moves it to the end rather than adding a second:
   * the list is a thing with a current state, not an event that happened,
   * and ten copies of it down the scroll would bury the work between them.
   */
  | {
      id: number;
      kind: "todos";
      items: TodoItem[];
      /**
       * How many steps were still open when the turn ended, if a turn
       * has ended since the list was written.
       *
       * The to-do bug, said in the one place that can say it honestly.
       * The window cannot know that the model finished a step — only
       * the model can say that, and the whole trouble is that it
       * sometimes does not. What the window *can* know is that the
       * work stopped with the list unfinished, and that is what this
       * is: a fact about the turn, not a guess about the work.
       *
       * Cleared the moment the list is written again.
       */
      openAtEnd?: number;
    };

/* ─── Reading JSON that is not finished ───────────────────────────────────── */

/**
 * The value of a string field out of JSON that is still arriving.
 *
 * `{"path":"a.tsx","content":"export default function` is not JSON
 * and will not be for another thirty seconds, which is exactly how
 * long somebody watches a file being written with nothing on screen.
 * `JSON.parse` cannot help; this can.
 *
 * It scans from `"<key>":"` to the closing quote, honouring escapes
 * so a `\"` inside the string does not end it, and returns
 * everything so far when the string has not closed yet. Escapes are
 * unescaped as it goes, so `\n` is a newline rather than two
 * characters — which is the whole point, since what this feeds is a
 * code box.
 *
 * `null` when the key has not arrived. Deliberately not `""`: "no
 * content yet" and "content is empty" are different, and only one
 * of them should blank a box that already has lines in it.
 */
export function partialString(json: string, key: string): string | null {
  const opener = `"${key}":`;
  let at = json.indexOf(opener);
  if (at < 0) return null;
  at += opener.length;
  while (at < json.length && /\s/.test(json[at])) at += 1;
  if (json[at] !== '"') return null;
  at += 1;

  let out = "";
  while (at < json.length) {
    const ch = json[at];
    if (ch === '"') return out;
    if (ch !== "\\") {
      out += ch;
      at += 1;
      continue;
    }
    // An escape, which may itself be half-arrived.
    const next = json[at + 1];
    if (next === undefined) return out;
    const simple: Record<string, string> = {
      n: "\n",
      t: "\t",
      r: "\r",
      b: "\b",
      f: "\f",
      '"': '"',
      "\\": "\\",
      "/": "/",
    };
    if (next === "u") {
      const hex = json.slice(at + 2, at + 6);
      if (hex.length < 4) return out;
      out += String.fromCharCode(parseInt(hex, 16));
      at += 6;
      continue;
    }
    out += simple[next] ?? next;
    at += 2;
  }
  return out;
}

/* ─── Typing a number ─────────────────────────────────────────────────────── */

/**
 * Bengali digits to Latin ones: `০.৬` becomes `0.6`.
 *
 * The number row of a Bangla InScript layout produces these, and
 * `Number("০.৬")` is `NaN` — so without this, typing a price with the
 * keyboard you are already using silently sets it to nothing.
 */
export function toLatinDigits(text: string): string {
  return text.replace(/[\u09E6-\u09EF]/g, (d) => String(d.charCodeAt(0) - 0x09e6));
}

/** What may be in the box while a number is still being typed. */
const PARTIAL_NUMBER = /^[0-9]*[.,]?[0-9]*$/;

/**
 * One keystroke in a number field: what the box should now show, and
 * what that means as a number.
 *
 * `null` means the keystroke is refused and nothing changes.
 *
 * It exists as a function because the obvious version is wrong in a way
 * that is invisible until somebody tries to type a real price. A field
 * whose value is `Number(text)` turns `0.` into `0` on the keystroke
 * after the zero, re-renders as `"0"`, and eats the decimal point —
 * making `0.10`, and every other fractional price, impossible to enter.
 *
 * So the text and the number are two different things, and the text is
 * what the box shows. Half-way through `0.10` the value really is zero
 * for one keystroke — that part was never wrong — but the box goes on
 * saying `0.` and the next digit lands where it should.
 *
 * An empty box, and a lone separator, are "no number" rather than zero:
 * a context window of 0 and one nobody has set are different things.
 * A letter is refused rather than silently becoming zero, which is how
 * `Number("3x") || 0` used to turn a typo into a price of nothing.
 */
export function typedNumber(raw: string): { text: string; value: number | undefined } | null {
  const text = toLatinDigits(raw.trim());
  if (!PARTIAL_NUMBER.test(text)) return null;
  const parsed = text.replace(",", ".");
  return {
    text,
    value: parsed === "" || parsed === "." ? undefined : Number(parsed),
  };
}

/* ─── Small arithmetic the footer and the spinner need ────────────────────── */

/**
 * Which tools change a named file, and so are counted in a turn's
 * `3 files changed`.
 *
 * Narrower than the `write` class on purpose, in both directions it
 * could be wrong. `git_commit` is a write and writes a great deal, but
 * what it writes is not a path anybody can open — counting it would put
 * a commit subject in a list of files. `bash` can write anything and
 * says nothing about what, so a turn that edits through a shell
 * under-counts rather than invents a path it never saw.
 */
const TOUCHES_FILE: ReadonlySet<string> = new Set(["edit", "write", "move", "delete"]);

/**
 * The file a call changed, or `null` when it changed no one named file.
 *
 * Takes the registry name — `edit` — rather than the written one, which
 * is `Edit` today and is allowed to stop being.
 */
export function changedFile(tool: string, target?: string): string | null {
  if (!TOUCHES_FILE.has(tool)) return null;
  const path = (target ?? "").trim();
  return path === "" ? null : path;
}

/** `14s`, then `2m 41s`. Seconds all the way down would read as a stopwatch. */
export function formatElapsed(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000));
  if (total < 60) return `${total}s`;
  return `${Math.floor(total / 60)}m ${String(total % 60).padStart(2, "0")}s`;
}

/**
 * What a diff weighs, in the row's one phrase.
 *
 * `7 changed` is right for an edit and wrong for `write`, whose diff
 * is a whole new file: nothing was changed, seven lines were added,
 * and a row saying "changed" about a file that did not exist a moment
 * ago is the kind of small lie that costs trust in the rows that
 * matter.
 *
 * So a diff that is all additions says so, one that is all removals
 * says so, and a real mix keeps the count it always had.
 */
export function diffSize(diff: DiffLine[]): string {
  const added = diff.filter((line) => line.sign === "+").length;
  const removed = diff.filter((line) => line.sign === "-").length;
  if (added > 0 && removed === 0) return `+${added}`;
  if (removed > 0 && added === 0) return `-${removed}`;
  return `${added + removed} changed`;
}

/*
  `SMALL_LINES` was here: six, the size at which a caret was reckoned
  to cost more than it saved. It was the threshold `shouldOpen` used
  to let small results open themselves, and it went with them — the
  row's own line is the summary now, and what is in the box is one
  click away whatever its size.
*/

/**
 * Whether a row opens itself, before anybody has touched it.
 *
 * It used to be `!!tool.diff`: a diff opened and everything else was
 * shut. Which left two cases wrong in opposite directions.
 *
 * **A failure stayed shut.** The output of a failed call *is* the
 * explanation — the compiler's error, the command's stderr — and it
 * is the row people look at longest. Shut, a red row said only that
 * something had gone wrong, and the reason was one click away in the
 * one state where nobody should have to look for it.
 *
 * **A one-line result stayed shut.** `ls` of a folder with two files
 * in it, a definition that found one place, a grep with a single hit:
 * a caret over one line is a tax, paid per row, for nothing.
 *
 * Everything else stays shut, which is still almost everything: the
 * point of the transcript is the shape of the work, and a
 * four-hundred-line file open by default is the scroll this window
 * was built to stop.
 *
 * Not the initial state: the *current* one, recomputed every render.
 * A row that nobody has touched follows this as the call goes
 * through — open while it runs, shut when it lands — and the moment
 * anybody clicks, `toggled` in `ToolCall` wins and this stops being
 * consulted for that row.
 */
export function shouldOpen(tool: ToolRow): boolean {
  /*
    Open while it runs, and shut when it is done.

    The opposite of what this said, and the old reason was sound as
    far as it went: a row that opens when the result lands moves the
    page under the reader. The trouble is that the thing worth
    watching is the running call — the build's output arriving, the
    file being written line by line — and it was the one thing
    hidden. Shut, a thirty-second command was a spinner.

    So it opens at the start, which moves nothing because the body is
    empty and grows, and closes at the end, which is the row saying
    "done, and here is the shape of it" rather than leaving forty
    lines of build log in the middle of the transcript.
  */
  if (tool.running) return true;
  /*
    An edit stays open after it lands, which is the one exception.

    What changed is the answer to the question the edit was asked,
    and it is the thing somebody scrolls back for. `tool.diff` is
    also how a new file arrives — every line an addition — so this
    covers `write` as well as `edit`.
  */
  if (tool.diff) return true;
  if (tool.failed) return true;
  // A refusal is a sentence on the row already — plan mode declining
  // an edit — and its body is the same sentence again.
  if (tool.refused) return false;

  /*
    Everything else lands shut.

    This used to be a case per view kind, each asking whether the
    result was small enough that a caret cost more than it saved —
    one match, one problem, a tree of six, a command that printed two
    lines. The reasoning was right about each in isolation and wrong
    about the screen: a turn of twelve calls came back as four rows
    and eight open boxes, and the shape of the work, which is what
    the transcript is for, was somewhere inside them.

    A finished call that did what it was asked needs one line. The
    two that do not are above — an edit, because what changed is the
    answer, and a failure, because the error is.
  */
  return false;
}

/**
 * The number on the right of a row, or nothing when it would be the
 * third copy of a number already on it.
 *
 * A screenshot of one `edit` row read:
 *
 * > `dummy-data.md — 1 replacement at line 1, +12…  · U…  +12  -12  14 changed`
 *
 * Three counts, two of which disagree — `+12 -12` comes from the
 * tool's own `detail` and `14 changed` from counting the rendered
 * diff rows — and a headline and a reason both cut to make room for
 * them. A `read` row was quieter and no better: `dummy-data.md — 12
 * lin…` on the left and `12 lines` on the right.
 *
 * So: if the row is already showing `+n −m`, the scale has nothing to
 * add. If the headline already ends with the scale, neither does it.
 * What is left is the case the scale was for — a count the headline
 * does not carry, like `12 matches` beside `` `x` — 12 matches in 3
 * files ``… which it also does carry, and so also goes.
 */
export function rowScale(tool: {
  meta?: string;
  added?: number;
  removed?: number;
  diff?: DiffLine[];
  scale?: string;
  output?: string[];
}): string {
  // `+12 -12` is the better form of the same fact: it says which way.
  if (tool.added !== undefined || tool.removed !== undefined) return "";

  const scale = tool.diff
    ? diffSize(tool.diff)
    : tool.scale
      ? tool.scale
      : tool.output
        ? `${tool.output.length} lines`
        : "";
  /*
    The headline used to veto this, and no longer can.

    `if (tool.meta && tool.meta.includes(scale)) return ""` was right
    while the headline was on the row a few characters to the left:
    `dummy-data.md — 12 lines` and then `12 lines` again is one fact
    twice. The headline is inside the body now, behind the caret this
    number is the label for — so the veto was a count suppressed
    because of something you cannot see until you have pressed the
    thing the count was meant to help you decide about.
  */
  return scale;
}

/**
 * Where a token count stops being counted and starts being scaled.
 *
 * Smallest first, because the rule is "the first one that still fits in
 * three digits". `k` is lower case and the other two are not: that is the
 * convention wherever else these numbers are written, and a lone `m` reads
 * as milli.
 */
const TOKEN_TIERS: readonly (readonly [number, string])[] = [
  [1e3, "k"],
  [1e6, "M"],
  [1e9, "B"],
];

/** `940`, `2.1k`, `31k`, `2.4M`, `4.0B`. One decimal only where it says something. */
export function formatTokens(n: number): string {
  if (n < 1000) return String(Math.round(n));
  // Chosen on what the tier would print rather than on `n >= at`: a
  // hundred-million-token window used to come out as `100000k`, which is a
  // number nobody takes in at a glance. 999,999 is `1.0M` for the same
  // reason — the thousands have run out of room.
  const [at, suffix] = TOKEN_TIERS.find(([at]) => Math.round(n / at) < 1000) ?? [1e9, "B"];
  const scaled = n / at;
  return scaled < 10 ? `${scaled.toFixed(1)}${suffix}` : `${Math.round(scaled)}${suffix}`;
}

/**
 * `$0.0042`, `$1.37`. Four decimals under a cent, because the interesting
 * number early in a session is tenths of a cent and `$0.00` says nothing.
 */
export function formatCost(usd: number): string {
  if (usd === 0) return "$0";
  return usd < 0.01 ? `$${usd.toFixed(4)}` : `$${usd.toFixed(2)}`;
}

/* ─── Turns ───────────────────────────────────────────────────────────────── */

/** One turn and everything that happened inside it. */
export interface TurnGroup {
  /** The header, or `null` for whatever sits above the first one. */
  head: Extract<Block, { kind: "turn" }> | null;
  /** The blocks under it, in order, the header itself excluded. */
  body: Block[];
}

/**
 * The transcript, cut into turns.
 *
 * A turn is its header and everything after it up to the next header —
 * there is no end marker to look for, because a turn ends exactly where
 * the next one starts. Collapsing a turn hides its `body` and keeps its
 * `head`, which is the whole reason the grouping exists.
 *
 * The first group can have no header at all. A resumed conversation that
 * opens with an assistant message, and a transcript whose first blocks
 * are notices about the model or the project, both put rows on screen
 * before anybody has said anything. Those belong to no turn and are
 * returned in a group with `head: null` rather than silently attached to
 * the first turn, which would collapse them out of sight along with it.
 */
export function groupTurns(blocks: Block[]): TurnGroup[] {
  const groups: TurnGroup[] = [];
  for (const block of blocks) {
    if (block.kind === "turn") {
      groups.push({ head: block, body: [] });
      continue;
    }
    const last = groups[groups.length - 1];
    if (last) last.body.push(block);
    else groups.push({ head: null, body: [block] });
  }
  return groups;
}

/**
 * What the quiet line at the end of a finished turn says, or `null` when
 * there is nothing to say.
 *
 * Only for a turn that ended the way turns are supposed to: the model
 * stopped because it had finished. A run cut off by the budget or the
 * step limit already has a notice saying so, and `done` underneath it
 * would be the window contradicting itself a line later.
 *
 * `startedAt: 0` means the timing was never stored — a resumed turn —
 * so the clock is left out rather than reported as `0s`.
 */
export function turnEnd(turn: Extract<Block, { kind: "turn" }>): string | null {
  if (turn.ended !== "stop") return null;
  const parts: string[] = ["done"];
  if (turn.startedAt > 0 && turn.endedAt !== undefined) {
    parts.push(formatElapsed(Math.max(0, turn.endedAt - turn.startedAt)));
  }
  if (turn.files.length > 0) {
    parts.push(`${turn.files.length} file${turn.files.length === 1 ? "" : "s"} changed`);
  }
  return parts.join(" · ");
}

/**
 * The one-line summary a collapsed turn shows in place of its work.
 *
 * Steps and files, in the order somebody asks about them: how much it
 * did, then what it touched. A turn still running has no file count
 * worth printing — it is a number that would keep changing — so it says
 * what it is doing instead.
 */
export function turnSummary(turn: Extract<Block, { kind: "turn" }>, running: boolean): string {
  if (running) return turn.steps === 1 ? "1 step" : `${turn.steps} steps`;
  const parts: string[] = [turn.steps === 1 ? "1 step" : `${turn.steps} steps`];
  if (turn.files.length > 0) {
    parts.push(`${turn.files.length} file${turn.files.length === 1 ? "" : "s"}`);
  }
  if (turn.costUsd > 0) parts.push(formatCost(turn.costUsd));
  return parts.join(" · ");
}
