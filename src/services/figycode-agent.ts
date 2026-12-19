/**
 * The agent, as the window sees it.
 *
 * Everything here is a wrapper over `src-tauri/src/agent/`. The loop, the
 * tools and the ledger are Rust; this file is the four commands that reach
 * them and the shape of the events that come back. There is no turn loop on
 * this side and there must never be one — `docs/CODE-AGENT.md` says it in
 * bold, and the reason is that two implementations of "what happens after a
 * tool call" diverge within a month.
 *
 * The event names are matched as strings. There is a test in
 * `agent/session.rs` that pins them, because a serde default producing
 * `cost_usd` where this expects `costUsd` would leave the status bar reading
 * `undefined` with nothing in either build to say why.
 */

import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";

/**
 * Where a conversation is drawn: the big window, or the editor's column.
 *
 * Still the thing `agent/ledger.rs` files its rows under, which is how
 * we find out whether the panel is paying for itself, and still what
 * decides which tools are offered and which list `/resume` shows.
 */
export type Surface = "window" | "panel";

/**
 * Which conversation a call is about.
 *
 * The surface was the whole answer while there was one window
 * conversation and one panel conversation. The window keeps several
 * projects open now, each with its own session, its own root and its own
 * turn in flight, so the address carries a slot as well — a number the
 * window mints when it opens a project and holds while it is open.
 *
 * A bare surface is a lane with no slot, which is what the panel is and
 * what every caller was before this existed. `agent/lane.rs` reads these.
 */
export type Lane = Surface | `window/${number}`;

/** The slot's own surface, for the few things that are still about the kind
 *  of place rather than about the conversation. */
export function laneSurface(lane: Lane): Surface {
  return lane.startsWith("panel") ? "panel" : "window";
}

/** What a tool does to the world, which is what a permission prompt is about. */
export type ToolClass = "read" | "write" | "exec" | "net";

export interface ToolInfo {
  name: string;
  description: string;
  class: ToolClass;
  /** The OpenAI-compatible definition, exactly as it goes to the provider. */
  schema: unknown;
}

/**
 * What a stretch of work has come to, while it is still coming to it.
 *
 * `cached` is `null` until something reports one, and stays `null` for
 * a whole message if nothing ever does: a message half of whose steps
 * reported a cache count did not cache half as well.
 */
export interface Spend {
  input: number;
  cached: number | null;
  output: number;
  costUsd: number;
}

/**
 * One thing that happened during a turn.
 *
 * A discriminated union on `kind`, mirroring `TurnEvent` in
 * `agent/session.rs`. Adding a variant there without adding it here is a
 * compile error at every `switch`, which is the point of writing it this
 * way rather than as a bag of optional fields.
 */
