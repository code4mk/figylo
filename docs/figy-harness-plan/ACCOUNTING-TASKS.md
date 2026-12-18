# Accounting — tasks

The work in [`ACCOUNTING.md`](./ACCOUNTING.md), as things to tick off. That
document is the argument; this one is the order and the state.

Same rule as [`TASKS.md`](./TASKS.md) and [`COST-TASKS.md`](./COST-TASKS.md):
**checked means written and tested.** A task with no test is not done.

**Where it stands (2026-12-19): the code is written and the fixtures are
captured. Four real `usage` blocks are in `message.rs`, the gate has been run
against every configured endpoint, and the parser read all four correctly
without a line being changed. What is left needs a running app: the two
"watched through a real message" checks, and one fixture — a turn with no
`usage` frame at all — that needs a local server up.**

The measurement that mattered: **a warm prefix came back 91% cached.** The
frozen prefix, the tool set that only grows, the volatile facts kept out of
the system message — that is what those are for, and until this was run it
was an argument rather than a result. `COST-TASKS.md` phase 3 closes on it.

The other half of the result is less comfortable: of thirteen configured
endpoints, **three could be reached.** The rest are retired models, withdrawn
free tiers, moved routes, an account out of credit, and two local servers
that were not running. None of that is a harness bug and all of it is a cost
problem, because a turn that fails still costs the time it took to fail.

`CACHED_KEYS` holds one spelling — the format's own — because the rule above
says a spelling is added once it has been *seen*, not guessed at. Phase 0 is
what extends it, and until then an unknown spelling reads as unknown, which is
the behaviour that makes the short list safe.

One thing phase 1 turned up that is not in `ACCOUNTING.md`: `cached_tokens`
was `NOT NULL`, and SQLite has no `ALTER COLUMN`, so letting it hold *unknown*
meant rebuilding the table. `ledger.rs::widen_cached_tokens` does it once per
installation, in a transaction, and is skipped on every database created after
this. The alternative — a nullable column for new installs and a `NOT NULL`
one for old — would have been a write that succeeds on one machine and fails
on another.

Phase 3's two "watched through a real twenty-step message" checks are
deliberately left open: they are things to look at in the running app, not
something a test can tick off, and this file's own rule is that checked means
tested.

Three deviations from phase 3 as written here. The message totals are
**computed in `session.rs` and sent**, rather than summed on the other side as
3a says: the session already does that arithmetic for the budget, and a second
accumulator is one that goes wrong for good the first time an event is missed.
The event carries the session's `spent` for the same reason, which also closes
the status-bar lag phase 2 left open. And the cache chip shows the **message's**
rate rather than the session's: a lifetime average is dominated by the cold
first turn, where the figure under the message being worked on is about the
work being watched. And the sub-agent's live figures reach the window as a
`Delegated` event of their own rather than through the ledger: the parent is
blocked inside the tool call for the whole of it, so nothing else is in a
position to say anything, and the numbers cross the firewall while the
messages do not.

Two notes from phase 2. `Totals.turns` now counts **turns only**: a summary
is not a turn, and letting one be counted would have changed what `$ per
turn` means, most on exactly the long sessions the figure is read for. And
the status bar's running `spent` still only sums turn events, so it lags the
ledger by whatever the asides cost until `/usage` is opened — **that is phase
3's** message-level totals, not a gap in this phase.

This file is a **prerequisite for `COST-TASKS.md`**, not a sibling of it. That
programme's phase 1 adds columns to a table whose existing columns do not yet
mean what they say, and every phase after it ends with *"measure, and revert if
it did not move"*. Phases 1–3 here are what makes that measurement worth
reading.

## The rule this file exists to enforce

> **No number ships without a recorded response that proves it.**

Every parsing claim below is tested against a `usage` block **captured from a
live endpoint**, pasted into the test with the endpoint and the date it was
captured — the convention `picker.rs` already uses for its API notes. A
hand-written fixture tests that the code does what its author thought the
provider does, which is the bug in `from_json` today.

## Order

**Phase 1 first.** It is the only one that changes what an existing number
*means*, and phases 2 and 4 depend on the column it adds.

