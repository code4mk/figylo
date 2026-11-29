# Tool presentation — the result contract and the rows that draw it

**Status: proposal.** Nothing here is built. Everything it describes as
*current* was read out of the tree on **2026-11-29** and is cited by file and
line, so a reader can disagree with the evidence rather than with the summary.

[`TOOLS.md`](./TOOLS.md) settles *which* tools exist and what they are allowed
to return. This document is the layer above it: **what a result says, and what
it looks like.** They are one subject because they have the same source — a
tool's first line is both the sentence the model reads and the sentence the row
shows, and today that coincidence is a convention nobody enforces rather than a
field anybody declared.

---

## The two readers, and the one mistake

> **Every tool result is read twice: once by a model that pays for it on every
> remaining turn, and once by a person deciding whether to trust it.**

`output.rs` is written entirely for the first reader and is good at it — caps
that announce themselves, truncation notices with a next step, errors phrased
as corrections. There is no equivalent for the second reader. The window gets
the same string the model got, slices the first line off it, and prints the
rest in a `<pre>`.

That is the mistake the whole document follows from. **The first line is doing
two jobs and was only designed for one.** Twenty-six tools write it to twenty-six
different grammars, four of them do not write one at all, and the window — which
has no way to tell a headline from content — throws that line away.

---

## What was checked

| Surface | Files |
|---|---|
| The tools | all 26 in `src-tauri/src/agent/tools/`, via `registry()` at `mod.rs:450` |
| The result type | `tools/mod.rs:347` (`ToolOutput`), `tools/output.rs` (the caps) |
| The wire | `TurnEvent` in `agent/session.rs:278`, mirrored at `services/figycode-agent.ts:50` |
| The reducer | `services/figycode-session.ts` — `kindOf`, `title`, `summarise`, `body`, `fromDetail` |
| The rows | `components/FigyCode/FigyBlocks.tsx`, `FigyPrompt.tsx`, `styles.css:13248–13700` |

Both surfaces share one renderer — `AgentPanel.tsx:500` and `FigyCodeModal.tsx:955`
both mount `BlockView`. Everything below therefore lands in both places at once,
which is the main reason this is worth doing as one piece of work.

---

## A. Four defects, before any polish

These are not taste. Each is a thing the window currently gets wrong.

### A1. Opening a row loses the first line of the result

`body()` drops line 1 on the floor (`figycode-session.ts:790`), because
`summarise()` has already put it on the row (`:809`). That is correct for the
tools that write a headline. For the ones that do not, **the first line is
content, and it is now nowhere** — the row shows a 120-character truncation of
it and the body starts at line 2.

| Tool | Its first line today | What is lost |
|---|---|---|
| `git_log` | `a1b2c3d 2026-11-20 · Mostafa · Fix the thing` | **the most recent commit** |
| `git_diff` | `diff --git a/src/x.ts b/src/x.ts` | the first file's diff header |
| `definition` | `src/x.ts:44:7` | **the definition**, when there is one |
| `task` | the first line of the sub-agent's answer | the opening of the answer |
| `fetch_url` | the page title | the title, from the body |

`git_log` is the plain bug: ask for ten commits, open the row, count nine.

### A2. Twelve of twenty-six tools wear the "this changed something" mark

`kindOf` (`figycode-session.ts:241`) maps to five kinds and falls through to
`"bash"` (`:262`), which `GLYPH` draws as a filled amber `◆`
(`FigyBlocks.tsx:152`, `styles.css:13324`). The comment above it says the shape
is the one distinction a reader scans for: hollow looks, filled changes.

It names eleven tools. **The other fifteen take the default**, and only three
of those — `bash`, `bash_kill` and `git_commit` — have earned it. The remaining
twelve are `git_status`, `git_diff`, `git_log`, `git_blame`, `git_show`,
`definition`, `references`, `diagnostics`, `bash_output`, `bash_wait` (ten of
them `Class::Read` in their own spec) and `search_web`, `fetch_url` (`Class::Net`
— they leave the machine, they do not change the project). All twelve are drawn
in the same filled amber as a commit.

The one signal the row carries is wrong for nearly half the registry, and a
`default:` is why: no single fallback can be right for a registry that is
half reads.

The backend already knows the answer: `Class` at `tools/mod.rs:69`, exposed to
the window as `ToolInfo.class` (`figycode-agent.ts:37`). It is loaded only when
somebody opens `/tools` (`useAgentSurface.ts:224`).

### A3. `ls` sends the model to a tool that does not exist

Both the description (`ls.rs:30`) and the truncation note (`ls.rs:123`) tell the
model to "use `glob`". There is no `glob` in `registry()`. `TOOLS.md` lists it
under A; it was never built.

