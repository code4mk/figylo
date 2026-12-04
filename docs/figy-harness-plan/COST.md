# What a turn costs, and how to make the harness cost less

> **The agent is built. The thing that decides what it costs is not.**
> [`../CODE-AGENT.md`](../CODE-AGENT.md) argued the economics and the loop
> honours them — frozen prefix, append-only history, capped tools, one late
> compaction. That is the *discipline*. This document is the **programme**:
> what to build next, in the order that pays, with each step verified by the
> ledger rather than by the argument that it ought to work.

It is written to be disagreed with. Where a saving is a guess it says so, and
where a lever is cheaper to *measure* than to build, measuring first is the
recommendation.

---

## The two numbers, and why both halves matter

The bill for a task is, near enough, a product:

```
cost  ≈  (round trips the task takes)  ×  (what the conversation weighs at each one)
```

`CODE-AGENT.md` is almost entirely about the right-hand factor — caching, tool
output, compaction — and it is right that it dominates. But a product has two
factors, and **the left one is the cheaper to improve and the one this project
has barely touched.**

For the 30-turn window session it models:

```
input   ≈ 30 × ~32K  ≈  975,000 tokens      97% of the volume
output  ≈ 30 × ~700  ≈   21,000 tokens
```

Those 30 round trips are not 30 user messages. They are **model round trips**:
a message that reads four files, greps twice and then edits is seven of them,
and each one re-sends everything said so far. So:

- **Halving the weight of the conversation halves the bill.** Hard, and most
  of this document.
- **Halving the number of round trips halves it too.** Often a prompt line and
  a `for` loop.

The harness controls both. It is the only thing that does.

---

## Where we actually are

Read out of the code on 2026-12-01, not out of the plan:

| Already built | Where | Worth noting |
|---|---|---|
| Frozen system prefix | `session.rs` — `system` is a `String` set in `new`, no mutator | Pinned by a test: `the_system_prompt_is_the_same_bytes_on_every_turn` |
| Append-only history | `message.rs` — no mutating methods; `ToolCall::arguments` kept as raw bytes | The subtlest cache bug in an agent, already closed |
| Offered tool set grows, never shrinks | `session.rs::offer` | A stable picker answer rebuilds nothing |
| Every tool capped, every cut announced | `tools/output.rs` + per-tool constants | `read` 200/2000 lines, `grep` 40/200, `bash` 40 head + 80 tail, `git` 300 diff lines |
| Late, single compaction | `session.rs` — 85%, keep 2 turns, never the first request | At a task boundary only, which is the one safe moment |
| **Retry only before the answer starts** | `provider.rs` | Already the cost-correct policy: a mid-stream drop is reported, not replayed and re-billed |
| Interrupt answers every outstanding call | `session.rs` | A dangling call is a conversation no provider will take |
| Per-turn ledger | `ledger.rs` → SQLite `turns` | input, cached, output, cost, tool calls, largest tool result, wall ms |
| Window breakdown | `session.rs::breakdown` → `/context` | Including the five heaviest tool results, by name |
| Budget ceiling | `SessionConfig::budget_usd`, checked **before** a request | Covers sub-agents, because they bill to the parent |
| Sub-agent as a context firewall | `delegate.rs` | Twenty files read, one paragraph returned, read-only, 12 steps |
| Delta-context, in the panel only | `figycode-panel.ts::seedContext` | "Only what changed" — the right idea, in one of two surfaces |
| `bash_wait` instead of polling | `tools/bash.rs`, both preambles | The one round-trip lever already pulled, and it is the model of what Part A is for |

**This is a good starting position.** The cheap mistakes are not being made.
What follows is the next 2–5×, and most of it is in places nothing currently
looks.

---

## The six things we cannot currently see

A cost programme that starts with a feature is a guess. Ours starts with six
missing numbers, because most of the levers below are only worth building if
the number says so.

