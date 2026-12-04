# Figy Atlas — tasks

The work in [`FIGY-ATLAS.md`](./FIGY-ATLAS.md), as things to tick off. That
document is the argument; this one is the order and the state.

Same rule as [`../figy-harness-plan/TASKS.md`](../figy-harness-plan/TASKS.md):
**checked means written and tested.** A task with no test is not done.

**Where it stands (2026-12-05): phase 0 settled, phases 1–8 written and
green, and phase 2's one deferred item closed.** `cargo test --lib` is
**975 passing**, `npm test` **881**, clippy is
clean and `tsc` is clean. It indexes this repository — 497 files, 5,293
symbols, 6,272 chunks — a second scan reads nothing, `atlas_symbol` answers
questions asked in words, and every session opens with a 100-token card
saying what the project is. **Phases 1–4 are done, which is the line the plan
said had to be useful on its own before anything is spent.** Phase 5 lets
somebody configure the paid half, test both ends of it, and see what it would
cost before deciding; phase 6 is the engine that spends it — embedder, Milvus
schema, and a resumable run; phase 7 is `atlas_search`, the hybrid query all
of it was built to serve. Two items in phase 2 stay open, phase 5's version
check is closed by phase 6, and what remains `[!]` is the live run itself: it
needs a Milvus 2.5+ and a funded key, which is what phase 6 was always
blocked on. Phase 8 is the gate, and it has already paid for itself: it
found that the free half answered **nothing at all** to twenty questions as
real people type them, which no test in the repository could see.
**Phase 8 is built but has not passed** — the three legs that would settle
whether the fusion earns its place need the same server phase 6 is waiting
on, and until they run, phase 7's ranking is a set of arguments rather than
a measured result.

Phases 1–4 are local, add no network call and (bar `sha2`, already in the lock
file) no dependency; they are useful on their own whether or not anyone ever
switches the rest on. Phases 5–7 are the feature a user activates. Phase 8 is
the gate that says whether phase 7 was worth building.

Each phase leaves the tree working and is shippable on its own.

---

## Status

| Mark | Means |
|---|---|
| `- [ ]` | **todo** — not started |
| `- [~]` | **ongoing** — started, not finished. One at a time where possible; two `[~]` in a phase wants a reason |
| `- [x]` | **done** — written **and tested**, `cargo test --lib` and `npm test` green |
| `- [!]` | **blocked** — names what it is waiting on, on the same line |

Four rather than three because this plan has things that can genuinely block
and that nothing in the tree can fix: **a Milvus 3.x server to talk to, and a
funded OpenAI key.** Every task in phases 6 and 7 waits on both. A task sitting
at `[ ]` for a week because of one of those is a lie about the state of the
work — `[!]` says *we cannot start*, where `[ ]` says *nobody has*.

**A task that is dropped is struck through with the reason, not deleted.** The
next person needs to know it was considered.

A phase heading carries its own state once it moves: `— **done, 2026-12-11**`,
or `— **ongoing**`.

---

## The rule this file exists to enforce

> **Nothing in phases 5–7 ships until phases 1–4 are useful without it.**

Phases 1–4 are a walker, a Merkle tree, a symbol table and a map. They cost no
money, send nothing anywhere, and make the harness better on their own. If the
vector half is never built — or is built, measured, and found not to earn its
keep — that work stands.

This is deliberate insurance against the one failure this plan can have: a
retrieval feature that is interesting to build, expensive to run, and quietly
worse than `grep` on the questions people actually ask. Phase 8 is where that
gets found out, and it is cheaper to find out with phases 1–4 already banked.

**And the second rule, from how we work here:** one phase at a time, with a
check-in between. A batch of approved phases is not permission to run them all
together.

---

## 0 · Decisions — **settled, 2026-12-04**

Kept as the record of what was decided and why, so phase 6 does not reopen it.

- [x] **Atlas is part of the harness.** `src-tauri/src/agent/atlas/`, beside
      `tools/`, `ledger.rs` and `rules.rs` — it shares the workspace root, the
      permission classes, the cancellation channel and the ledger, and a
      sibling module would have needed its own copy of all five. Tools in
      `agent/tools/atlas.rs`
- [x] **Store:** `figy-atlas.db` in `app_data_dir()` beside `figy-agent.db`.
      Its own file, **not** `figyman.db` (which syncs to a user's own
      Postgres) and not inside `figy-agent.db` — deleting the atlas should cost
      a re-index, never somebody's conversations
- [x] **Milvus 3.x**, via `milvus-sdk-rust = "3"` and `ClientV2`. The 3.x SDK
      line targets 3.x servers, so that is what we support — checked at connect
      time, with no second code path and no compatibility shim for 2.x clusters
- [x] **Embedding model is the user's choice**, not ours to lock: provider base
      URL, model name, dimensions and key are settings fields. We ship
      `text-embedding-3-small`/1536 as the default because the cost table
      assumes it. **`dimensions` is therefore user-settable, which makes the
      re-normalisation task in phase 6 mandatory rather than conditional**
- [x] **Tool names, frozen before phase 3:** `atlas_search`, `atlas_symbol`,
      `atlas_impact`. The `atlas_` prefix groups them in the registry, in the
      permission prompt and in the transcript, and says which feature a model
      is reaching for. They enter the cached prefix of every request, so
      renaming one later is a cache rewrite for every session in flight
- [~] **The chunk token budget is deliberately not set yet.** ~500 tokens is
      the working assumption behind the cost table and the batcher's
      arithmetic; the real number comes out of phase 2, where the chunker
      exists and can be measured against this repository. Setting it earlier
      would be guessing with extra steps

---

## 1 · The walk and the Merkle tree — **done**