export type TurnEvent =
  | { kind: "text"; text: string }
  | {
      kind: "toolStarted";
      id: string;
      name: string;
      /**
       * What the tool does to the world, from its own `ToolSpec`.
       *
       * Sent so the row is drawn right the moment it appears. The
       * window kept a name-to-shape table of its own and defaulted
       * anything it did not recognise to "this changed something",
       * which was wrong for twelve of twenty-six tools.
       *
       * Absent for a tool the registry does not have — a model
       * inventing one — and for a backend older than this field.
       */
      class?: ToolClass | null;
    }
  | {
      kind: "toolFinished";
      id: string;
      name: string;
      /**
       * The result's first line, which is the row's summary.
       *
       * Sent rather than worked out here. The window used to take line
       * 1 of `text` for the row and start the body at line 2, which is
       * right only while every tool opens with a summary — five did
       * not, and their first line was content the row quoted and the
       * body then skipped. `ToolOutput` in `agent/tools/mod.rs` has
       * the argument.
       *
       * Optional, because a conversation stored before this existed
       * has only `text`. See `resumeSession`.
       */
      headline?: string;
      /** The whole result, headline included: what the model was handed. */
      text: string;
      detail: unknown | null;
      /** What this result costs on every remaining turn of the session. */
      tokens: number;
    }
  /**
   * The arguments are in and the tool is about to run.
   *
   * `toolStarted` comes off the stream the moment the model names a
   * tool, before it has said what to do with it — so the row appears
   * with a verb and nothing else, and this is what fills it in.
   */
  | {
      kind: "toolRunning";
      id: string;
      name: string;
      target: string;
      why: string;
      /**
       * The grant that let this run without asking, if one did.
       *
       * A call nobody was ever asked about and a call allowed by
       * something said twenty minutes ago looked identical, which is
       * the wrong way round: the second is the one worth knowing
       * about. Absent whenever the call would have been allowed
       * anyway, so the badge stays rare enough to be worth noticing.
       */
      allowedBy?: string;
    }
  /**
   * A piece of a tool call's arguments, while the model writes them.
   *
   * For the case where the tool is instant and the *call* is not:
   * `write` with two hundred lines takes half a minute to say and a
   * moment to do, so the window used to show a spinner through the
   * whole of the interesting part.
   */
  | { kind: "toolArguments"; id: string; delta: string }
  /**
   * A line from a tool that is still running.
   *
   * Only `bash` sends these. None of it reaches the model, which
   * gets the whole output once, at the end — this is for the person
   * watching a two-minute build.
   */
  | { kind: "toolProgress"; id: string; line: string }
  /**
   * What a sub-agent has spent so far, as the call it is running in.
   *
   * Running totals, never increments — see `TurnEvent::Delegated`.
   * Only the numbers cross the firewall: a sub-agent's reading must
   * not reach the parent's context and its tool calls must not be
   * drawn as the parent's own work, but what it spends is the
   * parent's money and counts against the parent's ceiling.
   */
  | { kind: "delegated"; id: string; steps: number; output: number; costUsd: number }
  | { kind: "toolFailed"; id: string; name: string; error: string }
  | { kind: "toolRefused"; id: string; name: string; reason: string }
  | {
      kind: "needsApproval";
      id: string;
      name: string;
      arguments: Record<string, unknown>;
      /** What the row says while the card waits. See `subject_of`. */
      target: string;
    }
  /** A question of the model's own, from `ask_user`. */
  | {
      kind: "askingUser";
      id: string;
      question: string;
      options: string[];
      /** A plan's steps, when that is what is being asked about. */
      steps: string[];
    }
  | {
      kind: "turn";
      input: number;
      /**
       * `null` where the endpoint reported a cache in words the parser
       * does not read — which is drawn as `—`, never as `0`.
       */
      cached: number | null;
      output: number;
      costUsd: number;
      /**
       * Everything this **message** has cost so far.
       *
       * Sent whole rather than summed here. The event fires once per
       * round trip, so a message with twelve tool steps sends a dozen,
       * and a window that adds them up is a window that is wrong for
       * the rest of the session if it ever misses one.
       */
      message: Spend;
      /** The session's spend, asides included. */
      spent: number;
      hitRate: number | null;
      /**
       * Whether these numbers were measured or worked out.
       *
       * The endpoint sent no usage block, so the tokens were charged and
       * nobody counted them. Showing the figure is fine; showing it as a
       * reading is not.
       */
      estimated: boolean;
      /** How full the window is, when its size is configured. */
      contextPercent: number | null;
    }
  | { kind: "compacting" }
  | {
      kind: "compacted";
      messages: number;
      /**
       * What the model wrote, as it went into the history.
       *
       * The transcript shows it rather than only saying that a
       * summary happened: it is what the model will be reading for
       * the rest of the session, and the only evidence of whether
       * anything that mattered was lost.
       */
      summary: string;
      /**
       * Tokens the window got back, estimated.
       *
       * The whole benefit, and the only part of it anybody can check
       * afterwards: "18 messages were replaced" says what happened,
       * this says whether it was worth happening.
       */
      reclaimed: number;
    }
  | {
      kind: "retrying";
      attempt: number;
      total: number;
      seconds: number;
      reason: string;
    }
  /**
   * The turn is ending and the plan still has steps in it.
   *
   * Arrives just before `finished`, and only when there is a plan with
   * something open. Nothing used to check: the model wrote a list,
   * worked part of the way down it, answered — and the list on screen
   * still said `2 of 5`, because the only thing that updates it is the
   * model remembering to.
   *
   * Not a failure. A turn that stops to ask a question leaves steps
   * open too; the window says what is true and offers to carry on.
   */
  | { kind: "planOpen"; open: number; first: string }
  | { kind: "finished"; reason: string }
  | { kind: "failed"; error: string };

/**
 * One model, where to reach it, and what it costs.
 *
 * A list rather than a single setting, because the single setting was
 * wrong about how this is used: a cheap model for the panel and an
 * expensive one for a refactor, a local endpoint and a hosted one, two
 * providers while deciding between them. Switching meant retyping a
 * base URL and a key, which nobody does twice — they pick one and stop
 * comparing.
 */
export interface ProviderModel {
  /** Stable across edits, minted here. What `active` points at. */
  id: string;
  /** What to call it. Empty means the model name does. */
  label: string;
  /** The part before `/chat/completions`. */
  baseUrl: string;
  model: string;
  /**
   * Only on the call that sets it, and never handed back: a window that
   * can read a key can leak it into a screenshot or a bug report. Leave
   * it out to keep the one already stored.
   */
  apiKey?: string;
  /** Whether one is stored. The key itself never comes back. */
  hasKey?: boolean;
  temperature?: number;
  /** Dollars per million tokens. Data, because a price in a binary is wrong. */
  inputPrice?: number;
  cachedPrice?: number;
  outputPrice?: number;
  /** Its context window in tokens. Nothing on the wire reports it. */
  contextWindow?: number;
  /**
   * Whether it can be sent pictures.
   *
   * A setting rather than something to discover, because discovering
   * it means sending one and reading a 400 — after somebody has
   * attached a screenshot and typed a question. Off by default.
   */
  vision?: boolean;
  /**
   * Whether to name this conversation in the request, so an endpoint
   * with many machines can route it back to the one holding its cache.
   *
   * Off by default: it is an extra field in the body, and a strict
   * gateway answers one it does not know with a 400. Worth turning on
   * for the big hosted endpoints and nothing else.
   */
  promptCacheKey?: boolean;
}