| Question | Why it is unanswerable today |
|---|---|
| **Is prompt caching on at all?** | `provider.rs::body` sends `model`, `messages`, `stream`, `stream_options`, `tools`, `tool_choice` — and no `cache_control`. On an OpenAI-style endpoint caching is automatic and fine. On an Anthropic-style one it is **opt-in**, and without the field the hit rate is zero while everything looks like it works. |
| **How many round trips a task takes** | Nearly answerable: `turn` increments once per user message (`session.rs:1047`) and `record` writes a row per *step*, so `COUNT(*) GROUP BY session_id, turn` is steps-per-message **today**. Nothing reads it. |
| **How much of what we read, we have already read** | Nothing tracks `path → ranges`. `TASKS.md` §2 has the box unticked. |
| **What one completed task costs** | The ledger's unit is a turn. `$ per completed task` — named in `CODE-AGENT.md` as the number every decision rests on — has never been measured, because nothing marks where a task ends. |
| **What cancelled and failed turns cost** | They are **not recorded at all.** The error path in `send` emits `Failed` and returns without calling `record`, so a turn the user escaped out of — input already charged — is invisible to `/usage` and to the budget. Escape is pressed often in agent work; this is not a rounding error. |
| **What the tool schema weighs** | `picker.rs` says "about 3.8K". `agent_tools()` already returns every schema; nothing counts them. |

> **Part D is instrumentation, and it is not optional. It is also small** —
> three columns, one marker, one command, one replay test — **and it comes
> first.**

---

## Part A — Fewer round trips

The neglected factor. Every item here reduces how many times a task goes round
the loop, and a round trip costs the whole conversation.

### A1 · Ask for several things at once

**The largest single round-trip lever, and it is a prompt line.**

The loop already supports it: `completion.tool_calls` is a list, and
`session.rs` runs `for call in &completion.tool_calls`. Four reads asked for in
one assistant message are **one** round trip. Four reads asked for one at a
time are four, and the fourth re-sends the first three's results.

Neither preamble says so. `FigyCodeModal.tsx` and `figycode-panel.ts` tell the
model to be brief, to pass `why`, to use `todo_write` and not to poll — all
correct, and nothing about batching. So the model does what models do
unprompted, which is one call at a time.

What to add, to both preambles:

> When you need several things that do not depend on each other — three files,
> two searches, a read and a `git_status` — ask for them in one message rather
> than one at a time. Each message is a whole round trip that re-sends this
> conversation. Only chain calls when the second genuinely needs the first's
> answer.

Cheap to try, cheap to measure (A1's number is `tool_calls` per row, already
recorded), and reversible. **Do this one first among the levers, because it is
an afternoon and it is the only one that pays immediately.**

The honest caveat: a model asked to batch will sometimes batch things it should
have chained, reading a file it would not have wanted after seeing the first
result. That is a few hundred wasted tokens against a saved round trip of tens
of thousands. The trade is lopsided in our favour, but it is a trade, and the
`reads never used` count is worth watching after this ships.

### A2 · Run independent calls concurrently

The same `for` loop, executed in parallel for read-class calls.

**This is a latency lever, not a token lever** — the round trip was already one
either way. Saying so plainly matters, because it is the kind of change that
gets credited with a saving it did not make. Four reads at 40ms each become
40ms instead of 160ms; the bill is identical.

Build it anyway, after A1, because A1 makes batches common and a serial batch
is a visibly slow one. The rules:

- **Read-class only** (`ToolClass::Read`). `write`, `exec` and `net` stay
  serial and in order — two edits to one file racing is a corrupted file, and a
  permission card for a command that already ran is a lie.
- **Results are written to history in the order the model asked**, never in
  completion order. The history is the cache prefix; ordering it by a race is
  the one thing this codebase refuses to do.
- **One cancel receiver**, as now, so Escape still lands during the batch.

### A3 · A refused or malformed call is a wasted round trip

Three of them in the loop today, each costing a full re-send to recover from:

| Waste | Today | Proposal |
|---|---|---|
| Malformed arguments | Answered with `read: the arguments were not valid JSON (…)` and the model tries again | Include the *schema's* required fields in the error. One line, and the retry stops being a guess |
| A tool that does not exist | `no tool called 'serach'` | Add the nearest name: `no tool called 'serach' — did you mean 'search'?` The same courtesy `CODE-AGENT.md` already asks for on file paths |
| A declined permission | The model is told no, and often re-asks in a different shape | Say what *would* be allowed in this mode, so the next call is a working one rather than a second refusal |

None of these is big on its own. Together they are the difference between an
error that costs one round trip and one that costs three.

### A4 · Stop a loop that is not going anywhere

`MAX_STEPS` is 40 for a person's turn and 12 for a sub-agent, which is a bill
rail and a good one. What it does not catch is the *shape* of a stuck agent:
the same call, with the same arguments, three times.

A cheap detector in the loop — a hash of `(name, arguments)` per turn — and on
the third identical call, answer it with the previous result plus one line:

```
This is the third identical `read src/main.rs:1-200` this turn. The result
has not changed. If it is not answering the question, try a different approach.
```

That costs nothing and it catches the failure mode that spends forty steps.

### A5 · Already done, and worth naming as the model for all of this

`bash_wait` exists because a model with only `bash_output` polls it, and a
four-minute build became forty round trips each re-sending the conversation to
say "still running, 7 lines". That fix is the template: **find the thing the
model does in a loop, and give it one call that waits.**

---

## Part B — A lighter conversation

The context-engineering half. One new module, so the decisions stop being
spread across four files and three conventions:

```
agent/context/
  mod.rs       the Engine: what this message carries, and what it may admit
  cache.rs     breakpoints — where the prefix is pinned
  files.rs     the file-state map — what we have already been given
  card.rs      orientation — the repo card, and per-message deltas
  summary.rs   compaction that keeps its anchors
```

`session.rs` keeps the loop and loses the policy. `Breakdown` moves to
`context/mod.rs`, where the thresholds that act on it already want to live. The
engine is a **struct the session owns**, not a trait — there is one
conversation and one answer to "what does this message carry". The seams that
genuinely need a trait (`Provider`, `Picker`, `Delegate`) already have one.

### B1 · Explicit cache breakpoints

**Potentially the largest single win in this document, and possibly worth
nothing. One command tells you which, in an afternoon.**

`CODE-AGENT.md` already names the four positions:

```
[1] tool definitions + system prompt        frozen for the session
[2] repo card / project rules               frozen per session
[3] last compaction boundary                moves rarely
[4] rolling, two user turns behind the head moves often
```

Nothing emits them. The proposal:

```rust
pub struct Pin { pub after: usize, pub ttl: Ttl }   // index into messages
pub struct TurnRequest { pub messages: …, pub tools: …, pub pins: Vec<Pin> }
```

`provider.rs` translates `pins` into whatever the endpoint wants — Anthropic's
`cache_control` on the last content block before each pin, nothing at all for
an endpoint that caches automatically — and a provider that does not understand
them ignores them. **The session decides where; the provider decides how.**
That split is the one that survives the next provider.

Three rules, each a thing that goes wrong without it:

- **Four maximum**, and `[1]` and `[2]` are never spent on anything else.
- **The rolling pin moves on a user turn, never on a tool round trip.** A pin
  that advances mid-turn pays a write per tool call and reads it once — the
  failure mode that makes explicit caching *more* expensive than none.
- **`ttl: 1h` in the window, 5-minute in the panel.** The window's turns are
  minutes apart and a 2× write buys an hour; the panel's whole session is often
  shorter than the TTL it would pay double for.

| If the hit rate today is | Then |
|---|---|
| 70–95% | Caching is automatic here and working. Pins change nothing. **Skip this**, and put the check in `/context` so the next endpoint's silence is visible. |
| ~0% with a stable prefix | Every input token is at 1×. Pins take the cached share to 0.1×. On the 975K-token session that is roughly **$2.90 → $0.90**. |

The second row is a hypothesis, not a finding. Nobody has looked.

### B2 · The file-state map

