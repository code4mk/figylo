# Compaction — tasks

The work in [`COMPACT.md`](./COMPACT.md), as things to tick off. That document
is the argument; this one is the order and the state.

Same rule as the rest of `docs/`: **checked means written and tested.** A task
with no test is not done.

**Where it stands (2026-12-08): all five phases done, nothing committed.**
Compaction itself exists and
works — see `session.rs` (97, 1061, 1501). Everything below is the threshold,
the guards and the surface around it.

Phases 1–3 leave no visible change and are shippable on their own. Phase 4 is
the whole of the UI and is the only phase that touches the two surface files.

## The rule this file exists to enforce

> **No number reaches the modal that the code cannot defend.**

Every figure in the consent modal is an estimate at four characters a token,
and the modal says so in the words `figycode-views.ts` already uses. A benefit
figure that overstates its case is worse than no modal, because somebody
pressed yes on it.

---

## 1 · The threshold is configuration — **the gate** ✅

Nothing here changes what compaction does. It changes who decides when.

- [x] `commands/agent.rs` — `compact: AutoCompact` on `AgentSettings`. `None`
      inside it is **off**, and off is a thing somebody chose. Its own type
      rather than a bare `Option<u8>`, so a file written before the field
      existed reads back as the default while an explicit `null` reads back as
      off — under `#[serde(default)]` those are otherwise the same thing, and
      the upgrade would have quietly stopped compacting for everybody
- [x] `AutoCompact::percent()` holds the stored value to `COMPACT_FLOOR ..=
      COMPACT_CEILING` (50–95). In the accessor rather than in `merge`, so a
      hand-edited settings file is held to it too. `merge` needs no rule for
      it: the field is on screen, so what the window sends is what is meant
- [x] `commands/agent.rs` — `AgentStatus.compact_at_percent`, beside
      `budget_usd`: what stuck, not what was typed
- [x] Test: `a_settings_file_from_before_the_threshold_existed_still_compacts`
- [x] Test: `a_threshold_survives_the_trip_to_disk_and_back`
- [x] Test: `a_threshold_edited_by_hand_is_held_to_the_band_where_compacting_pays`
- [x] `agent/session.rs` — `SessionConfig.auto_compact`; `should_compact`
      reads it; `COMPACT_AT_PERCENT` gone, `DEFAULT_COMPACT_PERCENT` in its
      place
- [x] `Session::set_auto_compact`, called per message in `agent_send` beside
      `set_mode` and `use_model` — a threshold moved in a dialog open over a
      live conversation applies to that conversation
- [x] `agent/delegate.rs` — off for a sub-agent: `max_steps` already bounds
      it, and a second unasked-for model call inside a task nobody is watching
      is the wrong kind of help
- [x] Test: `a_threshold_switched_off_never_compacts`
- [x] Test: `a_threshold_moved_down_compacts_sooner`
- [x] Test: `a_model_with_no_window_configured_cannot_compact_at_any_threshold`
      — gap 1, pinned
- [x] **`agent/session.rs` — `fill()` is `max(measured, estimated)`, and
      `context_percent` reads it.** `estimated()` sums `breakdown`'s own
      parts, so the figure that decides and the figure `/context` draws are
      the same number by construction
- [x] Test: `how_full_the_window_is_counts_what_is_there_now_not_what_was_measured`
- [x] Test: `the_measurement_still_wins_when_it_is_the_larger_of_the_two`

**One visible consequence, intended.** The window-fullness percentage now
includes the tool schemas and whatever landed in the history after the last
measurement, so a short conversation reads a point or two higher than it did.
Two existing tests pinned the old figure, and both were asserting a percentage
derived from a fake provider's invented usage. They now assert what they were
about: that the window moves with the model, and that the status line and
`should_compact` cannot be reading two different numbers.

## 2 · The algorithm earns "production grade" ✅

- [x] `agent/session.rs` — `CompactionPlan { split, summarised, kept, before,
      after, reclaim, worth_it_above, blocked }`, drawn without a model call.
      The modal and the turn loop both read it, so they cannot disagree about
      what is about to happen
- [x] Test: `the_plan_splits_where_the_split_does`
- [x] Test: `the_first_request_is_not_counted_as_reclaimed` — it is kept
      verbatim in front of the summary, so counting it would overstate the
      benefit of every compaction by the length of the thing that was asked
- [x] **One guard, not two: `RECLAIM_SHARE`.** The reclaim must beat
      `before / 5`, floored at `MIN_RECLAIM`. Proportional rather than fixed,
      because both sides of the trade move — the request that writes the
      summary carries the part being summarised, so a conversation twice the
      size costs twice as much to compact, and a bar in fixed tokens waves
      through exactly the trade this exists to refuse: a 180k-token request to
      get 20k back.

      *This replaces the planned pair.* The remembered floor was there to
      catch a tail that grows slowly past a fixed bar — but a bar that moves
      with `before` is never cleared by that growth, because `before` grows
      with it. One rule, no extra state, and the case the floor existed for is
      pinned below