export interface AgentSettings {
  /** Every model set up, in the order they are shown. */
  models: ProviderModel[];
  /**
   * Whether typesafe.ai's Jev narrows the tool list before the model
   * sees it. Off unless this is on *and* there is a key.
   *
   * It trades: fewer tool definitions in the prefix against a round
   * trip per message and a prefix rewrite whenever the set grows. At
   * our size the default is off, and `agent/picker.rs` has the
   * arithmetic.
   */
  router?: boolean;
  routerKey?: string;
  routerModel?: string;
  /** Dollars per million input tokens, as data rather than a guess. */
  routerPrice?: number;
  /** Which one is used, by id. */
  active?: string | null;
  /** What one conversation may spend before it stops and says so. */
  budgetUsd?: number;
  /**
   * How full the window gets before the conversation is summarised, as
   * a percentage of the model's own window. `null` is off.
   *
   * **Always send it.** Leaving the field out is not "no opinion": the
   * stored settings are read with `#[serde(default)]`, so an absent
   * `compact` is read as the default of 85 and would turn
   * auto-compaction back on for somebody who had switched it off. A
   * percentage rather than a token count because the model can be
   * changed from a dropdown, and 400,000 against a 200,000-token model
   * is a threshold that can never be reached.
   */
  compact?: number | null;
  /**
   * Exa, for `search_web` and `fetch_url`. Without it the agent has no web
   * tools at all — which is a configuration rather than a failure, and the
   * tools say so if the model reaches for them.
   */
  exaKey?: string;
}

/** What one kind of request that is not a turn cost this session. */
export interface Aside {
  kind: "summarise" | "name";
  /** `Summarising`, `Naming` — written by the backend, shown as given. */
  label: string;
  requests: number;
  costUsd: number;
}

export interface Totals {
  /** **Turns only.** Every per-turn figure divides by this. */
  turns: number;
  input: number;
  cached: number;
  output: number;
  /** Turns and asides together — the whole session's model spend. */
  costUsd: number;
  /** Spent by the tools rather than the model — Exa, so far. */
  toolCostUsd: number;
  /**
   * 0–100. Below ~70 over a long session is a bug, not a tuning opportunity.
   *
   * `null` where no turn reported a cache count the parser reads, which is
   * a different thing from 0 and has to read differently: 0 is the
   * signature of a prefix being invalidated, and sending somebody to look
   * for that when the real answer is "we could not tell" wastes the
   * afternoon the figure was supposed to save.
   */
  hitRate: number | null;
  /**
   * Turns whose numbers were worked out rather than measured. Any at all
   * means every figure here is a floor.
   */
  estimatedTurns: number;
  /**
   * Model requests that were not turns — summarising, naming.
   *
   * Beside the turns rather than inside them, because the question they
   * answer is *what is the agent spending money on that nobody asked
   * for*, and a number already folded into another cannot answer it.
   * Empty where none happened, so a short conversation says nothing
   * about summarising rather than a reassuring `$0.00`.
   */
  asides: Aside[];
  largestToolResult: number;
  /**
   * Input tokens paid for at the write rate rather than the read one.
   *
   * Zero until something asks for a cache to be written. Once something
   * does, this against `cached` is the only way to tell a cache that is
   * saving money from one that is writing pages nobody reads back.
   */
  cacheWrite: number;
  /**
   * Requests that carried a tool schema the one before them did not.
   *
   * One or two in a session is the design — the model needed a tool it
   * had not been given. A count near `turns` is the prefix being written
   * again every message.
   */
  prefixRewrites: number;
}

/** Every tool the model will be offered, in prefix order. */
export function agentTools(): Promise<ToolInfo[]> {
  return invoke<ToolInfo[]>("agent_tools");
}

/**
 * What the agent is actually set up with.
 *
 * One question with one owner. The window used to assemble this from "is
 * there a key" plus its own copy of the settings, and a window that has to
 * guess at the backend's state eventually guesses wrong — in this case by
 * refusing to send a message the agent would have accepted.
 */
export interface AgentStatus {
  /** Whether the chosen model has a key, which is the whole of "can I send". */
  hasKey: boolean;
  /** Whether the web tools will work. The key itself never comes back. */
  hasExaKey: boolean;
  /** Whether the tool router is on, and whether it could be. */
  router: boolean;
  hasRouterKey: boolean;
  routerModel?: string | null;
  routerPrice?: number | null;
  /** The model a turn would use, by id. */
  active: string | null;
  /** Its name, for the footer. Empty when nothing is set up. */
  model: string;
  /** Every model, with the keys replaced by whether there is one. */
  models: ProviderModel[];
  budgetUsd?: number;
  /**
   * The auto-compaction threshold as a session will actually run it —
   * held to the band where compacting pays, or `null` for off. What
   * stuck, rather than what was typed.
   */
  compactAtPercent?: number | null;
  /** Where they are written — stated when saving, because it is plaintext. */
  path: string;
}

/** Saves the settings, stores the key, and answers with what stuck. */
export function agentConfigure(settings: AgentSettings): Promise<AgentStatus> {
  return invoke<AgentStatus>("agent_configure", { settings });
}