The unticked box in `TASKS.md` §2, with the clearest arithmetic in the
document:

> Asked for a range it already has, unchanged, answer
> `already in context (lines 40–120)` — ~8 tokens instead of 800.

**It lives in the session, not in `ToolContext`.** It is a fact about *this
conversation*, and `ToolContext` is handed to a sub-agent whose conversation is
thrown away — a shared map would have the parent believing a sub-agent's read
was in its own window.

```rust
pub struct Seen { ranges: Vec<(u32, u32)>, len: u64, mtime: SystemTime, call: String }
pub struct Files { seen: HashMap<PathBuf, Seen> }
```

Four rules to make it safe:

1. **Stat before answering.** `len` *and* `mtime`, both, on every read, with no
   fast path. A stale "already in context" is the agent confidently describing
   a file that no longer says that.
2. **Our own writes invalidate immediately.** `edit`, `write`, `move`, `delete`
   drop the entry on the way out, before the next stat, so an edit and a
   re-read in the same turn cannot race.
3. **`bash` is not parsed.** A command can rewrite the tree — `git checkout`, a
   formatter, `npm install` — and a parser that decides which ones did is a
   guesser with a long tail. Rule 1 catches it for the price of a syscall.
   Write that down in the code, because the next reader will want the parser.
4. **The dedupe reply must be navigable** — the rule that decides whether this
   saves money or costs a turn:

   ```
   src/agent/session.rs:40–120 — already in context, unchanged
   It is the result of call_7, above. Lines 121–260 were not shown; ask for those.
   ```

   Naming the call and the gap is the difference between the model moving on
   and the model re-asking with a shifted range to defeat what it reads as a
   refusal. A vague dedupe is `output truncated` all over again.

**Measure before building.** Count duplicate `(path, offset, limit)` pairs for
a week without acting on them (Part D), and read the prize off the ledger. If
re-reads are 4% of input, this is not next.

And it survives compaction, because it is not in `history` — which matters more
than it sounds. See B5.

### B3 · Orientation, in the first user message

**The window currently sends the raw prompt and nothing else.**
`useAgentSurface.ts` takes a `decorate`; only `AgentPanel` passes one. So the
window's model opens every session knowing its preamble, its tools and
`FIGY.md` — and not the name of the project, the branch, the language, or how
to run the tests. It spends two to four round trips on `ls`, `glob` and
`read package.json` finding the light switch.

Those are the *cheapest* round trips of the session, since the window is small
early — call it 15–25K input, a couple of percent. The honest case for this
lever is Part A's case, not Part B's: it is **turns**, and it is the chance that
a model guessing the test command wrong spends far more than it saved.

The repo card, ~300 tokens:

```
Project: fig-alternative (git, branch main, clean)
Rust + TypeScript. src-tauri/ (Rust, cargo), src/ (React, vite)
Scripts: npm test · npm run typecheck · cargo test --manifest-path src-tauri/Cargo.toml
Top level: docs/ frontend/ public/ scripts/ src/ src-tauri/
```

Four rules:

- **First user message, after breakpoint `[2]` — never the system prompt.** A
  branch name in the frozen prefix is the exact bug `session.rs` and
  `FigyCodeModal.tsx` both carry warnings about.
- **Discovered, never hardcoded.** `package.json` scripts, `Cargo.toml`, the
  lockfiles actually present. A built-in list of frameworks is wrong about this
  repo within a year.
- **Capped, with the cut announced** — the contract every tool already honours.
- **Never re-sent whole.** A changed branch is a one-line delta on the next
  message, exactly as `seedContext` already does for the open file. Which is
  the other half of this lever: **`seedContext` moves to `context/card.rs` and
  both surfaces use it.** "Only what changed" is correct and currently belongs
  to one surface by accident.

### B4 · Retrieval that is not RAG

The reflex when somebody says "context engine" is an embedding index. We should
not build one, and not for reasons of taste:

- It must be built, stored and invalidated on edits — a background job that is
  wrong between a keystroke and its rebuild.
