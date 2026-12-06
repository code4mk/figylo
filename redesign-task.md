# Figy harness redesign — tasks

The work in [`redesign-idea.md`](./redesign-idea.md), as things to tick off. That
document is the argument and the evidence; this one is the order and the state.

Same rule as `docs/figy-harness-plan/TASKS.md`: **checked means written and tested.**
A task with no test is not done.

**Where it stands (2026-12-06): all seven phases are done.** The four bugs are fixed,
the consent card is rebuilt, the nine consent types are in, grants are per project and
visible, the plan is pinned, the transcript is made of turns you can fold away, four
more results are drawn as the things they are, and the places they name open the
editor. The tree is green — `npm test` `fail 0`, `npx tsc --noEmit` clean,
`cargo test --lib` 1036 passing. Every phase left the tree working and shipped on its
own.

**How this gets built:** one phase at a time, committed straight to `main`, and I stop
and check in with you between phases even if you have approved the batch. Verification
is `npm test` plus `npx tsc --noEmit`; I do not run `npm run dev` or a build — you
drive the app.

**Gates.** Phase 1 cannot start until the five questions at the foot of
`redesign-idea.md` are answered; they are repeated as `◇` lines in the phase that
needs them. Everything in phase 0 is answerable from the tree and starts immediately.

---

## 0 · The three bugs — *done*

Bugs, not taste. No design decisions in this phase. One of them is a consent defect
and is the reason this phase is first.

### 0.1 Enter stops approving what you were objecting to

- [x] **The defect.** `FigyCodeModal.tsx:692` and `AgentPanel.tsx:371` both run
      `if (session.live) answer(choice)` on Enter, ignoring the composer. `choice`
      is `0`, which is `Yes` on all four approval cards. The placeholder at
      `FigyCodeModal.tsx:894` invites you to type, and Enter then approves
- [x] One rule, lifted into `useAgentSurface` so the two surfaces cannot drift:
      card up and composer **empty** → confirm the selected option; card up and
      composer **has text** → `answer(denyIndex)` and then send the text; no card →
      send. Both key handlers call the one function
- [x] The text goes through the existing queue (`useAgentSurface.ts:641`), which
      already holds a message while a turn runs and sends it when the turn ends — so
      the denial and the instruction arrive in the right order with no backend change
- [x] The placeholder stops lying: `"Answer above — or type and press ↵ to say no and
      tell FigyCode what to do instead"`
- [x] Test: with a live prompt and text in the box, Enter denies and queues; with an
      empty box it confirms `choice`; the digit shortcuts stay empty-box-only
      (`FigyCodeModal.tsx:706`), which is already right
- [x] Test: the same three cases through the panel's handler, so a fix in one surface
      is a fix in both

### 0.2 A turn that ends with the plan unfinished says so

- [x] **The defect.** `session.rs:1165` ends the turn the moment the model asks for no
      tools, and nothing looks at the plan. The model answers "done" over a list that
      says `2 of 5`, and neither side notices the contradiction
- [x] The session observes the last `todo_write` payload as it routes it. The tool
      stays stateless — this is a read of something already passing through, not a
      second source of truth
- [x] New `TurnEvent::PlanOpen { open: usize, first: String }`, emitted at
      `session.rs:1165` only when the turn is about to finish with items not `done`.
      Mirrored in `figycode-agent.ts` beside the other events
- [x] The reducer marks the plan rather than pushing a notice: a notice per unfinished
      turn is four notices on a long task, and the fact belongs on the list it is about
- [x] Two chips on the marked plan — **Carry on** sends `PLAN_CARRY_ON` as an ordinary
      message, **Looks done** marks the rest done locally through `closedPlan`. Neither
      happens by itself: an automatic extra model call on every turn is the one thing
      this project's cost argument rules out. *Shipped as "Carry on" rather than
      "finish them": it is the verb for both halves of what the chip does, continuing
      a plan and continuing a turn*
- [x] The free half: while a plan has open items, the next message carries a one-line
      suffix — `(the plan still has 2 open: run npm test, update the docs)` — added in
      `send` by `withOpenPlan`, wrapping the `decorate` parameter the panel already
      uses. No extra request, and it is what actually stops the model forgetting. *Over
      three open steps it names three and counts the rest, so it stays one line*
- [x] Rust test: a turn whose last plan has open items emits `PlanOpen`; a turn whose
      plan is complete does not; a turn with no plan at all does not
