# Figy Harness — speed and cost, as tasks

The work in `figy-harness-speed.md`, broken into boxes. Order is deliberate:
measurement first, then the win that needs no provider cooperation, then the one
gated on a number. **Phase 5 may be deleted rather than built** — phase 2 is what
decides.

Nothing here is started. Checked against the code on **2026-12-19**.

---

## 1 · The ledger columns — **done**

- [x] `ledger.rs` — `cache_write INTEGER` in the `ALTER TABLE` migration list
      beside `tool_cost_usd`, `estimated`, `kind`, `step`. **Nullable**, for the
      same reason `cached_tokens` is: a row written before it existed has no
      write count to recover, and zero would be a claim nobody measured
- [x] Both columns named in `widen_cached_tokens` as well. The rebuild runs
      after the `ALTER` loop and copies by name, so a column left out of it is
      dropped — and only on installations old enough to be rebuilt
- [x] `message.rs::Usage` — a `write` field, read from
      `cache_creation_input_tokens` where the endpoint sends one, `None` where
      it does not. No `Some(0)` branch: the reasoning that earns `cached` one
      does not transfer, because nothing has asked for a write yet
- [x] `ledger.rs::Price::cost` — writes billed at `WRITE_PREMIUM` × the input
      rate, as a subset of the input rather than a total beside it. A pin that
      writes every turn now costs more in the ledger than no pin
- [x] `ledger.rs` — `tools_changed` on the row where `offer()` grew the set, so
      a router that rewrites the prefix repeatedly is visible as thrashing. Not
      on the first schema of a session, which is the prefix being built
- [x] Test: a ledger opened against a database written before these columns
      still reads and still writes
- [x] Test: a usage block with no write count records `NULL`, not `0`
- [x] Test: the write is read apart from the read, and is not a cache hit
- [x] `/usage` shows writes beside reads — a row that appears only where
      something wrote, and comes out of the fresh tokens rather than beside them

**Done:** a turn's row can tell a cache read from a cache write, and the screen
says which happened. `prefix_rewrites` reaches `Totals` and has no screen of its
own yet — there is nothing to compare it against until a session thrashes.

---

## 2 · The stored cache verdict — **done**

- [x] `ProviderModel` — `cache_verdict` and `cache_checked_at`. A stored fact
      about the model, exactly as `vision` is
- [x] `agent_test_cache` writes its answer to that row instead of only returning
      it. Nothing is written where nothing was settled: a request that failed
      has no verdict, and a stored `cold` for a wrong API key would be worse
      than none
- [x] The three answers survive as three: `caching`, `cold`, `unreported`,
      derived from the `CacheCheck` rather than decided a second time
- [x] `merge` carries the verdict across a save — the form has no field for it,
      so without that, saving an unrelated row would erase two paid-for requests
- [x] **And drops it when the row is pointed at another endpoint.** Not in the
      original list, and the half that would have been wrong on screen rather
      than merely lost: a verdict measured against OpenAI says nothing about a
      local server at the same row
- [x] `/context` — one line beside the model, through `facts`, so both surfaces
      get it
- [x] `FigySettings.tsx` — the check is offered per model row and says what the
      two requests cost. This was already true before the phase
- [x] Test: a verdict older than 30 days reads as what it *said then*, not as
      what the endpoint does now
- [x] Test: switching the active model shows that model's verdict, not the last
      one measured

**Done:** `/context` answers "is this endpoint caching" without anybody running
anything, and the answer is attached to the endpoint it was measured against.

---

## 3 · Independent reads run together — **done**

- [x] `session.rs` — `batches()`, a pure function splitting the model's calls
      into runs that may happen at once. `Class::Read` runs batch; `Write`,
      `Exec` and `Net` are batches of one, in the order the model asked
- [x] ~~`tools::call` is synchronous, so each read goes through
      `spawn_blocking`; `ToolContext` becomes `Send + Sync`~~ — **already true.**
      `run` has dispatched through `spawn_blocking` all along and `ToolContext`
      is `Clone + Send + Sync`. The estimate that called this the expensive part
      was wrong; the serial `for` loop at the call site was the whole of it