`sha2` is the one addition, and it was already in `Cargo.lock` several times
over (reqwest and tauri both pull it in), so it costs no extra compile.
`ignore` and `rusqlite` were already doing this job elsewhere in the app.

**Where it stood when this phase closed (2026-12-04):** written and green at
**684 passing**, 40 of them the atlas's own, with clippy reporting nothing in
`agent/atlas/`. Three items were left open because they needed a *caller* and
there was none; **phase 3 brought it, and they are ticked below.** no Tauri command, no session hook, nothing
calls `scan()` outside its tests. That is phase 3's work and it is marked
honestly below rather than ticked on the strength of the code existing.

- [x] `agent/atlas/mod.rs`, `agent/atlas/db.rs` — `figy-atlas.db`, schema for
      `files`, `merkle`, `symbols`, `edges`, `manifest`, `state`, every table
      keyed by `workspace`. The last four are empty until phases 2, 9 and 6;
      they are created now because adding a table to a live database is a
      thing to get right once
- [x] `agent/atlas/walk.rs` — the `ignore` walker, `.gitignore` and
      `.figyignore` layered additively
- [x] **`require_git(false)`, and it is the one deliberate difference from the
      editor's walker.** `ignore` honours `.gitignore` only inside a git
      repository unless told otherwise — so a folder with a `.gitignore` and no
      `.git` (an exported worktree, a vendored copy, a project nobody has
      `git init`-ed) walked straight into `node_modules`. For project search
      that costs a slow search; here it costs money and puts somebody else's
      source in the index. **Found by a test that had no `.git` in it; in a
      real repository it would have shipped unnoticed**
- [x] **The root comes from `Workspace`, not from the caller's word** — phase
      3 wired it in `commands/agent.rs`, which resolves the project the same
      way every other tool does
- [x] **The secret denylist, by name, regardless of `.gitignore`:** `.env*`,
      `*.pem`, `*.key`, `id_rsa*`, `*.p12`, `*.pfx`, `credentials*`,
      `*.keystore`, `id_ed25519*`. Runs before anything is opened
- [x] Binary, minified, vendored and generated paths skipped by extension, by
      name and by size (1 MiB), plus a NUL sniff on the bytes when they are
      read anyway — an extension that lied is still caught
- [x] `agent/atlas/merkle.rs` — `leaf = sha256(path ‖ 0x00 ‖ contents)`,
      `node = sha256(sorted child hashes)`, root per workspace. Built in linear
      time by bucketing children by parent; the obvious implementation is
      quadratic and would be 250M comparisons on a 50,000-file monorepo
- [x] **The fast path: mtime and size first**, contents hashed only when either
      differs. Milliseconds, not seconds — an edit and a save inside one second
      is ordinary, and a scan that missed it would stay wrong until something
      else touched the file
- [x] The root comparison short-circuits the whole scan; `changed_directories`
      gives the subtree pruning for the watcher's single-path case in phase 10
- [x] Resumable, in the form that matters: **one transaction per scan**, so an
      interrupted run leaves the last complete state and the next one re-`stat`s
      a tree it still has hashes for
- [x] Hashing on a bounded pool — four threads, via `std::thread::scope`, no
      new dependency. Deliberately modest: this runs while somebody is working,
      and an indexer that makes the editor stutter is one people switch off
- [x] Cancellable, checked every 32 files rather than every batch, so Escape
      during a large scan stops within a few files. **A cancelled scan writes
      nothing**
- [x] Open-time reconcile, and never blocking app launch or the first turn.
      The scan starts on the **first turn of a session**, not at app launch,
      and is deliberately detached: nothing joins the thread, the first
      question is answered while it runs, and `atlas_symbol` says "still
      indexing" until it is not
- [x] Test: **unchanged repository → one root comparison, zero files opened.**
      The property the whole design rests on; if it ever fails, keeping the
      atlas current has stopped being free and everything downstream needs
      re-costing
- [x] Test: one character changed, same length → exactly one file re-read
- [x] Test: renamed, deleted, moved between directories — all three reconcile,
      and a rename is an add plus a remove because the leaf hashes its own path
- [x] Test: a large change between two scans reconciles as a diff, not a
      rebuild — 40 files indexed, 10 edited, 10 re-read
- [x] Test: a `.env` whose `.gitignore` does not mention it is **absent from
      `files`**
- [x] Test: two workspaces keep separate atlases; the same folder reached two
      ways is one workspace; forgetting one leaves the other alone
- [x] Test: an empty workspace still has a root to compare against

**Acceptance — met:** `cargo test --lib agent::atlas` is 40 passing, including
an unchanged repository costing zero reads and a one-character edit costing
exactly one.

**Closed by phase 3.** `scan()` now has a caller — `commands/agent.rs` opens
one index per project and starts it on the first turn — so the acceptance
above is the app and not only a test.

---

## 2 · tree-sitter — symbols, imports, chunks — **written and green**

One pass gives all three. The only heavy new dependency in the plan, and it
arrives once.

**Where it stands (2026-12-04):** `cargo test --lib` is **714 passing**, 71 of
them the atlas's own, and clippy reports nothing in `agent/atlas/`. Parsing
happens inside `read_all`, while the file's bytes are already in hand, so
chunking costs no second read.

- [x] **Grammar set chosen and vendored, and the permanent cost measured** —
      Rust, TypeScript, TSX, JavaScript, JSX, Python, Go, on `tree-sitter`
      0.27.2. **9.1 MB of debug rlibs** (`typescript` 3.4 MB and the runtime
      2.7 MB are most of it; `go` is 0.4 MB), **~30s added to a cold build**,
      nothing on an incremental one. All six grammar crates agree on
      `tree-sitter-language` 0.1.9, so cargo unifies them rather than building
      two incompatible sets
