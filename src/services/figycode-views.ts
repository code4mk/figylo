/**
 * What `/context`, `/usage`, `/tools` and `/resume` say — once, for
 * both surfaces.
 *
 * There are two front ends onto one backend: the FigyCode window and
 * the panel in the editor. They draw differently, and for a while they
 * also *said different things* — the window's context screen led with
 * the estimate and the panel's with the provider's measured count; the
 * window listed six parts in wire order and the panel five in an order
 * of its own; the window's spend table had a total and the panel's did
 * not; a conversation was "4 messages" in one and "4 turns" in the
 * other.
 *
 * None of that was a decision. Each was a reasonable call made twice,
 * and the result is two screens about the same conversation that
 * cannot both be right. Somebody checking a number in the panel and
 * then in the window has to work out which one lied.
 *
 * So the content lives here and the components render it. Layout stays
 * theirs — a 560px dialog and a 320px column genuinely need different
 * shapes — but every label, every order, every number and every
 * footnote comes out of this file. A view they disagree about is now a
 * compile error or a failing test rather than something to notice in a
 * screenshot.
 *
 * Everything in here is pure, which is the other half of the point: it
 * is tested in `figycode-views.test.ts` without a DOM.
 */

import type {
  CacheAnswer,
  CacheCheck,
  CompactionPlan,
  CompactPreview,
  ContextBreakdown,
  Conversation,
  ToolInfo,
  Totals,
} from "./figycode-agent";
import { formatCost, formatTokens } from "./figycode-blocks";

/* ─── Which command opens what ────────────────────────────────────────────── */

/**
 * The screens a slash command can open.
 *
 * Named once so both surfaces agree on the set. The window draws each
 * as a dialog and the panel as a tab in one sheet, but *which* screen a
 * command opens is not a thing either of them should be deciding for
 * itself.
 */
export type Screen =
  | "settings"
  | "context"
  | "usage"
  | "tools"
  | "resume"
  | "project"
  | "permissions"
  | "compact";

/**
 * Every command the composer offers, and what it does.
 *
 * `"clear"` is the one that is an action rather than a screen.
 *
 * This exists because `/project` was offered by the completion popup
 * on both surfaces and handled on only one: typing it in the editor
 * panel completed from the list and then answered "No command
 * /project". A command list and a command handler written in two
 * places drift the moment one of them gains an entry, so the handler
 * reads from this and a test checks it against `COMMANDS`.
 */
export const COMMAND_SCREEN: Record<string, Screen | "clear"> = {
  "/compact": "compact",
  // `/settings` is unlisted and accepted, because it is what the
  // dialog is now and half of everybody will try it.
  "/model": "settings",
  "/settings": "settings",
  "/context": "context",
  "/usage": "usage",
  "/tools": "tools",
  "/permissions": "permissions",
  // Half of everybody will reach for the singular.
  "/permission": "permissions",
  "/resume": "resume",
  "/project": "project",
  "/folder": "project",
  "/folders": "project",
  "/clear": "clear",
};

/** What a command opens, or null when there is no such command. */
export function screenFor(name: string): Screen | "clear" | null {
  return COMMAND_SCREEN[name] ?? null;
}

/* ─── /context ────────────────────────────────────────────────────────────── */

/**
 * The parts of the context window, **in the order they go on the
 * wire**.
 *
 * Not sorted by size, and not grouped into "what you can do about it".
 * The order is the thing that decides what a cache keeps: `tools`,
 * then the preamble, then the conversation — and a part is invalidated
 * by anything before it changing. A list in any other order is a list
 * that cannot be reasoned about.
 */
/**
 * Named for the thing, not for the command.
 *
 * "Context" on its own is a word with three meanings in this window and
 * none of them a noun somebody would look for. What the screen is about
 * is the model's context window — how much of it the next message will
 * fill, and with what.
 *
 * Here rather than in the component because the editor panel's sheet is
 * the same view under its own heading, and the two drifting apart is the
 * bug `contextView` exists to prevent.
 */
export const CONTEXT_TITLE = "Context window";

export const CONTEXT_PARTS = [
  {
    key: "tools",
    label: "Tool definitions",
    note: "Sent before anything else, on every turn, for the whole session",
  },
  { key: "system", label: "System prompt", note: "Frozen at the start, including FIGY.md" },
  { key: "user", label: "What you asked", note: "Every message you have sent" },
  {
    key: "assistant",
    label: "What it said",
    note: "Answers, and the arguments of its tool calls",
  },
  {
    key: "toolResults",
    label: "Tool results",
    note: "Each one re-sent on every later turn — usually the largest part",
  },
  {
    key: "imageTokens",
    label: "Pictures",
    note: "The one part that cannot be trimmed — an image is its size for good",
  },
] as const;