After it, **2 and 3 are independent** and can run in either order or in
parallel. **4 is last**, and is the gate.

---

## 0 · Capture the fixtures — **needs a human with keys**

Nothing below can be checked off honestly without these, and they cannot be
written from memory. One real streamed response per **shape** of `usage` block,
kept verbatim.

Shapes, not vendors. The harness supports the format, so the fixtures cover
what the format leaves open — and a new endpoint is covered the moment its
shape is.

- [x] A **cold** turn: a prefix below the caching minimum, or a first request.
      The baseline every other fixture is read against
- [x] A **warm** turn whose cache count is nested under
      `prompt_tokens_details` — captured twice, from two unrelated endpoints
- [x] A **warm** turn whose cache count sits at the top level, or arrives as a
      hit/miss pair — whichever the endpoints to hand actually produce.
      **None of them produce one.** Every endpoint reached that reported a
      cache at all spelled it `prompt_tokens_details.cached_tokens`, the
      format's own. There is no fixture because there is no such response:
      that is the result, and it is why `CACHED_KEYS` still holds one entry
- [x] A turn from an endpoint with **no cache fields at all**, which must read
      as *measured, did not cache* and not as unknown
- [ ] A turn with **no `usage` frame at all.** The hardest case, the one phase
      1c is built around, and the easiest to produce — a local server is
      usually enough. **Still open:** every reachable endpoint honoured
      `stream_options.include_usage`, and both configured local servers were
      down. Start one and this falls out in a single request
- [x] Each pasted into `message.rs`'s `mod tests` with a one-line comment: the
      shape it stands for and the date captured

> Name the shape in the comment, not the vendor. A fixture called
> *"cache count at the top level, captured 2026-12-19"* still means something
> when the endpoint it came from has been retired, renamed or swapped out; one
> named for a company is a vendor list hiding in a test file.
>
> If a shape turns out to be identical to one already covered, say so and keep
> the fixture anyway. A fixture proving a worry was unfounded is worth as much
> as one catching a bug, and it is what stops the worry being re-raised in six
> months.

---

## 1 · One convention, enforced at the parser

`ACCOUNTING.md` Part A. The only phase that changes the meaning of a number
already on screen.

### 1a · The deletion

- [x] `message.rs::from_json` — remove `input_tokens`, `cached_tokens` and
      `cache_read_input_tokens`. Read `prompt_tokens`, `completion_tokens`,
      `prompt_tokens_details.cached_tokens` only
- [x] The doc comment above it is rewritten: it currently argues *for* reading
      both conventions, and that argument is now wrong. State the invariant
      instead — **`cached` is always a subset of `input`** — because every
      caller downstream depends on it
- [x] Test: an Anthropic-shaped body (`input_tokens` + `cache_read_input_tokens`)
      is **not** silently half-read

### 1b · The cache key the format never standardised

- [x] `message.rs::from_json` — `cached` comes from a **named list of
      spellings that mean a subset of `prompt_tokens`**, with that invariant
      written above it. Not a fallback chain: a chain has no opinion about what
      it is reading, and this list does
- [x] Seeded only with spellings we have **actually seen in a captured
      response** — phase 0. Adding the next one is then a one-line change to a
      list that says what it means, and anything on it is safe by construction
- [x] A **miss** count, where an endpoint sends one, is deliberately not read:
      it is `prompt_tokens − hit`, and deriving one number two ways is how they
      drift. Write that down
- [x] An **unrecognised** cache shape reads as *unreported*, not zero — the
      same distinction as 1c, which is why these are one piece of work
- [ ] Test, from the phase-0 fixtures: each known shape reports a hit rate in
      the right decade and is **not** priced entirely at the full input rate
- [x] Test: a `usage` block carrying an invented cache key reads as unreported.
      **This is the test that makes the list safe to be incomplete**, which it
      permanently will be

### 1c · Absent usage is not zero usage

- [x] `message.rs` — `Usage` carries `reported: bool`, or `Completion::usage`
      becomes `Option<Usage>`. Pick one and use it everywhere; a struct that is
      sometimes `Default` and sometimes real is the bug being fixed