A truncation note whose advice is a dead end is the exact failure `output.rs:30`
exists to prevent, and this one is also in the cached prefix of every request.

### A4. The row's verb is `snake_case` run through `charAt(0).toUpperCase()`

`title()` (`figycode-session.ts:267`) produces **Fetch url**, **Todo write**,
**Ask user**, **Bash output**, **Git status**, **Search web**. A product that
writes "Fetch url" in its main transcript reads as unfinished whatever else it
gets right.

### A4b. The tool spinner is not covered by reduced motion

`styles.css:14295` slows `.figy-spinner`. The row's own spinner is
`.figy-tool-spinner` (`:13304`) and spins at 0.8s regardless.

---

## B. The result contract

### What it looks like now

Every tool's first line, as written today:

| Tool | First line | Grammar |
|---|---|---|
| `read` | `src/main.rs (lines 1–200 of 412)` | subject + parenthetical |
| `grep` | `12 matches for \`x\` in 3 files` | count-first |
| `ls` | `. — 3 folders, 12 files` | subject — counts |
| `edit` | `Edited src/x.ts: 1 replacement at line 44, +3 -0` | past-tense verb |
| `write` | `Created src/x.ts, 24 lines` | past-tense verb |
| `move` | `Moved a.ts → b.ts` | past-tense verb |
| `delete` | `Moved src/x.ts to the trash` | past-tense verb — **the same verb as `move`** |
| `bash` | `exit 0 in 27.0s` | outcome only, no subject |
| `bash_output` | `job-3 — still running, 41 lines so far` | subject — outcome |
| `bash_wait` | `job-3 — FAILED, exit 1, 212 lines total` | subject — outcome |
| `bash_kill` | `Stopped job-3.` | verb, **trailing period** |
| `definition` | `src/x.ts:44:7` | *no headline* |
| `references` | `7 references` | count only |
| `diagnostics` | `src/x.ts — 3 problems` | subject — counts |
| `search_web` | `5 results for “x”` | count-first |
| `fetch_url` | the page's title | *no headline* |
| `git_status` | `main · 2 ahead` then `4 changed` on line 2 | **headline split over two lines** |
| `git_diff` | `diff --git a/…` | *no headline* |
| `git_log` | the first commit | *no headline* |
| `git_blame` | `src/x.ts:44` | subject only |
| `git_show` | `a1b2c3d Fix the thing` — and the subject again on line 3 | **duplicated** |
| `git_commit` | whatever `operations::commit` returned | unspecified |
| `todo_write` | `2 of 6 done` | count-first |
| `ask_user` | `Asked: …` | verb |
| `plan` | `The plan was approved. Plan mode is lifted — …` | a paragraph |
| `task` | the answer's first line | *no headline* |

Seven grammars, four absences, one duplication, one collision, one split. Each
one was a reasonable local decision; the set is not a product.

### B1. Make the headline a field

**The central proposal.** `ToolOutput` grows one required field:

```rust
pub struct ToolOutput {
    /// One line. The sentence the model reads first and the sentence the
    /// row shows. Never ends in a full stop; never longer than 100 chars.
    pub headline: String,
    /// Everything under it. Does not repeat the headline.
    pub body: String,
    pub detail: Option<Value>,
}
```

`text` for the provider stays exactly what it is today — `headline\n` + `body` —
so nothing about the wire format or the cache changes. What changes is that the
window is **told** which line is the headline instead of inferring it by
slicing, and A1 stops being possible: a tool with no headline will not compile.

`TurnEvent::ToolFinished` carries `headline` alongside `text`; the reducer's
`summarise()` and the `.slice(1)` in `body()` both go.

### B2. One grammar

> `<subject> — <outcome>[, <scale>]`

- **subject** — the path, pattern, command, job id, sha, branch or URL. The thing
  the call was about, written the way the model would have to write it to call
  again.
- **outcome** — what happened, in the present tense of a fact: `12 matches`,
  `exit 0 in 27.0s`, `3 problems`, `still running after 300s`.
- **scale** — the number that decides whether to open the row.

No trailing stop. No past-tense narration — `Edited src/x.ts` is the agent
telling you what a good agent it was; `src/x.ts — 1 replacement at line 44, +3 −0`
is the fact. A helper in `output.rs`:

```rust
pub fn headline(subject: &str, outcome: &str) -> String
pub fn headline_with(subject: &str, outcome: &str, scale: &str) -> String
```

and a shared test assertion — `assert_headline(&out)` — checking the shape, the
length and the absence of a trailing stop, called from **every tool's own
tests**. A convention with no test is this document again in six months.