- Its unit of output is **a chunk of a file**, the most expensive kind of token
  to admit. A retriever answering with 2K tokens of "probably relevant" has
  spent more than the `grep` it replaced.
- And a better retriever is already running. `code.rs` makes the case better
  than this document can: `references` returning the 7 real uses instead of
  grep's 200 textual hits is a 30× saving on the operation an agent performs
  most often.

So **the index we build is the one the language server already maintains.** Two
tools, both small, because `services/lsp/client.ts` already does the protocol
work for the editor:

| Tool | Backed by | Replaces | Rough shape |
|---|---|---|---|
| `outline(path)` | `textDocument/documentSymbol` — `client.documentSymbols` exists | `read(whole file)` to find out what is in it | ~40 symbols × ~8 tokens ≈ **300 tokens** against **~20,000** for a 2,000-line file |
| `find_symbol(query)` | `workspace/symbol` — needs the client call; `TASKS.md` §6 has it open | `grep` for a definition across the repo | One line per hit, capped at ~40 |

`outline` is the higher-leverage and the cheaper: an `Op::Outline` in
`agent/code.rs`, a case in the frontend bridge, a tool in `tools/lsp.rs` beside
the three that exist. It also fixes the commonest expensive mistake a coding
agent makes — reading a whole file to find one function.

Both inherit the caveat stated in `code.rs`: they need the webview alive and
the server up, and they must **say so** when it is not, rather than fail in a
way the model retries.

### B5 · Compaction that keeps its anchors

Today's compaction asks for prose and keeps prose. What it throws away:

- **Which files were read, and which ranges.** The map survives (B2) but the
  model's *knowledge* that it read them does not — so the turn after a
  compaction is a re-read storm, at exactly the moment the window is full.
- **The to-do list**, which is the plan, is cheap, and is already structured.

Three changes, all in `summary.rs`:

1. **Ask for a shape, not an essay.** Four headed sections — what was asked,
   what was learned (with paths), what was changed (with paths), what is
   outstanding — keeping the instruction that paths and symbol names are copied
   exactly.
2. **Append the anchors verbatim**: the to-do list as it stands, and the
   file-state map as a list of `path:lines` already given. Both are facts,
   neither needs a model to produce, and together they are a few hundred tokens
   that prevent a few thousand.
3. **Compact on the cheap model** — see C1.

One thing **not** to change: the 85% threshold. Compacting late and once is
right, and `session.rs` already argues it.

---

## Part C — Cheaper tokens

### C1 · The cheap model, where it is actually free

> **Caches are keyed per model.** A turn routed elsewhere forfeits the cached
> prefix *and* writes a second one. Routing inside the main loop loses money.

Exactly two places in this codebase are off the main thread, and both run on
the expensive model for no reason:

| Job | Today | Proposed | Why it is safe |
|---|---|---|---|
| Sub-agent (`delegate.rs`) | The parent's model — the file says "not wired up yet" | A second model id from settings | Own session, own prefix, 12 steps, read-only, answer is a paragraph |
| Compaction (`session.rs::compact`) | The parent's model | The same cheap model | One request, no tools, output is a summary |

`ProviderModel` is already a list with ids and prices and `AgentSettings`
already has an `active`. This is one more field — `cheap: Option<String>` —
plus the plumbing for a second `Provider`. Unset, both jobs use the active
model, which is today's behaviour exactly.

The caveat belongs in the settings screen and not only here: **judge on cost
per completed task.** A sub-agent on a cheap model that misreads the codebase
and answers confidently wrong costs the parent a wrong turn, which is more than
it saved. Part D's `task_id` is what makes that argument settleable.

### C2 · The tool-schema diet

Lowest priority, listed so nobody spends a week on it believing otherwise.

26 tools at roughly 3.8K tokens sit in front of every request. That sounds like
the first thing to cut, and it is not: once caching works those bytes are read
at **0.1–0.25×**, so across a 30-turn session the whole schema costs about what
two tool results cost. And they are the *first* bytes, so editing them is the
most expensive edit available — the same reason `picker.rs` argues against
routing at this tool count.

