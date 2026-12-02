# Cost optimisation — tasks

The work in [`COST.md`](./COST.md), as things to tick off. That document is the
argument; this one is the order and the state.

Same rule as [`TASKS.md`](./TASKS.md): **checked means written and tested.** A
task with no test is not done. `TASKS.md` stays the record for the agent
itself — sections 1–11 — and this file is the cost programme over it, kept
separate because it is one piece of work with its own order, its own gates and
its own end.

**Where it stands (2026-12-01): nothing started.** Phase 1 is the gate on
everything after it, and three of the later phases may close as *not worth
doing* once it has run for a week. That is the intended outcome of a gate, not
a failure of one.

Each phase leaves the tree working and is shippable on its own. The only hard
ordering is that **phase 1 comes first**; after it, phases are independent and
can run in any order, by whoever is free.

## The rule this file exists to enforce

> **No lever ships without the number it moved.**

Every phase below ends with a measurement, taken against the same recorded task
before and after. A phase whose number did not move is reverted, not kept
because it was reasonable. Four of these are prompt and policy changes that
*feel* like improvements whether or not they are.

And the column to watch on every one of them: **steps per message.** Every
context lever in phase 5 onward can be faked by an agent that needs one more
round trip, and a round trip costs the whole conversation.

---

## 1 · The ledger can answer the question — **the gate**

Nothing here changes what the agent does. It changes what we can say about it.

- [ ] `ledger.rs` — `cache_write`, `task_id`, `reads_deduped` columns, added
      with the `ALTER TABLE`-and-ignore-the-error migration the file already
      uses for `tool_cost_usd`
- [ ] Test: a ledger opened against a database written before these columns
      existed still records a turn
- [ ] `ledger.rs` — the `tool_results` table: `session_id, turn, name, tokens,
      duplicate`. `session.rs::breakdown` already computes every field and
      throws them away at the end of a session
- [ ] `session.rs` — mint a `task_id` on the first user message of a session
      and again after a compaction; stamp it on every `TurnRecord` until the
      next one
- [ ] Test: two user messages either side of a compaction carry different task
      ids, and three steps of one message carry the same one
- [ ] **`session.rs` — record the turns that fail and the turns that are
      cancelled.** The error path emits `Failed` and returns without calling
      `record`, so an escaped turn — input already charged — reaches neither
      `/usage` nor the budget check. A cancelled stream has no usage block, so
      the row carries an estimate and is **marked** as one
- [ ] Test: a turn cancelled after the first token still writes a ledger row,
      and the row says its numbers are estimated
- [ ] `commands/agent.rs` — `agent_test_cache(surface)`, beside
      `agent_test_router`: send the same prefix twice, report what the second
      one was charged, keep the failure rather than falling back silently
- [ ] The tools dialog shows tokens per tool and a total. `agent_tools()`
      already returns every schema; nothing counts them
- [ ] `/usage` gains three rows: **steps per message**, **$ per completed
      task**, and **cache writes this session**
- [ ] Steps per message needs no new column — `COUNT(*) GROUP BY session_id,
      turn` — because `turn` increments once per user message
      (`session.rs:1047`) and `record` writes a row per step

### 1b · The cost regression test

- [ ] A fixed task replayed against the scripted provider `session.rs`'s tests
      already use, asserting **total input tokens** within a tolerance
- [ ] It fails `cargo test` when a change adds 10% to the prefix
- [ ] Three recorded tasks, not one: a short panel question, a two-file edit,
      and a twenty-step window session. One task measures one shape

### The gate

- [ ] Run a week of real work. Then read, and write the answers down in this
      file:
      - cache hit rate → decides whether **phase 3** happens at all
      - `reads_deduped` as a share of read tokens → decides **phase 6**
      - steps per message → the baseline **phase 2** is measured against
      - `$ per completed task` → the baseline for everything

---

## 2 · Fewer round trips

The neglected factor, and the cheapest work in this document. See `COST.md`
Part A.

- [ ] **A paragraph in both preambles telling the model to batch independent
      calls.** `FigyCodeModal.tsx` and `figycode-panel.ts`. The loop already
      runs `for call in &completion.tool_calls`, so four reads in one message
      are one round trip and four messages are four
- [ ] Test: both preambles contain it, so a reworded prompt cannot quietly drop
      it. The existing preamble tests are the pattern
- [ ] Measure: steps per message against the phase-1 baseline, on all three
      recorded tasks. **Revert if it does not move**