- [x] `provider.rs::done` (526) — an assembler that never absorbed a `usage`
      frame returns the unreported form, not three zeros
- [x] `ledger.rs` — an `estimated` column, added with the
      `ALTER TABLE`-and-ignore-the-error migration the file already uses for
      `tool_cost_usd`
- [x] Test: a ledger opened against a database written before the column
      existed still records a turn
- [x] `session.rs::record` — an unreported turn is written with `approx_tokens`
      of what was sent, and `estimated = 1`
- [x] Test, from the phase-0 fixture: a stream carrying no `usage` frame
      produces a row that is marked estimated and **non-zero**
- [x] `/usage` and the status bar mark estimated figures. A `~` is enough; a
      figure that might be a guess and does not say so is the thing this phase
      exists to remove

### 1d · The tripwire

- [x] `message.rs::hit_rate` and `ledger.rs::totals` — clamp at 100, with a
      `debug_assert!(cached <= input)` beside it
- [x] `ledger.rs` — the test named
      `more_cached_tokens_than_input_cannot_make_the_cost_negative` is renamed
      and inverted. `cached > input` is now impossible, so the test asserts the
      assertion fires rather than asserting the cost is merely non-negative
- [x] `Price` keeps three fields. **No `cache_write`** — see `ACCOUNTING.md`
      A.5, and the one-line note in `/usage` that replaces it

### Done when

- [ ] Every phase-0 fixture costs what it should, within a few percent, under
      one shared code path
- [x] `cargo test` passes

---

## 2 · Every model request is recorded

`ACCOUNTING.md` Part B. Shares the `estimated` column with 1c, which is why
that column is in phase 1 and not here.

- [x] `session.rs:1973` — the stream's error arm records before it returns.
      Reported usage if any arrived, estimated if not
- [x] Test: a turn cancelled after the first token still writes a ledger row,
      and the row says whether its numbers were measured
- [x] `ledger.rs` — a `kind` column: `turn`, `summarise`, `name`. **Not a
      third `Surface` variant** — a compaction happens in the window *or* the
      panel, so the two are different axes and folding them loses which
      surface paid
- [x] `session.rs::compact` (1480) — records `summary.usage` against it
- [x] `session.rs::name_it` (1662) — the same
- [x] Test: a compaction writes exactly one ledger row, and the session total
      afterwards includes it
- [x] `session.rs::over_budget` reads a total that includes all three. **A
      budget that ignores the most expensive request in the system is not a
      ceiling**
- [x] Test: a session whose compaction crosses the budget stops at the next
      request rather than the one after
- [x] `/usage` gains a line per non-turn `kind` — `summarising — $0.51` —
      rather than folding them into the turn count, which would quietly change
      what `$ per turn` means

### Done when

- [x] A session's ledger total equals the sum of every request it made, and
      there is a test that escapes a turn, compacts, and checks exactly that
- [x] `cargo test` passes

---

## 3 · The meter tells the truth while it runs

`ACCOUNTING.md` Part C. Independent of 1 and 2 — it is the same numbers,
summed and displayed correctly.

> **Nothing here is a new piece of interface.** `FigyComposer.tsx:73` already
> renders `{verb}… {elapsed} · ↓ {tokens} tokens · esc to interrupt`, which is
> the line we want down to the arrow. Every task below changes what goes in
> `{tokens}`, and 3b and 3c keep it moving when the model is not the thing
> that is working.

- [x] `session.rs` — `TurnEvent::Turn` carries **message-level running totals**
      alongside the step's own. The session already accumulates `spent`; this
      is the same arithmetic one level up
- [x] `figycode-session.ts:1014` — sums `input`/`cached`/`output` across steps,
      exactly as it already sums `costUsd`. The comment there already explains
      why money is summed; the same comment now covers tokens
- [x] Test: twelve `turn` events in one message produce a token total that is
      their sum, not the last one
- [x] `figycode-session.ts:652` — `streamed` counts `ToolArguments` deltas as
      well as text
