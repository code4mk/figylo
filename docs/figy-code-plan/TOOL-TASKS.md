# Tool presentation — tasks

The work in [`TOOL-PRESENTATION.md`](./TOOL-PRESENTATION.md), as things to tick
off. That document is the argument; this one is the order and the state.

Same rule as [`TASKS.md`](./TASKS.md): **checked means written and tested.** A
task with no test is not done. `TASKS.md` stays the record for the agent
itself — sections 1–11 — and this file is the presentation layer over it, kept
separate because it is one piece of work with its own order and its own end.

**Where it stands (2026-11-29): phases 1, 2 and 3 are in.** `cargo test --lib` is
555 passing and `npm test` 763. Phases 4–7 are open.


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

## 4 · The row

The visible half. Independent of phase 5.

- [ ] `Class` rides on `ToolStarted` so the window has it without loading
      `agent_tools()` (which it does only for `/tools` today,
      `useAgentSurface.ts:224`). This is A2's real fix
- [ ] `.figy-tool-row` becomes a 4-column grid — icon, verb, subject, scale +
      caret — so a run of twenty calls aligns. It is `display: flex` with nine
      conditional children today (`FigyBlocks.tsx:217–273`) and nothing after
      the glyph lines up
- [ ] Measure the verb column rather than guessing it: longest is
      `Diagnostics` at 11.5px mono
- [ ] `why` sits in the subject column's right half behind a `·`, so prose
      never pushes the numbers around
- [ ] lucide icons replace the nine Unicode glyphs (`◇ ◆ ▸ ▾ ○ ✓ ⌞ ◔ ✕ ›`),
      13px, `strokeWidth={1.75}`, one per family — the mapping is in
      `TOOL-PRESENTATION.md` §D2. `lucide-react` is already a dependency
- [ ] Colour from `Class`: read muted, write teal, exec amber, net violet
- [ ] The five states drawn deliberately — running, ok, empty, failed, refused.
      `failed` and `refused` differ only by italics today
      (`styles.css:13413–13420`)
- [ ] **Copy and Retry on a failed row.** It is the row somebody looks at
      longest and the only one with nothing to do about it
- [ ] The row's scale comes from `detail` rather than from counting lines of
      text (`FigyBlocks.tsx:203`) — `12 matches`, `3 problems`, `+84 −19`.
      Needs phase 5's tagged detail for most tools; counts for the rest

## 5 · The detail channel

Tools fill `detail` well and the window reads six keys of it
(`figycode-session.ts:837`). Ships tool by tool behind the existing `<pre>`,
so a tool that has not been converted still works.

- [ ] `detail` carries a `view` tag. Unknown or missing falls back to today's
      `<pre>` — the fallback is what makes this incremental
- [ ] `FigyToolViews.tsx`, one component per view
- [ ] `file` — `read`. Numbered source, language-highlighted, range in the head
- [ ] `matches` — `grep`, `references`. Path headers, and line numbers that
      **open the editor at that line**
- [ ] `diff` — `edit`, `write`, `git_diff`. The existing `<Diff>`, per file
- [ ] `tree` — `ls`. Folders first, sizes right-aligned
- [ ] `terminal` — `bash`, `bash_output`, `bash_wait`. `$ cmd`, output, exit badge
- [ ] `problems` — `diagnostics`. Severity dot, line link, errors before warnings
- [ ] `commits` — `git_log`, `git_show`, `git_blame`
- [ ] `files` — `git_status`, `git_commit`. Status column, path, `+n −m`
- [ ] `page` — `fetch_url`, `search_web`. Title, host, external link
- [ ] A reducer test per view, plus one asserting the fallback on an unknown
      `view`

## 6 · Runs, and the card

- [ ] Consecutive rows of the same family collapse after the third —
      `Read · 4 files ▸`, opening to the individual rows. The biggest reduction
      in transcript noise available, and pure frontend. Only worth doing once
      rows align, which is why it is here and not in phase 4
- [ ] The approval card takes phase 4's icons, so what you approved and what
      ran wear the same mark. Its `◆ ▲ ?` (`FigyPrompt.tsx:62`) is a fourth
      glyph vocabulary, and the comment at `:108` already says they should
      match
- [ ] A written question for each of the five tools that can ask.
      `questionFor`'s fallback (`figycode-session.ts:963`) shows the person
      `Run git_commit on …?` — the tool name, raw
- [ ] An option carries an `effect` field. `answerOf` decides what "accept
      edits" means by running `/allow all edits/i` over the label (`:986`) —
      it works, and it is one copy-edit from silently not working

## 7 · `glob`, if A3 is settled that way

- [ ] `tools/glob.rs` — `(pattern, limit?)` over `fs_list_files`.
      `TOOLS.md` §A has it; it is the cheapest tool in the registry and it
      closes the dead-end advice properly rather than by deleting a sentence
      the model benefits from
- [ ] `ls`'s description and truncation note say `glob` again, truthfully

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