- [ ] Watch for the other side of the trade: results the model asked for and
      never used. A batched read that was wasted is a few hundred tokens
      against a saved round trip of tens of thousands, but it is a trade and it
      should be visible

### 2b · Errors that correct themselves

A refused or malformed call is a full round trip to recover from.

- [ ] `message.rs::parsed` — a malformed-arguments error names the schema's
      required fields, so the retry is not a guess
- [ ] `session.rs::run` — an unknown tool name suggests the nearest real one:
      ``no tool called `serach` — did you mean `search`?``
- [ ] `policy.rs` — a refusal says what *would* be allowed in this mode, so the
      next call is a working one rather than a second refusal
- [ ] Test, one per case, asserting the error text contains the next step
- [ ] Measure: failed and refused rows per task, from `tool_results`

---

## 3 · Explicit cache breakpoints — **gated on phase 1**

> Run `agent_test_cache` first. At 70–95% this phase is **closed as not
> needed**, and the diagnostic stays for the next endpoint. At ~0% with a
> stable prefix it is the largest item in this document.

- [ ] `provider.rs` — `Pin { after, ttl }` on `TurnRequest`; the session says
      *where*, the provider says *how*
- [ ] The four positions in `session.rs`: tools+system, repo card/rules, the
      last compaction boundary, and a rolling pin two user turns behind the
      head
- [ ] **The rolling pin moves on a user turn, never on a tool round trip.** A
      pin that advances mid-turn pays a write per tool call and reads it once
- [ ] Test: the pin positions across a ten-step turn are identical at step 1
      and step 10
- [ ] `ttl: 1h` in the window, 5-minute in the panel
- [ ] A provider that does not understand pins ignores them, and the OpenAI
      body is byte-identical to what it sends today
- [ ] Test: with no pins, `body()` produces exactly the JSON it produced before
      this phase — every open session's cached prefix survives the feature
- [ ] Measure: `cached / input` up, `cache_write` not growing per turn

---

## 4 · Concurrent read-class calls

**Latency, not tokens.** The round trip was already one either way. Write that
in the commit message, or this will be credited with a saving it did not make.

- [ ] `session.rs` — independent `Class::Read` calls in one assistant message
      dispatched together
- [ ] `write`, `exec` and `net` stay serial and in order
- [ ] **Results are written to history in the order the model asked**, never in
      completion order
- [ ] Test: a batch whose second call finishes first still produces history in
      the asked order — the cache prefix cannot be ordered by a race
- [ ] Test: Escape during a concurrent batch answers every outstanding call, as
      the serial path already does
- [ ] Measure: `wall_ms` down, tokens **unchanged**

---

## 5 · Orientation

The window sends the raw prompt and nothing else: `useAgentSurface.ts` takes a
`decorate` and only `AgentPanel` passes one.

- [ ] `agent/context/card.rs` — the repo card: project name, VCS branch and
      dirty count, detected toolchain, the scripts actually in `package.json`
      and `Cargo.toml`, a capped top-level tree
- [ ] **Discovered, never a built-in list of frameworks**
- [ ] Capped, with the cut announced — the contract every tool already honours
- [ ] **It goes in the first user message, never the system prompt.** A branch
      name in the frozen prefix is the bug `session.rs` and `FigyCodeModal.tsx`
      both carry warnings about
- [ ] Test: the system prompt is byte-identical with and without a repo card
- [ ] `figycode-panel.ts::seedContext` moves to `context/card.rs` and both
      surfaces use it. "Only what changed" is correct and currently belongs to
      one surface by accident
- [ ] Test: the second message in a session carries no repeated card, and a
      changed branch arrives as one line
- [ ] Measure: turns-to-first-edit, grouped by `task_id`

---

## 6 · The file-state map — **gated on phase 1**

> If `reads_deduped` is a low single-digit share of read tokens, close this
> phase. The arithmetic is only good because re-reads are common; if they are
> not, this is three days for nothing.

- [ ] `agent/context/files.rs` — `path → (ranges, len, mtime, call_id)`, owned
      by the **session**, not by `ToolContext`: a sub-agent's conversation is
      thrown away and must not seed the parent's map
- [ ] `read` stats the file on **every** call — `len` and `mtime`, both, no
      fast path — and a mismatch drops the entry
- [ ] `edit`, `write`, `move`, `delete` drop the entry on the way out, before
      the next stat
- [ ] **`bash` is not parsed.** Rule 1 catches a tree rewritten by
      `git checkout` or a formatter for the price of a syscall. Write that down
      in the code, because the next reader will want the parser