- [x] `agent/atlas/parse.rs` — symbols with `name, kind, line, col, end_line,
      parent, signature`, by S-expression query per grammar, capture convention
      `@name` + `@def.<kind>`
- [x] `agent/atlas/chunk.rs` — one chunk per function, method, class, top-level
      declaration
- [x] **A container with chunked children gets a `header` chunk, not its whole
      body.** Otherwise a class is embedded once as itself and again inside
      every method — paying twice for the same text and returning the same code
      twice in one result
- [x] Oversized bodies split at statement boundaries, parent symbol name
      repeated on each piece, `part 2 of 3` in the header
- [x] Line-window fallback with overlap for files that will not parse and
      languages with no grammar. **Degraded, never skipped**
- [x] Symbol name and signature carried into the chunk's embedded text — the
      most informative token in the chunk, and what makes the BM25 half work.
      A signature spread over four lines collapses onto one, because a header
      with a newline in it would break the format the whole thing rests on
- [x] Grammar and chunker versions written to `state`; a bump invalidates and
      re-chunks. Reported as `reparsed` only when there was a previous scan to
      invalidate — a first scan is not a reparse
- [x] Test: a 900-line file with a 300-line function — boundaries land on
      functions, the big one splits at statements, **nothing ends
      mid-expression**
- [x] Test: a file with a syntax error still yields usable window chunks
- [x] Test: a language with no grammar yields window chunks, not zero
- [x] Test: every query compiles against its grammar. A query that fails to
      compile is silent at runtime — the file just yields no symbols — so it
      has to be caught here
- [x] Test: a single statement longer than the chunk budget still terminates.
      The generated-file case; the obvious splitter loops for ever on it

**Acceptance — met, and against real code rather than fixtures.** The ignored
test `indexing_this_repository` walks this repository: **493 files, 5,137
symbols, 6,117 chunks**, 7.2s cold in a debug build, **17ms warm with zero
files re-read**. Run it with
`cargo test --lib agent::atlas -- --ignored --nocapture`.

**Done later, 2026-12-05:**

- [x] `universal-ctags` when it is on `PATH` and we have no grammar —
      `agent/atlas/ctags.rs`, 30 tests. A Ruby, PHP, Java, C, C#, Swift,
      Kotlin, Lua or shell project was indexed with **zero symbols** and
      invisible to `atlas_symbol`, which is the tool somebody reaches for
      first
- [x] **Probed, not hardcoded** — and it turned out to need four questions
      rather than one. See below
- [x] **Symbols only, never chunks.** A chunk id is the primary key in
      Milvus and is shared by everyone indexing the same repository: if
      ctags could move a boundary, a machine with it installed and one
      without would write rival rows into the same collection for ever.
      Symbols are local to SQLite, so a machine without ctags simply has
      fewer. That is a degradation; the other is corruption
- [x] For the same reason ctags is deliberately **not** part of
      `GRAMMAR_VERSION`: a version that varied per machine would have two
      people on one repository invalidating each other's index on every pull
- [x] Test: a language with no grammar gains symbols where ctags exists and
      **loses nothing where it does not** — one test, asserting on both
      sides, because a test that only ran where the tool happened to be
      installed is a test nobody sees fail

**`ctags` on `PATH` is usually not this program.** macOS ships BSD ctags at
`/usr/bin/ctags`, which rejects `--version` outright — it is what is on the
machine this was written on. Many Linux images ship Exuberant Ctags, which
is the dangerous one: it accepts `--version`, it accepts
`--output-format=json`, and it answers in its own unrelated format. A check
that merely ruled out the BSD one would hand it every file and get nothing
back, with no error anywhere.

**So five questions, and the plan only knew about one of them.** The task
said probe `--list-languages`. That is necessary and nowhere near
sufficient:

1. `--version` — is this Universal Ctags? Positive identification, not
   elimination
2. `--list-features` — was JSON compiled in? Universal Ctags emits it only
   when built against libjansson, and without it `--output-format=json` is
   a fatal error once per batch, on every scan
3. `--list-maps` — which extensions does *this build* handle
4. `--list-fields` — which fields can *this build* be asked for. Upstream
   documents that the letters differ between releases and that this is how
   to find out, so `--fields=` is assembled from the answer. An unknown
   letter is not a field quietly omitted; it is a fatal argument error
5. **And then the real invocation, on a file we wrote, looking for a tag we
   know is in it.** Four right answers and one wrong flag still produce
   silence, and silence is indistinguishable from a repository that has no
   symbols in it

**A CSS selector is not a class.** Ctags reports one with kind `class`,
colliding exactly with Ruby's and Java's, so `styles.css` alone would file
a thousand `.figy-*` rules as classes — a fifth of this repository's symbol
table, matching any query containing "panel" or "row". Markdown headings
and JSON keys are the same shape of problem with less volume. Those
languages are excluded by name, which is a *policy* about what belongs in a
symbol index rather than a guess about the program, and it is the one list
here that is written down rather than asked for. Nothing is lost: those
files are chunked and searchable as text, which is the right way to find a
heading or a selector.

**It cannot wedge a scan.** A third-party binary spawned inside the
indexing loop runs under a watchdog that kills it after twenty seconds,
batched 256 files at a time, capped at 2,000 symbols per file. A killed run
keeps the lines it had already written: the alternative is throwing away
two hundred good files because the last one was pathological.

**And a grammar that found nothing has answered.** A file whose language we
parse properly is never offered to ctags, so a second opinion can never
contradict the parser.

**Still not done, and still deliberately so:**