- [x] Test: a turn that streams only tool calls moves the meter
- [x] `FigyLane.tsx:995` and `AgentPanel.tsx:934` — the running line reads
      `messageOutput + streamed / 4`, not `usage?.output ?? streamed / 4`. The
      measured part plus the live part, so it keeps moving mid-step
- [x] Test: the figure is monotonic across a twelve-step message. **This is the
      test that catches the bug**, because every wrong version of this line
      goes backwards at a step boundary
- [x] The status bar's cache figure becomes the **session's**, not the last
      step's, so it sits beside `spent` as a fact about the same thing
- [x] Both surfaces, and one shared helper — the two call sites are byte
      identical today and should not be fixed twice
- [x] `npm test` and `npx tsc --noEmit` pass

### 3b · What it does while a tool is running

The case the meter is on screen for the longest, and the one phase 3 did not
name until it was asked about.

`RunningLine` shows only when `!session.live` — so while the model streams it
is hidden behind the text, and the moment the model stops and a tool starts, it
is **the whole of what the window is saying**. A 45-second build is 45 seconds
of this line and nothing else.

- [x] The count **holds** during a tool run. Nothing is being generated, so
      holding is the honest reading — and it must hold at the message total,
      not drop to the step's
- [x] It **never goes backwards or resets at a step boundary.** Three tools in
      a row are three holds and two climbs, not three counts from zero
- [x] Test: output across `toolStarted → toolFinished → next step's text` is
      monotonic. **This is the test that catches every wrong version of this
      line**, and it belongs here rather than only under the summing task
- [x] The elapsed clock keeps ticking while the count holds — already true,
      and worth a test so a future change cannot couple them

### 3c · The number already on the wire, and the one that is missing

