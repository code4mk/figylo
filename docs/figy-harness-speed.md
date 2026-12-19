# Figy Harness — what is left to make it faster and cheaper

**Status: proposal.** Checked against `src-tauri/src/agent/session.rs`,
`provider.rs`, `message.rs`, `cache.rs`, `ledger.rs`, `tools/mod.rs` and
`commands/agent.rs` on **2026-12-19**. Replaces the `figy-harness-plan/` folder
removed in `31870fe`; where this document says "already closed", it means the
code was read, not that a plan said so.

---

## The part that is already right

Worth stating first, because it decides what is left.

The prefix is frozen. `system` is built once in `Session::new` and no method
touches it afterwards (`session.rs:1190`); `messages()` is the system message
and then the history, unmodified (`session.rs:1970`); a test asserts the first
message is the same bytes on every turn of a session (`session.rs:3875`).
Volatile facts — branch, index freshness — ride on the first *user* message
through `with_seed`, taken once (`session.rs:2021`), so they cost one message
rather than the whole prefix.

History is append-only. Nothing rewrites an earlier message, and
`ToolCall::arguments` is kept as the raw string the model produced rather than
as a `Value` that would be re-serialised byte-for-byte differently next turn
(`message.rs:40`). That is the subtlest cache bug an agent can have and it is
closed.

The tool block is stable. `offer()` only ever grows the offered set and caches
the built schema (`session.rs:1930`), and `openai_tools_named` emits in registry
order (`tools/mod.rs:813`), so a router with stable answers rewrites nothing.

Tool output is capped everywhere it matters: `read` at 200 lines by default and
2,000 at most, `grep` at 40 and 200, `bash` at head 40 / tail 80, each with the
cut announced in the result.

**So the money left is not in restructuring the prompt.** It is in four things
the loop does not do yet, and in the two columns that would prove whether any
of them worked.

---

## 1 · Measure which endpoints cache, and keep the answer

`cache.rs` sends the same ~3,600-token prefix twice and reads what the second
was charged. It already distinguishes the three answers that matter: caching,
not caching, and **said nothing either way** — which is not a failure and not a
zero, and collapsing it into one would send somebody to fix a configuration
that is fine.

What is missing is that the answer goes nowhere. `agent_test_cache`
(`commands/agent.rs:2618`) is a button; nothing stores what it found.

The proposal: store the verdict on the provider row — `caching`, `unreported`,
`cold`, with the date it was measured — and show it in `/context` beside the
model. Two things follow from having it written down:

- Everything in §4 is gated on it. On an endpoint that caches automatically,
  explicit breakpoints cost 1.25× writes and buy nothing at all.
- A provider swapped for a cheaper one that silently caches nothing becomes
  visible on the first screen instead of a month later on a bill.

**This is the cheapest item here and it is first for that reason.** Until it
exists, every other number in this document is a hypothesis.

---

## 2 · Independent reads should run together

`session.rs:2275` runs the model's tool calls one at a time:

```rust
for call in &completion.tool_calls {
```

A model that asks for four files in one assistant message waits for four round
trips through the filesystem, in sequence, for work that has no order to it.
This costs **wall time, not tokens**, and it is the single most visible thing in
the window.

The shape:

- Only `Class::Read` calls batch (`tools/mod.rs:71`). They never ask for
  approval, which is what makes the batch clean — no approver to serialise on.
- `Write`, `Exec` and `Net` stay serial, in the order the model asked, always.
- **Results are written to history in the order the model asked, never in
  completion order.** The history is the cache prefix; ordering it by a race is
  a prefix that differs between two runs of the same conversation.
- Escape during a batch answers *every* outstanding call, exactly as the serial
  path already does — a call with no result is a message every provider rejects.

The real implementation cost is that `tools::call` is synchronous, so each read
needs `spawn_blocking` and `ToolContext` has to be `Send + Sync`. `run` already
takes `&self` (`session.rs:2467`), so the loop itself does not fight this.

The other half is a paragraph in both preambles telling the model that
independent reads may be asked for together, with a test that both preambles
contain it — the feature is worth nothing if nothing ever emits a batch.

---

## 3 · A file-state map, so the same file is not bought twice

Nothing dedupes reads today. A file read on step 2 and read again on step 9 is
two full copies in the history, and **both are re-sent on every turn after**,
because the API is stateless and the history is the request.

The proposal: the session keeps what it has already handed over — path, line
range, and the modification time it had when it was read. A read of a range
already in context, unchanged, answers:

```
already in context (lines 40–120)
```

Roughly eight tokens instead of eight hundred, and the saving compounds for the
rest of the session rather than being paid once.

Three rules it needs, each a way it goes wrong without them:

- **A changed file is a real read.** The map stores mtime and size; if either
  moved, the answer is the file, not the sentence. An agent told it already has
  a file it has just edited is an agent reading its own stale copy.
- **A write or an edit invalidates the entry.** Same reason, from the other
  direction, and this one is ours to get wrong rather than the filesystem's.
