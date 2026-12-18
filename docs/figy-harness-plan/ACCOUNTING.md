# The numbers the harness reports, and why they are wrong

> **[`COST.md`](./COST.md) asks what a turn costs. This document says the
> harness cannot currently answer — and, worse, answers confidently.**
> That is a different and more urgent problem than an unpulled lever. A
> missing number is a gap somebody can see. A wrong number is a gap
> nobody looks for, and every decision in `COST.md` is made against one.

`COST.md` opens its instrumentation section with *"the six things we cannot
currently see"* and treats the ledger as sound but incomplete — a thing to
**add columns to** before the levers are worth building. Read out of the code
on 2026-12-19, that is too generous. Three of the figures the ledger and the
status bar already show can be wrong by an order of magnitude, in the
direction that reassures.

So this document sits **in front of** `COST.md`'s phase 1 rather than beside
it. Phase 1 adds columns to a table whose existing columns do not yet mean
what they say.

---

## The constraint this is written under

> **Every model Figy talks to speaks OpenAI's `/v1/chat/completions`.**
> One wire format, one usage convention, no second port. Decided
> 2026-12-19.

This is the right call and it is already what `provider.rs` is: a base URL, a
key and a model name — so **any endpoint that speaks the format is a setting
rather than a second implementation**, including one that ships after this was
written. The settings screen already takes the same line one level down, where
a model name is typed rather than chosen from a list, *"so one released
tomorrow works tomorrow"*.

Nothing below names a vendor, and that is deliberate. A harness that supports
*a list* of endpoints is a different and worse product from one that supports
*the format*, and the list is the thing that rots.

It also closes most of what the first draft of this document was about. That
draft argued the harness had to carry two token conventions at once. It does
not, and it should not.

**But it does not close as much as it looks.** `OpenAI-compatible` is a
statement about the *request* and about the shape of a streamed chunk. It is
**not a contract about what goes in `usage`** — that is the one field where
conforming endpoints routinely differ, and it is the field the whole ledger is
built on. Part A is smaller than it was and still has three live bugs in it.

---

## The claim, in one table

| What is on screen | What it actually is | How wrong |
|---|---|---|
| `cache 92%` in the status bar | The **last step's** ratio, offered beside a session total | Reads `0%` on any endpoint that reports a cache hit under a key we do not read |
| The running line's `↓ … tokens` | The **previous step's** output count, frozen | Stops moving mid-turn; near zero on a tool-heavy message; cannot move at all while a sub-agent runs |
| `$0.04` for the session | Excludes cancelled turns, compaction and naming; and counts a turn whose endpoint sent no `usage` as **free** | Understates, and by more the harder the session worked |
| `ctx 31%` | Sound under OpenAI semantics — see A.5 | The one figure here that is broadly right |

None of the first three is a rounding error.

---

## Part A · One convention, not yet enforced

`Usage::from_json` (`message.rs:290`) reads whichever spelling it finds:

```rust
input:  number(&["prompt_tokens", "input_tokens"]),
output: number(&["completion_tokens", "output_tokens"]),
cached: prompt_tokens_details.cached_tokens
          ?? number(&["cached_tokens", "cache_read_input_tokens"]),
```

Under the constraint above, the second name in each of those lists is no
longer compatibility. It is a trap, and the rest of this part is what it
catches.

### A.1 · The Anthropic fallbacks must be deleted, not kept as insurance

`input_tokens` and `cache_read_input_tokens` are Anthropic's `/v1/messages`
spellings, and in that convention the counts are **disjoint** —
`input_tokens` excludes the cache reads — where OpenAI's `prompt_tokens`
**includes** them. Everything downstream assumes the OpenAI reading.
`Price::cost` (`ledger.rs:101`) separates them by subtraction:

```rust
let fresh = usage.input.saturating_sub(usage.cached) as f64;
```

Correct for OpenAI. A category error for anything that arrives spelled the
other way, where the counts are already disjoint and nothing needs separating:
`input_tokens: 500` with `cache_read_input_tokens: 40_000` saturates `fresh`
to **0**, prices 40,000 tokens at the cached rate, and records the turn's
input as 500 when it was 40,500.

Nothing we point at is supposed to send that any more. The problem is that the
parser still *accepts* it, half-reads it, and reports the result as fact — so a
proxy that forwards an upstream body without normalising it produces a wrong
bill and no error. Accepting a key from a format we have excluded is strictly
worse than not understanding it, because the second case can be reported.