- [ ] `test_of` inferred from imports first and path convention second, the
      result recording which it was. **Moved to phase 9**, where it belongs:
      turning `./token` into a path in this repository needs the set of files,
      which `parse.rs` does not have and should not — it parses one file at a
      time and knows nothing about its neighbours. Import *specifiers* are
      extracted now; resolving them is the edge-building step

---

## 3 · `atlas_symbol` — **written and green**

The first user-visible win, and it closes the gap `TOOLS.md` calls *"the gap
worth closing first"*. No network, no spend.

**Where it stands (2026-12-05):** `cargo test --lib` is **763 passing**, 119 of
them the atlas's own, clippy is clean, and the frontend's 2 tool tables are
updated so the row is not drawn as a write. The index now has a caller: a
scan starts on the first turn of a session and nothing waits for it.

- [x] `agent/atlas/terms.rs` — identifiers into words, so "refresh token"
      finds `refreshToken`. **The piece the rest rests on**, and not in the
      original plan: `unicode61` splits on `_` and `-` for free but cannot
      split a case change, which is most of how code is named
- [x] `agent/atlas/db.rs` — `symbols_fts`, an FTS5 table carrying each
      symbol's name, the pieces of its name, its parent and its path.
      Deletion by trigger, insertion from Rust — **asymmetric on purpose**:
      SQL cannot split `refreshToken`, but forgetting to delete is the
      failure that leaves an index pointing at functions that are gone
- [x] `agent/atlas/service.rs` — the background indexer. `start()` is
      idempotent, so a watcher, two windows and a tool call can all ask at
      once and only one scan runs
- [x] `Watch` replaces the bare cancel closure: cancellation and progress
      travel together, because a progress bar with no cancel button is not a
      thing anybody wants
- [x] `agent/tools/atlas.rs` — `atlas_symbol(query, kind?, limit?)`,
      declarations only, FTS5-backed
- [x] Headline obeys the existing grammar — `<subject> — <outcome>[, <scale>]`,
      one line, no full stop. The assertion in `tools/mod.rs` enforces it
- [x] Says which backend answered: `(index)`, because an index can lag the
      files where a language server cannot
- [x] Added to `FLOOR` and to `SUB_TOOLS`
- [x] Registered in `registry()` **in a fixed position**, after the three
      language-server tools — the order is part of the cache prefix
- [x] Wired into the app: one index **per project, not per window**, opened in
      `commands/agent.rs` and shared. Keying it per window would have two
      conversations on one repository scanning the same tree into the same
      SQLite file and fighting for the write lock
- [x] Degrades out loud while indexing: `still indexing (38%) — use grep for
      now`. **The point is not politeness.** An empty result reads to a model
      as *this does not exist*, and it acts on that
- [x] Test: the registry stays under 6,000 tokens — **5,561, and the test was
      not relaxed**. 439 left, and phases 7 and 9 add two more tools, so the
      next one to be written should be costed before it is written
- [x] Test: every parameter has a description, and the guard against a
      description naming a tool that does not exist still passes — **it
      caught `refreshToken` in backticks on the first run**
- [x] Test: forty `grep` hits for a name become one declaration
- [x] Test: an FTS5 operator in a query (`Result<T, E>`, `NOT token`) is text
      and not syntax. Unquoted, each is a syntax error surfacing as a failed
      tool call, which would teach the model to avoid a whole class of real
      question

**Acceptance — met, against this repository rather than a fixture.** The
ignored test asks it four questions no text search can answer and checks the
answers: "merkle tree" → `Tree`, "split identifier" → `split_identifier`,
"binary extension" → `BINARY_EXTENSIONS`, "workspace id" → both definitions of
`workspace_id`. No language server involved.

**What running it against real code changed:**

> **Code now outranks the tests of it**, and that rule exists because the
> index answered a real question badly. Asking this repository for "chunk
> file" returned five tests and no code — the house style names a test in a
> whole sentence, so to BM25 a test is a better match for any question asked
> in words than the function it covers. `walk::is_test_symbol` and a band in
> the `ORDER BY` fix it; tests are ranked down, never hidden, because "where
> is this tested" is a real question too. **A fixture would never have shown
> this**, because a fixture does not have a house style.

---

## 4 · The map seed — **written and green**

**Where it stands (2026-12-05):** `cargo test --lib` is **786 passing**,
clippy clean, frontend green, typecheck clean. On this repository the card is
**100 tokens of its 600 budget**:

```
## This project

fig-alternative — 497 files.
Languages   typescript 207 · tsx 131 · rust 100 · markdown 34 · json 9 · javascript 5 · shell 2 · xml 2
Layout      src/components 155 · src/services 148 · src-tauri/src 98 · docs 23 · src/hooks 9
Build       npm: build, dev, preview, tauri, test · cargo (src-tauri)
```

**A conflict in this phase's own task list, and how it was settled.** It asked
for one block holding both the project's shape *and* `indexed 4 min ago`, and
also that the block contain no volatile value. Those cannot both hold. So the
map is **two functions**, and the split is the design:

| | Where it goes | Why |
|---|---|---|
| `map::card` | System prompt, beside `FIGY.md` | Structural. Does not move. Byte-identical between runs, which is what lets it be cached at all |
| `map::status` | **First user message**, past the breakpoint | `4 min ago` is a different string every minute. In the prefix it would cost every byte of every request for the session, and nothing on screen would ever say so |

- [x] `agent/atlas/map.rs` — generated, never written: directory counts from
      the walk, languages from extensions, build commands from the manifests
      that declare them
- [x] **Hard cap 600 tokens**, enforced by building sections in priority order
      and stopping — in code, not by discipline
- [x] Frozen for the session, beside `FIGY.md`, in `commands/agent.rs`
- [x] **The git branch line rides in the first user message.**
      `Session::with_seed` holds it and `send` attaches it **once**, then
      drops it: history is append-only, so a line re-sent per turn would
      leave turn thirty carrying thirty freshness lines contradicting each
      other