- **It lives on the `Session`, not on `ToolContext`.** `ToolContext` is handed
  to sub-agents whose conversation is thrown away (`delegate.rs:191`); a shared
  map would have the parent believing a sub-agent's read was its own, and the
  parent would then be missing a file it was told it had.

---

## 4 · Explicit cache breakpoints — gated on §1

`provider.rs::body` (line 205) sends `model`, `messages`, `stream`,
`stream_options`, `tools`, `tool_choice` — and nothing about caching. On an
OpenAI-style endpoint caching is automatic and this is correct. On an
Anthropic-style one it is **opt-in**, and the hit rate is zero while everything
on screen looks like it is working.

The four positions, which the prefix discipline above has already arranged for:

```
[1] tool definitions + system prompt       frozen for the session
[2] repo card / project rules              frozen per session
[3] last compaction boundary               moves rarely
[4] rolling, two user turns behind the head  moves often
```

The shape:

```rust
pub struct Pin { pub after: usize, pub ttl: Ttl }   // index into messages
pub struct TurnRequest { pub messages: …, pub tools: …, pub pins: Vec<Pin> }
```

**The session decides where; the provider decides how.** `provider.rs`
translates pins into whatever the endpoint wants, and an endpoint that caches
automatically translates them into nothing. A test must assert that with no
pins, `body()` produces exactly the JSON it produces today — this change may not
touch the path it is not helping.

Three rules:

- Four pins maximum, and `[1]` and `[2]` are never spent on anything else.
- **The rolling pin moves on a user turn, never on a tool round trip.** A pin
  that advances mid-turn pays a write per tool call and reads each one once,
  which is how explicit caching ends up more expensive than none. The test:
  pin positions at step 1 and step 10 of the same turn are identical.
- `ttl: 1h` in the window, five minutes in the panel. Window turns are minutes
  apart and a 2× write buys an hour; a panel session is often shorter than the
  TTL it would be paying double for.

If §1 reports 70–95% on every endpoint in use, **this section is deleted rather
than built**, and the measurement that killed it was an afternoon.

---

## 5 · The two columns that make the rest honest

`ledger.rs` records `input_tokens`, `cached_tokens`, `output_tokens` and cost
per turn, and `cached_tokens` is nullable so that *unknown* survives as its own
answer rather than being averaged in as zero (`ledger.rs:497`). Good, and not
enough for what is above.

- **`cache_write`** — writes are billed at 1.25× and read back at 0.1×. Summed
  into `cached` as it is now, a pin that writes every turn and reads nothing
  looks like a pin that is working. This is the number that says whether §4 was
  worth building.
- **A marker when the tool schema changed** — `offer()` growing mid-session
  rewrites the prefix once, by design. A router that makes it grow repeatedly is
  thrashing, and today the only evidence is a bill.

Both are `ALTER TABLE … DEFAULT 0`, and the existing test that a ledger opened
against an older database still works covers the shape of it.

---

## Two smaller ones, named and not built

**`prompt_cache_key`.** OpenAI routes implicit cache lookups by prefix hash plus
this key; a long session without it can drift across shards and lose hits it had
already paid to write. One field in `body()` — but `session_id` has to reach the
provider, and strict compatible endpoints reject unknown fields, so it is a
per-provider flag rather than a line of code.

**Model switching.** `session.use_model(...)` runs per message
(`commands/agent.rs:~2015`), which is right — a conversation switched to another
model was being costed at the old model's prices. What nothing says is that
caches are keyed per model, so a switch on turn 20 discards the whole cached
prefix and pays a fresh write. One line in the window when the model changes
with a non-empty history.

---

## Order of work

Measurement first, then the win that needs no provider cooperation, then the one
gated on a number.

1. §5, the ledger columns. Nothing to decide, and everything after it is judged
   by them.
2. §1, the stored cache verdict. An afternoon, and it may delete §4.
3. §2, parallel reads. Pure wall time, tokens unchanged, no cache risk.
4. §3, the file-state map. The clearest arithmetic in this document.
5. §4, breakpoints — **only if §1 says the endpoint caches nothing.**

## What this deliberately does not propose

- **Per-turn pruning of old tool results.** It destroys the cache to save the
  cheapest tokens in the request. Letting the conversation grow with cache
  behind it and compacting hard, once, at 85% beats trimming continuously.
- **Re-reading `FIGY.md` mid-session.** A file the user can touch to invalidate a
  thirty-turn cache is a worse surprise than the one it fixes. `/clear` picks up
  a change.
- **Shrinking the offered tool set mid-session.** It thrashes the prefix and
  takes away a tool the model may be mid-way through reasoning about.
- **Routing the main loop to a cheaper model.** It forfeits the prefix and pays
  to write a second cache, and the saving it is competing with is larger than
  the one it is buying.

## How each is measured

- §2 — `wall_ms` per turn down; input and output tokens unchanged. If tokens
  move, the batch changed what the model asked for and that is a different
  change.
- §3 — reads deduped per session, and `tool_results` weight at the same point in
  a replayed task.
- §4 — `cached / input` up, and `cache_write` **not** growing per turn.
- All of it against a fixed task replayed through the scripted provider in
  `session.rs`'s tests, so a regression fails `cargo test` rather than a bill.