export interface Part {
  key: string;
  label: string;
  note: string;
  tokens: number;
  /** Of the scale the bar is drawn against, 0–1. */
  share: number;
}

export interface ContextView {
  /** The sum of the parts, at four characters a token. */
  estimated: number;
  /** The provider's own count for the last turn. Exact, and different. */
  measured: number;
  /** Zero when no window is configured — nothing on the wire reports it. */
  window: number;
  free: number;
  /**
   * The free part's share of the bar, on the same scale as the parts.
   *
   * In the model rather than at each call site, which is where the two
   * surfaces had computed it slightly differently — they agreed only
   * because `free` is zero whenever the window is unknown.
   */
  freeShare: number;
  percent: number | null;
  parts: Part[];
  heaviest: { name: string; tokens: number; share: number }[];
  /**
   * What is in the window besides tokens, as figures rather than prose.
   *
   * These were three sentences strung together with middle dots —
   * *"24 messages · 8 from you · 2 pictures · gpt-5.6"* — which is a
   * paragraph pretending to be a readout. Nothing in it could be
   * scanned, nothing lined up with anything, and a reader looking for
   * one of the four had to parse the other three to find it. A label
   * and a value each, so the screen can lay them out in a row.
   */
  facts: { label: string; value: string }[];
  /**
   * The one thing on this screen that has to be said in words.
   *
   * The parts are characters over four and `measured` is the
   * provider's own count for one request. They will not agree, and
   * scaling the parts until they did would make the sum honest and
   * every part a lie — so the screen admits it instead.
   */
  caveat: string;
  /** Why the heaviest list is worth reading. */
  heaviestNote: string;
  /**
   * The window in the two groups that behave differently.
   *
   * `fixed` is rebuilt whole on every request and no amount of
   * summarising touches it; `conversation` is the only part compaction
   * can move. Without this the headline is one number that barely
   * shifts when a compaction frees most of the history, and the screen
   * reads as though nothing happened — which is what sent somebody
   * looking for a bug in compaction that was not there.
   */
  fixed: number;
  conversation: number;
  /**
   * The part of the window nothing can reach, when it is big enough to
   * be the reason the screen reads full.
   *
   * Tool definitions and the system prompt go in front of the history
   * on every request, and compacting summarises the middle of the
   * conversation — so a floor this size is a window that reads 100%
   * after every compaction, for good. Without this line the screen
   * reports the number and leaves the reader to compact again.
   */
  floor: string | null;
}

/**
 * Half the window, which is where the floor stops being background.
 *
 * Below it the line would be noise on every screen; at it, the
 * conversation has less room than the preamble, and what to do about
 * it is a different thing from what the rest of the screen suggests.
 */
const FLOOR_SHARE = 0.5;

/**
 * A verdict goes stale, because an endpoint can change its mind.
 *
 * Providers turn caching on, change what they charge for a write, and
 * move a model to different hardware, and none of that announces
 * itself. A month is long enough that nobody is re-measuring for the
 * sake of it and short enough that the word on screen is still about
 * the endpoint somebody is using today.
 */
const VERDICT_STALE_AFTER = 30 * 24 * 60 * 60 * 1000;

const VERDICT_WORD: Record<CacheAnswer, string> = {
  caching: "caching",
  cold: "not caching",
  /*
    Not "unknown", which would read as *we did not look*. The check ran
    and the endpoint answered; what it did not do is say anything about
    a cache, and it may be caching perfectly.
  */
  unreported: "does not report",
};

/**
 * What `/context` says about the endpoint behind this conversation.
 *
 * Never measured is its own answer and the commonest one: automatic
 * caching is a discount applied silently, so an endpoint applying none
 * looks exactly like one applying a great deal until somebody asks.
 */
function cacheVerdictReads(context: ContextBreakdown): string {
  if (!context.cacheVerdict) return "not measured";

  const word = VERDICT_WORD[context.cacheVerdict];
  const at = context.cacheCheckedAt;
  if (at === null) return word;

  // Past the month, the word is reported as what it said then rather
  // than as what the endpoint does now.
  return Date.now() - at > VERDICT_STALE_AFTER
    ? `last said ${word} · ${when(at)}`
    : `${word} · checked ${when(at)}`;
}