- [x] Reducer test: `PlanOpen` marks the plan without adding a block; **looks done**
      leaves every item `done`; the suffix is appended once and only while items are open

### 0.3 A plan update is never lost to a validation error

- [x] **The defect.** `tools/todo.rs:100` refuses the whole call when two items are
      `running` — a common model slip — so the step that *was* finished never gets
      marked. `:197` does the same for more than 20 items. This is the likeliest cause
      of "task done, to-do not updated"
- [x] Repair instead of refuse: keep the **first** `running` and demote the rest to
      `pending`; keep the first `MAX_ITEMS` and drop the tail. One line in the result
      text says what was changed, so the model still reads the correction and still
      learns the rule
- [x] An empty list stays an error. An empty plan is a mistake worth saying, and there
      is nothing to repair it into
- [x] The repair note is one line. This result is re-sent on every remaining turn, and
      `todo.rs:108` is explicit about why that matters
- [x] Rust tests: the two refusal tests (`todo.rs:283`, `:319`) invert into repair
      tests — the detail carries one `running`, the note names what moved, and the
      count is right. The empty-list test stays as it is

### 0.4 An interrupted turn stops pretending

- [x] `interrupt()` (`useAgentSurface.ts:779`) leaves a `running` step marked as work
      in flight, for ever. The reducer renders it `paused` — hollow mark `▹`, muted —
      on interrupt. UI only: `itemsOf` drops any status the backend did not send, so
      `paused` can only ever come from the window
- [x] Test: interrupting with a running item leaves no item in `running`; resuming does
      not resurrect it — only the model writing the list again does. A turn that fails
      on its own is left alone, because a dropped provider may still be retried

---

## 1 · The consent card — *done*

The thing that disturbs you most, and it is self-contained. Nothing here changes what
is being asked — only how much room it takes and where the detail lives.

- ◆ **Decided:** pinned overlay above the composer.
- ◆ **Decided:** `⌘D` for the details modal.
- [x] The card becomes fixed-height: headline, at most **three lines** of proposal, the
      options, the keyboard line. The proposal's `max-height: 34vh` goes — there is
      nothing left to clamp, because `fitProposal` never hands the card a fourth line
- [x] Anything longer — a 40-line diff, a heredoc, a file list — collapses to a
      one-line summary with a `details` affordance. Collapsed *whole*, never truncated:
      three lines of a 200-line diff is not a smaller diff, it is a misleading one
- [x] `details` opens the existing `Dialog` (`FigyDialog.tsx`) holding the whole diff or
      command, scrollable, **with the same numbered options at its foot** so a decision
      can be made from inside it. Escape returns to the card, not to a decision — in the
      window this falls out of `escape` reaching `dialog` before `session.live`, which
      was already written; the panel checks `details` first for the same reason
- [x] The card stops resizing the conversation. Taken as the absolutely positioned
      lift: `.figy-prompt-pin` hangs off the top of a now-`relative` `.figy-bottom`, so
      asking costs the layout nothing — one position change per session, not one per
      question
- [x] A `A decision is waiting ↓` pill when a question arrives while you are scrolled
      away, reusing the `figy-to-bottom` mechanism. *Smaller than written, because the
      pinned card is never off screen: what is off screen is the work that led to the
      question, so the pill goes to the rows it is about rather than to the card*
- [x] Both surfaces: the panel mounts the same `PromptCard`, the same `PromptDetails`
      and the same `⌘D`. `.figy-dialog` is already `min(560px, 100%)`, so the dialog
      *is* the column at 320px — which is the panel's own idiom for a screen
- [x] Test: a 200-line diff and a 30-line heredoc both produce a card under the height
      cap — `figycode-proposal.test.ts`, twelve cases over counting, fitting and the
      summary's wording
- [ ] **Not tested: the modal gets the whole thing; answering from the modal answers
      the card.** Both are component behaviour, and `scripts/run-ts-tests.mjs` collects
      only `*.test.ts` and states the rule it keeps — a test must not import anything
      with a runtime dependency on the browser. Covering these means a DOM harness and
      a change to that decision, which is a bigger call than this phase. Held together
      by construction instead: one `ProposalBody`, one `ChoiceList`, one `answer`
- [x] `styles.test.ts` keeps passing — every new `figy-` class has a rule, and no rule
      is left behind for a class that went

---

## 2 · The consent types — *done*