Still worth doing, cheaply:

- **Count them.** `agent_tools()` returns every schema; the tools dialog should
  show tokens per tool and a total. One number, and it keeps the next tool
  honest.
- **Move shared advice out of 26 descriptions into one preamble line.** "Pass
  `why`", the truncation convention, the headline grammar — repeated across
  tools, each is paid per tool, per session, forever. `tools/mod.rs:122`
  already makes this argument in a comment.
- **Leave the router off.** The file that implements it is also the file that
  argues against switching it on, and nothing here changes that arithmetic.

---

## Part D — Instrumentation, which comes first

Three columns, one table, one marker, one command:

```sql
ALTER TABLE turns ADD COLUMN cache_write    INTEGER NOT NULL DEFAULT 0;
ALTER TABLE turns ADD COLUMN task_id        TEXT;
ALTER TABLE turns ADD COLUMN reads_deduped  INTEGER NOT NULL DEFAULT 0;

CREATE TABLE IF NOT EXISTS tool_results (
  session_id TEXT, turn INTEGER, name TEXT, tokens INTEGER, duplicate INTEGER
);
```

- **`cache_write`** — a write never read is money for nothing, and the only way
  to tell a working breakpoint from a churning one. The migration style is
  already established in `ledger.rs`: `ALTER TABLE`, ignore the error when the
  column is there.
- **`task_id`** — minted on the first user message after `/clear` or a
  compaction, stamped on every turn until the next. A rough boundary, and a
  rough boundary is the whole difference between having `$ per completed task`
  and not. It is then one `GROUP BY`.
- **`tool_results`** — `breakdown()` computes exactly this per call already and
  throws it away when the session ends. Keeping it turns "which tool is eating
  the window" into a question about the last fifty sessions.
- **`reads_deduped`** — zero until B2 exists. **Count it first anyway**, and
  let the number decide whether B2 is next.

**Record the turns that fail and the turns that are cancelled.** The error path
in `send` returns without a ledger row, so escaped turns — input already
charged — never reach `/usage` or the budget. A cancelled stream has no usage
block, so the row carries an estimate and is marked as one. An estimate in the
ledger is better than a hole in it.

And one command beside `agent_test_router`, which already set the pattern:

```rust
/// Sends the same prefix twice and reports what the second one was charged.
/// A router that falls back silently is why `agent_test_router` exists;
/// a cache that is not on is the same failure and costs more.
pub fn agent_test_cache(surface: Surface) -> CacheCheck
```

**The cost regression test.** A fixed task, the scripted provider that
`session.rs`'s tests already use, and an assertion on total input tokens within
a tolerance. A change that adds 10% to the prefix should fail `cargo test`, not
show up on a bill in March.

---

## What we are deliberately not building

| Not building | Why |
|---|---|
| A vector/embedding index over the repo | B4. Its output unit is the expensive one, and the LSP is a better retriever we already run |
| Per-turn pruning of old tool results | Destroys the cache to save the cheap tokens. The arithmetic is in `CODE-AGENT.md` and in `session.rs`, and it is negative |
| A memory file the agent writes to itself | `rules.rs` has it: a second, invisible source of behaviour nobody reviews. Rules go in `FIGY.md`, which has a diff and a `git log` |
| Re-reading `FIGY.md` mid-session | A file the user can touch to invalidate a 30-turn cache is a worse surprise than the one it fixes. `/clear` picks up a change |
| Shrinking the offered tool set mid-session | `session.rs::offer` — thrashes the cache and removes a tool the model may be mid-way through reasoning about |
| Routing the main loop to a cheaper model | C1. Forfeits the prefix and writes a second cache |
| Parallel *write* or *exec* calls | A2. Two edits to one file racing is a corrupted file |
| A bigger context window as a strategy | The same tokens at the same price, bought later. It changes when you compact, not what you pay |

---

## Order of work

Sized in days of one person. Each step ends with a number.