**The fix is a deletion.** Read `prompt_tokens`, `completion_tokens`,
`prompt_tokens_details.cached_tokens` and nothing else. A body missing those
is a body we do not understand, and A.3 is about saying so.

> There is a test named
> `more_cached_tokens_than_input_cannot_make_the_cost_negative`
> (`ledger.rs:383`) which pins the `saturating_sub`. It was written to stop a
> negative dollar figure, and `cached > input` is impossible under the
> convention we have now committed to — so it is no longer a guard rail, it is
> a **detector**, and it should be reporting rather than absorbing.

### A.2 · The format standardises the totals; it does not standardise the cache

The live bug, and the reason this part survives the constraint at all.

`prompt_tokens` and `completion_tokens` are the format. **How a cache hit is
reported is not.** It arrived in the ecosystem after the format did, every
endpoint that offers caching added it independently, and the result is that
conforming endpoints report the same fact under different keys — sometimes
nested under `prompt_tokens_details`, sometimes at the top level, sometimes
split into a hit/miss pair, and on endpoints with no caching at all, not
present.

`from_json` reads exactly one of those shapes. An endpoint that caches well and
reports it under any other key produces:

```json
"usage": { "prompt_tokens": 40500, "<some other spelling>": 40000 }
```

→ `cached = 0`, `fresh = 40500`, and the turn is priced entirely at the full
input rate.

Both halves are wrong in the worst possible pairing. The bill is
**overstated** — by close to an order of magnitude on a well-cached turn, since
a cached read is typically a tenth of a fresh one — while the status bar reads
**`cache 0%`**, which is the signature of caching being *broken*. The correct
response to `cache 0%` is to go and investigate the prefix. There would be
nothing to find.

Note what is and is not wrong. `prompt_tokens` is inclusive on every endpoint
that speaks this format, so `Price::cost`'s subtraction is the right
arithmetic. The totals are fine. Only the cache key was missed.

**The fix is not a longer fallback chain**, because the next endpoint will
spell it differently again and a chain has no opinion about what it is reading.
Two things instead:

1. A **named list of spellings that mean *a subset of `prompt_tokens`***, with
   that invariant written above it. Adding one is then a one-line change to a
   list that says what it means, and anything on it is safe by construction.
2. **An unrecognised shape is unreported, not zero** — which is A.3, and is
   why these two are one piece of work rather than two. `cache 0%` must mean
   *measured, and it did not cache*. If we cannot tell, the honest output is
   `cache —`, and that is also the thing that makes a missing spelling show up
   as a question instead of as a confident wrong number.

### A.3 · A turn whose endpoint sent no `usage` is recorded as free

`StreamAssembler::usage` is `Usage::default()` — three zeros — and `absorb`
(`provider.rs:418`) only overwrites it if a frame carries a non-null `usage`
object. `done` then returns it unconditionally (`provider.rs:526`). So
**absent is indistinguishable from zero**, and a turn that cost money is
written to the ledger as a turn that cost nothing.

`body()` sends `stream_options: {include_usage: true}`, and the comment above
it is right that this is the easily-missed line. But it is a **request**, not a
guarantee: honouring it is optional in practice, and an endpoint can conform to
the format perfectly while streaming no usage frame at all.

This is a bug the constraint makes **more** likely, not less — and that is not
an argument against the constraint. Supporting the format rather than a list is
the correct decision; it just means the harness meets endpoints nobody here has
ever run, and it has to behave well on the one that reports nothing. Today that
user gets a session reporting `$0.00` and a budget ceiling that can never be
reached.

`Usage` needs to be `Option`, or to carry a `reported: bool`. A turn with no
usage should be estimated, **marked** as estimated, and visible as such — the
same treatment `COST.md` phase 1 already specifies for cancelled turns, which
is not a coincidence: they are the same missing distinction.

### A.4 · The hit-rate clamp

`Usage::hit_rate` (`message.rs:314`) and `Ledger::totals` (`ledger.rs:325`)
both compute `((cached / input) * 100.0).round() as u8`. Rust's float-to-int
casts saturate, so a ratio above 1 reads **`cache 255%`** on screen.

Under one inclusive convention `cached ≤ input` always holds and this is
unreachable. It stays on the list as a clamp and a `debug_assert`, demoted
from a bug to a tripwire: if it ever fires, A.1's deletion did not hold.

### A.5 · What the constraint genuinely does close

Worth writing down so nobody rebuilds it:

- **No `Convention` enum, no `total_input()`.** One convention. `input` is
  `prompt_tokens`, inclusive, everywhere.