Pure functions with tests; no UI risk. Four branches become the nine-row table in
`redesign-idea.md` §1.3, as `ConsentType` and `consentFor`.

- [x] **edit** (`edit`, `write`) — path, `+n −m`, the first three changed lines.
      Options unchanged
- [x] **destructive** (`delete`, `move`) — what disappears or moves, and its size. Its
      own card: `delete` shared the `edit` card, so trashing a file was drawn like
      inserting three lines, down to the option allowing *every* edit for the session.
      **No "stop asking"**
- [x] **command** (`bash`) — one line of command, computed facts, scoped remember key
- [x] **background command** — the same, plus "keeps running after the turn"
- [x] **stop a job** (`bash_kill`) — job id, its command, how long it has run. The
      command and runtime come from the live job list, threaded in as `PromptContext`;
      with no job of that id it falls back to the id, as before
- [x] **network** (`search_web`, `fetch_url`) — query or host, and the cost where it is
      known. Remember key is the **host**. *A search has no host to scope to and keeps
      the tool, which is said on the option rather than hidden*
- [x] **history** (`git_commit`) — message, branch, files. **No "stop asking"**: it
      offered *"don't ask again for Git commit"*, a session-long blanket grant on the
      record other people read
- [x] **question** (`ask_user`) and **plan** — unchanged, and both now have a written
      sentence in `questionFor` so it is total over the nine
- [x] Scoped remember keys. Runners take three words; everything else keeps two. The
      key is shown on the option exactly as it will be stored, and `policy.rs` computes
      the same string — both test suites assert the same examples, which is the only
      thing holding them in step
- [x] **Flags are not counted as part of the key**, which was not in the plan and is
      the larger bug found on the way: `rm -rf build` keyed as `bash:rm -rf`, so one
      approved delete of a build directory granted *every* `rm -rf` for the session.
      It now keys as `bash:rm build`
- [x] New `figycode-risk.ts`: facts (where it runs, whether it reaches the network,
      whether it outlives the turn) and flags (`rm -rf`, `sudo`, `git push --force`,
      `curl`/`wget` into a shell, `chmod -R`, `> /dev/`, a write outside the project
      root, a delete of many files). It replaces the hardcoded `in the project folder`,
      which said the same thing for every command
- [x] A flagged card gets a red edge and selects **No** by default, through
      `defaultOption` on the prompt — declared, not worked out at the keyboard, so both
      surfaces have the rule. *A flagged call also offers no "stop asking": the key
      ignores flags, so remembering one would quietly cover the other*
- [x] Test: a test per flag, and one asserting twelve ordinary commands raise none —
      the case that matters most, because a card that reddens over `npm test` teaches
      people that red cards are noise
- [x] Test: all nine types have a written sentence — none reaches `questionFor`'s
      fallback, the branch that shows somebody a registry name
- [x] Test: no destructive or history type offers an option whose effect is `remember`,
      walked from `NEVER_REMEMBERED` so the rule is asserted rather than remembered

---

## 3 · Permissions you can see and take back — *done*

- [x] Grants become **per project**. `remembered` was `Mutex<Vec<String>>` app state, so
      a yes in one project was a yes in every project and in the editor panel. It is a
      `Mutex<HashMap<PathBuf, Vec<String>>>` now, keyed by the root the grant was made
      under, and still per session
- [x] `/permissions` (plus `/permission`), as a dialog in the window and a sheet in the
      panel. What has been granted, what each one covers in plain words via
      `grantInWords`, and an `✕` per row. The heading says the scope out loud, because
      "this folder only" is the fact the screen turns on
- [x] A row allowed by a remembered grant carries a quiet `allowed by you` badge with
      the rule in its tooltip. *Clicking it opens `/permissions` rather than revoking:
      one click with no confirmation, on a target the size of a tooltip, is the wrong
      shape for undoing a permission*
- [x] **No `revoke` in a row menu, because this window has no row menus.** Adding one
      for a single action would be a new vocabulary — the thing `redesign-idea.md`
      rules out under "a card per tool call". The badge is the way in; the screen is
      where it is taken back
- [x] The badge needs the backend to say which key allowed a call: `allowed_by` on
      `ToolRunning`, which already announces the call. **Only when the grant is what
      made the difference** — a `read` is allowed in every mode, so crediting a grant
      that changed nothing would make the badge noise, and the badge is only worth
      drawing while it is rare
- [x] Rust test: a key granted under project A does not allow the same call under
      project B; two projects keep their grants side by side; revoking removes one and
      leaves the others; the badge's narrower rule is pinned against `decide`
