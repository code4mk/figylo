# Tool presentation — tasks

The work in [`TOOL-PRESENTATION.md`](./TOOL-PRESENTATION.md), as things to tick
off. That document is the argument; this one is the order and the state.

Same rule as [`TASKS.md`](./TASKS.md): **checked means written and tested.** A
task with no test is not done. `TASKS.md` stays the record for the agent
itself — sections 1–11 — and this file is the presentation layer over it, kept
separate because it is one piece of work with its own order and its own end.

**Where it stands (2026-11-29): every phase is in.** `cargo test --lib` is
565 passing and `npm test` 800. Nothing here is open.

What this document does not cover, and what the next person should read
`TOOL-PRESENTATION.md` §C1 for: **nothing in a result is clickable yet.** A
`path:line` that opened the editor there is the obvious next thing and it is a
cross-surface request rather than a span with an `onClick` — `open_file` in
`TOOLS.md` §G.


Each phase leaves the tree working and is shippable on its own. Phases 4 and 5
are independent of each other and can run in either order.

---

## 1 · The four defects — **done, 2026-11-29**

Bugs, not polish. No design decisions in this phase, and nothing here waits on
anything else.

- [x] **A1 — opening a row loses the first line.** `body()` dropped line 1
      because `summarise()` put it on the row. For the five tools that write no
      headline that line is content: ask `git_log` for ten commits, open the
      row, count nine. A `HEADLESS` set of those five keeps their whole text
      and gives the row a count instead — `10 commits`, `4 lines of diff`. It
      is the interim half, marked for deletion when phase 2 makes the headline
      a field a tool declares
- [x] It was **five**, not four: `fetch_url` opens with the page's title, which
      the body then started below
- [x] Reducer test: a `git_log` result with ten commits keeps ten in `output`,
      live **and** through `resumeSession`, which had its own copy of the bug
- [x] **A2 — twelve of twenty-six tools wear the "this changed something"
      mark.** The `switch` named eleven and defaulted *fifteen* to `"bash"`;
      three of those had earned it. `TOOL_KIND` names all twenty-six, and the
      default is kept only for a tool the window has never heard of
- [x] The two web tools are `Class::Net`, not `Class::Read` — they are hollow
      because the glyph's question is whether the *project* changed. Net gets
      its own colour in phase 4
- [x] Test: every registry name has a glyph whose fill matches its `Class`,
      and the tables have no stranger in them. The registry list is pinned in
      `tools/mod.rs`, whose comment now says to update both tables
- [x] **A3 — `ls` sent the model to a tool that does not exist.** Both the
      description and the truncation note said "use `glob`"; both say `grep`
      now. Building `glob` properly is phase 7
- [x] And a guard against the next one: `no_description_names_a_tool_that_does
      _not_exist` reads every backticked lower-case word in every description
      and insists it is a tool or a listed non-tool. It caught one on its first
      run
- [x] **A4 — `title()` was `snake_case` with one letter capitalised**, so the
      transcript said "Fetch url", "Todo write", "Bash output". `TOOL_NAME`
      writes all twenty-six out: `Fetch`, `To-dos`, `Wait`, `Web search`
- [x] **A4b — the row's spinner ignored reduced motion.** `.figy-spinner` was
      slowed and `.figy-tool-spinner` is a different class. A transcript can
      have a dozen turning at once

## 2 · `headline` becomes a field — **done, 2026-11-29**

The centrepiece. Everything after this depends on the window being *told*
which line is the headline instead of slicing for it.

- [x] `ToolOutput { headline, body, detail }`, with `text()` joining the two.
      What goes to the provider is the same string it always was, so the wire
      format and the cache prefix did not move
- [x] `ToolOutput::text(…)` as a *constructor* is gone, replaced by `line()`
      for a one-line result and `new(headline, body)` for the rest. Deliberate:
      keeping the old name would have let a tool skip the split, and renaming
      it turned every one of the 36 construction sites into a compile error
- [x] All 26 tools converted
- [x] The five that had no headline now declare one — `git_log` says how many
      commits and which is newest, `git_diff` how many files, `definition` how
      many it found, `task` how long the answer is, `fetch_url` the address and
      the size. This is the only place text changed, and it is the fix
      completing itself: those are the results whose first line was content
- [x] `git_show` stops printing its subject twice, which fell out of splitting
      it — the duplicate *was* the hand-written headline
- [x] `TurnEvent::ToolFinished` carries `headline`, mirrored in
      `figycode-agent.ts`. So does `ToolResult`, for `agent_call_tool`
- [x] The reducer stops guessing: `summarise()` is gone and `body()` strips
      the headline it was handed. `HEADLESS` and `HEADLESS_UNIT` — phase 1's
      interim fix — are deleted
- [x] The `!` shell path took the same slice by hand and then took line 1 of
      *that* for the row, so the outcome went on the row and the command went
      nowhere. It uses the headline now