- [x] Test: `a_conversation_whose_weight_is_in_the_kept_turns_is_left_alone` —
      and asserts the provider was never asked, which is the whole point
- [x] Test: `a_second_compaction_does_not_pay_for_a_summary_of_a_summary`
- [x] **The plan is drawn before the spinner, not after it.** A conversation
      that cannot usefully be compacted is over the threshold at every later
      task boundary, so announcing first and finding out second would have put
      "Summarising the conversation so far…" on screen every turn for the rest
      of the session, each time followed by nothing
- [x] `agent/session.rs` — `clip_for_summary`: tool results head-and-tail **in
      the request only**, reusing `bash::head_and_tail` and
      `output::truncation_note`, with the note between the halves where the
      cut is. A person's own words are left whole — they are a small share of
      any conversation near its window, and clipping the sentence that said
      what the task was, in the request whose job is to remember what the task
      was, trades the wrong thing for the space
- [x] Test: `the_request_that_summarises_is_smaller_than_what_it_summarises`
- [x] `agent/session.rs` — `SUMMARISE`: headings, not a sentence. Asked,
      Learned, Changed, Decided, Outstanding; paths and symbols kept exactly
- [x] `agent/session.rs` — the optional focus line, appended
- [x] Test: `an_empty_focus_leaves_the_prompt_the_bytes_it_already_was`
- [x] **`agent/session.rs` — `context_used` is re-estimated from the rebuilt
      history instead of zeroed.** Zero is as wrong as the stale figure and is
      the one that gets believed
- [x] Test: `what_the_window_is_told_afterwards_is_the_conversation_that_exists`
- [x] **`carry_plan`** — an open `todo_write` list is carried across the
      summary as state, as a fresh call-and-result pair rather than the
      original messages, so an orphaned sibling call cannot come with it.
      `plan_open` reads the list out of the history, so summarising the turn
      that wrote it lost it silently: the model simply stopped being reminded
      of steps it never did. The summary is asked what is outstanding and
      usually says, but a checklist that is *usually* carried is not a
      checklist
- [x] Test: `an_open_to_do_list_survives_being_summarised_away`
- [x] `TurnEvent::Compacted` gains `reclaimed`, for the notice in phase 4

**The test fixture had to grow up.** `conversation()` built tool results nine
characters long, which the new guard correctly refuses — the compaction tests
would have been asserting the refusal while claiming to test the mechanics.
Its results are now the size a `read` actually returns.

## 3 · The commands ✅

- [x] `commands/agent.rs` — `agent_compact_preview(surface)` → the plan, the
      summary-call cost, the prefix-rewrite cost, the per-turn saving and
      break-even in turns. **No model call**, so the modal opens instantly
- [x] `preview(plan, model)` is pure and apart from the command: this is the
      arithmetic a person is asked to agree to, and a rule that can only be
      exercised through a `tauri::command` is a rule with no tests
- [x] Test: `a_cached_token_is_not_also_charged_as_a_fresh_one` — every figure
      goes through `Price::cost` rather than being multiplied out by hand,
      which is the 10× mistake `ledger.rs` documents
- [x] Test: `the_preview_says_how_many_turns_it_takes_to_pay_for_itself`
- [x] Test: `a_compaction_that_is_a_bad_trade_says_so_rather_than_hiding_it`
- [x] Test: `a_model_with_no_prices_reads_as_unknown_rather_than_free` — a row
      of zeroes under a dollar sign is a different claim from "nobody has said
      what this model costs"
- [x] Test: `a_blocked_plan_is_still_previewed_so_the_window_can_explain_it`
- [x] `commands/agent.rs` — `agent_compact(surface, focus)`. Refuses while a
      turn is running; takes the session out of the map for the call and puts
      it back; emits `Compacting` / `Compacted`; **saves the snapshot before
      reporting**, because a compaction that succeeded and was not written
      down is undone by the next resume, silently
- [x] `not_while_running` — the guard and its sentence, shared by
      `agent_send`, `agent_compact` and the preview rather than written three
      times
- [x] Test: `nothing_runs_beside_a_turn_on_the_same_conversation`
- [x] `ready_model`, `endpoint`, `price_of` — extracted from `agent_send`
      rather than copied into the new command. The three "nothing happened"
      sentences in `ready_model` are what somebody reads when a compaction
      does not start, and two copies of them drift into two accounts of one
      misconfiguration
- [x] `lib.rs` — both registered

**Two things this phase did not do, stated rather than quietly skipped.**