- [x] **Results are written to history in the order the model asked**, never in
      completion order — `join_all` preserves it, and a test asserts it
- [x] Escape during a batch answers every outstanding call
- [x] The window's rows still start and finish independently
- [x] A paragraph in both preambles: independent reads go in one message. The
      `bash` advice beside it had to change too — it claimed several calls were
      several round trips, which is no longer true within one message
- [x] Test: every read in a batch starts before any of them finishes. Structural
      rather than timed: each `run` yields at its `spawn_blocking`, so serially
      this reads Running, Finished, Running, Finished
- [x] Test: a batch mixing `read` and `write` serialises at the `write`
- [x] Test: Escape mid-batch leaves a continuable conversation
- [x] Test: both preambles contain the batching paragraph
- [ ] **Measure: `wall_ms` down on a replayed task; tokens unchanged.** Not done
      — there is no replayed task to measure against yet (the harness at the
      foot of this document). The tests prove the batch is concurrent; nothing
      yet proves what it saves on real work

**Done:** four reads in one message are in flight together. What it is worth in
seconds is unmeasured, and stays unmeasured until the replay harness exists.

---

## 4 · The file-state map — **done**

- [x] `agent/files.rs` — its own module. The map lives on `Session`, **not** on
      `ToolContext`: a sub-agent's reads are not the parent's
- [x] It stores path, line ranges, **total lines**, mtime and size. The total
      was not in the plan and is load-bearing: `read` with no arguments asks for
      200 lines and a 40-line file answers all of it, so without it the
      commonest read of all would never be recognised as held
- [x] `read` of a range already in context, unchanged, answers in one sentence —
      about twenty tokens against eight hundred, and saved again on every turn
      after
- [x] A changed mtime or size is a real read, in full
- [x] A tool that writes to a path forgets that file. Overlapping guards on
      purpose: the stamp catches what nothing here can see (`sed -i`, the person
      saving in the editor), and forgetting catches what the stamp cannot (an
      edit inside one millisecond that keeps the length)
- [x] Compaction clears the map — all of it, rather than working out which spans
      survived in the kept tail
- [x] Not persisted across a resume, which is the conservative direction: paying
      for a read again is cheap, and a map claiming lines a restored history did
      not have is the one failure this must be incapable of
- [x] Test: the same range twice is answered once, and the second answer is a
      sentence
- [x] Test: a file edited between two reads is read again in full
- [x] Test: a sub-agent's read does not mark the parent's map
- [ ] ~~Test: overlapping ranges — asking for 1–50 after 40–120 returns 1–39 and
      says where the rest already is~~ — **deliberately not done.** Containment
      only: a request half of which is held is read in full, as asked. Handing
      back the missing part alone means answering a different question from the
      one the model asked, and a model that skimmed the note would then reason
      about lines it never saw. The saving is in the repeated read, which is the
      one that actually happens
- [ ] Measure: reads deduped per session. Same gap as phase 3 — no replay
      harness yet, so what this saves on real work is still unmeasured

**Done:** reading the same unchanged file twice costs once.

---

## 5 · Explicit cache breakpoints — **built, and switched off by the measurement**

The gate has not been run: nobody has pressed the check from phase 2 yet. So
rather than wait on it, the gate is the switch — breakpoints are sent to an
endpoint whose stored verdict is `cold`, and to no other. Until a check records
that, the bytes on the wire are unchanged.

- [x] `provider.rs` — `Breakpoint { after }` and `pins: Vec<Breakpoint>` on
      `TurnRequest`. Named for the wire because `std::pin::Pin` is in scope
      where they are decided
- [x] The session says *where*, the provider says *how*
- [x] `ProviderConfig::cache_breakpoints`, from the model row's `cache_verdict`.
      Off is not a guess about the endpoint: a cache write costs 1.25×, and
      paying that to an endpoint that already caches is a loss
- [x] The positions in `session.rs`: through the system prompt, through the
      first user message, through the last compaction boundary, and the rolling
      one. The plan listed the repo card and the rules as a position of their
      own; in this codebase they are concatenated into the system prompt, so
      that is one pin, not two — the first user message takes the place freed,
      being where the seed rides