- [x] A result with no headline still renders: an older backend, or a replayed
      event, falls back to line 1 — which is what the window always did. Tested
- [x] **A stored conversation keeps its headline too.** This was going to be
      the one place the old guess survived — the argument being that what
      persists is the conversation, and that is the whole result as one
      string. It was the wrong call: a resumed `git_log` of ten commits opened
      to nine, which is the original bug, reappearing on every conversation
      anybody picked back up. `Message.headline` is an `Option<String>` with
      the same `serde(default, skip_serializing_if)` treatment `images` has,
      so an older snapshot still loads and one without a headline serialises
      to the bytes it always did
- [x] It never reaches the provider. `as_openai` is written by hand and does
      not mention it, and a test asserts the wire form is byte-identical with
      and without one — otherwise shipping this would have thrown away every
      cached prefix in every stored conversation
- [x] A conversation stored before the field existed still resumes, on the
      first-line fallback. Tested both ways
- [x] Three invariants, tested across the tools that run without a shell: a
      headline is one line, `text()` opens with it, and the body does not
      repeat it

**One task was done differently.** The plan asked for a test that each tool's
`text` is byte-identical to what it returned before. That test was not written,
because the existing 150 tool tests already assert on `text()` — they are the
regression suite, and three of them caught exactly the five-tool change above
when it landed. What went in instead is the shape test: the three invariants,
which are what the window actually relies on and what a *future* tool can get
wrong. The one byte that did move: a one-line result no longer carries a
trailing newline, since there is no body to separate it from.

## 3 · One grammar, one error shape — **done, 2026-11-29**

- [x] `headline(subject, outcome)` and `headline_with(subject, outcome, scale)`
      in `tools/output.rs`, plus `clip_part` for the pieces that come from
      outside — a typed question, a commit subject, a sub-agent's brief
- [x] All 26 headlines rewritten to `<subject> — <outcome>[, <scale>]`,
      the empty results included: `` `x` — no matches ``, `src/ — empty`,
      `main — nothing changed`. Those were the last sentences in the registry
      with full stops on the end
- [x] `bash` has its command back, and the body no longer repeats it. A test
      asserts the command appears in the result exactly once — it was there
      three times for one `docker build` before any of this
- [x] `git_show` stops printing its subject twice. That fell out of phase 2:
      the duplicate *was* its hand-written headline
- [x] `delete` stops saying "Moved", which is `move`'s verb, on the one tool
      whose mistake is hardest to undo
- [x] Three results gained a scale that had to be computed rather than
      reworded: `git_diff` counts `+84 -19`, `diagnostics` says how many of
      the problems are errors, `references` says how many files the uses are
      spread across. Those are the numbers that decide whether to open a row
- [x] `bash_wait` stops shouting `FAILED`. The capitals guarded against
      "finished" being read as "worked", and the word `failed` already does
      that — it was the only headline in the registry using a font as a signal