/**
 * The stored settings, as something that can be saved back.
 *
 * `agent_configure` takes the whole shape and writes what it is given,
 * which means a partial save is a reset of everything left out. The
 * model picker learned that the hard way: sending `{models, active}`
 * to switch model turned the tool router off, every time, silently —
 * `router` is a boolean and an absent boolean is false.
 *
 * So nothing builds that object by hand. This takes what the backend
 * says is stored and changes only what was asked for. Keys are left
 * out on purpose: they never come back from the backend, and an empty
 * one means "keep the stored one".
 *
 * It lives here rather than in either surface because both of them
 * have a model picker, and two copies of this is two places for that
 * bug to come back.
 */
export function settingsFrom(
  status: AgentStatus,
  change: Partial<AgentSettings> = {}
): AgentSettings {
  return {
    models: status.models,
    active: status.active,
    budgetUsd: status.budgetUsd,
    router: status.router,
    routerModel: status.routerModel ?? undefined,
    routerPrice: status.routerPrice ?? undefined,
    ...change,
  };
}

export function agentStatus(): Promise<AgentStatus> {
  return invoke<AgentStatus>("agent_status");
}

/**
 * One user message, carried to the end of whatever it sets off.
 *
 * Resolves when the turn is over. Everything worth showing has already
 * arrived as events by then — this resolving is the signal that the
 * composer can be re-enabled, not where the answer is.
 */
/**
 * A picture on a message.
 *
 * Base64 without the `data:` prefix, which the backend adds when it
 * serialises. Images ride on *user* messages and nowhere else: the
 * OpenAI wire format has no shape for one in a tool result, which is
 * the reason there is no tool that opens an image.
 */
export interface AgentImage {
  mime: string;
  data: string;
}

export function agentSend(
  prompt: string,
  mode: string,
  system: string,
  lane: Lane,
  images: AgentImage[] = []
): Promise<void> {
  return invoke("agent_send", { request: { prompt, images, mode, system, lane } });
}

/**
 * Answers an `ask_user` card.
 *
 * One string, which is the option as it was picked. The tool puts it in
 * the conversation verbatim, so this is what the model reads as the
 * person's own words.
 */
export function agentAnswer(
  id: string,
  answer: string,
  lane: Lane,
  /** An approved plan lifts plan mode, in the turn that proposed it. */
  mode?: string
): Promise<void> {
  return invoke("agent_answer", { id, answer, lane, mode: mode ?? null });
}

/**
 * Answers a permission question. `remember` is per command, never per class.
 *
 * `mode` is how "allow all edits this session" keeps its promise: it
 * changes the mode of the turn that is running, rather than the one after
 * it. Granting it and then being asked again two tool calls later reads
 * as the button not having worked.
 */
export function agentApprove(
  id: string,
  allow: boolean,
  lane: Lane,
  remember?: string,
  mode?: string
): Promise<void> {
  return invoke("agent_approve", {
    id,
    allow,
    lane,
    remember: remember ?? null,
    mode: mode ?? null,
  });
}

export function agentCancel(lane: Lane): Promise<void> {
  return invoke("agent_cancel", { lane });
}

/**
 * What this project has been granted, in the order it was granted.
 *
 * Per project, which is the whole of the change: a yes in one
 * repository used to be a yes in every repository and in the editor's
 * panel.
 */
export function agentGrants(lane: Lane): Promise<string[]> {
  return invoke<string[]>("agent_grants", { lane });
}

/** Takes a grant back for the rest of the session. */
export function agentRevoke(grant: string, lane: Lane): Promise<void> {
  return invoke("agent_revoke", { grant, lane });
}

/**
 * Lets go of the command this surface is running, leaving it running.
 *
 * Not a cancel. The command keeps going, in the background, under the
 * id this returns — and the agent gets its turn back rather than
 * spending four minutes of it watching a build.
 *
 * Rejects when nothing is running, which is the window's cue to say
 * nothing rather than to report an error: a key pressed at the wrong
 * moment should do nothing visible.
 */
export function agentBackgroundRunning(lane: Lane): Promise<string> {
  return invoke<string>("agent_background_running", { lane });
}

/** Forgets the conversation. The folder, the key and the model stay. */
export function agentClear(lane: Lane): Promise<void> {
  return invoke("agent_clear", { lane });
}

export interface ToolResult {
  /** The result's first line, so a caller does not have to find it. */
  headline: string;
  text: string;
  detail: unknown | null;
  approxTokens: number;
}

/**
 * Runs one tool directly, with no model and no permission prompt.
 *
 * For `!` in the composer: the user typed the command, so there is nobody
 * to ask. It does **not** enter the conversation — the loop owns the
 * history, and a window that could append to it would be a second writer
 * of the one thing that must stay append-only.
 */
export function agentCallTool(
  lane: Lane,
  name: string,
  args: Record<string, unknown>
): Promise<ToolResult> {
  return invoke<ToolResult>("agent_call_tool", { lane, name, args });
}

export function agentUsage(lane: Lane): Promise<Totals> {
  return invoke<Totals>("agent_usage", { lane });
}

/* ─── The project's own instructions ──────────────────────────────────────── */

/**
 * `FIGY.md`, as the window reports it.
 *
 * The token count is the point of showing this at all: the rules sit in
 * the cached prefix of every request for the whole session, and a window
 * that hides the cost is a window that invites a thousand-line file.
 */
export interface ProjectRules {
  name: string;
  path: string;
  tokens: number;
  /** Past the cap, and the prompt says so to the model as well. */
  truncated: boolean;
}