- [x] The picker is given the **unseeded** prompt. It routes on what the
      person asked for, and `atlas: 497 files · indexed 4 min ago` is not
      something anybody asked
- [x] Freshness is **rounded to the minute**, so a whole minute of elapsed
      time is one string rather than sixty
- [x] Shows atlas state: `atlas: 497 files · 5,293 symbols · indexed just
      now`, or `atlas: building, 38%`
- [x] Test: the cap holds on a 50,000-file monorepo — and the card still says
      something, rather than being cut to a stub
- [x] Test: **no volatile value in the frozen block.** Checks for the
      *shapes* a volatile value takes, not one string, because the next
      person to add a line here will not have read the comment
- [x] Test: a ten-turn scripted session caches on every turn — the prefix is
      byte-identical ten times over, the card is in it, and exactly one
      message in the conversation carries the seed
- [x] Test: ties are broken by name, so the ranking never wobbles between
      runs. A `HashMap` order anywhere in here and two identical sessions
      would have different prefixes, visible only on a bill

**Two defects found by running it on this repository, not by review:**

> **`cargo` was missing from a project that is half Rust.** The first version
> looked for manifests at the root only — but this is a Tauri app, so
> `package.json` is at the top and `Cargo.toml` is in `src-tauri/`. A
> frontend at the root with its backend one level down is one of the most
> common shapes there is. Now searched one level deep and labelled
> `cargo (src-tauri)`; not recursive, or a monorepo would list forty.
>
> **Three of eight npm scripts were things nobody runs.** `prebuild`,
> `predev` and `postinstall` are lifecycle hooks npm fires itself. Listing
> them tells the model `npm run prebuild` is a thing to do, which is untrue.
> Dropped when they hook a script in the file *or* one of npm's own
> lifecycle events — the second half is what `postinstall` needed, and the
> first version let it through without it.

**Acceptance:** a cold session's first turn does not call `ls`.

---

## 5 · Settings, keychain, connection test, cost estimate — **written and green**

Before anything can send code anywhere. Phases 1–4 must be in; nothing here
depends on 6 or 7, and **6 and 7 cannot start without it**.

**Where it stands (2026-12-05):** `cargo test --lib` **815 passing**, `npm
test` **881 passing**, typecheck clean, clippy clean in every touched file.
The pane is there, both Test buttons make real calls, and nothing in it has a
key in it.

- [x] Settings → **Atlas** pane: feature toggle, **default off**
- [x] Milvus URI, token, collection name
- [x] **Embeddings: provider base URL, model name, dimensions, key — all
      user-settable.** Model is a text field, not a fixed list: a new model
      should work the day it ships, and an OpenAI-compatible endpoint of
      somebody's own should work without a release from us. Dimension count
      ~~and price~~ come from the first successful call, not a table we maintain
- [x] **Keys in the `secrets` keychain module** — never a config file, never
      the ledger, never a log. `Credential::MilvusToken` and
      `Credential::EmbeddingKey`, under account `figy-atlas`
- [x] **Test connection** for Milvus, reporting a sentence a person can act on
- [x] …**including the server-version check** — was `[!]` on phase 6 and is
      now closed by it. Milvus publishes **no REST version endpoint**; the
      version is reachable only over gRPC, which arrived with
      `milvus-sdk-rust`. `probe::milvus` now connects through
      `store::Store::connect`, which asks and refuses anything below 2.5
- [x] OpenAI key validated with one cheap call before it is accepted — one
      word embedded, and the vector's own length is the dimension count
- [x] Per-project row: chunk count, indexed-at, **Index** / **Re-index** /
      **Forget**
- [x] **The pre-index confirmation** — files, chunks, estimated tokens,
      estimated dollars, and the two destinations by name. Nothing is estimated
      after the fact: the walk and the chunker have already run
- [x] **Forget this project** deletes the SQLite rows
- [x] …**and the Milvus partition** — closed by phase 6.
      `Indexer::forget_everywhere` deletes the remote rows first and the
      local ones second, because `manifest` is the only record of which
      remote rows are this project's. **An unreachable Milvus does not stop
      the local half**: the person asked for the project to be forgotten, and
      the orphans are reported in the sentence rather than hidden
- [x] **Feature off ⇒ the tools that would spend money are not in
      `registry()` at all** — decided once at session start and frozen.
      See the conflict below for why that is not every `atlas_` tool
- [x] Test: feature off ⇒ zero network calls, and a tool list byte-identical
      to today's plus `atlas_symbol`
- [x] Test: no key material reaches the ledger, a log line, or an error
      message. Three of them: the settings struct **cannot hold** a secret,
      the JSON written to disk has none, and no failure sentence quotes the
      credential it failed with

**A second conflict in this file, and how it was settled.** The line above
read *feature off ⇒ **the three** atlas tools are not in `registry()`*. But
phase 3 shipped `atlas_symbol` in `FLOOR`, and this plan's own promise is
that **phases 1–4 are useful on their own** — a local index, searched
locally, costing nothing. Both cannot hold.

> The gate is **network dependence, not the `atlas_` prefix.**
> `LOCAL_ATLAS_TOOLS = &["atlas_symbol"]` names what stays; everything else
> under the prefix is held back until the switch is on. Two tests keep phase
> 7 to the promise: one asserts the list with the feature off, one asserts
> that a tool not in `LOCAL_ATLAS_TOOLS` never appears there.

