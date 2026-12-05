# Figy harness — redesign proposal

**Status: proposal. Nothing here is built.** Everything described as *current* was
read out of the tree on **2026-12-05** and is cited by file and line, so you can
disagree with the evidence rather than with my summary.

The ask, in your words: redesign the harness UI — the conversation, the tool rows
and where a tool's response is shown; make consent take *consent only* and put the
extra detail in a modal; redesign the consent types; and fix the to-do list, which
sometimes does not update when the work is done. And above all: **someone is using
this window to build something, so the window must not get in their way.**

---

## What I checked

| Layer | Files |
|---|---|
| The window | `src/components/FigyCode/FigyCodeModal.tsx` (1378 lines) |
| The panel | `src/components/Editor/AgentPanel.tsx` — mounts the same `Transcript` and `PromptCard` |
| The blocks | `FigyBlocks.tsx`, `FigyToolViews.tsx`, `FigyPrompt.tsx` |
| The chatbox | `useAgentSurface.ts`, `FigyComposer.tsx` |
| The reducer | `src/services/figycode-session.ts` (1546 lines), `figycode-blocks.ts` |
| The loop | `src-tauri/src/agent/session.rs`, `policy.rs`, `tools/todo.rs`, `commands/agent.rs` |
| The styles | `src/styles.css` — the `figy-` block, ~13250–17000 |
| The intent | `docs/figy-harness-plan/TOOL-PRESENTATION.md`, `docs/figycode-design/*.png` |

`TOOL-PRESENTATION.md` phases 1–6 have largely shipped: `headline` is a field, the
icons come from `lucide-react`, colour comes from `Class`, runs of calls collapse,
seven tagged views exist. **This document starts where that one stopped**, and does
not re-propose anything already in the tree.

---

## The verdict in one paragraph

The transcript is good — better than most harnesses — and the parts that are wrong
are wrong in a specific way: **the window is well designed for reading and badly
designed for being interrupted.** Everything that stops you — a permission card, a
plan that goes stale, a long diff — is handled by making the bottom of the window
taller, which resizes the conversation above it. And the one interaction where a
mistake is expensive, consent, has a defect where a key that means "send my message"
means "yes, do it" instead. There are three real bugs, one of them in consent, one
of them the to-do bug you reported. The rest is design work that follows from a
single rule: **nothing that asks you a question is allowed to move anything you were
reading.**

---

# Part 1 — Assessment

## A. Consent

### A1. Enter approves the thing you were typing an objection to — *bug*

A permission card is up. You start typing *"no, use the staging config"* and press
Enter. What happens:

```ts
// FigyCodeModal.tsx:692
if (e.key === "Enter" && !e.shiftKey && bare) {
  stop();
  if (completion.items.length) { complete(completion.at); return; }
  if (session.live) { answer(choice); return; }   // ← approves option 0
  send(text);
}
```

`choice` defaults to `0`, which is `Yes` in every approval card
(`figycode-session.ts:1369`, `:1393`, `:1420`, `:1445`). The typed text is never
looked at. It stays in the box, un-sent, while the command runs.

`AgentPanel.tsx:371` has the same three lines, so both surfaces do it.

It is worse than a slip, because the window invites it:

```ts
// FigyCodeModal.tsx:894
placeholder: "Answer above, or type to tell FigyCode something else"
```

The placeholder tells you to type. Enter then approves. This is the single most
important thing in this document.

### A2. The command card states facts it has not checked

```ts
// figycode-session.ts:1392
facts: `in the project folder${args.background ? " · in the background" : ""}`,
```

Hardcoded. It says "in the project folder" for `rm -rf ~/Downloads`, for
`git push --force`, for `curl … | sh`. The design mock
(`docs/figycode-design/FigyCode — Permission — run a command@1x.png`) shows what this
line was meant to be — `writes to src-tauri/target · network: crates.io · about 3 min`
— computed per command. A fact line that is the same for every command is furniture,
and furniture under a question teaches people to stop reading the question.

### A3. "Don't ask again" grants more than it says

```ts
// figycode-session.ts:1381
const head = command.split(/\s+/).slice(0, 2).join(" ");
// policy.rs:122 — approval_key takes the first two words
```