export function contextView(context: ContextBreakdown): ContextView {
  const raw = CONTEXT_PARTS.map((part) => ({ ...part, tokens: context[part.key] }));
  const estimated = raw.reduce((sum, part) => sum + part.tokens, 0);
  const window = context.window ?? 0;
  /*
    Against the window where there is one, against itself where there
    is not: a bar with no scale is a bar that says nothing.
  */
  const scale = window > 0 ? window : Math.max(estimated, 1);
  const free = Math.max(0, window - estimated);
  const percent = window > 0 ? Math.min(100, Math.round((estimated / window) * 100)) : null;
  const top = Math.max(1, context.heaviest[0]?.tokens ?? 1);

  const preamble = context.tools + context.system;
  const conversation = estimated - preamble;
  const floor =
    window > 0 && preamble >= window * FLOOR_SHARE
      ? preamble >= window
        ? `Tool definitions and the system prompt come to ${formatTokens(preamble)} on their own — ` +
          `more than this model's whole ${formatTokens(window)} window. Both are re-sent in front of ` +
          `the conversation on every turn and compacting cannot reach either, so this will read full ` +
          `however much you summarise. Offer fewer tools, shorten FIGY.md, or set this model's real ` +
          `context window in settings.`
        : `Tool definitions and the system prompt take ${formatTokens(preamble)} of the ` +
          `${formatTokens(window)} window before anything is said. Compacting only summarises the ` +
          `conversation, so that part stays whatever you do.`
      : null;

  return {
    estimated,
    measured: context.measured,
    window,
    free,
    freeShare: free / scale,
    percent,
    parts: raw.map((part) => ({ ...part, share: part.tokens / scale })),
    heaviest: context.heaviest.map((one) => ({ ...one, share: one.tokens / top })),
    heaviestNote:
      "Each of these is re-sent with every later message. A 3k result on turn three of a " +
      "thirty-turn session is about 80k input tokens.",
    fixed: preamble,
    conversation,
    floor,
    facts: [
      {
        label: "Messages",
        value: `${context.messages} · ${context.turns} from you`,
      },
      /*
        What the picker did, said here and nowhere else.

        A router that cannot be reached offers everything and says
        nothing during the turn, which is the right behaviour and makes
        "narrowed", "switched off" and "not running" identical from the
        transcript. This figure is the difference.
      */
      {
        label: "Tools offered",
        value: `${context.toolsOffered} of ${context.toolsTotal}${
          context.picker ? ` · ${context.picker}` : ""
        }`,
      },
      /* Only when there are any: a row reading "Pictures 0" is a row
         somebody reads and learns nothing from. */
      ...(context.images > 0
        ? [
            {
              label: context.images === 1 ? "Picture" : "Pictures",
              value: String(context.images),
            },
          ]
        : []),
      {
        label: "Last request",
        /* The exact figure, labelled as the one measurement on a screen
           of estimates — it was buried in the middle of a sentence
           explaining itself. */
        value: context.measured > 0 ? formatTokens(context.measured) : "not yet measured",
      },
      { label: "Model", value: context.model || "none" },
      { label: "Endpoint cache", value: cacheVerdictReads(context) },
    ],
    caveat:
      context.measured > 0
        ? "The breakdown above is an estimate at four characters a token. Only the last request's figure is the provider's own count, so the two will not add up."
        : "An estimate at four characters a token, until the first turn is measured.",
  };
}

/* ─── /compact ────────────────────────────────────────────────────────────── */

export const COMPACT_TITLE = "Compact this conversation";

/**
 * One line a reader can act on, from a plan that will not run.
 *
 * A disabled button with nothing beside it is the worst version of
 * this screen: somebody typed `/compact` because the window was full,
 * and "no" without a reason sends them looking for a setting that does
 * not exist.
 *
 * Built from the figures rather than picked from two fixed sentences,
 * because there are two quite different reasons a plan refuses and one
 * fixed sentence was saying the wrong one. "Almost all of the weight
 * is in the most recent work" describes a conversation whose last
 * turns are enormous. It is nonsense about a two-thousand-token
 * conversation sitting behind six thousand tokens of tool schemas —
 * and that is the one somebody is more likely to be reading, because
 * the window says it is full and this screen is where they came to
 * fix it.
 */
function blockedBecause(plan: CompactionPlan): string {
  const conversation = plan.before - plan.fixed;
  /* The fixed part is worth naming when it is the larger half of what
     goes on the wire: then the full window is not the conversation's
     doing, and nothing this screen offers will move it. */
  const preamble =
    plan.fixed > conversation
      ? ` This conversation is only ${formatTokens(conversation)} of what goes on the wire — ` +
        `the ${formatTokens(plan.fixed)} in front of it is tool definitions and the system ` +
        `prompt, which compacting cannot reach.`
      : " A new conversation is the way to get the window back from here.";

  if (plan.blocked === "tooShort") {
    return (
      "There is nothing in the middle to summarise yet — the first thing you asked and the " +
      `work since it are the whole conversation.${preamble}`
    );
  }
  return (
    `Summarising the ${plan.summarised} ${plan.summarised === 1 ? "message" : "messages"} in the ` +
    `middle would free about ${formatTokens(plan.reclaim)} tokens, and the summary standing in ` +
    `for them costs more than that to carry.${preamble}`
  );
}