/**
 * What the *next* conversation in this folder will be given.
 *
 * A running session keeps the copy it started with: the prefix is frozen,
 * so an edit to `FIGY.md` applies after `/clear` rather than immediately.
 */
export function agentRules(lane: Lane): Promise<ProjectRules | null> {
  return invoke<ProjectRules | null>("agent_rules", { lane });
}

/* ─── Where the window is going ───────────────────────────────────────────── */

/**
 * What the next request will carry, and what it is made of.
 *
 * Two kinds of number in here, and the difference is the point.
 * `measured` is the provider's own count for the last turn and is
 * exact. Everything else is characters over four. They do not add up,
 * and the dialog says so rather than scaling the parts until they do:
 * the parts answer *what* is filling the window, the total answers how
 * full it is.
 */
export interface ContextBreakdown {
  model: string;
  /** The window, when it is configured. Nothing on the wire reports it. */
  window: number | null;
  measured: number;
  system: number;
  tools: number;
  user: number;
  assistant: number;
  toolResults: number;
  messages: number;
  turns: number;
  /**
   * Pictures in the conversation, and roughly what they cost.
   *
   * Counted apart because they are the one thing in the window that
   * cannot be trimmed: a long tool result can be re-run smaller, and
   * an image is the size it is for the rest of the session.
   */
  images: number;
  imageTokens: number;
  /** Tools on the table, and how many this surface has. */
  toolsOffered: number;
  toolsTotal: number;
  /**
   * What the tool picker did on the last message, when there is one.
   *
   * The only place a silent fallback can be seen. During a turn a
   * router that cannot be reached quietly offers everything, which is
   * right and makes "narrowed" and "not running" look identical.
   */
  picker: string | null;
  /** The five largest tool results — where a window usually goes. */
  heaviest: { name: string; tokens: number }[];
  /**
   * What two identical requests settled about this model's endpoint.
   *
   * `null` until somebody runs the check in settings. It is on this
   * screen because this screen says what the conversation costs, and
   * whether the prefix behind it is charged at full price is the
   * largest term in that.
   */
  cacheVerdict: CacheAnswer | null;
  /** Unix ms. `null` where the verdict predates this being stored. */
  cacheCheckedAt: number | null;
}

/**
 * What an endpoint does about caching, in one word.
 *
 * Three, because the third is real: `unreported` is an endpoint that
 * may be caching perfectly and does not say. Drawn as its own answer,
 * never as `cold` — one sends somebody to fix a configuration that is
 * fine, and the other to look for a prefix that is not broken.
 */
export type CacheAnswer = "caching" | "cold" | "unreported";

/** What one real call to the tool picker did. */
export interface RouterCheck {
  ok: boolean;
  /** What it chose. Empty when it could not be reached. */
  picked: string[];
  total: number;
  costUsd: number;
  error: string | null;
}

/**
 * Makes one real request to the tool picker and says what happened.
 *
 * A router that falls back silently is right during a turn and
 * useless when the question is whether it works at all — switched
 * off, bad key, and changed endpoint all look identical from the
 * outside. This is the call made on purpose, with the failure kept.
 */
export function agentTestRouter(lane: Lane): Promise<RouterCheck> {
  return invoke<RouterCheck>("agent_test_router", { lane });
}

/** What two identical requests revealed about an endpoint. */
export interface CacheCheck {
  /** The second request was charged at a cache rate. The only good news here. */
  caching: boolean;
  /**
   * The endpoint said nothing about a cache either way.
   *
   * Apart from `caching: false`, and the distinction is the point:
   * this one may be caching perfectly, and nobody can tell from here.
   */
  unreported: boolean;
  prefixTokens: number;
  input: number;
  cached: number | null;
  hitRate: number | null;
  costUsd: number;
  error: string | null;
}

/**
 * Sends one model the same long prefix twice and reports what the
 * second was charged.
 *
 * Automatic caching is a discount applied silently, so an endpoint
 * that applies none behaves exactly like one that applies a great
 * deal — until the bill arrives a month later. Two requests on
 * purpose is the only way to tell.
 *
 * By model id rather than for the session: the question is about an
 * endpoint, and the one being configured is rarely the one in use.
 */
export function agentTestCache(modelId: string): Promise<CacheCheck> {
  return invoke<CacheCheck>("agent_test_cache", { modelId });
}

/** `null` when this folder has no conversation yet. */
export function agentContext(lane: Lane): Promise<ContextBreakdown | null> {
  return invoke<ContextBreakdown | null>("agent_context", { lane });
}

/* ─── Compaction ──────────────────────────────────────────────────────────── */

/** Why a conversation cannot usefully be summarised right now. */
export type Blocked = "tooShort" | "notWorthIt";

/**
 * What compacting would do, worked out without asking the model.
 *
 * Every figure is an estimate at four characters a token — the same
 * arithmetic the context screen draws and labels the same way.
 */