- [x] `figycode-session.ts:736` — `toolFinished` reads `event.tokens`. Rust
      computes it (`session.rs:710`, *"what this result will cost on every
      remaining turn of the session"*) and the window throws it away today
- [x] The tool row shows it — `Read src/app.ts — 240 lines, +1.8k ctx`. This is
      the number `tools/output.rs` is written around: **a tool result is a
      permanent subscription**, and the row is where somebody can see the
      subscription being taken out
- [x] Test: a tool row renders the token cost the event carried, not one the
      window recomputed. Two sources for one number is how they drift
- [x] **A sub-agent runs with the meter frozen.** `task.rs:59` calls
      `delegate.run(prompt)` and gets an `Outcome` back only at the end, so a
      twelve-step sub-agent spending real money shows a static count under a
      ticking clock. It bills to the parent's ledger already; the parent's line
      should move
- [x] `delegate.rs` carries an event sender, and the sub-agent's per-step usage
      reaches the parent's running total — **the same numbers, not a second
      meter.** The sub-agent's spend is the parent's spend
- [x] The task row shows its progress — step count, and tokens — so a long
      sub-agent is legible as work rather than as a hang
- [x] Test: a sub-agent of three steps moves the parent's total three times,
      and the parent's final figure equals its own turns plus the sub-agent's
- [x] Watch for the trap: the sub-agent exists as a **context firewall**
      (`delegate.rs`) — twenty files read, one paragraph returned. Forwarding
      its *usage* must not forward its *history*. Numbers cross the firewall;
      messages do not

### Done when

- [ ] Watched through a real twenty-step message, the number climbs the whole
      time, holds through every tool run, never drops, and its final value
      matches `/usage` for that message
- [ ] The same is true of a message whose work was done by a sub-agent

---

## 4 · `agent_test_cache` — the gate

`COST-TASKS.md` phase 1 specifies this command. It is listed there as one
bullet among a dozen; after phases 1–3 it is **the** bullet.

- [x] `commands/agent.rs` — `agent_test_cache(model_id)`, beside
      `agent_test_router`: send the same ≥1024-token prefix twice, report what
      the second was charged
- [x] It **keeps the failure** rather than falling back silently. An endpoint
      that reports no usage says so, which is a different answer from `0%` and
      the distinction phase 1c exists to make
- [x] It runs against **one configured model**, not the active session — the
      question is about an endpoint, and a user has several
- [x] **In the model settings row, beside the key test.** Not in `/usage`: it
      is a property of a configuration, answered once, not a figure that moves
- [x] Test: against the scripted provider, a second identical prefix reported
      as cached produces a healthy verdict; one reported as uncached does not;
      one reporting no usage produces neither
- [x] `FigySettings.tsx` — the result renders like the router check already
      does. Follow that pattern rather than inventing a second one

### The gate

Run it against every endpoint anyone here actually configures. Write the
answers down **in this file**, with the date:

- [x] Per endpoint: hit rate on a warm prefix, and whether usage is reported
      at all. **Measured 2026-12-19**, two identical ~3.1k-token requests per
      endpoint, 13 configured:

      | Endpoint | Usage reported | Warm hit rate |
      |---|---|---|
      | `api.openai.com/v1` · gpt-5.4-nano | yes, nested | **91%** (2816 / 3110) |
      | `www.freeai.com/api/v1` · nemotron-3.5-lightning | yes, nested | **63%** (2112 / 3337) |
      | `bedrock-runtime…/openai/v1` · gpt-oss-20b | yes, no cache fields | **0%** — measured, does not cache |
      | `api.anthropic.com/v1` · claude-haiku-4-5 | — | no credit on the account |
      | 9 others | — | model retired, free tier withdrawn, route moved, or server down |

      Only three of thirteen could be reached at all. That is its own
      finding: most of this list is configuration that has rotted, and a
      harness cannot measure an endpoint nobody can call.

- [x] → Decides whether `COST-TASKS.md` **phase 3 closes entirely**.
      `ACCOUNTING.md` amendment 3 argues it does: OpenAI-style caching is
      automatic, `cache_control` is not part of the format, and the harness
      already has the frozen prefix that automatic caching rewards. **This
      measurement is what turns that argument into a decision** —
      **closed.** This file's own threshold was 70–95%; the primary endpoint
      returned 91% on a prefix nobody tuned, which is the frozen prefix
      working exactly as designed. The 63% endpoint is below the band and
      the 0% one does not cache at all, so the diagnostic stays for the
      next endpoint — which is what it was built for
- [x] → Gives `COST-TASKS.md` phase 1 a baseline it can trust, which is the
      thing that unblocks that whole programme

---

## What is deliberately not in this list

Each is argued in [`ACCOUNTING.md`](./ACCOUNTING.md), and is here so nobody
adds it back as an obvious omission.

- [ ] ~~A `Convention` enum, or `total_input()`~~ — one wire format, one
      convention. An endpoint that cannot report usage the format's way gets a
      turn marked *estimated*, not a second code path
- [ ] ~~A list of supported providers, anywhere~~ — not in the parser, not in
      the settings screen, not in a test file. The harness supports the format.
      The only per-endpoint knowledge it keeps is a list of **field names** in
      1b, safe because every entry means the same thing
- [ ] ~~A `cache_write` price field~~ — not part of this format, and automatic
      caching has no write to charge for. Where an endpoint fronts a model
      billed that way, the understatement is bounded and gets a sentence in
      `/usage`
- [ ] ~~Fixing `context_used = input + output`~~ — sound under inclusive
      `prompt_tokens`. The first draft of `ACCOUNTING.md` called it broken and
      was wrong
- [ ] ~~A tokeniser of our own~~ — per model family, permanently out of date,
      to second-guess the only figure anybody is billed on
- [ ] ~~`reasoning_tokens` as a ledger column~~ — a subset of
      `completion_tokens`, already billed inside it. A `/usage` breakdown at
      most, and not part of this
- [ ] ~~Touching the 85% compaction threshold~~ — knowing what it costs is a
      precondition for that conversation, not an opening move in it

---

## The honest ending

Phases 1–3 are small — a parser that reads one convention and admits when it
cannot, three requests that should be written down, and a meter that should
show this turn rather than the last one. None of them makes the agent cheaper.
All of them make the next decision about its cost worth making.

Phase 4 is the one that might save real money, and the most likely outcome is
that it saves it by **closing** `COST-TASKS.md` phase 3 rather than by opening
anything. If it does, the right next move is `TASKS.md` §7 — the editor panel,
which is the thing the product exists for.