- **No `cache_write` price field.** A separate cache-write count is not part
  of this format, and automatic caching has no write to charge for. Where an
  endpoint fronts a model billed that way, the write tokens arrive inside
  `prompt_tokens` and are billed by us at the plain input rate against a
  slightly higher upstream one. That is a bounded understatement on write turns
  only, and the right response is a sentence in `/usage` rather than a column
  no endpoint will populate.
- **`context_used = usage.input + usage.output` (`session.rs:2555`) is sound.**
  Under inclusive `prompt_tokens` it is a fair figure for what the next request
  carries, and `fill()`'s `max` against the char/4 estimate does what its doc
  comment claims. The first draft of this document called it broken; under this
  constraint it is not, and it comes off the list.

---

## Part B · What is never counted at all

Unaffected by the constraint. Three model requests leave no trace; `COST.md`
found the first, the other two are new here.

### B.1 · Cancelled and failed turns

`session.rs:1973` — the stream's error arm sends `TurnEvent::Failed` and
returns without calling `record`. `COST.md` names this and is right about it:
*"Escape is pressed often in agent work; this is not a rounding error."* The
input was charged the moment the request was accepted; nothing in `/usage` or
in `over_budget` ever learns.

### B.2 · Compaction

`Session::compact` (`session.rs:1480`) makes a full model request and reads
exactly one field off the answer:

```rust
if summary.content.trim().is_empty() { return Ok(None); }
```

`summary.usage` is dropped on the floor. Compaction fires at 85% of the
window by design — *late and once*, which is the correct policy — so this is
the **single most expensive request the harness makes**: roughly 170K input on
a 200K window, and invisible.

The irony is sharp. Compaction exists to control cost, it is the one mechanism
whose threshold we might want to tune, and it is the one request whose price we
have never once seen.

### B.3 · Naming a conversation

`Session::name_it` (`session.rs:1662`) — same shape, same dropped `usage`. Its
doc comment is careful about the cost and concludes it is "the cheapest request
this app makes", which is true and is an estimate. One request per conversation
is small; it is also the kind of small that is only known to be small because
somebody reasoned about it rather than measured it.

> The pattern across B.1–B.3: **`record` is called from inside the step loop,
> so only requests that are steps get recorded.** Three requests are not
> steps. The fix is not three fixes.

---

## Part C · The live meter shows the wrong turn

Also unaffected by the constraint, and the one a person notices first.

`FigyLane.tsx:995` and `AgentPanel.tsx:934`, identically:

```ts
tokens={session.running
  ? formatTokens(session.usage?.output ?? session.streamed / 4)
  : undefined}
```

Three things are wrong with that line, and the comment above it describes a
fourth behaviour it does not have.

**1 · `usage` is per *step*, not per message.** `TurnEvent::Turn` fires once
per model round trip; `record` is called from three places inside the step
loop. `figycode-session.ts:1014` is explicit about this — *"a turn with twelve
tool steps sends a dozen of these"* — and handles it correctly for money,
summing `costUsd`. For tokens it **replaces** the figure. So the meter shows
one step's output, not the message's.

**2 · `??` makes it stick.** Once any step has landed, `session.usage.output`
is non-null forever, so the fallback never runs again. The meter freezes at
step 1's number and sits there for the remaining eleven steps. The comment
beside it says *"the rough one until then — a meter that reads zero while text
is pouring in is worse than an estimate"*. The intent is right; the operator
inverts it after the first step.

**3 · `streamed` counts only assistant text.** `figycode-session.ts:652` adds
`event.text.length` and nothing else. `ToolArguments` deltas — the bulk of what
streams in an agentic turn — are not counted, so the fallback reads near zero
on exactly the turns it was written for.

**4 · The status bar has the same shape.** `cache {hitRate}%` beside
`formatCost(spent)` puts a **last-step** ratio next to a **session** total and
offers them as one row of facts.

### C.1 · The line is right; only the number in it is wrong

Worth stating plainly, because the fix is smaller than it sounds.
`FigyComposer.tsx:73` already renders

```
{verb}… {elapsed} · ↓ {tokens} tokens · esc to interrupt
```

with `formatTokens` giving `2.7k`, and a rotating verb of its own. Nothing
above proposes a new piece of interface. The whole of Part C is **what goes in
`{tokens}`**.

### C.2 · The meter matters most when the model is not the one working

`RunningLine` is drawn only when `!session.live` — so while the model streams,
it is hidden behind the text it would be describing, and it appears exactly
when the model has stopped and something else is running. A 45-second build is
45 seconds of this line and nothing else on screen.