export interface CompactLine {
  key: string;
  label: string;
  value: string;
  /** The second line, where one is worth having. */
  note?: string;
}

export interface CompactView {
  title: string;
  /** What this does, before any figure. */
  lead: string;
  /** The window, which is the reason to do it. */
  reclaim: {
    tokens: string;
    /** Of the model's window, when its size is known. */
    share: number | null;
    before: string;
    after: string;
  };
  /** What happens to the conversation, in messages. */
  shape: CompactLine[];
  /** What it costs, and when it pays back. */
  price: CompactLine[];
  /** Why the button is off, or null. */
  blocked: string | null;
  /** Whether there is anything to press. */
  runnable: boolean;
  /** The one thing on this screen that has to be said in words. */
  caveat: string;
  /** The label on the field nobody has to fill in. */
  focusLabel: string;
  focusHint: string;
}

/**
 * What the consent modal says, for both surfaces.
 *
 * **The window leads, not the money.** A conversation is compacted to
 * keep working: at the point somebody reaches for this, the next
 * message is about to not fit. The spend is real and is shown, but a
 * screen headed by "pays for itself in 16 turns" invites somebody to
 * decline a compaction they need — and 16 is the honest figure, from
 * `commands/agent.rs`, because the summary request carries the whole
 * conversation once at the fresh rate while the saving is counted at
 * the cached one.
 */
export function compactView(preview: CompactPreview): CompactView {
  const { plan } = preview;
  const share = preview.window ? plan.reclaim / preview.window : null;

  const price: CompactLine[] = preview.priced
    ? [
        {
          key: "summary",
          label: "Writing the summary",
          value: formatCost(preview.summaryCostUsd),
          note: "One request, carrying everything being summarised",
        },
        {
          key: "rewrite",
          label: "Losing the cache",
          value: formatCost(preview.rewriteCostUsd),
          note: "The next message writes the whole prefix again instead of reading it",
        },
        {
          key: "saving",
          label: "Saved per later message",
          value: formatCost(preview.savingPerTurnUsd),
          note:
            preview.breakEvenTurns === null
              ? undefined
              : `Pays for itself after about ${preview.breakEvenTurns} more ${
                  preview.breakEvenTurns === 1 ? "message" : "messages"
                }`,
        },
      ]
    : [
        /* One row saying nothing is known, rather than three saying
           zero. Zeroes under a dollar sign read as "free", which is a
           different claim from "nobody has said what this costs". */
        {
          key: "unpriced",
          label: "Cost",
          value: "not known",
          note: `No prices are set for ${preview.model} — add them in /model and this screen can say`,
        },
      ];

  return {
    title: COMPACT_TITLE,
    lead:
      /* "The last two exchanges" was a promise the split rule stopped
         keeping: a session of one request and forty tool calls is cut
         on steps instead, and the modal would have described a shape
         it was not going to produce. */
      "The middle of this conversation is replaced by a summary of it. What you asked first " +
      "stays, the most recent work stays word for word, and everything between them becomes " +
      "a few hundred words of notes.",
    reclaim: {
      tokens: formatTokens(plan.reclaim),
      share,
      before: formatTokens(plan.before),
      after: formatTokens(plan.after),
    },
    shape: [
      {
        key: "summarised",
        label: "Replaced by a summary",
        value: `${plan.summarised} ${plan.summarised === 1 ? "message" : "messages"}`,
        note: "Tool results, files read, commands run — the bulk of the window",
      },
      {
        key: "kept",
        label: "Kept word for word",
        value: `${plan.kept} ${plan.kept === 1 ? "message" : "messages"}`,
        note: "What you asked first, and the most recent work",
      },
    ],
    price,
    blocked: plan.blocked ? blockedBecause(plan) : null,
    runnable: plan.blocked === null,
    caveat:
      "Every figure here is an estimate at four characters a token, the same arithmetic the " +
      "context screen uses. The summary itself is written by the model, so its length is a " +
      "guess until it arrives.",
    focusLabel: "Anything to keep in detail?",
    focusHint:
      "Optional. A note here is added to what the model is asked for — a decision, a file, a " +
      "constraint you do not want summarised away.",
  };
}

