# Figy Atlas — index the repository once, retrieve by meaning

**Status: proposal.** Supersedes an earlier sketch, since deleted; where this
document argues against "the earlier sketch", that is what it means. Modelled on
[zilliztech/claude-context](https://github.com/zilliztech/claude-context).
Checked against `src-tauri/src/agent/tools/mod.rs`, `src-tauri/Cargo.toml`,
the Milvus docs and the OpenAI embeddings API on **2026-12-04**.

---

## What it is

A repository is walked once, split into chunks on syntax boundaries, embedded,
and stored in **Milvus**. From then on the harness asks a question in English
and gets back the three functions that answer it, instead of discovering the
project again from `ls`.

> **Every question the harness is asked begins by rediscovering the same
> repository, and the discovery is billed on every turn that follows.**

`CODE-AGENT.md` establishes why that is expensive: the API is stateless, input
is ~97% of the volume, and a tool result on turn 3 is still being paid for on
turn 30. What it could not say — the agent had no way to fix it — is that **the
expensive turns are the early ones, and they are the same every time.** The same
four greps, the same three speculative reads, the same `package.json`, on
Tuesday and again on Wednesday, in a repository that did not change in between.

Figy Atlas is that work done once, when nobody is waiting, and kept.

### Decisions already taken

| | |
|---|---|
| **Where it lives** | **Inside the harness** — `src-tauri/src/agent/atlas/`. Atlas is part of Figy Harness, not a component beside it |
| **Vector store** | **Milvus 3.x** — self-hosted open source, or Zilliz Cloud. `milvus-sdk-rust = "3"`. URI and credentials in settings |
| **Embeddings** | OpenAI. **The user sets model, dimensions and key in settings**; we ship defaults, not a hardcoded choice |
| **Integration** | Three functions in `tools::registry()`, named `atlas_*`. No server, no protocol, nothing to supervise |
| **Default state** | **Off.** Figylo works exactly as it does today until somebody turns this on |

**Atlas is a part of the harness, and that is a structural decision, not a
filing one.** It sits at `src-tauri/src/agent/atlas/`, beside `tools/`,
`ledger.rs` and `rules.rs`, because everything it does is in service of a turn:
it shares the workspace root, the permission classes, the cancellation channel
and the ledger. A sibling module would have needed its own copy of all five.

```
src-tauri/src/agent/
├── atlas/
│   ├── mod.rs        the index, and its public surface to the tools
│   ├── db.rs         SQLite: files, merkle, symbols, edges, manifest, state
│   ├── walk.rs       the `ignore` walk, .figyignore, the secret denylist
│   ├── merkle.rs     leaves, nodes, the changed-file set
│   ├── parse.rs      tree-sitter: symbols and imports
│   ├── chunk.rs      AST chunk boundaries, oversize splitting, fallback
│   ├── embed.rs      the embedding provider trait, and OpenAI behind it
│   ├── milvus.rs     collection, insert, delete-by-filter, hybrid search
│   └── map.rs        the 600-token project card
└── tools/
    └── atlas.rs      atlas_search, atlas_symbol, atlas_impact
```

### Off until it is switched on

Figylo's promise is that it needs no account and no network. Figy Atlas needs
both, so it is **a feature the user activates**, not a thing that happens to
them: no key, no indexing, no network calls, and a harness whose tool list does
not mention it.

What activation looks like, in order:

1. Settings → **Atlas**: a Milvus URI, a token, an OpenAI key.
2. Per workspace, **Index this project** — a button, never automatic.
3. Before the first request leaves the machine, a confirmation that states the
   facts: *"493 files, 6,117 chunks, ~1.5M tokens → OpenAI
   (`text-embedding-3-small`), about **$0.03**. Chunks and embeddings will be
   stored in Milvus at `milvus.internal:19530`."*

Nothing is estimated after the fact. The count comes from the walk and the
chunker, which have already run — walking and chunking are local and free, and
only the embedding call costs anything. `ScanReport::chunk_bytes` is the figure
the quote is built from, and it is the chunk text rather than the file sizes:
every chunk carries a header line and windowed files repeat ten lines at each
seam, so the text sent is larger than the source it came from. Quoting from
file sizes would quote low.

---

## What it costs

Verified against OpenAI's pricing page, 2026-12-04:

| Model | Dimensions | Max input | Per 1M tokens |
|---|---|---|---|
| `text-embedding-3-small` | 1536 | 8,192 | **$0.02** |
| `text-embedding-3-large` | 3072 | 8,192 | $0.13 |
| `text-embedding-ada-002` | not stated | 8,192 | $0.10 |

The first row below is **measured**, not estimated — `cargo test --lib
agent::atlas -- --ignored --nocapture` indexes this repository and prints it.
The rest scale from it.

| | Chunks | Tokens | `3-small` | `3-large` |
|---|---|---|---|---|
| **This repository** (measured) | **6,117** | **1.47M** | **$0.029** | $0.19 |
| A large monorepo (×8) | ~50,000 | ~12M | **$0.24** | $1.56 |
| A day's editing, re-indexed | ~200 | 48K | **$0.001** | $0.006 |
| One query | 1 | ~20 | **$0.0000004** | — |

The measurement corrected a guess that was 2.7× too high. This doc previously
assumed ~500 tokens to a chunk, reasoning that a chunk is a function; the real
figure on this corpus is **240**, because most functions are short and the long
ones are the minority that gets split. Worth recording as a caution rather than
quietly fixing: the arithmetic in a design doc is a guess until something runs
it, and this one was wrong in the direction that flatters the design.

**The first index of a large repository costs less than a cup of coffee, and
every day after that is free.** `text-embedding-3-small` is the default for that
reason; `3-large` is 6.5× the price for a gain nobody has measured on our
corpus, so it is a setting rather than a recommendation.

Embedding tokens are recorded in `agent/ledger.rs` beside completion tokens, so
the number stays a fact rather than a memory.

---

## The three questions

The specification is the list of questions that cost turns today, against the
tools in `registry()` as it stands.

| The question | Today | After |
|---|---|---|
| *What is this project?* | `ls`, `glob`, read `package.json`, read `README.md` — 3–4 turns, ~4K tokens, **every session** | seeded, 600 tokens of frozen prefix |
| *Where is `claimFront`?* | `grep` → 40 hits across comments, strings and a changelog | `atlas_symbol` → 3 declarations |
| *Where is the code that retries a failed upload?* | `grep "retry"`, `grep "upload"`, guess again — **unanswerable**, because `grep` needs a name the model has not got | `atlas_search` → the function, wherever it is, whatever it is called |

The third is why this exists. The first two fall out of the same walk, which is
why they are in this document rather than a different one.

**What this does not replace.** `definition`, `references` and `diagnostics`
already work, through a language server that understands the language. Where a
server is up it wins — it knows about shadowing, re-exports and overloads, and
no embedding does. **Figy Atlas answers *where should I look*. The language
server answers *what is true*.**

---

## The pipeline

```
workspace
   │
   ├─ walk ......... `ignore` (ripgrep's walker — already a dependency, already
   │                  honours .gitignore; it is what makes project search skip
   │                  node_modules), plus .figyignore and the secret denylist
   │
   ├─ Merkle ....... hash every file, hash every directory from its children,
   │                  compare the root against last time. Equal → stop here.
   │
   ├─ parse ........ tree-sitter → symbols, imports, chunk boundaries
   │
   ├─ chunk ........ one chunk per function, method, class; oversized bodies
   │                  split at statement boundaries keeping the parent symbol;
   │                  a line window for anything unparseable
   │
   ├─ embed ........ OpenAI, batched by token count, retried with backoff.
   │                  A chunk whose content hash is unchanged is never re-sent.
   │
   └─ store ........ Milvus: chunk text + dense vector (+ BM25 sparse, which
                      Milvus generates itself). SQLite: everything local.
```

**Nothing in this blocks anything.** Not app launch, not the first turn. The one
thing this app cannot afford is to become what `LSP.md` warns about —
*"rust-analyzer sitting on a gigabyte of RAM while a terminal tries to start
fast."* On a workspace mid-index the map line reads `atlas: building, 38%` and
`atlas_search` answers `atlas_search: still indexing (38%) — use grep for now`,
which is rule 5: phrased as what to do instead.

### The Merkle tree

claude-context's best idea, and the one that makes "maintained continuously"
affordable. Their README confirms they use one and does not describe the
mechanics, so here are ours — a leaf per file, a node per directory:

```
leaf(file) = sha256(relative_path ‖ 0x00 ‖ contents)
node(dir)  = sha256(sorted child hashes, concatenated)
root       = node(workspace)
```

On open:

1. Walk, recomputing leaves — **mtime and size first**, contents hashed only
   when those differ, so a clean repository is one `stat` per file.
2. Compare the new root against the stored one. Equal → **done**, in a single
   comparison. No parsing, no embedding, no network, no spend.
3. Unequal → descend only into subtrees whose hash changed. A one-file edit in a
   50,000-file monorepo touches one path from root to leaf.
4. Re-chunk those files; embed only chunks whose content hash is new; delete the
   Milvus rows for chunks that no longer exist.

This is why the watcher is an optimisation rather than the mechanism. `notify`
(already a dependency, already used by the editor) tells us *sooner*; the walk
on open catches everything it missed — a `git checkout`, time with the app
closed, a network volume.

### Chunking

A chunk should be a function, not 512 characters that end mid-expression.
tree-sitter per language gives symbols, imports and chunk boundaries in one
pass, and **this is where it earns its build time** — not in symbol extraction,
where `universal-ctags` on `PATH` is enough.

- One chunk per function, method, class, or top-level declaration.
- A body over the embedding budget splits at statement boundaries, with the
  parent symbol name repeated on each piece so a fragment is still legible.
- No grammar for the language, or a file that will not parse: a line window with
  overlap. Degraded, never skipped.
- Each chunk carries its symbol name and signature into the embedded text. The
  name is the most informative token in the chunk, and it is what makes the BM25
  half of the search work.

---

## Embeddings

**The user chooses the model.** Provider base URL, model name, dimensions and
key are all settings fields — we ship sensible values, not a hardcoded choice.
`text-embedding-3-small` at 1536 is what the cost table above assumes and what
the field defaults to, and somebody who wants `3-large`, a shortened vector, or
an OpenAI-compatible endpoint of their own changes it there.

The key lives in the existing `secrets` module (the keychain), never in a
config file and never in the repository.

**Batch by tokens, not by items.** The API allows 2,048 inputs *or* 300,000
tokens per request, whichever comes first — at ~500 tokens a chunk the binding
limit is **~600 chunks**, not 2,048. A batcher that counts items will start
getting 400s on a repository of large functions.

**Other limits that matter at index time:**

- 8,192 tokens per input. A chunk over that is split, not truncated.
- Retry on 429 and 5xx with exponential backoff and jitter; a rate limit is not
  a failed index. The run is resumable — the Merkle state and the chunk manifest
  are on disk, so an interrupted index continues where it stopped.
- Concurrency is bounded and configurable; the default is modest, because this
  runs while somebody is working.

**If `dimensions` is used to shorten vectors, re-normalise.** Full-length v3
vectors come back unit length; shortened ones do not, and Milvus's `COSINE`
metric assumes they are. This is one line and it silently ruins retrieval if it
is missing.

**Model and dimension are part of the collection's identity.** Both are stored
in `state`; changing either invalidates every vector, because comparing two
models' output produces confident nonsense. A changed model is a **rebuild,
announced, with its cost shown** — never a silent degradation.

---

## Milvus

### What runs where

| Option | What it is | Fits |
|---|---|---|
| **Milvus Standalone** | one Docker image, port 19530 | a developer's own machine or a team server |
| **Milvus Distributed** | Kubernetes | an organisation that already runs one |
| **Zilliz Cloud** | managed | somebody who wants a URI and a token and no ops |

**Milvus Lite is not an option for us:** it is a Python library, and its docs
say full-text search is unsupported there. Nothing is lost — we were never going
to embed a Python runtime in a Tauri app.

The client is **`milvus-sdk-rust`**, the official Rust SDK, pinned to the
**3.x line** — `milvus-sdk-rust = "3"`, which is v3.0.5 at the time of writing
(2026-12-02, MSRV 1.86). Use `ClientV2`; the original `Client` is in
maintenance mode.

The 3.x line targets **Milvus 3.x**, so that is the server we support — one
code path, no compatibility shim for 2.x clusters. **The
server version is checked at connect time** and a mismatch is a sentence in
settings rather than a confusing runtime failure — somebody pointing this at an
older cluster should be told which version they are on and which we need, not
handed a decode error on their first search.

### The collection

One collection for every workspace, partitioned by workspace — a user has
several projects and one Milvus.

```
code_chunks
  id           VARCHAR(64)   primary key   sha256(path ‖ symbol ‖ content_hash)
  workspace    VARCHAR(64)   partition key hash of the absolute path
  path         VARCHAR(1024)
  symbol       VARCHAR(256)
  kind         VARCHAR(32)                 function | method | class | window
  lang         VARCHAR(32)
  start_line   INT32
  end_line     INT32
  text         VARCHAR(65535)              enable_analyzer = true
  text_sparse  SPARSE_FLOAT_VECTOR         ← generated by Milvus
  dense        FLOAT_VECTOR  dim = 1536
```

```
Function { type: BM25, input: ["text"], output: ["text_sparse"] }

index(dense)        HNSW,                   metric COSINE
index(text_sparse)  SPARSE_INVERTED_INDEX,  metric BM25,
                    params { inverted_index_algo: "DAAT_MAXSCORE" }
```

**Milvus computes BM25 itself.** Since 2.5 you insert raw text into an
analyzer-enabled `VARCHAR` field and the server generates and stores the sparse
vector. We send text and a dense vector; we never build a sparse one, never ship
a tokeniser, and never maintain a second index.

**`id` is deterministic**, which is what makes re-indexing safe: the same chunk
produces the same id on every machine and every run, so an insert is idempotent
and an interrupted index leaves no orphans. Re-indexing a file is *delete by
filter* `path == "…" && workspace == "…"`, then insert — the Rust SDK's
`DeleteRequest` takes a filter expression.

### Retrieval is one request

Hybrid, because the two halves fail in opposite directions:

| Query | Dense alone | BM25 alone |
|---|---|---|
| `claimFront` | plausible neighbours, not the symbol | **exact** |
| *"retries a failed upload"* | **the function** | nothing — the words are not in the code |

`hybrid_search` takes two `AnnSearchRequest`s — the dense vector against
`dense`, the raw query text against `text_sparse` — fused by **`RRFRanker(k=100)`**.
Reciprocal rank fusion has no weights to tune and no score calibration between
two scales that are not comparable. `WeightedRanker` exists if the evaluation
ever says otherwise; it will not say so on a hunch.

Then one local pass over facts we already hold in SQLite:

- a chunk whose **symbol name** matches a query term, up-ranked;
- test files **down**-ranked unless the query mentions tests;
- a file **recently touched** by the user or this session, up-ranked — the
  question is usually about what they are doing;
- at most **two chunks per file**, so one sprawling module cannot take the page.

---

## Two stores, and which one is right

SQLite — `figy-atlas.db`, in `app_data_dir()` beside `figy-agent.db` — holds
everything that is local, free and needed before the network is touched:

```sql
files    (path PRIMARY KEY, lang, size, mtime, hash, indexed_at)
merkle   (path PRIMARY KEY, hash, kind)             -- file | dir
symbols  (path, name, kind, line, col, parent, signature)
edges    (from_path, to_path, kind)                 -- import | test_of
manifest (chunk_id PRIMARY KEY, path, hash, embedded_at)
state    (key, value)                               -- model, dim, grammar and
                                                    -- chunker versions, root hash
```

**Not** in `figyman.db` — that one syncs to a user's own Postgres, and
`ledger.rs` already makes this argument for token rows.

The earlier sketch asks that two stores "remain logically synchronised" and
never says how. Here is how, and it is one sentence:

> **SQLite is the source of truth for what should be in Milvus; Milvus is a
> derived cache that can be dropped and rebuilt for the price of a re-embed.**

There is no two-master problem because there is no second master. The manifest
says which chunk ids should exist; a repair sweep asks Milvus for the ids under
a workspace, inserts what is missing and deletes what is orphaned. Deterministic
ids make both operations idempotent. And `atlas_symbol`, `atlas_impact` and the map all
read **only** SQLite — so **the harness keeps working when Milvus is
unreachable**, with one tool degraded instead of a dead feature.

---

## The tool surface: three tools

| Tool | Signature | Answers | Needs | Class |
|---|---|---|---|---|
| `atlas_search` | `(query, limit?, path?)` | *where is the code that does X* | Milvus + OpenAI | read |
| `atlas_symbol` | `(query, kind?, limit?)` | *where is X defined*, by name | SQLite | read |
| `atlas_impact` | `(path)` | *what breaks if I change this, and what tests it* | SQLite | read |

Three, not claude-context's four and not the earlier sketch's ten. Every
definition sits in the cached prefix of every request for the whole session,
and the registry is held under 6,000 tokens **by a test**.

No `index_codebase` tool — a workspace is indexed because somebody pressed the
button, not because the model asked. No `get_indexing_status` — the map line
carries the state, and a stale answer says so in its own headline. No
`clear_index` — that is a button in settings, and a model that can trigger a
re-index is a model that will, in a loop.

**When the feature is off, these three are not in the registry at all.** The
tool set is decided once at session start and frozen (Lever 1), so this costs a
session that has not enabled Figy Atlas exactly nothing.

**`atlas_symbol` closes the gap `TOOLS.md` already named** — it calls
`workspace/symbol` *"the gap worth closing first"* and marks it not implemented.
Where a language server is up, `atlas_symbol` asks it and says so; otherwise the
symbol table answers. One tool either way: the model should not have to choose a
backend.

**`atlas_search` and `atlas_symbol` join `FLOOR`**, the set a session is always
offered — they are searching, they are the cheapest search we have, and a
narrowed session is exactly the one that most needs to find something without a
walk. **All three join `SUB_TOOLS`**: a sub-agent's whole job is to explore and
return a few hundred tokens, so it should start from an index rather than from
`glob`.

### `atlas_impact`, and the question before an edit

```
atlas_impact — src/services/lsp/client.ts, 6 importers and 2 tests
imported by
  src/services/lsp/manager.ts:3
  src/components/Editor/EditorModal.tsx:18
  … 4 more
tests
  src/services/lsp/search.test.ts       (imports it)
imports
  ./transport, ./protocol, ./uri
```

Today this has no good answer: `references` needs a cursor position the model
has not got until after it has read the file, and a language server for that
language. `atlas_impact` takes a path — which the model always has — and works
in every language the walk covered.

**Why it is one tool and not three.** "What imports this", "what does this
import" and "what tests this" are one question asked about a file from three
sides, and a model about to edit wants all three. Three tools would be three
definitions in the prefix and two more round trips.

**Limits:** dynamic imports and anything computed are invisible. Barrel files
(`index.ts` re-exporting twenty modules) make everything look like it imports
everything — so barrels are detected and **marked rather than followed**,
because an edge that is true and useless is still a lie about blast radius.

### What a result looks like

claude-context returns `relativePath`, `startLine`, `endLine`, `score` and full
`content` for every hit. `TOOLS.md` rule 2 says search returns locations, not
content — but that rule was written against `grep`, which returns 200
*unstructured* lines. A semantic hit is a whole function selected for relevance,
and making the model spend a round trip and a 200-line `read` window to see a
40-line function is worse on both counts.

So: **graded.**

```
atlas_search — 7 hits for "retries a failed upload" (atlas 4 min old)

src-tauri/src/http/retry.rs:88-126  ·  fn send_with_backoff        92%
    async fn send_with_backoff(req: Request, policy: &Policy) -> Result<Response> {
        let mut attempt = 0;
        loop {
            match client.execute(req.try_clone()?).await {
                Ok(r) if !r.status().is_server_error() => return Ok(r),
                …

src/services/upload/queue.ts:140-171  ·  enqueueRetry              74%
    function enqueueRetry(item: QueueItem, after: number) {
    …

also, read for detail:
  src-tauri/src/http/policy.rs:12-40    · struct Policy            61%
  src/services/upload/queue.test.ts:88  · describe("retry")        55%
  src-tauri/src/agent/web.rs:203-240    · fetch_with_retry         52%
  … 2 more
```

Top two or three carry their body, capped at ~60 lines each and elided with a
marker; ranks 4–10 are one line apiece. Roughly **1,500 tokens** for an answer
that is usually complete, against ~7,800 for the three `read`s it replaces, plus
three round trips of latency. If the model wants rank 5, `read` is right there
and knows the exact range.

### The map, which is not a tool

The project's shape is a stable fact, so paying a round trip to learn it is
waste. It is **seeded** at cache breakpoint [2], beside `FIGY.md` — frozen for
the session, written once, read at 0.1× thereafter:

```
figylo — Tauri 2 · React 18 · Rust · 1,204 files · 8 languages
  src/            React UI       612 files   components/ services/ stores/ hooks/
  src-tauri/src/  Rust backend   198 files   agent/ lsp/ terminal/ commands/
  docs/           markdown        31 files
entry: src/main.tsx · src-tauri/src/main.rs
build: npm run tauri dev · cargo test --manifest-path src-tauri/Cargo.toml
atlas: 1,204 files · 18,330 symbols · 8,310 chunks · indexed 4 min ago
```

Hard-capped at **600 tokens**, generated rather than written: counts from the
walk, languages from extensions, entry points and build commands from the
manifests that declare them. Nothing in it is a judgement, so nothing in it can
be wrong the way a generated summary can be wrong.

> **The earlier sketch's file, module and architecture summaries are the one
> idea to drop outright.** A 5,000-file repository is 5,000 *completion* calls
> before anybody has asked a question — hundreds of times the price of
> embedding the same repo — repeated on every rebuild, producing unreviewed
> prose the agent will quote back as fact. The deterministic card costs nothing
> and cannot hallucinate.

The git branch line is volatile, so by Lever 1 it rides in the **first user
message**, not the frozen block. A map that changes mid-session rewrites the
cache.

### What it costs in tokens, and what it has to beat

Three definitions plus the map seed ≈ **1,400 tokens of frozen prefix**. Over a
30-turn session — one cache write at 1.25×, 29 reads at 0.1×:

```
1,400 × 1.25  +  1,400 × 29 × 0.1   ≈   5,800 token-equivalents
```

Against it, one avoided 200-line speculative `read` on turn 3 — ~2,600 tokens
that never enter, and are never re-read for the 27 turns after:

```
2,600  +  2,600 × 27 × 0.1          ≈   9,600 token-equivalents
```

> **It pays for itself by avoiding a single exploratory read per session.** A
> realistic cold orientation is four or five.

**The failure mode, named so we watch for it:** a model that calls `atlas_search`
*and then greps anyway* has paid for both. That is a tool-description problem,
it is visible in the transcript, and it is the first thing to check if the
ledger does not move.

---

## Freshness — a finding aid, never a source of truth

`../CODE-INTELLIGENCE.md` on terminal diagnostics: *"a stale diagnostic
presented as current is worse than none."* Same sentence, same force.

- **Every answer carries its age** — `(atlas 4 min old)` in the headline.
- **A row whose file changed since indexing says so**, per row, not per result.
- **The agent re-reads before it edits.** `edit` already goes through the
  editor's atomic-save path with its mtime conflict check. A chunk body in a
  search result is a quotation from an index, and an index is never what an edit
  is based on.
- **A chunk whose file hash has moved is re-read from disk before it is shown,
  or dropped to a location-only row.** Quoting stale code confidently is the one
  failure here that causes a wrong edit rather than a wasted turn.

---

## What leaves the machine

This is the part that has to be exactly right, because turning the feature on
means source code goes to two third parties.

**To OpenAI:** the text of each chunk, once, at index time, and the query text at
search time. Nothing else — no paths, no repository name, no identifiers beyond
what is inside the code.

**To Milvus:** chunk text, vectors, paths, symbol names. If the user points this
at Zilliz Cloud, that is their repository on somebody else's disk; if they run
Standalone on their own machine or their own server, it never leaves the
building. **Both are one field in settings, and the difference is stated there**
rather than buried in a doc.

**Never sent anywhere, whatever `.gitignore` says:**

`.env*`, `*.pem`, `*.key`, `id_rsa*`, `*.p12`, `credentials*`, `*.keystore` —
skipped by name, because the common case is a `.env` somebody committed by
accident, and this feature must not be the thing that ships it to two vendors
and makes it semantically searchable afterwards.

**And the rest of the boundary:**

- The walk honours `.gitignore` and `fs_set_roots` — same walker and same roots
  as every other read tool — plus `.figyignore` in the workspace root, layered
  additively the way claude-context layers `.contextignore`.
- Binary, minified, vendored and generated paths are skipped by extension and by
  size. A bundle is ten thousand useless chunks and a few dollars.
- Keys live in the `secrets` keychain module, never in a config file, never in
  the ledger, never in a log.
- One partition per workspace, keyed by absolute path, so no result can cross
  from one client's repository into another's.
- A **"forget this project"** button deletes its partition and its SQLite rows.
  A feature that sends code somewhere needs a way to take it back.

---

## Settings

One pane, because the number of knobs is the feature's real cost.

```
Atlas                                                [ Off ]

Vector store
  URI          milvus.internal:19530        [ Test connection ]
  Token        ••••••••                     (keychain)
  Collection   figy_code_chunks

Embeddings
  Provider     OpenAI
  Base URL     https://api.openai.com/v1
  API key      ••••••••                     (keychain)
  Model        text-embedding-3-small       1536 dimensions · $0.02 / 1M tokens
  Dimensions   default                      (shortened vectors are re-normalised)

Projects
  figylo              8,310 chunks · indexed 4 min ago   [ Re-index ] [ Forget ]
  barca-staging       not indexed                        [ Index — ~$0.11 ]
```

**Model is a text field, not a fixed list.** A new embedding model should be
usable the day it ships, and an OpenAI-compatible endpoint of somebody's own
should work without a release from us — so the field takes a name, the base URL
is editable, and the dimension count and price shown beside it come from the
first successful call rather than from a table we would have to maintain.

**Test connection is not a courtesy.** A wrong URI or an expired token should be
a sentence in settings, not a tool that fails on turn 9 of somebody's session.

---

## What we deliberately do not build

- **A server for other programs to call.** It is our agent's index, and a tool
  is a function call. Anything outside this app wanting it would need a process,
  a wire format and a permission model of its own — three things to maintain for
  a caller we do not have.
- **Our own BM25.** Milvus has done it since 2.5, server-side, from raw text.
- **Our own tokeniser, sparse encoder or ANN index.** Same reason.
- **LLM-written summaries** of files, modules or architecture. See above.
- **Automatic indexing of whatever is open.** Cost and code leave the machine
  only when somebody chooses it, per project.
- **A daemon.** The app is running; the indexer lives inside it.
- **Cross-repository or team-shared retrieval.** Interesting, and it is a
  different product: an auth story, a tenancy model, and somebody else's source
  in your results.
- **`build_task_context`.** Assembling context is the agent's job and it happens
  in a transcript a person can read. A tool that decides what the agent should be
  thinking about is a second agent with no transcript.
- **A rename built on the index.** Rename must be correct, which means a
  language server. A textual rename from an index that does not understand
  shadowing is the one feature here whose mistakes cost data.

---

## Verification

- **Merkle** — index this repository, change one character: the re-index touches
  one file, one embedding request, and the open-time check is a `stat` per file
  rather than a hash per file. Change nothing: one comparison and no network.
  `git checkout` a 400-file branch with the app closed: reopening reconciles
  without a rebuild.
- **Chunking** — a 900-line file containing a 300-line function: chunks land on
  function boundaries, the big one splits at statements with its parent symbol on
  each piece, and nothing ends mid-expression. A language with no grammar still
  produces usable line-window chunks.
- **Batching** — a repository of very large functions indexes without a single
  400: the batcher is counting tokens, not items.
- **Retrieval, the test that decides everything** — **twenty real questions taken
  from our own transcripts**, answers known in advance, measured on *answer in
  top 3*. Run dense-only, BM25-only and hybrid; **if hybrid does not beat both,
  the fusion is wrong.** Checked in as `evaluation/`, run in CI — claude-context
  publishes one, and a retrieval system without one gets tuned by whoever
  complained most recently.
- **Degradation** — stop Milvus mid-session: `atlas_search` returns a one-line
  error naming the URI, `atlas_symbol` and `atlas_impact` keep working, and the session
  continues.
- **Freshness** — edit a file without re-indexing: its hit is marked stale and
  its body is re-read or withheld, never quoted from the index.
- **Cost** — the figure shown before indexing is within 10% of what the ledger
  records afterwards. An estimate nobody can trust is worse than none.
- **The ledger, which is the only verdict that counts** — twenty real tasks with
  Figy Atlas and without, compared on `$ per completed task`,
  turns-to-first-edit and cached-read hit rate. **If the hit rate falls, the
  prefix is being invalidated and this is a net loss** however good the answers
  look.

---

## Order of work

| Step | What | Why here |
|---|---|---|
| 1 | `src-tauri/src/agent/atlas/` — walk + Merkle + the SQLite tables | Everything is a query against this, and incremental-from-day-one is far cheaper than retrofitting it |
| 2 | tree-sitter: symbols, imports, chunk boundaries | One pass gives all three |
| 3 | `atlas_symbol`, into `FLOOR` and `SUB_TOOLS` | The gap `TOOLS.md` named first — closed, with no network and no spend |
| 4 | The map seed at breakpoint [2] | Hours once the walk exists, and it is the cold-start turns |
| 5 | Settings pane, keychain, connection test, cost estimate | Before anything can send code anywhere |
| 6 | Milvus collection + OpenAI embedder + the index run | The engine room |
| 7 | `atlas_search`: hybrid + RRF, graded results | The point of the whole document |
| 8 | **`evaluation/`** — twenty questions, three retrieval modes, in CI | Ship it beside step 7, or step 7 gets tuned by vibes |
| 9 | `edges` and `atlas_impact` | The pre-edit question; needs steps 1–2 and nothing else |
| 10 | Watcher, re-index on branch change, `workspace/symbol` in the LSP client | A day each, none on the critical path |

Steps 1–4 add **no new dependency and make no network call**: `ignore`, `notify`
and `rusqlite` are already in `Cargo.toml`, all three already doing this job for
something else in the app. They are also independently useful — a harness that
can find a symbol and knows the shape of the project is better than today's
whether or not anybody ever turns the rest on.

Steps 5–7 are the feature the user switches on: `milvus-sdk-rust`, an OpenAI
embedder on the `reqwest` client we already ship, and one settings pane.

**The thing to hold on to:** claude-context is a product that has to bring its
own agent integration. This is a cache, and the reason it is smaller is that the
harness already owns the expensive parts — a walker, a watcher, a database, a
language-server client, a sub-agent, and a ledger that can tell us whether any
of it worked.