Which inverts the priority. The streaming case is the one the line is *written*
for and the one it is on screen for least. Two cases follow from that, and
neither was in the first draft of this document:

- **During a tool run the count must hold**, at the message total, and resume
  climbing. Not reset, not drop to the step's figure, not go backwards at a
  step boundary. Nothing is being generated, so holding is the honest reading —
  and a counter that jumps backwards while a person watches it is worse than
  one that is quietly wrong, because it destroys trust in the rest of the row.
- **During a sub-agent run it currently cannot move at all.** `task.rs:59`
  calls `delegate.run(prompt)` and receives an `Outcome` only at the end, so a
  twelve-step sub-agent spending real money shows a static count under a
  ticking clock — the longest, most expensive, least legible thing the window
  does. Its turns already bill to the parent's ledger; only the live figure is
  missing.

  The constraint on fixing it is `delegate.rs`'s whole purpose: the sub-agent
  is a **context firewall**, twenty files read and one paragraph returned.
  **Numbers cross that firewall; messages do not.** Forwarding usage is correct
  and forwarding history would undo the feature.

### C.3 · A number the backend already sends and the window discards

`TurnEvent::ToolFinished` carries `tokens` — *"what this result will cost on
every remaining turn of the session"* (`session.rs:710`). `figycode-session.ts`
handles `toolFinished` and never reads the field.

It is the number `tools/output.rs` is built around — *a tool result is a
permanent subscription* — and the tool row is the one place a person could
watch the subscription being taken out. It costs nothing to show: it is on the
wire, computed, and thrown away.

---

## Part D · What follows

Four steps. Each leaves the tree working and is shippable alone. **Nothing in
`COST.md` phases 2–10 should start before step 3 lands**, because each of those
phases ends with *"measure, and revert if it did not move"*, and the
measurement is the thing being repaired here.

### 1 · One convention, enforced at the parser

- Delete `input_tokens`, `cached_tokens` and `cache_read_input_tokens` from
  `from_json`. Read the format's own names only.
- `cached` comes from a **named list of spellings that mean a subset of
  `prompt_tokens`**, with that invariant written above it — not a fallback
  chain. Seed it with the spellings we have actually seen in a response.
- An unrecognised cache shape is **unreported**, not zero, and the status bar
  shows `cache —` rather than `cache 0%`.
- `Usage` becomes `Option`, or carries `reported: bool`. Absent usage is
  estimated and marked, never silently zero.
- `hit_rate` clamps at 100 with a `debug_assert`, which should be unreachable.
- `ProviderModel` keeps its three price fields. No fourth.

The test that matters is not a unit test per branch. It is a **fixture per
shape of `usage` block**, not per vendor — cache nested under
`prompt_tokens_details`, cache at the top level, cache as a hit/miss pair, no
cache fields, and no `usage` at all. Each a response actually recorded off the
wire; each asserting the same conversation costs what it should and reports a
hit rate in the right decade, or honestly reports none.

Shapes, because a vendor list in a test file is a vendor list in the product.
A new endpoint is covered the moment its shape is, and if it brings a sixth
shape, the fixture that catches it is the one asserting an unknown shape reads
as unreported.

### 2 · Every model request is recorded

- `record` moves out of the step loop's three call sites, or gains three more.
- The error path records what arrived, marked `estimated` — the same column
  A.3 needs, which is why these are one piece of work.
- `compact` and `name_it` write rows with their own `Surface`, so `/usage` can
  show `summarising — $0.51` as a line rather than folding it into turns.
- `over_budget` then sees the real total, which is the point: a budget that
  ignores the most expensive request in the system is not a ceiling.

### 3 · The meter tells the truth while it runs

- `TurnEvent::Turn` carries message-level running totals alongside the step's
  own, since the session already accumulates `spent` and the arithmetic is the
  same one level up.
- The frontend sums `input`/`cached`/`output` across steps exactly as it
  already sums `costUsd`.
- The running line reads `messageOutput + streamed / 4` — the measured part
  plus the live part, so it keeps moving mid-step instead of freezing, and
  holds rather than drops while a tool runs.
- `streamed` counts `ToolArguments` deltas too.
- `delegate.rs` forwards a sub-agent's per-step usage to the parent's running
  total, so the meter moves during the longest thing the window does. Numbers
  cross the context firewall; messages do not.
- The tool row shows the `tokens` its `ToolFinished` event already carries.
- The status bar's cache figure becomes the session's, not the last step's.