**A thing the task list asked for that does not exist.** "Dimension count and
price come from the first successful call." Dimensions do — the response
vector's length *is* the answer, which is better than a table because it
cannot drift. **Price does not: no embedding API reports what it charges.**
Neither OpenAI, Voyage, Cohere nor an endpoint of somebody's own returns a
figure in any response. So the price is **declared**, with the precedent
already in this codebase — `ProviderModel.input_price`, typed by the person
who knows what they are paying. The field says so in its hint, so nobody
files it as a missing feature. A price left unset says *for an unknown
amount* rather than showing a confident `$0.00`.

**The settings dialog's one rule, broken here on purpose.** Every other tab
feeds one draft and the footer's **Save** writes all of it, and the file's
own comment says why. The Atlas tab loads and saves itself, because **the two
credentials never enter the draft** — nothing loads them, since the window is
told `hasMilvusToken: true` and never the token. So the key boxes start empty
and mean *leave what is stored alone*; the save is three-state (omit to keep,
empty string to delete, a value to replace). On that tab the footer's Save is
**not offered at all**: one button that wrote four tabs and silently skipped
the fifth is the worse of the two surprises.

**Index and Re-index are one button.** On a Merkle index they are the same
operation — the walk compares hashes and touches only what changed. A full
rebuild is Forget, then Index: two deliberate clicks, rather than one button
that quietly costs a hundred times what the other does.

**Acceptance:** a person can set the whole thing up, find out what it would
cost them, and decide not to — without a byte having left the machine.

---

## 6 · Milvus and the OpenAI embedder — **written and green; the live run is `[!]`**

The engine room.

**Where it stands (2026-12-05):** `cargo test --lib` **877 passing**, `npm
test` **881**, clippy clean in every touched file, typecheck clean. Every
piece is written and tested as far as it can be tested without a server — and
the retry loop is tested against a **real socket**, not a mock. What is left
`[!]` is the one thing that genuinely needs a Milvus and a funded key: the
end-to-end run.

- [x] `milvus-sdk-rust = "3.0.5"` added, using `ClientV2`. **It is not a
      small dependency** — 36 crates, `tonic` and `prost` among them, and a
      second TLS stack in `rustls` beside the `native-tls` everything else
      uses. Weighed against doing it over the v2 REST API with the `reqwest`
      already here, which is how phase 5's Test button worked and which costs
      nothing new. REST loses on one point and it is decisive: **there is no
      REST endpoint for the server version**, and a version we cannot read is
      a version we cannot refuse. The failure then arrives as a collection
      that will not create, mid-index, in front of somebody who has already
      paid to embed half their repository. Pinned to a patch version, not
      `"3"`, because `tonic` is pinned with `=` inside it
- [x] Server version checked at connect; a mismatch names the version found
      and the version needed, **in settings**, not as a runtime failure on
      turn 9. This also closes phase 5's `[!]` — `probe::milvus` now goes
      through `Store::connect`, so the Test button and the indexer fail in
      the same place for the same reason
- [x] Collection created: `id`, `workspace` (partition key), `path`, `symbol`,
      `kind`, `lang`, `start_line`, `end_line`, `text` (`enable_analyzer`),
      `text_sparse` (`SPARSE_FLOAT_VECTOR`), `dense` (`FLOAT_VECTOR`)
- [x] `Function { type: BM25, input: ["text"], output: ["text_sparse"] }` —
      **Milvus builds the sparse vector; we never ship a tokeniser**
- [x] Indexes: `HNSW` + `COSINE` on `dense`; `SPARSE_INVERTED_INDEX` + `BM25`
      with `DAAT_MAXSCORE` on `text_sparse`
- [x] **Deterministic ids** — `sha256(path ‖ symbol ‖ line ‖ text)`, from
      phase 2 — so a re-index overwrites rather than duplicates, and an
      interrupted run leaves no orphans. See the correction below: it is
      `upsert` that makes this idempotent, not `insert`
- [x] Re-index a file: delete by filter `path == … && workspace == …`, then
      write
- [x] `agent/atlas/embed.rs` — OpenAI on the `reqwest` client already shipped
- [x] **Batch by token count, not item count.** 2,048 inputs *or* 300,000
      tokens, whichever binds first
- [x] Inputs over 8,192 tokens split, never truncated; the pieces are
      averaged back into one vector
- [x] 429 and 5xx retried with exponential backoff and full jitter; a rate
      limit is not a failed index. 4xx that will not improve is **not**
      retried
- [x] **Re-normalise when `dimensions` shortened the vector** — applied to
      every vector unconditionally, because a conditional here is wrong the
      first time a provider changes its mind
- [x] Bounded, configurable concurrency — `embed_concurrency`, clamped 1–16
      where it is read rather than at the form
- [x] Model and dimension written to `state`; changing either forces an
      announced rebuild, never a silent degradation
- [x] **Embedding tokens and dollars recorded in `agent/ledger.rs`** beside
      completion tokens, in their own table
- [x] Test: a corpus of large functions batches without exceeding either limit
- [x] Test: the same chunk indexed twice produces one row
- [x] Test: a run killed halfway resumes and converges to the same row count
- [x] Test: a 429 is retried and the index completes — **against a real
      socket**, because what is being tested is the client's retry path and a
      mock that stands in for the client tests neither
- [x] Test: the switch being off stops it before a socket opens, timed rather
      than asserted on a string
- [!] **Acceptance: index this repository for real** — waits on a Milvus 2.5+
      and a funded key, which is what this phase was always `[!]` for

**The correction that mattered most: `insert` is not idempotent.** This file
said *"deterministic ids so insert is idempotent"*. The first half is right
and the second is not. **Milvus `insert` does not replace a row with a
duplicate primary key** — it keeps both, and a query returns whichever
segment answers first. A re-index would have doubled the collection instead
of refreshing it, with nothing anywhere reporting a problem. `store::Store`
uses `upsert`. The deterministic id is what makes *that* work; it was never
`insert` that made it idempotent.