Approve `npm run tauri build` with "don't ask again" and the key stored is
`bash:npm run`. Every npm script in the session now runs unasked — `npm run deploy`,
`npm run publish`. Two words is right for `cargo build`, wrong for every runner
(`npm run`, `npx`, `pnpm run`, `make`, `docker run`, `git push`).

The generic branch is looser still:

```ts
// figycode-session.ts:1438
rememberKey: tool,
label: `Yes, and don't ask again for ${title(tool)}`,
```

For `git_commit` that reads *"Yes, and don't ask again for Git commit"* — one click
and the agent commits for the rest of the session without asking. A commit is a
record other people see; it should never be behind a blanket grant.

### A4. A remembered grant is invisible, app-wide, and cannot be taken back

`remembered: Mutex<Vec<String>>` (`commands/agent.rs:309`) is on the **app** state,
not on a session or a project. So:

- a grant made in project A applies in project B and in the editor panel;
- nothing lists what has been granted;
- nothing revokes it short of quitting;
- when a remembered rule silently allows a call, **the row says nothing** — the
  command just runs. You cannot tell "the agent was allowed" from "the agent was
  never asked".

### A5. The card resizes the conversation

The card renders inside `.figy-bottom`, which is `flex-shrink: 0`
(`styles.css:15450`), and its proposal is `max-height: 34vh` (`styles.css:15015`).
`.figy-body` is `flex-1 min-h-0`. So every permission question shrinks the transcript
by up to 40% of the window, and answering it grows it back. On a turn with six
commands the conversation pumps six times. That is the "disturbing" you described,
and it is structural, not cosmetic.

### A6. One card for four very different stakes

`promptFor` has four branches and they flatten a real difference. `delete` shares the
`edit` card, so "move this file to the trash" is drawn exactly like "insert three
lines", with the same `Yes / all edits this session / No`. "All edits this session"
then covers deletions too (`policy.rs:101` — `AcceptEdits` allows all of `Class::Write`).

---

## B. The conversation

### B1. A long run has no structure above the row

The transcript is a flat list: user line, assistant prose, rows, prose. After forty
rows there is no way to answer *"where did my last request start"* except to scroll
and look for a `›`. There is no turn boundary, no elapsed, no cost per turn, no way
to collapse a turn you are done with.

### B2. The one thing that should stay put is the thing that moves

See §D. The plan is re-appended to the end of the block list on every update
(`figycode-session.ts:548`), so it drifts up the scroll as work continues and is
usually off screen exactly when you want it.

### B3. Nothing can be done with a turn after it happens

No copy on an assistant answer, no re-run, no "edit my last message". Copy exists on
every code block, diff and output (`FigyBlocks.tsx:107`) but not on prose, which is
the thing people paste into a PR description.

### B4. Nothing says a turn ended, or how it ended

`Finished { reason }` arrives with `stop`, `budget`, `step_limit`
(`session.rs:1091`, `:1191`, `:1298`). The window shows a notice for the bad ones and
nothing at all for the good one. A finished turn and a turn that is about to produce
more look identical once the spinner goes.

---

## C. Tool rows and responses

The rows are in good shape. Four gaps:

### C1. What opens itself is decided by tool, not by usefulness

`const open = toggled ?? !!tool.diff` (`FigyBlocks.tsx:303`). A diff opens; everything
else is shut. So a `grep` with **one** match is shut — one click for one line — and a
**failed** `bash` is shut too, which is the row people look at longest. The error is
on the row, but the output that explains it is behind a caret (`FigyBlocks.tsx:441`).

### C2. Four result shapes still fall back to the blob

`ToolView` has seven kinds (`figycode-blocks.ts:95`). Missing, and each one is a tool
people read often:

| Tool | Today | Should be |
|---|---|---|
| `read` | numbered `<pre>` | a source block with the range and the file in the header |
| `fetch_url` | blob | title, host, link, body |
| `definition` / `references` | `matches` is close | a location list, one line each |
| `task` (sub-agent) | blob | the answer as Markdown, with its cost |

### C3. `path:line` is not clickable

`FigyToolViews.tsx:36` says so explicitly, and gives the reason (it needs an
`open_file` cross-surface request). It remains the single highest-value missing
affordance in the window: every grep hit, every diagnostic, every stack line.

### C4. The row cannot tell you *why it was allowed*

Follows from A4. There is no `auto-allowed` badge, so a session where you granted
something once reads the same as one where you were never asked.

---

## D. The to-do list — the bug you reported

You said: *"todo is buggy, sometimes task done but todo not updated."* I found four
distinct causes. The first two are real bugs; the last two are why it looks worse
than it is.

### D1. A turn can end with the plan unfinished and nothing notices — *bug*

`session.rs:1165` — when the model returns no tool calls, the turn ends:

```rust
if completion.tool_calls.is_empty() {
    …
    let _ = events.send(TurnEvent::Finished { reason: completion.finish_reason });
    return Ok(());
}
```

Nothing checks the plan. The model is *told* to keep it current
(`FigyCodeModal.tsx:197`) and usually does, but "usually" over twenty turns is a list
that says `2 of 5` under an answer that says "done". **Neither side ever notices the
contradiction**, so it stays on screen as a lie about the work.

### D2. A plan update that breaks a rule is thrown away — *bug*

`tools/todo.rs:100`:

```rust
if running > 1 {
    return Err("todo_write: only one item can be `running`. …".into());
}
```

The model marks step 2 done and step 3 *and* 4 running — a common slip. The whole
call is refused. The result: **step 2 never gets marked done**, because the call that
would have marked it was rejected for an unrelated reason. The model reads the error
and often moves on rather than retrying. The rule is good; refusing the entire
payload to enforce it is not. Same for `MAX_ITEMS` (`:197`): 21 items loses all 21.

### D3. The list moves to the end on every update

`figycode-session.ts:548` filters out the previous `todos` block and appends a new one.
Correct as a model — there is one plan, not ten — but it means the plan sits wherever
the last `todo_write` happened and then scrolls away under the next eight rows. People
read "the plan is not updating" from "the plan I can see is an old screenful".

### D4. An interrupted turn leaves a step `running` for ever

`interrupt()` (`useAgentSurface.ts:779`) stops the turn. The plan keeps a `▸` on a step
nothing is working on, indefinitely.

The design mock already shows the answer: `docs/figycode-design/FigyCode — To-dos +
background task@1x.png` draws the plan as a pinned block with `ctrl+t to hide`.

---

# Part 2 — The redesign

One rule behind all of it:

> **Anything that asks you a question appears *over* the conversation, never *instead*
> of part of it.** The transcript keeps its size, its scroll position, and what you
> were reading.

## 1. Consent

### 1.1 The card gets smaller and gains a modal

The card becomes a fixed-height overlay pinned above the composer: at most the
headline, **three lines of proposal**, the options, the keyboard line. Anything longer
— a 40-line diff, a heredoc, a list of files — is replaced by a one-line summary and a
`details` affordance.

```
┌ Run a command ─────────────────────────────────── exec · ⌘D details ┐
│ $ npm run tauri build -- --target universal-apple-darwin            │
│ writes src-tauri/target · reaches crates.io · ~3 min                │
│                                                                     │
│  › 1  Yes                                                           │
│    2  Yes, and stop asking for `npm run tauri build`                │
│    3  No — type what to do instead                             esc  │
│                                                                     │
│ ↑↓ select · ↵ confirm · esc no · ⌘D see everything                  │
└─────────────────────────────────────────────────────────────────────┘
```

`⌘D` (and a click on `details`) opens the existing `Dialog` (`FigyDialog.tsx`) with the
whole diff or the whole command, scrollable, **and the same numbered options at its
foot** — so you can decide from inside the detail without a trip back. Escape in the
modal returns to the card, not to a decision.

This is the literal reading of your note: *consent time, just take consent; extra
things show in modal.*

### 1.2 The card never resizes the transcript

`.figy-bottom` gets a reserved minimum height equal to the tallest card, or the card
moves to `position: absolute` over the body with a backdrop-free lift. Either way the
scroll container's height stops changing. One layout change per session instead of one
per question.

If you have scrolled away when a question arrives, a pill appears at the bottom edge:
`a decision is waiting ↓` — the same mechanism as the existing `figy-to-bottom`
button, which already works well.

### 1.3 Nine consent types, with the grammar written down

Today four branches cover nine situations. The proposal is one table, in
`figycode-session.ts`, which is also what the tests walk:

| Type | Tools | On the card | Options | May be remembered? |
|---|---|---|---|---|
| **edit** | `edit`, `write` | path · `+n −m` · first 3 changed lines | Yes · All edits this session · No | no (mode, not memory) |
| **destructive** | `delete`, `move` | what disappears or moves, and its size | Yes · No | **never** |
| **command** | `bash` | one line of command + computed facts | Yes · Stop asking for `<key>` · No | yes, scoped (§1.4) |
| **background command** | `bash` + `background` | same, plus "keeps running after the turn" | same | yes |
| **stop a job** | `bash_kill` | job id, its command, how long it has run | Yes · No | no |
| **network** | `search_web`, `fetch_url` | query or host, and the cost if known | Yes · Stop asking for `<host>` · No | yes, per host |
| **history** | `git_commit` | message, branch, files | Yes · No | **never** |
| **question** | `ask_user` | the model's question | the model's options + "none of these" | n/a |
| **plan** | `plan` | the numbered steps | Approve and carry on · Keep planning · No | n/a |

Two rules fall out of the table and are enforced by a test:

1. **Nothing irreversible gets a "stop asking".** Deleting and committing are each one
   decision, every time.
2. **Every type has a written sentence.** `questionFor`'s fallback
   (`figycode-session.ts:1464`) already exists; the test asserts no asking tool reaches
   it.

### 1.4 Facts, and a risk line, computed from the actual call

A small pure module — `figycode-risk.ts`, with its own test file — turns a pending call
into:

- **facts**: what it writes, whether it leaves the machine, whether it is long-running;
- **flags**: a short line when the call is one of a known-sharp set — `rm -rf`, `sudo`,
  `git push --force`, `curl`/`wget` piped to a shell, `chmod -R`, a write outside the
  project root, `> /dev/`, a `delete` of more than N files.

A flagged card gets a red edge and its options reorder so `No` is selected by default.
This is the one place where the default answer should not be "Yes".

### 1.5 Enter stops approving things — the A1 fix

New rule, in both surfaces:

| State | Enter does |
|---|---|
| card up, composer **empty** | confirm the selected option (as today) |
| card up, composer **has text** | **deny**, then send what you typed |
| no card | send |

Denying-then-sending is already fully supported: `answer(denyIndex)` plus the existing
queue (`useAgentSurface.ts:641`) means the typed sentence goes as the next message.
No backend change for the fix.

*Later, optionally:* `Approver::approve` returns `Option<String>` so the typed sentence
becomes the refusal the model reads, instead of a bare "the user said no" followed by a
separate message. Better, but not needed to close the bug.

### 1.6 A permissions screen, and a badge on the row

- **`/permissions`** (and Settings → Permissions): the remembered grants, what each one
  covers in plain words, and an `✕` per row. Grants become **per project**, keyed by the
  active root, rather than app-wide (`commands/agent.rs:309`).
- When a remembered grant allows a call, the row carries a quiet `allowed by you`
  badge with the rule in its tooltip and `revoke` in its menu. The badge is how you
  find out you granted something broader than you meant.

---

## 2. The conversation

### 2.1 Turns become objects

A thin, sticky turn header at the top of the scroll area for the turn you are inside:

```
› add a model field to Conversation and pass it to the CLI      2m 14s · $0.11 · 12 steps  ⌄
```

- sticky while that turn is on screen, so you always know what the agent is answering;
- click to collapse the whole turn to one line — the way you tidy a long session;
- holds the per-turn cost, which the status bar currently only has per session.

This is additive to `Block[]`: a `turn` marker block pushed on `pushUser`, with the
cost filled in from the existing `turn` event (`figycode-session.ts:740`).

### 2.2 A finished turn says so

One quiet line at the end of a turn: `done · 2m 14s · 3 files changed`, built from what
the window already has. For `budget` and `step_limit` it keeps today's notice. The
value is that a turn that stopped early and a turn that finished look different at a
glance.

### 2.3 Prose gets the affordances code already has

Copy on an assistant turn; copy on a user turn. Nothing else — no edit-and-rerun, which
needs the backend to rewrite history and is a separate piece of work.

### 2.4 Density, and nothing else moving

- a `compact` toggle that drops the transcript's vertical rhythm by ~30% for people
  working in the docked window all day;
- the existing conditional auto-scroll stays exactly as it is — it is already right;
- every new spinner respects `prefers-reduced-motion`, which `styles.css:14295` does for
  `.figy-spinner` and not for `.figy-tool-spinner` (noted in `TOOL-PRESENTATION.md` A4b
  and still true).

---

## 3. Tool rows and responses

### 3.1 What opens itself, decided by the result

| Result | Opens |
|---|---|
| a diff | yes (today) |
| **failed** | **yes — the output is the explanation** |
| small (≤ 6 lines, ≤ 1 match, ≤ 1 file) | **yes — a caret for one line is a tax** |
| everything else | no |

One function, `shouldOpen(tool: ToolRow): boolean`, with a test per case.

### 3.2 Four more views

`file` (for `read`), `page` (for `fetch_url`), `locations` (for `definition` /
`references`), `task` (the sub-agent's answer as Markdown, with its cost). Same
additive pattern as the seven that exist: an unknown `view` still falls back to the
blob, so each ships on its own.

### 3.3 `path:line` opens the editor

The piece `FigyToolViews.tsx:36` defers. Proposed shape: a `requestOpen(path, line)`
callback passed down from each surface — the panel opens the buffer it already owns,
the window raises the editor and asks it to. Every `matches`, `problems`, `locations`
and `files` view then links its numbers. This is the largest single improvement to "a
transcript you can act on", and it is the one item here I would schedule last because
it crosses two surfaces.

---

## 4. The plan

### 4.1 It gets pinned, and it says how fresh it is

The plan leaves the block list and becomes a strip directly under the turn header:

```
Plan  3 of 5 · wiring the stash list                    updated 6 steps ago  ⌄
```

- always visible while a plan exists, one line shut, the full list open;
- `ctrl+t` toggles it, as the design mock says;
- **`updated N steps ago`** is the honest fix for "the plan is stale": the window
  cannot know the model finished a step, but it can always say how long since the
  model last said anything about it. Staleness becomes visible instead of silent.

The inline block stays where the plan was *first* written, so the transcript still
records when planning happened.

### 4.2 A turn that ends with open steps says so — the D1 fix

In `session.rs`, the session tracks the last `todo_write` payload (read-only
observation of a tool it already routes; the tool stays stateless). At
`session.rs:1165`, if the turn is about to finish with items not `done`, it emits:

```rust
TurnEvent::PlanOpen { open: 2, first: "run npm test" }
```

The window draws it on the plan strip:

```
Plan  3 of 5 · Figy stopped with 2 steps open      [ finish them ]  [ looks done ]
```

- **finish them** sends a one-line message (`"carry on with the plan"`) — your choice,
  one round trip, not the window's choice;
- **looks done** marks the rest done locally and tells the model so on the next
  message, in one line.

**And the free half:** when a turn ends with open steps, the *next* user message
carries a one-line suffix — `(plan still open: run npm test, update the docs)` —
appended the way the editor panel already decorates its first message
(`useAgentSurface.ts:560`, the `decorate` parameter). It costs nothing extra, no extra
request, and it is what actually stops the model forgetting.

*Not proposed:* an automatic extra model call to tidy the plan. That is a round trip
you did not ask for, on every turn, and this project's whole cost argument is against
it.

### 4.3 A plan update is never lost to a validation error — the D2 fix

`tools/todo.rs` stops refusing and starts repairing:

| Today | Proposed |
|---|---|
| two `running` → whole call refused | keep the **first** `running`, demote the rest to `pending`, note it in one line of the result |
| > 20 items → whole call refused | keep the first 20, note it |
| empty list → refused | unchanged — an empty plan is a mistake worth saying |

The model still reads the correction and still learns the rule; the difference is that
the plan on screen is now the one the model meant. The existing tests
(`todo.rs:283`, `:319`) invert: they assert the repair and the note instead of the error.

### 4.4 Interrupting pauses the step

On `interrupt`, a `running` item renders `paused` — hollow mark, muted — instead of
pretending work is in flight. UI only, in the reducer.

---

## 5. What I deliberately would not change

- **The row stays a row.** No card per tool call. `TOOL-PRESENTATION.md` §F is right.
- **One renderer for both surfaces.** Everything above lands in the window and the
  editor panel at once; the panel's narrowness is a container query, not a fork.
- **No new vocabulary of glyphs.** The icon set and the class colours are settled and
  good; everything new borrows them.
- **Nothing extra sent to the model.** The only change to what the model reads is
  §4.2's one-line plan suffix and §4.3's repair note, both one line, both on turns that
  already happen.
- **No edit-and-rerun of a past message.** It needs the backend to rewrite history;
  it deserves its own proposal.

---

# Part 3 — Order of work

Each phase ships on its own and leaves the tree working. One feature at a time, and I
check in with you between them.

| Phase | What | Where | Why here |
|---|---|---|---|
| **0** | **The three bugs**: Enter no longer approves (A1/§1.5); a turn with an open plan says so (D1/§4.2); `todo_write` repairs instead of refusing (D2/§4.3) | `FigyCodeModal.tsx`, `AgentPanel.tsx`, `session.rs`, `tools/todo.rs`, reducer | They are bugs, not taste. Small, and one of them is a consent defect |
| **1** | **The consent card**: fixed height, details modal, no transcript resize | `FigyPrompt.tsx`, `FigyDialog.tsx`, `styles.css` | The thing that disturbs you most, and it is self-contained |
| **2** | **The nine consent types** + computed facts + risk flags | `figycode-session.ts`, new `figycode-risk.ts` | Pure functions with tests; no UI risk |
| **3** | **Permissions**: per-project grants, the screen, the row badge | `commands/agent.rs`, `FigySettings.tsx` | Needs phase 2's keys to be worth listing |
| **4** | **The plan strip**: pinned, `ctrl+t`, freshness, paused | reducer, `FigyBlocks.tsx`, both surfaces | Completes the to-do work phase 0 started |
| **5** | **Turn objects**: sticky header, collapse, per-turn cost, the end-of-turn line | reducer, `FigyBlocks.tsx` | The biggest readability win, and it touches the most |
| **6** | **Results**: `shouldOpen`, the four new views, copy on prose | `FigyToolViews.tsx`, `figycode-session.ts` | Additive, one view per commit |
| **7** | **`path:line` opens the editor** | both surfaces + a request channel | Last: it crosses the surface boundary |

**Testing, since this repo treats a task without one as not done.** `npm test` is green
today (`fail 0`); it stays green at every phase.

- reducer tests: Enter-with-text denies and queues; a turn ending with open items marks
  the plan; an interrupted plan pauses; `shouldOpen` per case.
- `figycode-risk.ts`: a test per flag, and one asserting a plain `npm test` raises none.
- `figycode-session.ts`: a test walking all nine consent types — every one has a written
  sentence, and no destructive type offers "stop asking".
- Rust: `todo.rs` repair tests replacing the two refusal tests; a `policy.rs` test that a
  per-project key does not leak across projects.
- `styles.test.ts` already enforces that every `figy-` class used has a rule and that
  `styles.css` has no orphan rules — so each phase cleans up after itself by construction.

I will not run `npm run dev` or a build; verification is `npm test` plus `tsc`, and you
drive the app.

---

# What I need from you before phase 1

1. **Where the consent card lives.** Pinned overlay above the composer (my
   recommendation — nothing moves), or inline at the end of the transcript (scrolls with
   the work, but can scroll out of sight)?
2. **The details modal key.** `⌘D` is free in this window as far as I can tell; say if
   you would rather it were `tab` or a click only.
3. **Scope of grants.** Per project is my recommendation. Per project *and* per surface
   (window separate from the editor panel) is stricter — tell me if you want it.
4. **"finish them" on a stale plan**: a button you press (my recommendation, costs one
   turn when you want it), or automatic? I am against automatic.
5. **Phase 5 (turn objects)** is the biggest change to the transcript's feel. Happy to
   build phases 0–4 first and show you phase 5 as a sketch before writing it.