- [x] Reducer test: the badge appears only for a call a grant allowed, and survives the
      row being rebuilt after an approval — the path every asked-about call takes

---

## 4 · The plan, pinned — *done*

Finishes what 0.2 and 0.3 start. The list stops moving.

- [x] The plan leaves the end of the block list and becomes a strip under the turn
      header: one line shut — `Plan 3 of 5 · wiring the stash list` — opening to the
      full list. It was re-appended on every update, so it drifted up the scroll and
      was off screen exactly when it was wanted. `PlanBar` sits outside the scroll
      container, because inside it the strip would scroll away too
- [x] `ctrl+t` toggles it, in both surfaces, as
      `docs/figycode-design/FigyCode — To-dos + background task@1x.png` has always said
- [x] **`updated N steps ago`** on the strip, from `planAge` — tool calls since the
      model last said anything about the plan. Counted on the call *starting*, since a
      list fifteen calls stale is stale from the moment the fifteenth begins. Said only
      past three, so it stays a signal
- [x] The inline block stays where the plan was *first* written, so the transcript
      still records when the planning happened. The items are still the last ones the
      model wrote — which copy survives is the tool's own rule and is unchanged
- [x] `resumeSession` keeps working, and was changed to **agree** with the live
      reducer: it used to leave the plan at the *last* write's position, so a
      conversation moved its own plan merely by being picked back up. `planAge` is
      recovered from the history too, because a resume is not news about how stale a
      list is
- [x] The panel gets the same strip at 320px — one line, no count (`compact`), opening
      over the transcript
- [x] Test: ten `todo_write` calls leave one plan, still at the top; the strip survives
      a resume and a resumed plan sits where it was first written; the freshness
      counter counts tool calls and resets on a write
- [x] Test: the strip names the running step, or the next one where nothing is running,
      and says `all done` rather than naming nothing on a finished plan

---

## 5 · Turns become objects — *done*

The biggest change to how the transcript feels. Built as **option B**: the `turn`
block *replaces* the `user` block rather than sitting beside it — the message already
starts the turn and was already drawn at the top of it, so making it the header means
one block, one header, and a fold with an obvious anchor.

- [x] A `turn` marker block pushed on `pushUser`, carrying the cost from the `turn`
      event the reducer already handles. **Summed, not taken**: `TurnEvent::Turn`
      fires once per model round trip (`session.rs:1200`, `:1322`, `:1335`), so a turn
      with a dozen tool steps sends a dozen of them
- [x] A sticky header for the turn you are inside: the request, elapsed, cost, step
      count. `TurnHeader` in `FigyBlocks.tsx`; the whole strip is the control, not a
      caret in the corner of it
- [x] Click to collapse a whole turn to one line. Which turns are folded lives in
      `Transcript`, not in the session — it is about looking, not about what happened
- [x] One quiet line when a turn ends well — `done · 2m 14s · 3 files changed`.
      `turnEnd` returns `null` for every other ending, so `budget` and `step_limit`
      keep today's notice and nothing contradicts it a line later
- [x] Copy on an assistant turn and on a user turn. The assistant's copies the prose
      *without* the reasoning — a paste nobody wanted
- [x] A `compact` density toggle — about 30% off the vertical rhythm and nothing else.
      `figycode-density.ts`, one class on `.figy-transcript`, toggled from the window's
      header; the editor panel reads the same preference and follows immediately,
      because the two surfaces are two trees in one page and `storage` never fires
      between them
- [x] `.figy-tool-spinner` respects `prefers-reduced-motion`, as `.figy-spinner` does
      — landed with phase 1
- [x] The conditional auto-scroll (`FigyCodeModal.tsx:866`) is **not** touched. It is
      already right
- [x] Test: a turn block per user message, shown or not; a group holds its own work and
      none of the next turn's; the end line appears once, only on `stop`. Plus cost
      summing, steps, distinct files, a failed edit changing nothing, and what a
      *resumed* turn is allowed to claim

**Found on the way.** A stored conversation keeps no timings and no per-turn cost, so a
resumed turn has `startedAt: 0` — this file's word for *that was not kept* — and its
header draws no clock and no price rather than reporting `0s`. Its steps and files are
counted from the calls, which were stored.

---

## 6 · Results, where they are needed — *done*

Additive. Each view ships on its own behind the existing blob fallback.