**Three decisions this phase had to make that the plan did not cover:**

> **Delete-then-write, not upsert alone.** A file that *lost* a function has
> rows nothing will ever write over, so the index keeps answering with code
> that is not there. That is the failure an index has and a grep does not,
> and the one people lose trust over. Every file's rows go before its new
> ones arrive.
>
> **Mark after the write, never before.** The queue is
> `manifest.embedded_at IS NULL` and nothing else. Marked first, a run that
> dies between the mark and the write loses chunks silently and for ever.
> Marked after, the worst case is paying for one batch twice — a fraction of
> a cent, converging on the same rows because the id is deterministic.
>
> **Three bytes to the token here, four in the dialog.** `settings.rs` counts
> four, which is about right for prose and a little optimistic for code; fine
> for a price with the word "about" next to it. It is not fine for a hard
> limit, where going over is a rejected request rather than a rounding error.
> So `embed.rs` uses three. The dialog's guess is then **corrected by
> measurement** — the provider reports what it billed, and the real ratio is
> stored per project and used for the next estimate.

**What the window gained:** an **Embed and store** button that appears only
when the switch is on, a Stop beside it, and a line showing what has actually
been billed against what was quoted — including the measured bytes-per-token,
so a bad guess is visible rather than believed.

---

## 7 · `atlas_search` — **written and green**

**Where it stands (2026-12-05):** `cargo test --lib` **909 passing**, `npm
test` **881**, clippy clean in every touched file, typecheck clean. The tool
exists, is gated, degrades out loud, and never quotes a body it has not
checked against the file on disk.

- [x] `hybrid_search` with two sub-requests — the dense vector against
      `dense`, the **raw query text** against `text_sparse`, where Milvus
      runs it through the same analyzer that built the index. Nothing of ours
      is in that path, which is the point of having the server own BM25
- [x] Fused with **`RRFRerank(k=100)`**. `WeightedRerank` is available in the
      SDK and deliberately not used: RRF compares *ranks*, and cosine
      similarity and a BM25 score are not comparable numbers. Phase 8 may say
      otherwise; a hunch may not
- [x] Local re-rank over facts already in SQLite: symbol-name match up, tests
      down unless asked for, recently-touched files up, **max two chunks per
      file**
- [x] **Graded output** — bodies for the top three, capped at 60 lines and
      elided **in the middle**; the rest one line apiece
- [x] A row whose file has moved is **re-read from disk before it is shown,
      or dropped to location-only** with a marker
- [x] Milvus unreachable ⇒ a one-line result naming the host, while
      `atlas_symbol` keeps working
- [x] Test: a typical result is **under ~1,500 tokens** — asserted twice, on
      the renderer and end to end through the tool
- [x] Test: stale rows are marked or withheld, never quoted confidently
- [x] Test: Milvus down and the free tool still answers in the same context
- [x] Test: the tool is **not in the registry** when the atlas is off, and
      switching it on adds exactly one tool and moves none

**Phase 5's gating promise, now actually under load.** `LOCAL_ATLAS_TOOLS`
was written in phase 5 to settle a conflict, with a test that said *the day
somebody adds `atlas_search`, this test fails and the only way to pass it is
to gate it on the setting*. It did fail, and it was. The registry is now
`registry_with(atlas_search: bool)`, behind a process-wide switch set
wherever the settings are read.

**The conditional tool is appended, not slotted in beside its sibling.** It
reads worse and it is right: the tool list is the first thing in the request
and caching is a prefix match, so a tool inserted in the middle moves every
tool after it and rewrites the whole block the day somebody switches the
feature on. At the end, the two sets share every byte up to the point they
differ. There is a test for that, and it is the second assertion in the
gating test rather than a comment.

**A bug this phase's own test caught, and it would have been invisible.**
The freshness check compared `metadata.modified()` in **seconds** against a
stored mtime in **milliseconds**, so every unchanged file read as changed.
Nothing failed: the tool silently re-chunked every file in every result and
the output stayed correct, just slower and for no reason. Fixed by calling
`walk::modified_millis` — the same function the scan uses — rather than
writing the conversion a second time.

**Three bands and no coefficients.** The re-rank sorts into bands rather than
computing a weighted score, for the reason `db.rs` already gives about
symbols: a weighted sum has coefficients, coefficients get tuned, and nobody
can say afterwards why a result moved. A band is a rule somebody can read and
argue with. Tests go **down, never out** — "where is this tested" is a real
question, and a hidden result cannot be asked for.

**Acceptance:** a model can ask what the code *does* without knowing what it
is called, and nothing it is shown is a quote of code that has moved.

---

## 8 · `evaluation/` — the gate — **written, and it has already found
something**

**Where it stands (2026-12-05):** `cargo test --lib` **945 passing**. The
question set, the scorer, the three gates and a CI workflow are checked in.
The symbol leg runs on every build. The three legs that need a server have
never run and report as such.

- [x] **Twenty real questions taken from our own transcripts**, answers known
      in advance. Verbatim, including the spelling — see below
- [x] Measured on **answer in top 3**
- [x] Three legs defined — dense-only, sparse-only, hybrid — with the gate
      written: **hybrid must beat both, or the fusion is wrong**
- [!] Running those three needs a Milvus 2.5+ and a funded key. Same block as
      phase 6's acceptance run, and the same honest reporting: *not run*
- [x] Checked in, runs in CI (`.github/workflows/check.yml`, which did not
      exist), fails the build on a regression
- [x] **The ledger comparison** — `Comparison`, on `$ per completed task`,
      turns-to-first-edit and cached-read hit rate, with the hit-rate rule
      checked first and on its own