The proposed set, in full:

| Tool | Headline |
|---|---|
| `read` | `src/main.rs — lines 1–200 of 412` |
| `grep` | `\`x\` — 12 matches in 3 files` |
| `ls` | `src/ — 3 folders, 12 files` |
| `edit` | `src/x.ts — 1 replacement at line 44, +3 −0` |
| `write` | `src/x.ts — created, 24 lines` |
| `move` | `a.ts → b.ts — moved` |
| `delete` | `src/x.ts — moved to the trash` |
| `bash` | `npm test — exit 0 in 27.0s, 212 lines` |
| `bash_output` | `job-3 — still running, 41 lines so far` |
| `bash_wait` | `job-3 — failed, exit 1, 212 lines` |
| `bash_kill` | `job-3 — stopped` |
| `definition` | `src/x.ts:44:7 — defined at src/y.ts:12:9` |
| `references` | `claimFront — 7 references in 4 files` |
| `diagnostics` | `src/x.ts — 3 problems, 1 error` |
| `search_web` | `“x” — 5 results` |
| `fetch_url` | `example.com/docs — 412 lines of text` |
| `git_status` | `main, 2 ahead — 4 files changed` |
| `git_diff` | `3 files — +84 −19` |
| `git_log` | `main — 10 commits, newest 2026-11-20` |
| `git_blame` | `src/x.ts:44 — a1b2c3d, Mostafa, 2026-03-02` |
| `git_show` | `a1b2c3d — Fix the thing, 4 files` |
| `git_commit` | `a1b2c3d — 3 files committed, nothing pushed` |
| `todo_write` | `the plan — 2 of 6 done` |
| `ask_user` | `asked — “the second one”` |
| `plan` | `the plan — approved` / `the plan — not approved` |
| `task` | `sub-agent — answered in 1.2k tokens` |

`bash` gains its command, which it deliberately dropped (`bash.rs:129`) because
the row printed it three times. With the row rebuilt (D1) that reasoning
expires: the row shows subject *or* headline, never both.

`git_show` stops printing its subject twice (`git.rs:419–421`).

### B3. One error grammar

Errors are results too — they land in the conversation and on the row. Today
most are `tool: sentence` (`read.rs:206`, `grep.rs:116`, `write.rs:78`) and
some are a bare sentence (`mod.rs:299`, `:308`). The prefix is worth keeping —
it is the only thing telling the model which of four calls in a batch failed —
so: **every error starts `<tool>: `, is one line, is lower case after the
prefix, and where a next step exists it is after an em dash.**

```
read: no such file: src/mian.rs — did you mean src/main.rs?
bash: timed out after 120s — run it with background=true
```

And A3's fix: `ls` stops naming `glob`. Either the tool gets built (it is in
`TOOLS.md` §A and is twenty lines over `fs_list_files`) or both strings say
`grep` instead. **Recommend building it** — the advice is good advice, it is the
cheapest tool in the registry, and the alternative is deleting a sentence the
model benefits from.

---

## C. The detail channel, which is currently thrown away

`ToolOutput.detail` exists so the window can draw something better than the
sentence the model is reading (`tools/mod.rs:344`). Tools fill it well:

| Tool | `detail` keys it emits |
|---|---|
| `read` | `path from to total tokens` |
| `grep` | `pattern matches shown files` |
| `ls` | `path folders files` |
| `write` | `path lines bytes created tokens content contentTruncated` |
| `bash` | `cmd why status timedOut ms lines` |
| `bash_wait` | `id total finished status waitedSeconds` |
| `definition` | `locations` |
| `diagnostics` | `path count` |
| `git_status` | `branch ahead behind changed` |
| `git_show` | `sha subject hasBody files` |
| `search_web` | `query results costUsd` |
| `fetch_url` | `url title lines costUsd` |
| `todo_write` | `items done` |
| `plan` | `approved answer steps` |
| `task` | `costUsd why` |

`fromDetail` (`figycode-session.ts:837`) reads **six**: `path`, `cmd`, `why`,
`pattern`, `added`, `removed`. Everything else — every count, every location,
every cost, every exit code — arrives in the window and is discarded, and then
the window re-derives a worse version of it by counting lines of text.

### C1. Make `detail` a tagged view

```rust
json!({ "view": "matches", "hits": [ { "path": …, "line": …, "text": … } ], … })
```

Nine views cover the registry:

| View | Tools | Drawn as |
|---|---|---|
| `file` | `read` | a numbered source block, language-highlighted, with the range in the header |
| `matches` | `grep`, `references` | path headers, line numbers as **links that open the editor at that line** |
| `diff` | `edit`, `write`, `git_diff` | the existing `<Diff>`, per file |
| `tree` | `ls` | two columns, folders first, sizes right-aligned |
| `terminal` | `bash`, `bash_output`, `bash_wait` | a shell block: `$ cmd`, output, exit badge |
| `problems` | `diagnostics` | severity dot, line link, message — errors before warnings |
| `commits` | `git_log`, `git_show`, `git_blame` | sha in mono, subject in text, author and day muted |
| `files` | `git_status`, `git_commit` | the two-letter status column, path, `+n −m` |
| `page` | `fetch_url`, `search_web` | title, host, and an external link |

`task`, `ask_user`, `plan` and `todo_write` already have their own blocks or are
prose, and stay as they are.

Unknown or missing `view` falls back to today's `<pre>`, so this ships tool by
tool and a tool that has not been converted still works.

### C2. The row stops counting lines

`size` on the row (`FigyBlocks.tsx:203`) says `"18 lines"` by counting the text
it was given. With `detail` typed it says what is actually in there — `12 matches`,
`3 problems`, `4 files`, `+84 −19` — which is the number that decides whether
opening the row is worth it.

---

## D. The row

### D1. A grid, not a flex row of nine optional spans

`.figy-tool-row` is `display: flex` with nine conditional children
(`FigyBlocks.tsx:217–273`), so no two rows in a run align: the glyph column is
shared, and nothing after it is. A column of twenty calls reads as a ragged
list.

```
┌──┬────────────┬─────────────────────────────┬──────────────┐
│◇ │ Read       │ src/services/figycode-…     │ 412 lines  ▸ │
│◇ │ Grep       │ claimFront                  │ 12 matches ▸ │
│◆ │ Edit       │ src/x.ts            +3 −0   │ 2 changed  ▾ │
│⠋ │ Bash       │ npm test · running the sui… │ 0:41       │ │
└──┴────────────┴─────────────────────────────┴──────────────┘
  16px   8ch min        1fr, truncating          right, fixed
```

- **Icon**, fixed 16px.
- **Verb**, `min-width: 8ch` so the subject column starts in the same place on
  every row. (Longest verb is `Diagnostics`; at 11.5px mono, 11ch is the true
  floor — measure, do not guess.)
- **Subject**, `1fr`, truncating at the head for paths (`direction: rtl` as
  today, which is right) and at the tail for commands and prose.
- **Scale and caret**, right-aligned, tabular numerals, fixed width so the
  carets form a column.

The `why`, when the model gave one, takes the subject column's right half with
a `·` between — it is prose and it should not push the numbers around.

### D2. Icons, from the dependency that is already installed

Nine Unicode glyphs at 10–11px are in the transcript today: `◇ ◆ ▸ ▾ ○ ✓ ⌞ ◔ ✕ ›`.
They render at different weights and baselines on every platform, and `⌞`
(notice: *stopped*) and `◔` (notice: *info*) are not readable as what they mean.

`lucide-react` is a dependency and is used throughout the rest of the app.
One icon per tool family, 13px, `strokeWidth={1.75}`:

| Family | Icon |
|---|---|
| read, ls | `FileText`, `Folder` |
| grep, references, definition | `Search`, `Crosshair` |
| edit, write, move, delete | `PenLine`, `FilePlus`, `ArrowRight`, `Trash2` |
| bash + background | `Terminal`, `Play` |
| diagnostics | `AlertTriangle` |
| git | `GitBranch`, `GitCommitHorizontal` |
| web | `Globe`, `Link` |
| todo, ask, plan, task | `ListChecks`, `MessageCircleQuestion`, `Map`, `Bot` |

**Colour comes from `Class`, not from the icon** — `read` muted, `write` teal,
`exec` amber, `net` violet — which is A2's fix and makes the row's one signal
true for all twenty-six. The class rides on `ToolStarted`; the spec already has
it and it costs a string on the wire.

### D3. Five states, each with a look that is decided once

| State | Row | Body |
|---|---|---|
| running | spinner in the icon's place, elapsed + progress right | live tail, masked |
| ok | icon in class colour, scale right | the view |
| empty | icon at 50%, `— no matches` muted | none, not expandable |
| failed | `AlertCircle` in `--figy-del`, error on the row | the error, with **Copy** and **Retry** |
| refused | `ShieldOff`, italic, muted — never red | the reason |

Today `failed` and `refused` differ only by italics (`styles.css:13413–13420`)
and neither offers anything to do about it. A failed `bash` is the row somebody
looks at longest and the only one with no affordance on it.