export interface CompactionPlan {
  /** Where the kept tail starts, as an index into the history. */
  split: number;
  /** Messages the summary would stand for. */
  summarised: number;
  /** Messages left untouched: the first request, plus the tail. */
  kept: number;
  /** What the next request carries now. */
  before: number;
  /** What it would carry afterwards. */
  after: number;
  /** The difference, which is the whole benefit. */
  reclaim: number;
  /** What `reclaim` has to beat for this to be worth doing. */
  worthItAbove: number;
  /**
   * The part of `before` compacting cannot reach: tool definitions and
   * the system prompt, rebuilt in full in front of every request.
   */
  fixed: number;
  blocked: Blocked | null;
}

/**
 * The trade `/compact` shows before it asks.
 *
 * The money is arithmetic over estimates and over prices somebody
 * typed into `/model`, so it is an estimate twice over — and still the
 * only honest answer to "is this worth pressing".
 */
export interface CompactPreview {
  plan: CompactionPlan;
  model: string;
  /** The model's window, when one is configured. */
  window: number | null;
  /** One request, carrying everything being summarised. */
  summaryCostUsd: number;
  /**
   * What the next request pays for having lost its cache. Compaction
   * changes every byte after the system prompt, so the prefix is
   * written again instead of read.
   */
  rewriteCostUsd: number;
  /**
   * What the reclaimed tokens would have cost on each later turn,
   * valued as cached reads — the conservative floor. A cold cache
   * makes the real payback several times faster.
   */
  savingPerTurnUsd: number;
  /** Turns before the saving covers the cost, when there is one. */
  breakEvenTurns: number | null;
  /** Whether this model has prices at all. */
  priced: boolean;
}

/** `null` when this folder has no conversation yet. */
export function agentCompactPreview(lane: Lane): Promise<CompactPreview | null> {
  return invoke<CompactPreview | null>("agent_compact_preview", { lane });
}

/** What a compaction did. */
export interface Compacted {
  summarised: number;
  messages: number;
  reclaimed: number;
}

/**
 * Summarises the conversation because somebody asked for it.
 *
 * `focus` is the one thing they want kept in full, and empty means the
 * prompt is left exactly as it was.
 */
export function agentCompact(lane: Lane, focus?: string): Promise<Compacted> {
  return invoke<Compacted>("agent_compact", { lane, focus: focus?.trim() || null });
}

/* ─── Figy Atlas ──────────────────────────────────────────────────────────── */

/**
 * The atlas settings, minus the two credentials.
 *
 * `hasMilvusToken` and `hasEmbeddingKey` are the only thing the window is
 * told about the keys, and that is deliberate: a key that crosses into the
 * webview is a key in a renderer process, in a devtools inspector, and in
 * whatever gets attached to a crash report. The form needs one bit — is
 * there one saved — and one bit is what it gets.
 */
export interface AtlasSettings {
  /** Off until somebody says otherwise. Nothing leaves the machine until it is on. */
  enabled: boolean;
  milvusUri: string;
  milvusCollection: string;
  /**
   * Which database on that server. Empty is the server's own default.
   *
   * Not optional on Zilliz Cloud: a serverless cluster's token has rights
   * over its own database and none over `default`, and the refusal names
   * a database nobody typed.
   */
  milvusDatabase: string;
  /**
   * A Milvus user, where the server authenticates by user rather than by
   * API key. Empty is the ordinary case.
   *
   * The password goes in the same box the token does — same secret, same
   * keychain slot. Only how it is sent changes, which is why typing
   * `user:password` as a token does not work.
   */
  milvusUsername: string;
  embedBaseUrl: string;
  embedModel: string;
  /**
   * Discovered by asking the provider, never typed. `null` until a test has
   * succeeded — which is also how the form knows it has not been reached.
   */
  embedDimensions: number | null;
  /** Dollars per million tokens. Declared, because no API reports its price. */
  embedPricePerMillion: number | null;
  /**
   * How many embedding requests may be in flight at once.
   *
   * Settable because the right number depends on somebody's rate limit, not
   * on anything this app can see. Clamped to 1–16 in Rust, so a hand-edited
   * settings file cannot produce a run that indexes nothing for ever.
   */
  embedConcurrency: number;
}

export interface AtlasView extends AtlasSettings {
  hasMilvusToken: boolean;
  hasEmbeddingKey: boolean;
  /** Why the keychain could not be read — not the same as "no key saved". */
  keychainError: string | null;
}

/** What one connection test came to, as a sentence rather than a code. */
export interface AtlasCheck {
  ok: boolean;
  message: string;
  /** The vector width the provider answered with. `null` for Milvus. */
  dimensions: number | null;
}

/**
 * What indexing this project would cost, measured rather than projected.
 *
 * The walk and the chunker are local and free and have already run, so the
 * counts are real. The only estimate is bytes to tokens.
 */
export interface AtlasEstimate {
  files: number;
  chunks: number;
  tokens: number;
  /** `null` when no price is set — a thing to say, not a zero to show. */
  dollars: number | null;
  milvus: string;
  embedder: string;
  model: string;
}

/**
 * Every settable field, in one list.
 *
 * The panel edits an `AtlasView` — the settings plus three read-only facts
 * about the keychain — and has to hand `atlasSave` the settings alone.
 * That was written out by hand, which is a field silently dropped the day
 * somebody adds one: the box takes a value, the Save button reports
 * success, and the value is gone on the next read.
 *
 * `missingAtlasKey` below turns that into a compile error instead.
 */