- [ ] The dedupe reply names the call and the gap:
      `already in context, unchanged — the result of call_7, above. Lines
      121–260 were not shown; ask for those`
- [ ] Test: a changed file is re-read in full; an unchanged one is not
- [ ] Test: a sub-agent's reads do not appear in the parent's map
- [ ] Test: the dedupe reply names a call id that is actually in the history
- [ ] Measure: `reads_deduped` up, input down, **and no rise in steps per
      message** — the number that catches a model re-asking to defeat what it
      read as a refusal

---

## 7 · The index we already have

- [ ] `agent/code.rs` — `Op::Outline`, and the case in the frontend bridge.
      `services/lsp/client.ts::documentSymbols` already exists for the editor's
      outline
- [ ] `tools/lsp.rs` — `outline(path)`, beside the three tools there now
- [ ] It says so when the webview or the server is unavailable, rather than
      failing in a way the model retries — as the other three already do
- [ ] Test: a 2,000-line file outlines to a few hundred tokens
- [ ] `services/lsp/client.ts` — `workspace/symbol`, which `TASKS.md` §6 has
      open
- [ ] `tools/lsp.rs` — `find_symbol(query)`, one line per hit, capped at ~40
- [ ] Both tool descriptions point at each other and at `read`, so the model
      knows which to reach for
- [ ] Measure: `read` tokens per task, from `tool_results`

---

## 8 · Compaction that keeps its anchors

- [ ] `agent/context/summary.rs` — the summary prompt asks for four headed
      sections: what was asked, what was learned (with paths), what was changed
      (with paths), what is outstanding
- [ ] The to-do list is appended verbatim under the summary
- [ ] The file-state map is appended as a list of `path:lines` already given
- [ ] Test: a compaction with a to-do list in flight keeps every item
- [ ] **The 85% threshold does not change.** Late and once is right
- [ ] Measure: input on the turn *after* a compaction

---

## 9 · The cheap model, where it is free

- [ ] `AgentSettings` — `cheap: Option<String>`, a second model id. Unset means
      today's behaviour exactly
- [ ] `delegate.rs` uses it. The file already says "not wired up yet"
- [ ] `session.rs::compact` uses it: one request, no tools, off the main thread
- [ ] Test: with `cheap` unset, both run on the active model and the request
      bodies are unchanged
- [ ] The settings screen says the thing the ledger cannot: **judge on cost per
      completed task.** A sub-agent that answers confidently wrong costs the
      parent a turn, which is more than it saved
- [ ] Measure: `$ per completed task` down **and outcomes unchanged**. Both
      halves, or it is not a saving

---

## 10 · The long tail

- [ ] `session.rs` — a repeated-call detector: a hash of `(name, arguments)`
      per turn, and the third identical call is answered with the previous
      result plus one line saying so
- [ ] Test: three identical reads in one turn produce two tool runs
- [ ] Measure: tasks hitting `MAX_STEPS`
- [ ] `tools/mod.rs` — shared advice out of 26 descriptions and into one
      preamble line: "pass `why`", the truncation convention, the headline
      grammar. `tools/mod.rs:122` already makes this argument in a comment
- [ ] Measure: the schema total in the tools dialog
- [ ] **The router stays off.** `picker.rs` is the file that implements it and
      the file that argues against it, and nothing in this programme changes
      that arithmetic

---

## What is deliberately not in this list

Each of these is argued in [`COST.md`](./COST.md), and is here so that nobody
adds it back as an obvious omission.

- [ ] ~~A vector index over the repo~~ — its output unit is the expensive one,
      and the LSP is a better retriever we already run
- [ ] ~~Per-turn pruning of old tool results~~ — destroys the cache to save the
      cheap tokens; the arithmetic is negative
- [ ] ~~A memory file the agent writes to itself~~ — `rules.rs` has the
      argument: a second, invisible source of behaviour nobody reviews
- [ ] ~~Routing the main loop to a cheaper model~~ — forfeits the prefix and
      writes a second cache
- [ ] ~~Parallel write or exec calls~~ — two edits to one file racing is a
      corrupted file

---

## The honest ending

If phase 1 says the hit rate is healthy, re-reads are rare and steps per
message are already low, then **the right next move is the editor panel in
`TASKS.md` §7 and not any of this.** A cost programme that cannot conclude
"we are near the floor" is not a measurement, it is a plan looking for a
justification.

Which is why the ledger is built first.