/** What a context screen says with nothing sent yet. Both of them. */
export const CONTEXT_EMPTY =
  "Nothing has been asked in this folder yet. The window fills from the first message — " +
  "and the tool definitions are in it before that.";

/* ─── /usage ──────────────────────────────────────────────────────────────── */

export interface UsageView {
  turns: number;
  /** The model and the tools together, which is what was spent. */
  total: number;
  perTurn: number;
  /**
   * The token figures, totalled once.
   *
   * Both screens were computing these from `totals` by hand at the
   * point of use — `formatTokens(totals.input)` in one place,
   * `input - cached` in another — which is how the window came to show
   * input as "the tokens" and the panel to show the same number under
   * a different word. They are the headline of the usage screen now,
   * so they are worked out where every other figure on it is.
   */
  tokens: {
    /** Everything that crossed the wire: sent and written back. */
    all: number;
    input: number;
    output: number;
    /** The part of input the provider served from its cache. */
    cached: number;
    /** The part of input it had not seen before. */
    fresh: number;
    /** The part of input it was paid a premium to remember. */
    cacheWrite: number;
    /** `all` over the turns, for the figure under the headline. */
    perTurn: number;
  };
  /** `null` where nothing reported one, which the screen draws as `—`. */
  hitRate: number | null;
  /** Below about 70 over a long session is a bug, not a tuning chance. */
  healthy: boolean;
  /**
   * Turns whose figures were worked out rather than measured.
   *
   * Any at all means everything on this screen is a floor, and the
   * screen says so rather than printing a total that looks exact.
   */
  estimatedTurns: number;
  /** Where the tokens went: cached, fresh, written. */
  flow: { key: string; label: string; tokens: number; share: number }[];
  /** The model, the tools, and the total — kept apart on purpose. */
  spend: { key: string; label: string; note?: string; cost: number; total?: boolean }[];
  /** The verdict on the cache, once there is enough session to judge. */
  verdict: CacheVerdict | null;
  /** The early warning, when there is one. */
  largest: { tokens: number; note: string } | null;
}

export function usageView(totals: Totals): UsageView {
  /*
    Written tokens come out of the fresh ones, not out of thin air.

    They are part of the input, charged at a premium instead of at the
    plain rate — the same arrangement as the cached ones, pointing the
    other way. Counted beside `fresh` rather than taken out of it, the
    screen would add up to more than was sent.
  */
  const written = totals.cacheWrite;
  const fresh = Math.max(0, totals.input - totals.cached - written);
  const all = Math.max(1, totals.input + totals.output);
  const total = totals.costUsd + totals.toolCostUsd;
  const asideCost = totals.asides.reduce((sum, aside) => sum + aside.costUsd, 0);
  const band = cacheBand(totals.hitRate);
  /*
    Only `good` is healthy, and `unknown` is not good.

    Not because it is bad — it may be caching perfectly — but because
    this flag tints a figure green, and green is a claim. The honest
    tint for "nobody could tell" is the neutral one.
  */
  const healthy = band === "good";

  const allTokens = totals.input + totals.output;

  return {
    turns: totals.turns,
    total,
    perTurn: totals.turns > 0 ? total / totals.turns : 0,
    tokens: {
      all: allTokens,
      input: totals.input,
      output: totals.output,
      cached: totals.cached,
      fresh,
      cacheWrite: written,
      perTurn: totals.turns > 0 ? Math.round(allTokens / totals.turns) : 0,
    },
    hitRate: totals.hitRate,
    healthy,
    estimatedTurns: totals.estimatedTurns,
    flow: [
      { key: "user", label: "Read from cache", tokens: totals.cached, share: totals.cached / all },
      /*
        Only where it happened, like the asides below.

        Nothing asks an endpoint to write a cache yet, so this row would
        otherwise be a zero on every screen — and a zero in a list of
        figures reads as a measurement of something, which this is not.
      */
      ...(written > 0
        ? [
            {
              key: "cacheWrite",
              label: "Written to cache",
              tokens: written,
              share: written / all,
            },
          ]
        : []),
      { key: "toolResults", label: "Sent fresh", tokens: fresh, share: fresh / all },
      {
        key: "assistant",
        label: "Written back",
        tokens: totals.output,
        share: totals.output / all,
      },
    ],
    spend: [
      { key: "model", label: "Turns", cost: totals.costUsd - asideCost },
      /*
        One line per kind of request nobody asked for.

        Summarising is the one that matters: it fires at 85% of the
        window, so it carries nearly the whole conversation, and it was
        folded into "the model" where it could not be told apart from
        the turns it was paying for. A line of its own is the only way
        somebody can see that a long session spent a fifth of its money
        on making itself shorter.

        Absent where it did not happen, rather than a row of zeroes.
      */
      ...totals.asides.map((aside) => ({
        key: aside.kind,
        label: aside.label,
        note: aside.requests === 1 ? "one request" : `${aside.requests} requests`,
        cost: aside.costUsd,
      })),
      /*
        Kept apart from the model's own cost. Folding them together
        makes a search-heavy session read as an expensive model, which
        sends somebody to change the wrong setting.
      */
      {
        key: "tools",
        label: "Tools",
        note: "Exa, and the tool picker",
        cost: totals.toolCostUsd,
      },
      { key: "total", label: "Total", cost: total, total: true },
    ],
    /*
      Not before there is a session to judge. Two turns in, a low rate
      means the first turn had nothing to hit — which is how caching
      works, not a problem.
    */
    verdict:
      totals.turns > 2
        ? {
            value: totals.hitRate === null ? "—" : `${totals.hitRate}%`,
            band,
            healthy,
            headline: CACHE_HEADLINE[band],
            text: CACHE_TEXT[band],
          }
        : null,
    /*
      The early warning this screen exists for. A result that was
      expensive once is expensive on every turn after it, so a spike
      shows up one turn after it starts rather than twenty.
    */
    largest:
      totals.largestToolResult > 0
        ? {
            tokens: totals.largestToolResult,
            note: "re-sent with every message after the one that fetched it",
          }
        : null,
  };
}