### D4. Runs of calls

Four `read`s in a row are one act of reading. The rail (`styles.css:13251`)
already groups them visually; it should group them structurally — consecutive
rows of the same family collapse to `Read · 4 files ▸` after the third, opening
to the individual rows. This is the single biggest reduction in transcript
noise available, and it is pure frontend.

---

## E. The approval card

`FigyPrompt.tsx` is the best-composed part of this surface and needs least.
Three things:

1. **Its glyphs are a fourth vocabulary** — `◆ ▲ ?` (`FigyPrompt.tsx:62`). Take
   D2's icon for the tool being approved, so what you approved and what ran
   wear the same mark. The comment at `:108` already says this is the intent.
2. **The generic card asks the wrong question.** `questionFor`'s fallback
   (`figycode-session.ts:963`) renders `Run git_commit on …?` — the tool name,
   raw, to the person. Every tool that can ask gets a written sentence;
   there are five.
3. **The middle option is built from a string.** `answerOf` decides what
   "accept edits" means by running `/allow all edits/i` over the label
   (`figycode-session.ts:986`). It works and it is one copy-edit away from
   silently not working. The option carries an `effect` field instead.

---

## F. What we deliberately do not do

- **A card per tool call.** The transcript is a list of what happened; twenty-six
  bordered boxes down a scroll is a worse answer than twenty-six aligned rows.
  The row stays a row.
- **Syntax highlighting in every view.** `read`'s source block, and nothing
  else. A grep hit is one line out of context and highlighting it costs a
  parser per language per row.
- **Animating the row's arrival.** Rows arrive during a stream; motion on each
  one makes a fast turn unreadable.
- **Changing what the model reads, except as B2 and B3 specify.** Every byte in
  `text` is re-sent on every remaining turn. A prettier result that is longer is
  a worse result.

  > **Corrected after the work, 2026-11-29.** This said the grammar was "the
  > same length or shorter in every row of B2's table". It is not. A fixed
  > nine-call fixture went from 362 bytes to 384 — +22, about 6% — because
  > ` — ` is five bytes where `: ` was two, and because three results gained a
  > subject they did not have. The cost was accepted at under three bytes a
  > call and written into `RESULT_CEILING` in `tools/mod.rs`, where the next
  > change has to argue past it. The constraint was right; the prediction was
  > not, and the guard is what found the difference.
- **A second renderer for the editor panel.** One `BlockView`, both surfaces.
  The panel is narrower, which is a CSS container query, not a fork.

---

## G. Order of work

Each phase is shippable on its own and leaves the tree working.

| Phase | What | Where | Why here |
|---|---|---|---|
| **1** | A1–A4b: the four defects + the spinner | `figycode-session.ts`, `ls.rs`, `styles.css` | Bugs, not polish. A day, no design decisions, and `git_log` stops losing a commit |
| **2** | B1: `headline` as a field, through the event, into the reducer | `tools/mod.rs`, all 26 tools, `session.rs`, `figycode-agent.ts`, `figycode-session.ts` | Everything after this depends on the window knowing what a headline is |
| **3** | B2–B3: one grammar, one error shape, `assert_headline` in every tool's tests | `tools/output.rs`, all 26 tools | Mechanical once phase 2 lands. The test is the deliverable |
| **4** | D1–D3: the grid, the icons, class colour, the five states | `FigyBlocks.tsx`, `styles.css` | The visible half. Independent of C, so it can run in parallel |
| **5** | C1: tagged `detail` + the nine views, one view per commit | `tools/*.rs`, a new `FigyToolViews.tsx` | The expensive one. Ships tool by tool behind the `<pre>` fallback |
| **6** | D4 runs, E1–E3 the card | `FigyBlocks.tsx`, `FigyPrompt.tsx` | Last because D4 is only worth doing once rows align |
| **7** | `glob`, if A3 is settled that way | `tools/glob.rs` | Twenty lines, and it closes the dead-end advice |

**Tests, per the repository's rule that a task without one is not done:**

- `assert_headline` over every tool's result, in that tool's own test module
  (Rust) — shape, length, no trailing stop.
- A size guard: the registry's total result bytes for a fixed set of calls does
  not grow. Phase 3 must not make results longer.
- `npm test` over the reducer: a result with a headline field is split
  correctly; a result *without* one (an old stored conversation) still renders;
  `git_log`'s body keeps all ten commits.
- A reducer test per view in phase 5, asserting the fallback when `view` is
  unknown.

The first three phases are the ones that matter. A transcript whose twenty-six
tools all say their result the same way is most of what "professional" means
here; the icons are the part people notice second.