### 4 · `agent_test_cache`, and the gate

`COST.md` phase 1 specifies this command: send the same prefix twice, report
what the second was charged, keep the failure rather than falling back
silently. It is listed there as one bullet among a dozen. After steps 1–3 it is
**the** bullet.

The constraint makes it more valuable, not less. Under one wire format the
question is no longer *which convention is this* but **does this endpoint cache
at all, and does it say so in a way we read** — and that cannot be answered
from a list, because the harness accepts endpoints nobody here has heard of.
It has to be answered by asking the endpoint.

One command, run per configured model. **It belongs in the model settings
row**, beside the key test, rather than buried in `/usage`: it is a property of
a configuration, answered once when that configuration is set up, not a figure
that moves. That placement is also what makes the whole vendor question
somebody else's — a user who points Figy at something we have never seen gets
a real answer about it in the place they added it.

---

## What this changes about `COST.md`

The levers are still the right levers. Three amendments, and the third is the
large one:

1. **Phase 1's gate is a step later than it reads.** Its four gate questions —
   hit rate, `reads_deduped`, steps per message, `$ per completed task` — are
   answered from columns that are wrong on at least one endpoint we ship
   against. Steps 1–3 are a prerequisite for the gate, not a parallel track.

2. **Phase 1 gains one task it does not have:** a turn with no reported usage
   must be distinguishable from a free one. It sits naturally beside the
   cancelled-turn work it already specifies.

3. **Phase 3 — explicit cache breakpoints — largely closes, and the constraint
   is what closes it.** Explicit breakpoints are not part of the format. Where
   an endpoint accepts them it is a non-standard extension, so building the
   harness around them would be building it around particular endpoints — the
   thing the constraint exists to stop. Meanwhile caching in this format is
   **automatic**, needs no field, and rewards exactly one thing: a long, stable,
   byte-identical prefix. The harness already has that, deliberately, and pins
   it with a test — frozen system prefix, append-only history, an offered tool
   set that only grows.

   So phase 3 stops being *"either the largest item in this document or already
   closed"* and becomes: **verify with `agent_test_cache`, and build nothing.**
   The lever we would have built is one we already pulled, by writing the
   history the way we did.

This is a real saving and it came from a product decision rather than from any
code. Worth noticing: the cheapest way to close the largest item in a cost
programme was to narrow what we support.

One thing this document does **not** change: the recommendation that the router
stays off, and that `$ per completed task` is the number every decision rests
on. If anything, Part B strengthens the second — a task's cost includes the
compaction it triggered, and that has never been part of any figure we have
shown anyone.

---

## What is deliberately not here

- **A second wire format, for anybody.** That is the constraint, and this
  document is built on it. An endpoint that cannot report usage this way is an
  endpoint whose turns are marked *estimated* — not a reason for a `Convention`
  enum. If that decision is ever reversed, this section is where it gets
  reopened.
- **A list of supported providers, anywhere.** Not in the parser, not in the
  settings screen, not in a test file. The harness supports the format. The
  only per-endpoint knowledge it keeps is the set of cache-key spellings in
  A.2, which is a list of *field names*, not of vendors, and is safe because
  every entry means the same thing.
- **A token counter of our own.** Counting locally to check the provider's
  arithmetic is a tokeniser per model family, permanently out of date, to
  second-guess the only figure anybody is actually billed on. The provider's
  count is the truth; our job is to read it correctly — and where it is absent,
  to say so rather than to invent one and present it as measured.
- **Reasoning tokens as a separate line.** `completion_tokens_details.
  reasoning_tokens` is a subset of `completion_tokens` and already billed
  inside it, so nothing is being lost. It is a breakdown, not a correction, and
  it belongs with `/usage`'s presentation rather than with this.
- **Changing the compaction threshold.** 85%, late and once, is argued in
  `COST.md` and nothing found here disputes it. Knowing what it costs is a
  precondition for that conversation, not an opening move in it.

---

## The honest ending

The constraint took this document from four parts to three and a half, and
took `COST.md`'s most expensive proposed phase off the table. What is left is
small: a parser that reads one convention and admits when it cannot, three
requests that should be written down, and a meter that should show this turn
rather than the last one.

If `agent_test_cache` then comes back healthy on every endpoint anyone actually
configures, the right next move is `TASKS.md` §7 — the editor panel, which is
the thing the product exists for.

That is a perfectly good result and it is not knowable today, because the
figure that would tell us reads `0%` both when an endpoint did not cache and
when it cached perfectly and said so in words we do not read.