export const ATLAS_SETTING_KEYS = [
  "enabled",
  "milvusUri",
  "milvusCollection",
  "milvusDatabase",
  "milvusUsername",
  "embedBaseUrl",
  "embedModel",
  "embedDimensions",
  "embedPricePerMillion",
  "embedConcurrency",
] as const;

/**
 * `never` while the list above is complete.
 *
 * Add a field to `AtlasSettings` and forget the list, and this becomes
 * that field's name — which does not satisfy `never`, so `tsc` names it.
 */
type MissingAtlasKey = Exclude<keyof AtlasSettings, (typeof ATLAS_SETTING_KEYS)[number]>;
// eslint-disable-next-line @typescript-eslint/no-unused-vars
type AssertNoAtlasKeyMissing = [MissingAtlasKey] extends [never] ? true : MissingAtlasKey;
const _everyAtlasKeyIsListed: AssertNoAtlasKeyMissing = true;
void _everyAtlasKeyIsListed;

/** The settings out of a view, with the keychain facts left behind. */
export function atlasDraft(view: AtlasView): AtlasSettings {
  const draft = {} as Record<string, unknown>;
  for (const key of ATLAS_SETTING_KEYS) draft[key] = view[key];
  return draft as unknown as AtlasSettings;
}

export function atlasSettings(): Promise<AtlasView> {
  return invoke<AtlasView>("atlas_settings");
}

/**
 * Saves the settings, and the credentials separately.
 *
 * The two keys are three-state: leave them out to keep what is stored, pass
 * an empty string to delete, pass a value to replace. That is what lets the
 * form never hold a key it did not just collect.
 */
export function atlasSave(
  settings: AtlasSettings,
  milvusToken?: string,
  embeddingKey?: string,
): Promise<AtlasView> {
  return invoke<AtlasView>("atlas_save", { settings, milvusToken, embeddingKey });
}

export function atlasTestMilvus(): Promise<AtlasCheck> {
  return invoke<AtlasCheck>("atlas_test_milvus");
}

/**
 * Creates the Milvus collection now instead of on the first index.
 *
 * Optional: a run makes it anyway. What this buys is finding out before
 * paying — a token that can read but not write, or a server that refuses
 * the schema, otherwise surfaces mid-run with half a repository already
 * embedded. Rejects with a sentence until the vector width is known,
 * since the width is the schema.
 */
export function atlasOffered(): Promise<string> {
  return invoke<string>("atlas_offered");
}

export function atlasCreateCollection(): Promise<string> {
  return invoke<string>("atlas_create_collection");
}

/** Embeds one word. Keeps the dimension count it answers with. */
export function atlasTestEmbedder(): Promise<AtlasCheck> {
  return invoke<AtlasCheck>("atlas_test_embedder");
}

/** `null` when no folder is open. */
export function atlasEstimate(lane: Lane): Promise<AtlasEstimate | null> {
  return invoke<AtlasEstimate | null>("atlas_estimate", { lane });
}

/**
 * Index, and re-index, which on a Merkle index is one operation.
 *
 * Answers with the status line rather than nothing, so the button that
 * started it can say what it started. Empty string: no folder is open.
 */
export function atlasIndex(lane: Lane): Promise<string> {
  return invoke<string>("atlas_index", { lane });
}

/** Where a running scan has got to, for a window watching one. */
export function atlasStatus(lane: Lane): Promise<string> {
  return invoke<string>("atlas_status", { lane });
}

/**
 * Forgets this project, in Milvus first and then here.
 *
 * Answers with a sentence rather than nothing, because the one case worth
 * reporting is the one where Milvus could not be reached: the local index is
 * gone either way, and the vectors left behind are something the person has
 * to be told about rather than something to log.
 */
export function atlasForget(lane: Lane): Promise<string> {
  return invoke<string>("atlas_forget", { lane });
}

/** What one project has actually cost, as against what it was quoted. */
export interface AtlasSpend {
  requests: number;
  chunks: number;
  /** Billed by the provider, not estimated from byte counts. */
  tokens: number;
  costUsd: number;
  /** "4,101 of 6,272 chunks embedded". */
  progress: string;
  /** What this project really bills at, once a run has measured it. */
  bytesPerToken: number | null;
}

/** `null` when no folder is open. */
export function atlasSpend(lane: Lane): Promise<AtlasSpend | null> {
  return invoke<AtlasSpend | null>("atlas_spend", { lane });
}

/**
 * Sends this project to the embedding provider and into Milvus.
 *
 * The one call in this file that spends money. It resolves when the run is
 * finished, not when it has started — the window put a price in front of
 * somebody, so it owes them a way to tell a finished run from one that never
 * began. Stop it with `atlasCancelEmbedding`; what is written stays written.
 */
export function atlasEmbed(lane: Lane): Promise<string> {
  return invoke<string>("atlas_embed", { lane });
}

export function atlasCancelEmbedding(lane: Lane): Promise<void> {
  return invoke<void>("atlas_cancel_embedding", { lane });
}

/* ─── Conversations, between runs ─────────────────────────────────────────── */