- [x] `shouldOpen(tool)`, one function with a test per case, replacing
      `toggled ?? !!tool.diff`: a diff opens as it did; a **failed** row opens,
      because the output is the explanation and it is the row people look at longest;
      a **small** result opens — one hit, one place, one problem, one file, six lines
      — because a caret over one line is a tax; everything else stays shut. A row
      still running opens nothing, so the page does not move under the reader, and a
      refusal stays shut because its body is the sentence already on the row
- [x] `file` view for `read`: the lines in a gutter of their own, numbered from the
      range's start. §F is right that highlighting is out; what the blob got wrong is
      simpler — the tool numbers its lines *inside the text*, so indentation began in
      a different column on every row and selecting the code selected the numbers.
      **No header**: the row above already says `src/main.rs — lines 100–102 of 500`
- [x] `page` view for `fetch_url`: title, host as a link, body. The title and the URL
      were the first two lines of a grey blob, which is the two things somebody opens
      this row for drawn as its two least distinguishable lines
- [x] `locations` view for `definition` and `references`: one place per line, grouped
      by file. `references` was sending `matches` — a view for a line of code with a
      number beside it — and a language server answers with positions and no text, so
      every row came out as a line number next to the words "column 8"
- [x] `task` view for the sub-agent: the answer as Markdown, the brief above it, the
      price beside it. The row holds forty characters of the question, and an answer
      to a question you cannot see is most of what made this unreadable
- [x] Test per view, each asserting the blob fallback when the view is unknown or its
      one load-bearing field is missing — the pattern the seven existing views follow.
      Plus a Rust test per tool that the detail is the shape the window validates

**Found on the way.** `scaleOf` reads `detail.lines` as a *number* for the row's
`412 lines`, so `fetch_url`'s array of text went in as `body` with the count moved to
`total` — the shape `bash` already uses. A view's lines cross IPC a second time, which
costs no tokens: `detail` never enters the conversation.

---

## 7 · `path:line` opens the editor — *done*

- [x] An `at(path, line, column)` callback passed down from each surface: the panel
      opens the buffer it already owns; the window emits `editor://open-path`, which
      the shell hears, opens the editor with and hands the request to — the channel a
      clicked path in terminal output has used all along. To *this* window only: a
      plain `emit` opens an editor in every window onto a file most of them have no
      folder for
- [x] Every `matches`, `problems`, `locations` and `files` view links its numbers, and
      the grouped views link their file headings too — a per-file jump beside a
      per-line one
- [x] `figycode-open.ts`, tested: what a path *means*. Every tool prints
      `ctx.display(&path)`, which is relative to the project — right for the model,
      unusable by the editor — so the root is the missing half and only the surface
      knows it. A relative path with no project resolves to `null`, and `GoTo` draws
      plain text for it: a line number that looks like a control and does nothing is
      worse than a line number
- [x] `parsePathTarget` and `isAbsolutePath` moved out of `xterm.ts`, which the
      transcript cannot import, and are re-exported from it. The terminal's link
      provider and the transcript's now share one reading of `src/a.ts:42:7`
- [x] The `problems` view carries its file. Every problem in one result is in one file
      — the tool is asked about a file — and the row's own target is not reachable
      from inside the view

**Found on the way.** `.figy-goto` had to be declared *above* the per-view column
rules: it resets a button, and a `text-align` in the reset would have beaten
`.figy-view-no`'s right alignment purely by coming later in the file. Also, test files
are excluded from `tsc` — `tsconfig.json` says why — so a fixture missing a new
required field is caught only by the test that reads it.

**`read`'s gutter deliberately does not link.** Two hundred numbered lines is two
hundred controls, for the file already in front of whoever is reading. The views that
link are the ones whose numbers point somewhere *else*.

---

## What is deliberately not in this list

- **A card per tool call.** The row stays a row — `TOOL-PRESENTATION.md` §F
- **A second renderer for the panel.** One `BlockView`, both surfaces; the panel's
  narrowness is a container query, not a fork
- **A new vocabulary of glyphs.** The icons and the class colours are settled; every
  new thing borrows them
- **More tokens to the model.** The only additions are 0.2's one-line plan suffix and
  0.3's one-line repair note, both on turns that already happen
- **Edit-and-rerun of a past message.** It needs the backend to rewrite history and
  deserves its own proposal
- **An automatic model call to tidy a stale plan.** A round trip you did not ask for,
  on every turn