export const USAGE_EMPTY = "Nothing has been sent yet.";

/** How healthy a cache rate reads, in one word. Both screens. */
/**
 * How well the cache is doing, as a band rather than a boolean.
 *
 * It used to be one line at 70%: above it the screen said nothing
 * useful and below it the screen said *too low* and gave one
 * explanation, the same one at 68% and at 4%. Those are not the same
 * situation. Sixty-eight per cent is a prefix that shifts now and
 * again — a tool the picker added, a system prompt with a clock in it.
 * Four per cent is a conversation being re-sent whole every turn, and
 * the thing to go and look at is different.
 *
 * Three bands, because three is what the advice splits into. A fourth
 * would be a shade of the same sentence.
 */
export type CacheBand = "good" | "low" | "bad" | "unknown";

export interface CacheVerdict {
  value: string;
  band: CacheBand;
  /** Kept: `good` is the old `healthy`, and two screens tint by it. */
  healthy: boolean;
  /** The short form, for the title of the card. */
  headline: string;
  /**
   * The explanation. It does **not** open with "read from cache" — the
   * card's own title said that, so the screen read *"39% read from
   * cache — too low"* and then *"read from cache. Below about 70%…"*,
   * which is the same four words twice in two lines.
   */
  text: string;
}

/**
 * The band alone, for the places that only tint.
 *
 * `null` is its own band rather than the worst one. An endpoint that
 * reports its cache in words the parser does not read would otherwise
 * be indistinguishable from one whose prefix is invalidated every turn
 * — and the advice for those two is opposite: go and find what is
 * rewriting the prefix, against add a line to `CACHED_KEYS`.
 */
export function cacheBand(hitRate: number | null): CacheBand {
  if (hitRate === null) return "unknown";
  if (hitRate >= 70) return "good";
  return hitRate >= 40 ? "low" : "bad";
}

const CACHE_HEADLINE: Record<CacheBand, string> = {
  good: "The cache is doing its job",
  low: "The cache is slipping",
  bad: "Almost nothing is being cached",
  unknown: "This endpoint did not say",
};

const CACHE_TEXT: Record<CacheBand, string> = {
  good:
    "Most of each turn's input is served from the provider's cache instead of being sent " +
    "again, which is where nearly all of the saving is. Cached input is usually around a " +
    "tenth of the price of fresh input.",
  low:
    "Something is changing the start of the request between turns, so the provider can only " +
    "match part of it. The usual causes are a tool list that grew mid-conversation and a " +
    "system prompt with something variable in it — a clock, a file list, a token count.",
  bad:
    "Nearly the whole conversation is being sent fresh every turn, at full price. Something " +
    "is rewriting the very start of the request: a tool the picker added mid-session, a " +
    "system prompt that embeds something which changes, or a model switch — a different " +
    "provider has never seen this conversation and has nothing to match.",
  unknown:
    "This endpoint reports its cache under a name Figy does not read, so there is nothing " +
    "to judge — it may be caching perfectly. This is not the same as a cache that is not " +
    "working, and it is the reason the figure is blank rather than zero. Run the cache " +
    "check on this model to find out.",
};