/** One line in the resume list. */
export interface Conversation {
  sessionId: string;
  /** The first thing that was asked, as one line. */
  title: string;
  model: string;
  /** User messages — what "turns" means to a reader. */
  turns: number;
  /** Everything in the history, which is what it costs to send again. */
  messages: number;
  spentUsd: number;
  /** Milliseconds since the epoch, formatted here rather than in Rust. */
  updatedAt: number;
}

/** A call, as a resumed transcript shows it. */
export interface PastCall {
  id: string;
  name: string;
  arguments: Record<string, unknown>;
}

export interface PastMessage {
  role: "system" | "user" | "assistant" | "tool";
  content: string;
  calls: PastCall[];
  /** Tool results only: the id of the call this answers. */
  answers: string | null;
  /**
   * Tool results only: where the result's headline ends.
   *
   * Absent for a conversation stored before the field existed, and for
   * the results that never had one — a refusal, an interruption, a
   * failure. `resumeSession` falls back to the first line for those.
   */
  headline?: string | null;
}

export interface Resumed {
  sessionId: string;
  title: string;
  model: string;
  spentUsd: number;
  messages: PastMessage[];
}

/**
 * One background command, running or just finished.
 *
 * Per *window*, not per surface: the shell is one per window, so a
 * build started from the FigyCode window is visible in the editor's
 * panel too. That is one machine and one set of processes, and a job
 * that disappeared because you looked from the wrong panel would be a
 * worse lie than a shared list.
 */
export interface BackgroundJob {
  id: string;
  command: string;
  /**
   * Which conversation started it — a lane, so two projects open in one
   * window own their own commands.
   *
   * Every conversation sees every job, because it is one machine and one
   * set of processes. Only the one that started a job reports its
   * outcome to its model: otherwise two conversations each spend a
   * request on the same finished build, and one of them never started it
   * and has no idea what it was for.
   */
  owner: Lane;
  finished: boolean;
  status: number | null;
  /** How long it has been going, or how long it took. */
  ms: number;
  lines: number;
}

/**
 * What is running in the background, and what has just stopped.
 *
 * The window polls this, which is the opposite of the rule `bash_wait`
 * exists to enforce — and the difference is the point. A *model*
 * polling spends a request that re-sends the whole conversation; the
 * window polling spends an IPC call and a `Vec` clone. The expensive
 * loop is the one with a language model in it.
 */
export function agentBackground(): Promise<BackgroundJob[]> {
  return invoke<BackgroundJob[]>("agent_background");
}

/** What a background job has written, from a cursor onwards. */
export interface BackgroundOutput {
  lines: string[];
  total: number;
  finished: boolean;
  status: number | null;
}

/**
 * The log of one background job.
 *
 * Separate from `agentBackground` because it is asked for far less
 * often and costs more. The list is polled once a second for every
 * job; this is polled only while somebody has one *open*, and `from`
 * is a cursor so each line crosses IPC once rather than the whole
 * buffer every second. A Docker build writes a few thousand.
 */
export function agentBackgroundOutput(id: string, from: number): Promise<BackgroundOutput> {
  return invoke<BackgroundOutput>("agent_background_output", { id, from });
}

/** Stops one from the chip, without going through the model. */
export function agentBackgroundKill(id: string): Promise<void> {
  return invoke("agent_background_kill", { id });
}

/** What was being worked on in this folder before, newest first. */
export function agentConversations(lane: Lane): Promise<Conversation[]> {
  return invoke<Conversation[]>("agent_conversations", { lane });
}

/**
 * Picks a past conversation back up.
 *
 * **Not free.** The provider's cache is keyed on a prefix it saw minutes
 * ago, not days, so the first message after this pays for the whole
 * conversation again — which is why it is a thing you choose rather than
 * something that happens on launch.
 */
export function agentResume(lane: Lane, sessionId: string): Promise<Resumed> {
  return invoke<Resumed>("agent_resume", { lane, sessionId });
}

/**
 * Gives a stored conversation the name somebody typed for it.
 *
 * The model writes one after the first turn and it is usually right;
 * this is for the times it is not, and for the long-running task
 * somebody wants to be able to find by the name they think of it by.
 * Rejected by the backend if the name is blank — a row with no words on
 * it cannot be picked out of a list.
 */
export function agentRenameConversation(sessionId: string, title: string): Promise<void> {
  return invoke("agent_rename_conversation", { sessionId, title });
}

/** Removes a stored conversation. What is on screen stays on screen. */
export function agentForgetConversation(sessionId: string): Promise<void> {
  return invoke("agent_forget_conversation", { sessionId });
}

/**
 * Subscribes to the turn — **for one lane**.
 *
 * Returns the unlisten function, so it can be handed straight back from a
 * `useEffect`.
 *
 * The channel carries the lane in its name rather than in a field every
 * listener has to remember to check, and the reason is that every
 * conversation in the app — the editor panel, and each project the window
 * has open — is a React tree in *one* Tauri window. A single channel is
 * one all of them hear: each would draw the others' tool rows, applying
 * events for a conversation it is not having. A name per lane is the
 * whole fix.
 */
export function onAgentEvent(
  lane: Lane,
  handler: (event: TurnEvent) => void
): Promise<UnlistenFn> {
  return listen<TurnEvent>(`agent://event/${lane}`, (event) => handler(event.payload));
}
