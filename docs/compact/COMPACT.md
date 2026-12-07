# Compaction: the threshold, the consent, and the arithmetic

> **Compaction is built. What is missing is the part a person can see and
> set.** `session.rs` has summarised a conversation's middle since the loop
> was written, at a constant nobody can change, on a figure that lags a turn,
> with no guard against doing it again next turn for nothing. This document is
> what to fix, in what order, and the arithmetic the consent modal has to
> show.

Read out of the code on 2026-12-08. Where a figure is an estimate it says so,
and the one number this feature must not get wrong is the one it puts in front
of somebody before asking them to say yes.

---

## Where we actually are

| Already built | Where | Worth noting |
|---|---|---|
| Split that cannot orphan a tool call | `session.rs::compaction_split` (97) | Lands on a user message; never before the first request; keeps the last two turns |
| The summary call itself | `session.rs::compact` (1061) | One request, no tools, rebuilt in one go rather than edited in place |
| Fired at a task boundary only | `session.rs` (1501) | After a turn that asked for no tools — the only moment the model is not holding something half-finished |
| Events to the window | `TurnEvent::Compacting` / `Compacted` | Rendered at `figycode-session.ts` (1013) as a spinner line and a notice |
| The threshold | `session.rs` — `COMPACT_AT_PERCENT: u8 = 85` (70) | A constant. No setting, no command, no preview |

The discipline is right and this document does not relitigate it. Late and
once beats trimming continuously; the module docs already argue why, and the
arithmetic there is sound.

---

## The five things wrong with it

### 1 · The threshold is a constant, and it is percent of a window that may not be set

`context_percent` (884) returns `None` when the chosen model has no
`context_window`. `should_compact` is `is_some_and(…)`, so **a model
configured without a window never compacts at all** — the conversation grows
until the provider refuses it, and nothing on screen said so.

That is the real bug behind "make the threshold configurable". The setting is
the visible half; the invisible half is that off-by-accident and off-on-purpose
are currently the same state.

### 2 · The fill figure lags by a turn

`context_used` is the last turn's **measured input**. A turn that read four
files and ran a build adds 200k of tool results *after* that measurement, so
the conversation is over the line for a whole turn before anything notices —
and the turn that notices is the expensive one.

The fix is one line and it is not a new measurement: `breakdown()` already
computes an estimate of every part. Take `max(measured, estimated)`. The
measured figure stays authoritative for what a request *cost*; the estimate is
the only thing that knows what the *next* one will weigh.

### 3 · Zeroing `context_used` after compacting is a lie

`compact` ends with `self.context_used = 0`. The comment is honest about why —
the old figure describes a conversation that no longer exists — but zero
describes one that does not exist either. Until the next turn is measured,
`/context` reads 0%, the status bar reads 0%, and a second compaction cannot be
reasoned about because the input to the decision is a placeholder.

The rebuilt history is right there. Estimate it.

### 4 · Nothing stops it compacting every turn for nothing

This is the one that costs real money.

`compaction_split` keeps the last two user turns verbatim. If those two turns
are where the weight is — two 80k tool results, which is an ordinary afternoon
— then the summarised middle is small, the reclaim is small, and the
conversation is still over the threshold when it finishes. Next task boundary:
`should_compact` is true again, the middle is now one summary line, the split
reclaims almost nothing, and it pays for another summary call.

Forever, silently, one model call per turn, on top of a window that is still
full.

The guard, and the shape of it matters more than the number:

**The reclaim has to beat a fraction of what the compaction costs**, not a
fixed count of tokens. The request that writes the summary carries the part
being summarised, so a conversation twice the size costs twice as much to
compact. A bar in fixed tokens waves through precisely the trade this exists
to refuse — spending a 180,000-token request to get 20,000 back — while a bar
proportional to `before` refuses it at every size.

*This replaced a planned pair of guards.* The second was to be a remembered
floor: what the history weighed after compacting, so a tail growing by 2k a
turn could not creep past a fixed bar. With a proportional bar there is
nothing to creep past — `before` grows along with the tail — so the floor is
state that buys nothing, and the case it existed for is pinned by a test
instead.

Below the bar, do not run: report that there is nothing worth reclaiming and
leave the conversation alone. A full window that compaction cannot help is a
thing to be told about, not a thing to be charged for.

**And the plan has to be drawn before the spinner.** A conversation in this
state is over the threshold at every later task boundary, so announcing first
and finding out second puts *"Summarising the conversation so far…"* on screen
every turn for the rest of the session, each time followed by nothing.

### 5 · The summary request assumes it fits

At the moment compaction fires, the conversation is by definition nearly as
large as the window. `compact` then sends `history[..split]` **verbatim** plus
an instruction, and asks for a completion. The request is smaller than a turn
— no tool schemas, and the tail is left off — but it is the same order of
magnitude, and the margin it relies on is unstated.