/* ─── The cache check ──────────────────────────────────────────────────────── */

export interface CacheVerdictLine {
  /** `ok` tints green, `bad` red, `plain` neither. */
  tone: "ok" | "bad" | "plain";
  text: string;
}

/**
 * What two identical requests proved, in a sentence.
 *
 * Three outcomes, not two, and the third is the reason this exists.
 * An endpoint that reports no cache count may be caching perfectly:
 * calling that a failure sends somebody to fix a configuration that is
 * fine, and calling it zero sends them hunting for a prefix that is
 * being invalidated. It is untinted because neither colour is honest.
 */
export function cacheCheckSays(check: CacheCheck): CacheVerdictLine {
  if (check.error) {
    return { tone: "bad", text: `Could not ask: ${check.error}` };
  }

  const cost = `${formatCost(check.costUsd)} for the two requests`;

  if (check.unreported) {
    return {
      tone: "plain",
      text:
        "This endpoint reports no cache figure, so there is nothing to measure from here " +
        `— it may be caching perfectly. ${cost}.`,
    };
  }

  if (check.caching) {
    return {
      tone: "ok",
      text:
        `Caching. The second identical request was charged ${check.hitRate}% from cache ` +
        `(${formatTokens(check.cached ?? 0)} of ${formatTokens(check.input)}). ${cost}.`,
    };
  }

  return {
    tone: "bad",
    text:
      `Not caching. The same ${formatTokens(check.prefixTokens)}-token prefix was charged ` +
      `in full twice over (${check.hitRate}% from cache). Long conversations on this ` +
      `endpoint cost several times what they would elsewhere. ${cost}.`,
  };
}

/**
 * The one word under the figure. Same bands, same line.
 *
 * The early-days case is only early days when there is a rate at all: a
 * blank figure on turn two is not a cache warming up, it is a cache
 * nobody measured, and it stays blank however long the session runs.
 */
export function cacheWord(totals: Totals): string {
  if (totals.hitRate === null) return "not reported";
  if (totals.turns <= 2 && totals.hitRate < 70) return "early days";
  return {
    good: "healthy",
    low: "slipping",
    bad: "barely hitting",
    unknown: "not reported",
  }[cacheBand(totals.hitRate)];
}

/* ─── /tools ──────────────────────────────────────────────────────────────── */

export interface ToolRowView {
  name: string;
  description: string;
  cls: ToolInfo["class"];
  tokens: number;
  /** Of the heaviest row, 0–1 — so the bars have a visible top. */
  share: number;
  /** Of the whole list, for a percentage column where there is room. */
  of: number;
}

export interface ToolsView {
  count: number;
  total: number;
  average: number;
  /** How many of each class, for the line under the figures. */
  classes: { cls: ToolInfo["class"]; n: number }[];
  /** The weight of each class, for a bar. */
  weights: { cls: ToolInfo["class"]; tokens: number; share: number }[];
  rows: ToolRowView[];
  /** What the picker did, when it narrowed. */
  offered: { count: number; by: string } | null;
  note: string;
}

const CLASS_ORDER: ToolInfo["class"][] = ["read", "write", "exec", "net"];

/** What each class does, in the fewest words that are still true. */
export const CLASS_NOTE: Record<ToolInfo["class"], string> = {
  read: "reads the project · never asks",
  write: "changes a file · asks unless the session says otherwise",
  exec: "runs a program · asks every time until told otherwise per command",
  net: "leaves the machine · asks every time, with the URL shown",
};

/**
 * Four characters a token, which is the usual rule of thumb for
 * English and close enough for JSON.
 *
 * The same arithmetic the context screen's estimate uses, so the two
 * numbers are comparable — a tools total that was counted differently
 * from the `tools` row in `/context` would be two answers to one
 * question.
 */
export function schemaTokens(schema: unknown): number {
  return JSON.stringify(schema).length / 4;
}

/**
 * Sorted by weight, descending.
 *
 * Alphabetical answers "is `grep` there"; by weight it answers "what am
 * I paying for", which is the question somebody opens this to ask.
 */