- [!] Running it needs twenty real tasks done twice. Instrument built,
      experiment not run
- [x] **The failure to watch for, by name:** `paid_twice` reads it out of the
      transcript — an `atlas_search` followed, in the same turn, by a `grep`
      for words the search already had
- [x] If the hit rate falls, the prefix is being invalidated — **a net loss
      however good the answers look** — and `Comparison::verdict` fails on
      that before it looks at the money

**The question set is taken, not written.** Twenty questions pulled out of
the ten transcripts of building this app, in the words somebody typed while
looking at a bug: *"our editor have a critical issue. lets say when open
.env then click other any file lets say demo.py but that file also showing
.env data sometime why fix that issue"*. Nothing is tidied up. An evaluation
set rewritten into clean English measures a question distribution nobody
asks, and the index would then be tuned for the questions we wish people
asked.

**Each question carries the commit that answered it, and that is the whole
audit trail.** The expected answer is the file that commit changed. The
answers were therefore fixed months before the index existed, so no question
here can have been quietly shaped around what the index happens to return —
which is the failure mode of every evaluation set written by the same person
who wrote the retrieval. A test asserts every expected path still exists,
because the set rots silently the moment a file moves.

**A leg that did not run is not a leg that passed.** `Verdict::NotMeasured`
is a third state, `passed()` is false for it, and the fusion gate returns it
whenever any of the three server legs is missing. The single thing this file
exists to prevent is a green check mark that means *we did not look*.

**The sparse leg is Milvus's BM25 and not SQLite's FTS5**, even though FTS5
is already here and free to run. They are different tokenisers over
differently chunked text; a fusion gate against FTS5 would be comparing
three things that differ in more than the fusion.

### What the gate found before the paid half ever ran

**The free half answered 0 of 20.** Not badly — *nothing*, an empty list,
twenty times. `match_query` joins every word with FTS5's implicit AND, which
is right for `refresh token` and fatal for a sentence: no symbol's indexed
terms contain every word of a user's complaint. And `atlas_symbol` invites
exactly that, in its own schema: *"What you are looking for, in words or as
a name."*

So the narrow query now widens when it finds nothing — `terms::match_any`,
an OR over the same words, run only after the AND returned empty. **5 of 20
in the top three, 3 of them first**, with six more at ranks 4–7. That is the
recorded baseline and the control the paid half has to beat.

**But a name is never widened, only a question** — four words or more,
counted on the words typed rather than the terms they expand into. Asking
for `oldName` after a rename must return nothing, which is the truth;
widening it returns `newName`, because `oldName` splits into `old` and
`Name` and `Name` matches. That is the index answering confidently about a
symbol that is not there — the exact failure phase 7 spends a whole
freshness check to prevent — arriving through the back door of a
helpful-looking fallback. There is a test named after it.

**None of this was visible before there was a gate**, which is the argument
for the gate. The tool had tests, the tests passed, and every question a
real person had typed at it returned nothing at all.

**The baseline is counts, not percentages.** A regression is a question that
stopped being answered. A float that drifts in its last bit is not one and
should not be able to look like one.

**Acceptance:** `$ per completed task` moves the right way, measured rather
than argued. Until the three server legs and the twenty paired tasks have
actually run, **phase 8 has not passed — it has only been built**, and the
plan's own rule applies: a phase whose number did not move gets reverted,
not kept because it was reasonable.

---

## 9 · `edges` and `atlas_impact`

Needs phases 1–2 and nothing else. Independent of 5–8, and can run before them.

- [ ] `atlas_impact(path)` — importers, imports, and the tests that cover it, in one
      result
- [ ] **Barrel files detected and marked, not followed** — an edge that is true
      and useless is still a lie about blast radius
- [ ] Added to `SUB_TOOLS`
- [ ] Test: a file behind a barrel re-export reports its real importers
- [ ] Test: a project with no test naming convention still finds tests by
      import

---

## 10 · The rest

A day each, none on the critical path.

- [ ] `notify` watcher, debounced, reusing the editor's — the walk stays the
      mechanism, the watcher is the optimisation
- [ ] Re-index on branch change
- [ ] `workspace/symbol` in `src/services/lsp/` — the one request the client
      does not implement, after which `atlas_symbol` prefers it where a server
      is up
- [ ] An `atlas` CLI surface for debugging, sharing the same core services

---

## Gates, and what each can close

| Gate | Where | What it can stop |
|---|---|---|
| Registry stays under 6,000 tokens | phase 3 | a fourth tool, or a long description |
| Cached-read hit rate unchanged | phase 4 | the map seed, if it invalidates the prefix |
| Cost estimate within 10% of the ledger | phase 6 | shipping the confirmation as written |
| Hybrid beats dense-only and BM25-only | phase 8 | the fusion, and possibly phase 7's ranking |
| `$ per completed task` moves the right way | phase 8 | **the whole vector half** |
| Cached-read hit rate does not fall | phase 8 | the whole vector half, before the money is even looked at |

The last row of the three phase-8 rows is checked first in code, and on its
own: a hit rate that fell is a loss on every turn of every session,
including the ones that never search, and no ranking number buys it back.

The `$ per completed task` row is the one to mean. Phases 1–4 stand on their own; phases 5–7 are
a bet, and phase 8 is how we find out whether it paid. A phase whose number did
not move gets reverted, not kept because it was reasonable.

---

## What this file does not cover

- **The panel's use of any of it.** `atlas_search` from the editor panel, with
  the open file as a `path` filter, is obvious and is not scoped here.
- **Anything multi-repository or team-shared.** A different product: an auth
  story, a tenancy model, and somebody else's source in your results.
- **Embedding providers other than OpenAI.** The embedder sits behind a trait,
  so a second one is a day's work; nobody has asked for one.