- [x] Every error reads `<tool>: <one line>[ — <next step>]`. The five context
      helpers take the calling tool's name now, because `no language server is
      available` does not say which of four calls in a turn stopped
- [x] `assert_headline(&out)` in every tool's own test module. `grep` is the
      exception: it has no result test of its own, and its results are covered
      by the cross-tool shape test in `mod.rs`
- [x] **The size guard** — and it caught something on its first honest run

**The guard failed, and it was the plan that was wrong.**
`TOOL-PRESENTATION.md` predicted the rewrite would be "the same length or
shorter in every row". The fixed nine-call fixture weighed **362 bytes**
before the grammar and **384** after: +22, about 6%. ` — ` is five bytes
where `: ` was two, and three results gained a subject they did not have.
Kept, at under three bytes a call, for a shape the window can rely on and a
reader can scan — but written into the constant, so it is a decision somebody
made rather than a drift nobody noticed, and the next change has to argue its
own case in a diff.

Two of those bytes were found rather than paid: `+3 −0` was using U+2212
MINUS SIGN, three bytes to say what `-` says in one, in a field the model may
well echo back.

- [x] **A hole in phase 2's shape test, found by writing this one.** Both
      fixtures built a `ToolContext` on an un-canonicalised temp path, and on
      macOS `/var` is a symlink to `/private/var` — so `resolve` rejected every
      path, and the loop's `continue`-on-error skipped every file tool. It had
      been asserting about `grep` and `todo_write`, and passing. Both
      canonicalise now, neither skips an error, and the shape test counts how
      many calls it actually ran

## 4 · The row — **done, 2026-11-29**

The visible half. Independent of phase 5.

- [x] `Class` rides on `ToolStarted`, read off the tool's own `ToolSpec` by
      the loop. This is A2's real fix: the window no longer decides for itself
      what a call does to the world
- [x] `ToolRow.kind` — the five-value shape the window invented — is gone,
      replaced by `cls`, the backend's own four. `TOOL_KIND` becomes
      `TOOL_CLASS`, and it is now only a *fallback*, for a conversation
      resumed from stored messages that carry a name and nothing else
- [x] A tool in neither gets no colour rather than a guessed one. That is a
      model inventing a tool, and the row says so
- [x] `.figy-tool-row` is a four-column grid — icon, verb, subject, numbers.
      It was `display: flex` with nine conditional children, so nothing after
      the glyph lined up and a run of twenty calls read as a ragged list
- [x] The verb column is `minmax(8ch, auto)`. Eleven characters is the true
      floor (`Diagnostics`) and eleven would push every subject a third of the
      way across a narrow panel, so the three longest names spill into their
      own gutter rather than indenting the other twenty-three
- [x] `why` sits beside the subject behind a `·`, and gives way last — a path
      is recognisable from its tail and a sentence cut in half is not
- [x] lucide icons, 13px, `strokeWidth={1.75}`, one per tool. The nine Unicode
      glyphs are gone: they rendered at different weights and baselines on
      every platform at 10px, and `⌞` for *stopped* was not readable as
      anything
- [x] Colour from `Class`: read muted, write teal, exec amber, net violet.
      `--figy-violet` is new, and it is violet because a second warm tone
      could not be told from amber at the size a row icon is drawn
- [x] Five states, each decided once and named on the row: running, done,
      empty, failed, refused. `empty` did not exist before — a call that found
      nothing looked exactly like one whose result had not arrived
- [x] A failed row gets the error in a panel under it, selectable, with a
      copy button. It is the row somebody looks at longest and it had a red
      line and nothing else
- [x] The row's scale is the tool's own count — `12 matches`, `3 problems`,
      `10 commits` — read out of `detail`, which the window had been
      discarding. It counted the lines it had been handed and said `18 lines`,
      which is a fact about the box rather than about the work

**Retry was dropped, deliberately.** The plan asked for "Copy and Retry" on a
failed row. Copy is there. Retry is not, because a failed tool result goes
straight back to the model, which reads it and decides what to do next inside
the same turn — usually before anybody has finished reading the row. A button
that ran the call again would either duplicate what the agent is already doing
or put work into the window that the conversation has no record of, which is
the same objection that keeps a sub-agent read-only. If a human override is
wanted later it should be a message to the agent, not a second caller of the
tool.

## 5 · The detail channel — **done, 2026-11-29**

Tools fill `detail` well and the window read six keys of it. Ships tool by
tool behind the existing `<pre>`, which is what made this safe to do in one
pass.

- [x] `detail` carries a `view` tag. Unknown, missing or malformed falls back
      to the blob — that fallback is the whole design, and it is what lets a
      window talk to a newer backend without drawing nonsense
- [x] `viewOf` in the reducer **validates** rather than casts. `detail`
      crosses an IPC boundary, and a reducer that throws takes the whole
      transcript down with it, including the rows that were fine. One
      unreadable row is dropped; the view survives
- [x] `FigyToolViews.tsx`, one component per view, plus `viewAsText` so every
      view keeps the copy button the blob had
- [x] `matches` — `grep`, `references`. Grouped by file, path written once,
      line numbers right-aligned in a column of their own
- [x] `problems` — `diagnostics`. **Errors first**, which the language server
      does not do: it returns them in file order, so one error among nine
      hints was sixth down a grey list. Severity is a word as well as a
      colour
- [x] `terminal` — the `bash` family. The command on a prompt line and the
      exit code as a badge, green on zero and red on anything else
- [x] `files` — `git_status`, `git_show`, `git_commit`. Git's own two-letter
      column kept as two letters
- [x] `commits` — `git_log`, with unpushed ones marked
- [x] `tree` — `ls`, folders first, sizes right-aligned in a column instead
      of trailing each name wherever it happened to end
- [x] `results` — `search_web`. Host rather than full URL, and the date kept
      where there is one
- [x] `diff` — `git_diff`, tinted by the same component an edit uses.
      `unifiedDiff` in `figycode-diff.ts` reads the line numbers out of each
      `@@` header. This was the worst of the blobs: the one result where two
      colours do more than any amount of layout, printed as grey monospace
- [x] A reducer test per view, plus the fallback, the malformed row, the
      empty view, and a `status: null` that must not read as `exit 0`

**`read` had no view, deliberately — and now it has one.** §F still rules out
syntax highlighting, and is still right: a parser per language per row, for a
file the model is reading rather than the person. What the argument missed is
that the tool numbers its lines *inside the text*, as `12 │ const x`, so the
blob put the numbers in the same column flow as the code — a line's
indentation began in a different place on every row, and selecting the code
selected the numbers with it. A gutter is a column; that is the whole of the
`file` view, added in the harness redesign's phase 6 along with `page`,
`locations` and `task`. `git_blame` still has none, for the original reason:
its result is two lines.

**Nothing is clickable yet.** A `path:line` that opened the editor there is
the obvious next thing and it is a bigger change than it looks: the editor's
`openFile` wants a loaded buffer rather than a path, and the FigyCode *window*
may have no editor open at all. That is `open_file` from `TOOLS.md` §G — a
tool and a cross-surface request — not a span with an `onClick`, and putting
it here would have turned this phase into the design project the plan warned
about.

## 6 · Runs, and the card — **done, 2026-11-29**

- [x] Consecutive calls to the same tool collapse from the fourth — `Read ·
      a.ts, b.ts and 2 more · 4 calls ▸`, opening to the individual rows.
      Only possible now: before the rows lined up, a run of them did not read
      as a run of anything, so there was nothing to fold
- [x] **A run never hides a failure, a refusal or a call still going.** Those
      break it. Burying the one red row in a run of eight greys is worse than
      the eight greys — it is the row somebody is looking for — and folding a
      row whose result has not arrived is a transcript that moves under the
      reader. Tested for all three
- [x] `groupRuns` is a pure function in the reducer's file and the grouping is
      tested there, not in a component
- [x] `Transcript` replaces two identical `blocks.map(…)` loops, the window's
      and the panel's. The grouping would otherwise have had to be written
      into both and kept in step
- [x] The approval card takes the tool's own icon, through a shared
      `iconFor` — so what you approved and what ran wear the same mark. `◆ ▲ ?`
      was a fourth glyph vocabulary after the rows', the notices' and the
      to-do list's
- [x] A written question for every tool that can ask, with `ASKING_TOOLS` and
      a test walking it: no registry name reaches the person, and nothing
      falls through to `Run <Name> on <x>?`
- [x] **`bash_kill` had been wearing `bash`'s card** — a job id under "Bash
      command", and "Run this command?" asked about *stopping* something. It
      has its own card, its own question and two options rather than three:
      there is nothing to remember about stopping one job
- [x] `PromptOption.effect` — `once`, `remember` or `acceptEdits` — replaces
      inferring it. `answerOf` ran `/allow all edits/i` over the label and
      assumed index 1 was the one that remembered; both were true, and both
      were one copy-edit from quietly not being. A test rewords the button and
      asserts the effect survives

## 7 · `glob` — **done, 2026-11-29**

- [x] `tools/glob.rs` — `(pattern, limit?)` over `operations::list_files`,
      reusing `grep`'s own `glob_matches` so the two agree about what `**`
      means
- [x] The walk's ceiling and the result's limit are **different numbers**, and
      that is the only subtle part: `list_files` caps the walk, so a shared
      number would have made `glob` an answer about the first hundred files in
      the tree rather than about the pattern. It scans to 40,000 and returns
      100
- [x] Sorted before it is returned. The walk's order is the filesystem's,
      which differs between machines and after a write, and an unstable result
      rewrites the cache prefix for nothing
- [x] The headline counts what *matched*, not what was shown — `` `*.txt` — 50
      files `` over a capped list of ten. A count of ten over fifty matches is
      the kind of answer that gets acted on wrongly
- [x] It reuses the `files` view, because a list of paths is a list of paths
      and two layouts for one shape are two things to keep in step
- [x] Eight tests, `assert_headline` among them
- [x] In `FLOOR` and `SUB_TOOLS`. A session narrowed to the floor could search
      file *contents* and not file *names*, and finding things is most of what
      a sub-agent is for
- [x] `ls` says `glob` again, truthfully, and its test now asserts that every
      tool it names is in the registry rather than that it avoids one word

**What it cost.** The registry is 27 tools and 5,286 tokens of definitions,
against the 6,000 the guard allows. Adding a tool also changes the tools array,
which is the first thing in every request — so every cached prefix in every
stored conversation is invalidated once, on the first turn after this ships.
That is the price of any registry change and it is paid once; it is worth
saying out loud because nothing in the code can show it.

**Why it was worth building rather than deleting.** `grep` searches what is
*inside* files. Asked where the tests are it can only look for the word "test"
in file contents and hand back every comment that mentions testing. "Which
files are named like this" had no answer in the registry at all, and it is one
of the first questions an agent asks. The advice `ls` had been giving was good
advice; what was missing was the tool.

---

## What would make this not worth finishing

Written down now, while it is still cheap to stop.

- **Phase 3 makes results longer.** The size guard is not a formality; if one
  grammar costs tokens on every turn of every session, the grammar is wrong and
  not the guard.
- **Phase 5 turns into a design project.** Nine views, each a day. If the
  third one is taking a week, ship phases 1–4 and leave the `<pre>`: the
  headline grammar is most of what this is for, and the views are the part
  people notice second.