- [ ] **D · Instrumentation** (~2 days) — the three columns, `tool_results`,
      failed and cancelled turns recorded, `agent_test_cache`, token counts in
      the tools dialog.
- [ ] **D2 · The cost regression test** (~1 day) — a fixed task against the
      scripted provider, asserting total input tokens.
- [ ] **A1 · Batch independent calls** (~0.5 days) — a preamble paragraph in
      both surfaces. *The first thing to ship after D, because it is an
      afternoon and it pays immediately.*
- [ ] **A3 · Self-correcting errors** (~1 day) — required fields on a malformed
      call, nearest name on an unknown tool, what-would-be-allowed on a refusal.
- [ ] **B1 · Cache breakpoints** (~2 days, *or zero* — run `agent_test_cache`
      first).
- [ ] **A2 · Concurrent read-class calls** (~2 days) — latency, after A1 makes
      batches common.
- [ ] **B3 · Repo card + shared `seedContext`** (~2 days).
- [ ] **B2 · The file-state map** (~3 days) — gated on what `reads_deduped`
      says after a week of real use.
- [ ] **B4 · `outline(path)`** (~2 days), then `find_symbol` (~3 days, needs
      `workspace/symbol` in the client — `TASKS.md` §6 has it open).
- [ ] **B5 · Compaction anchors** (~1 day).
- [ ] **C1 · The cheap model for sub-agent and compaction** (~2 days).
- [ ] **A4 · The repeated-call detector** (~1 day).
- [ ] **C2 · The schema diet** (~1 day).

Everything after D is independent of everything else after D.

---

## How each one is verified

A lever that cannot be shown to have worked has not been built. Against the
same recorded task, before and after:

| Lever | The number that moves | Where it is read |
|---|---|---|
| A1 Batching | **steps per message down**, `tool_calls` per row up | `COUNT(*) GROUP BY turn` |
| A2 Concurrency | `wall_ms` down, tokens **unchanged** | ledger — and if tokens moved, something else changed |
| A3 Errors | failed-call rows per task down | `tool_results` |
| A4 Detector | tasks hitting `MAX_STEPS` down | step counts per task |
| B1 Breakpoints | `cached / input` up; `cache_write` not growing per turn | `/usage`, `agent_test_cache` |
| B2 File map | `reads_deduped` up, input down, **no rise in step count** | ledger, `$ per task` |
| B3 Repo card | turns-to-first-edit down | `task_id` grouping |
| B4 `outline` | `read` tokens in `tool_results` down | heaviest-results view |
| B5 Anchors | input on the turn *after* a compaction down | per-turn rows |
| C1 Cheap model | `$ per completed task` down **and outcomes unchanged** | both halves, or it is not a saving |
| C2 Diet | the schema total in the tools dialog | one number |

The "no rise in step count" column is the one to watch. **Every lever in Part B
can be faked by an agent that needs one more round trip**, and a round trip
costs the whole conversation. That is why Part A and Part B are measured
together or not at all.

---

## Honest risks

- **B1 may be worth nothing**, if the endpoints in use already cache
  automatically. One command establishes it, and the diagnostic is worth having
  either way.
- **A1 is a prompt change, so its effect will drift** with the model. It needs
  the regression test behind it or it will quietly stop working.
- **B2 is where a correctness bug would hide.** A stale "already in context" is
  the agent describing a file that no longer says that. The stat is the defence
  and it must be on every read.
- **A2 will be credited with savings it did not make.** Write "latency, not
  tokens" in the commit message.
- **B4 needs the webview and a language server.** Every LSP tool carries that
  caveat; `outline` adds a fourth place it can be false.
- **C1 trades cost for quality in a way the ledger alone cannot judge.**
  `$ per completed task` needs the "completed" half to mean something.
- **And the meta-risk**: this is thirteen improvements to a harness that is
  already disciplined. The honest version of this document ends by admitting
  that **Part D might reveal the current cost is close to the floor** — in
  which case the right next move is the editor panel in `TASKS.md` §7, and not
  any of this.

Which is why the ledger is built first.