A model with a 200k window, 85% full, splitting at two-thirds: ~113k of
transcript into a request that must also leave room to write. It works. It
works less well at 90%, and not at all for a conversation whose middle is one
pathological tool result.

Tool results in the summarise request should be clipped head-and-tail before
sending — deterministically, in the request only, never in the history. The
summary does not need all 2,000 lines of a build log to say that the build
failed on a type error in `session.rs`.

---

## What the modal has to show, and the arithmetic behind it

A consent modal that says "this will compact the conversation" is a confirm
dialog with extra words. The thing worth consenting to is the trade, and the
trade is genuinely two-sided — compaction is **not free and not always worth
it**, which is exactly why 85% rather than 50%.

Three figures, all computable with **no model call**, so the modal opens
instantly:

```
reclaim        = before − after                  (estimated, 4 chars/token)
cost_now       = summary call  +  prefix rewrite
saving_per_turn = reclaim × cached_price
break_even     = cost_now / saving_per_turn      (in turns)
```

Where:

- **The summary call** is `before × input_price + ~800 × output_price`. One
  request, priced at the fresh input rate, because none of it is cached from
  the model's point of view once the messages are reordered into an ask.
- **The prefix rewrite** is the half everybody forgets. Compaction changes
  every byte after the system prompt, so the next request writes the whole
  prefix fresh instead of reading most of it cached:
  `after × (input_price − cached_price)`. `Price::cost` (ledger.rs) already
  splits fresh from cached exactly this way; the modal is applying the same
  rule forward instead of backward.
- **The saving** is the conservative floor: those reclaimed tokens would have
  been *cached reads* on every later turn, so they are valued at
  `cached_price`, not at the full input rate. If the cache was cold they were
  worth more and the real payback is faster. Understating the benefit is the
  right direction to be wrong in a dialog that asks for a yes.

**Break-even in turns is the number that makes the decision.** "Reclaims 142k"
is a fact about tokens. "Pays for itself in 2 turns" is a fact about whether to
press the button — and when it comes back as 30 turns, the honest answer is
don't, and the modal should be able to say so.

### What it costs to be wrong about the benefit

Nothing here is measured. Every token figure in the modal is `approx_tokens` —
characters over four — which the context screen already labels as an estimate
for the same reason. The modal says so once, in the same words
`figycode-views.ts` already uses, rather than inventing a second vocabulary for
the same uncertainty.

---

## The decisions, and why

### Percent of the window, not absolute tokens

The original ask was "400k, 500k or whatever", and absolute tokens is the
wrong shape for a setting in a window that can switch models from a dropdown.
A 400k threshold on a 200k model never fires: the feature silently turns
itself off, which is gap 1 reintroduced as a setting.

Percent travels. 85% is 170k on a 200k model and 850k on a 1M one, and the
Settings row shows the arithmetic for the chosen model underneath — *"gpt-5.6 ·
400k window → fires at ~340k"* — so the absolute figure is on screen without
being the thing stored.

**Off is a real option and must be explicit**, which is what closes gap 1: a
model with no `context_window` set is misconfigured, not opted out, and the
settings row is where that difference gets said out loud.

### Auto-compaction runs and reports; it does not ask

The threshold is crossed at a task boundary, with the window nearly full. A
modal there blocks on somebody who may have walked away, and while it blocks
the next message has nowhere to go. The current behaviour — a spinner that
says what the pause is, then a notice in the transcript — is right, and the
notice gets better numbers rather than a new modal.

Manual `/compact` is the opposite case by construction: somebody typed it, so
somebody is there, and the preview is what they typed it for.

### A focus field, because the main failure mode of a summary is losing the one thing

Optional, one line, appended to the summary prompt. Empty means the default
prompt and the default prompt stays a known quantity. It is the cheapest
available insurance against the summary that drops the schema decision the
next twenty turns depend on.

---

## What this does not change

- **The placement.** Task boundary only. A compaction mid-tool-call is a
  rewrite under a model that is holding something, and no setting should be
  able to ask for one.
- **The split rules.** First request kept, last turns kept, never cutting
  between a call and its result. All three are load-bearing against provider
  rejections, and `compaction_split` already has the tests.
- **Append-only history.** Compaction stays the one deliberate exception, paid
  for knowingly, as the module docs say.

---

## Where it lands

| Phase | What ships | Visible? |
|---|---|---|
| 1 | Threshold is configuration; fill figure stops lagging | No |
| 2 | Plan, guards, clipping, honest re-estimate | No |
| 3 | `agent_compact_preview`, `agent_compact` | No |
| 4 | `/compact`, the modal, the Settings row, the better notice | Yes |
| 5 | `cargo test`, `npm test`, `tsc` | — |

Phases 1–3 are shippable on their own and change no pixel. Phase 4 is the only
one that touches `FigyCodeModal.tsx` and `AgentPanel.tsx`, which are the two
files most likely to collide with other work in flight.

The tasks are in [`COMPACT-TASKS.md`](./COMPACT-TASKS.md).