- [x] Four maximum, sorted and deduplicated, so the truncation drops the pin
      nearest the head and the two frozen ones are never spent
- [x] **The rolling pin moves on a user message, never on a tool round trip.**
      Asserted against the requests the provider was actually handed, not
      against the session before and after
- [ ] ~~A rolling pin two user turns behind the head~~ — **changed to one.** Two
      back leaves a whole message of tool results outside the pin, paid at full
      rate on every step of the current one. One back is the largest prefix that
      holds still for the whole message, which is the thing worth having
- [ ] ~~`ttl: 1h` in the window, five minutes in the panel~~ — **not done.**
      Only the five-minute spelling is sent. The hour needs a field this harness
      has never seen an endpoint accept, and this codebase's rule is that a
      spelling is added once a captured response has shown it, not in
      anticipation. Worth revisiting with a real response in hand
- [x] Test: with breakpoints off, `body()` produces what it produced before any
      of this existed — and the same test asserts they do something when on, or
      it would prove nothing
- [x] Test: pin positions are identical across every request of one turn
- [x] Test: a message with no content to mark — an assistant turn that only
      called tools — loses the pin rather than being given a block to hang it
      from
- [x] Test: a message with pictures keeps them, marked on the last part
- [ ] Measure: `cached / input` up, and `cache_write` **not** growing per turn.
      The ledger columns from phase 1 are what this would be read from. Nothing
      to read yet, because nothing is switched on

**Done when** a cold endpoint reports a hit rate the ledger agrees with.

---

## 6 · The two small ones — **done**

- [x] `prompt_cache_key` on OpenAI-compatible bodies. **Per-provider opt-in**, a
      toggle on the model row beside Images, off by default — a strict gateway
      answers an unknown field with a 400, and that arrives as a conversation
      that worked a minute ago and now does not
- [x] The value is a digest, not the session key. It travels to someone else's
      server on every request and the endpoint has no use for its spelling: all
      it needs is one name per conversation, distinct between conversations
- [x] The cache check names itself with a constant, so measuring an endpoint
      twice does not land on two different machines
- [x] Test: off by default, so `body()` is unchanged for every provider that did
      not ask for it
- [x] Test: the name is steady for one conversation, different for two, and
      contains nothing of the conversation's own spelling
- [x] A line in the window when the model changes mid-conversation: the cached
      prefix stays with the old model, so the next message buys the whole
      conversation again. Shown only when there is a conversation to lose, using
      the notice the window already has for this

**Done:** both landed; the first is inert until somebody turns it on.

---

## The harness for all of it — **done, with one thing moved**

- [x] Three fixed tasks replayed against the scripted provider in `session.rs`'s
      tests — a question that needs nothing looked up, a two-file edit, a search
      that circles back to a file it already read. Each asserts requests, tool-
      result weight, reads deduped and total conversation weight against figures
      read off a passing run
- [x] The search replay pins phase 4 down from the outside: its second read of
      an unchanged file **must** come back deduped, or the test fails
- [ ] ~~It fails `cargo test` when a change adds 10% to the prefix~~ — **moved
      to `npm test`.** The preamble is TypeScript, supplied by the window; the
      Rust tests build their own tiny one, so a ceiling there would have guarded
      nothing. `figycode-prompt.test.ts` and `figycode-panel.test.ts` now hold
      the ceilings, measured at ~955 and ~866 tokens
- [ ] ~~Baseline recorded before phase 3, and again after each phase~~ — **not
      possible retroactively.** The figures recorded are today's, after all six
      phases. What the harness can do from here is catch the next change; what
      it cannot do is tell us what phases 3–6 bought, because nothing measured
      the before

## Not doing

Per-turn pruning of old tool results; re-reading `FIGY.md` mid-session;
shrinking the offered tool set mid-session; routing the main loop to a cheaper
model. Each is argued in `figy-harness-speed.md`, and each is negative
arithmetic rather than a matter of taste.