*No test that a manual compaction's snapshot resumes into the compacted
history.* It needs an `AppHandle`, a `Window` and a `Workspace`, none of which
exist in a unit test; the save path is the same one `agent_send` uses after
every turn. Worth an integration test if this file ever gets one.

*Escape does not interrupt a compaction.* It never has — `Session::compact`
makes its own cancel channel and nothing fires it — and threading the turn's
receiver through means forwarding it into an inner channel the way the step
loop does. One request, usually seconds. Left as it was rather than changed
quietly while the surrounding code was being touched.

**The break-even figure is larger than it feels like it should be**, and it is
worth knowing before the modal is drawn: reclaiming 140,000 tokens of a
180,000-token conversation pays for itself in *sixteen* turns, not two. The
summary request carries the whole conversation once at the fresh rate, and the
saving is counted at the cached rate — the conservative floor, since tokens
that would have been re-sent are usually cache reads, and a cold cache makes
the real payback several times faster. Pinned by a test at exactly 16, because
it is the number that decides, and because it is the argument for the modal
leading with the window rather than with the money: **a conversation is
compacted to keep working, not to economise.**

## 4 · The surface — both of them ✅

- [x] `services/figycode-agent.ts` — `agentCompactPreview`, `agentCompact`,
      and the types behind them. `AgentSettings.compact` is documented
      **always send it**: the stored settings are read with a default of 85,
      so an absent field is read as the default and would switch somebody's
      choice of off back on
- [x] `services/figycode-blocks.ts` — `/compact` in `COMMANDS`
- [x] `services/figycode-views.ts` — `/compact` in `COMMAND_SCREEN`, and
      `compactView()` beside `contextView()`. Every label, order, figure and
      footnote comes from there
- [x] Test: the existing `COMMANDS` ↔ `screenFor` agreement test now covers
      `/compact` without being touched, which is what it was written for
- [x] Test: `the modal leads with the window rather than with the money`
- [x] Test: `a plan that will not run says why, in a sentence, and offers
      nothing to press` — and that the two refusals are not the same advice
- [x] Test: `an unpriced model reads as unknown rather than as free`
- [x] Test: `the payback is said in messages, where there is one`
- [x] Test: `a window nobody configured leaves out the share rather than
      inventing one`
- [x] `components/FigyCode/FigyCompact.tsx` — the consent modal. Built from
      classes that already have rules in `styles.css`, so the stylesheet guard
      passes without a line of new CSS
- [x] `FigyCodeModal.tsx` — a `Dialog` case, so Escape treats it as the dialog
      it is
- [x] `Editor/AgentPanel.tsx` — **the same component**, inside
      `FloatingDialogs`, not a narrow copy of it
- [x] `useAgentSurface.ts` — `compaction`, `loadCompaction`, `compact`, so
      both surfaces get the behaviour rather than each wiring its own
- [x] `services/figycode-session.ts` — the `compacted` notice carries what was
      freed, not only how many messages are left
- [x] Test: `a compaction that freed almost nothing says so rather than
      rounding it up`
- [x] `FigySettings.tsx` — the threshold in the Limits section beside the
      spending cap: a short list inside the band the backend clamps to, with
      *never* as an explicit choice
- [x] `FigySettings.tsx` — an `INDEX` entry, so searching "compact",
      "summarise" or "full" finds it
- [x] **The misconfigured case, said out loud.** `compactionNote` puts the
      threshold in tokens for the model actually chosen — and where that model
      has no context window, it says compaction can never happen and points at
      the field that fixes it. Nothing else in the app could say this: a
      percentage on screen with no window behind it is a setting that claims
      to be on while being off

**One thing the plan missed, found while wiring it.** The backend refuses a
preview while a turn is running — but `show()` opened the dialog regardless,
and the dialog's empty state reads *"Nothing has been asked in this folder
yet."* That is the window inventing a reason it was not given, and the true
one was already in the transcript. `loadCompaction` now answers "is there a
screen to open" rather than "is there a plan": a conversation with nothing in
it still gets the empty dialog, a refusal gets the notice and no dialog.

## 5 · Verify ✅

- [x] `cargo test` — 1108 passed, 0 failed, no warnings
- [x] `npm test` — 12 suites, 0 failed, including the stylesheet guard
- [x] `tsc --noEmit` — clean

Not `npm run dev` and not a build — the app is run by hand.

---

## What is deliberately not here

- **Changing where compaction fires.** Task boundary only. A rewrite under a
  model holding a half-finished tool call is a bug no setting should be able
  to ask for.
- **Changing the split rules.** First request kept, last turns kept, never
  between a call and its result. All three are load-bearing against provider
  rejections and already have tests.
- **A second threshold** — a warning level below the compaction level. It is a
  reasonable feature and it is two numbers to explain where one will do. If
  the notice at 85% turns out to arrive too late to act on, it is one field
  away.