export function toolsView(tools: ToolInfo[], context: ContextBreakdown | null): ToolsView {
  const rows = tools
    .map((tool) => ({
      name: tool.name,
      description: tool.description,
      cls: tool.class,
      tokens: schemaTokens(tool.schema),
    }))
    .sort((a, b) => b.tokens - a.tokens);

  const total = rows.reduce((sum, row) => sum + row.tokens, 0);
  const top = Math.max(1, rows[0]?.tokens ?? 1);

  const weights = CLASS_ORDER.map((cls) => {
    const tokens = rows
      .filter((row) => row.cls === cls)
      .reduce((sum, row) => sum + row.tokens, 0);
    return { cls, tokens, share: tokens / Math.max(1, total) };
  }).filter((one) => one.tokens > 0);

  return {
    count: rows.length,
    total,
    average: rows.length ? total / rows.length : 0,
    classes: CLASS_ORDER.map((cls) => ({
      cls,
      n: rows.filter((row) => row.cls === cls).length,
    })).filter((one) => one.n > 0),
    weights,
    rows: rows.map((row) => ({
      ...row,
      share: row.tokens / top,
      of: total > 0 ? row.tokens / total : 0,
    })),
    /*
      What *this* surface was offered, out of what exists.

      `agent_tools` answers with the registry; a surface may be offered
      fewer — the editor's panel gets seven of twenty-four, and the
      tool picker narrows further per message. Only the breakdown
      knows, which is why this screen needs both calls.
    */
    offered:
      context?.picker && context.toolsOffered < rows.length
        ? { count: context.toolsOffered, by: context.picker }
        : null,
    note:
      "Definitions are the first thing in the request and caching is a prefix match, so this " +
      "list is decided once at session start and not changed — a set that varied would rewrite " +
      "the cache on the turn it varied. Token figures are estimated at four characters each.",
  };
}

export const TOOLS_EMPTY = "The tool list could not be read.";

/* ─── /resume ─────────────────────────────────────────────────────────────── */

/**
 * How long ago, in the fewest characters that are still useful.
 *
 * Was local to the window's dialog, which is why the panel's list had
 * no time on it at all.
 */
export function when(ms: number): string {
  const seconds = Math.max(0, (Date.now() - ms) / 1000);
  if (seconds < 90) return "just now";
  if (seconds < 3600) return `${Math.round(seconds / 60)}m ago`;
  if (seconds < 18 * 3600) return `${Math.round(seconds / 3600)}h ago`;
  if (seconds < 42 * 3600) return "yesterday";
  return new Date(ms).toLocaleDateString(undefined, { month: "short", day: "numeric" });
}

/**
 * One conversation, as both lists show it.
 *
 * `turns` is counted as **messages** because that is what it is — the
 * window said "4 messages" and the panel said "4 turns" about the same
 * number, which is the kind of disagreement nobody notices and
 * everybody has to resolve once.
 */
export function conversationRow(one: Conversation): { title: string; meta: string } {
  return {
    title: one.title || "Untitled",
    meta: `${one.turns} ${one.turns === 1 ? "message" : "messages"} · ${formatCost(
      one.spentUsd
    )} · ${when(one.updatedAt)}`,
  };
}

/**
 * Why picking one up is not free, said on both screens.
 *
 * The provider's cache is keyed on a prefix it saw minutes ago, not
 * days, so the first message after resuming pays for the whole
 * conversation again.
 */
export const RESUME_NOTE =
  "Picking one up re-sends the whole conversation on the first message, which that turn pays " +
  "for — the provider's cache is keyed on a prefix it saw minutes ago, not days.";

export const RESUME_EMPTY = "Nothing has been asked in this folder yet.";

/* ─── /usage ──────────────────────────────────────────────────────────────── */

/**
 * Named for the number it leads with.
 *
 * "Tokens and spend" put two things on an equal footing and led with
 * neither — the headline was the dollar total and the token count was
 * a footnote under the turn counter. Tokens are what somebody opens
 * this to see: the bill follows from them, and against a local model
 * there is no bill at all, so the screen was headed by `$0.00`.
 *
 * Here rather than in the component because the editor panel's sheet
 * is the same view under its own heading, and the two drifting apart
 * is the bug `usageView` was written to end.
 */
export const USAGE_TITLE = "Token usage";

/**
 * A session that has not spent anything yet.
 *
 * Shared because both surfaces need one and both had their own: the
 * window's was a module constant at the foot of `FigyCodeModal` and
 * the panel reached the same place by never rendering the view at all.
 * `usageView` turns this into the empty state, so there is one
 * definition of "nothing has happened yet" rather than two.
 */
export const EMPTY_TOTALS: Totals = {
  turns: 0,
  input: 0,
  cached: 0,
  output: 0,
  costUsd: 0,
  toolCostUsd: 0,
  // No turns is no rate, not a rate of zero. A session that has not
  // started has not failed to cache.
  hitRate: null,
  estimatedTurns: 0,
  asides: [],
  largestToolResult: 0,
  cacheWrite: 0,
  prefixRewrites: 0,
};
