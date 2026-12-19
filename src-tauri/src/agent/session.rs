//! The turn loop.
//!
//! Ask the model. If it asked for tools, run them and ask again. Stop when
//! it stops asking. Everything else in this file is about the three ways
//! that goes wrong: the prefix changing underneath the cache, a tool running
//! that should have been asked about, and a loop that will not end.
//!
//! ## The prefix is frozen, and that is a decision with teeth
//!
//! Order on the wire is `tools → system → messages`, and caching is a prefix
//! match: any byte that changes invalidates everything after it. So the
//! system prompt is built **once**, at session start, and may not contain a
//! timestamp, a branch name, a `cwd` or anything else that moves. Those
//! facts go in the first user message, after the breakpoint, where changing
//! them costs one message instead of the whole session.
//!
//! This is easy to get wrong in a desktop app, where the workspace, the
//! branch and the open file are all right there and tempting. [`Session`]
//! stores the system prompt as a `String` built in `new` and has no method
//! that touches it afterwards.
//!
//! ## History is append-only
//!
//! Nothing rewrites an earlier message. Not to tidy a tool result, not to
//! renumber an id, not to compact — compaction, when it arrives, replaces a
//! *prefix* once and deliberately, and pays for the rewrite knowingly.
//!
//! ## Where tool picking plugs in
//!
//! [`Picker`] is the seam. The default hands the model every tool and lets
//! it choose, which is what an OpenAI-compatible endpoint does natively,
//! and it is what ships. A router that chose on the model's behalf would
//! implement the same trait.
//!
//! **The warning that belongs with that, and the reason there is no
//! router:** a picker that narrows the tool list per turn changes the
//! first bytes of the request, which is the worst possible place to
//! change bytes. Either it narrows once per session, or
//! the cache saving it is competing with is larger than the routing saving
//! it is buying. Measure it with the ledger before believing otherwise.

use std::collections::{BTreeSet, HashMap};
use std::mem::take;
use std::sync::Arc;
use std::pin::Pin;
use std::time::Instant;

use serde::Serialize;
use serde_json::Value;
use tokio::sync::{mpsc::UnboundedSender, oneshot};

use futures_util::future::join_all;

use crate::agent::cache::CacheVerdict;
use crate::agent::files;
use crate::agent::ledger::{Kind, Ledger, Price, Surface, TurnRecord};
use crate::agent::message::{Image, Message, Role, ToolCall, Usage};
use crate::agent::store::Snapshot;
use crate::agent::permissions::Verdict;
use crate::agent::policy::{approval_key, decide, Decision, Mode, ModeCell};
use crate::agent::provider::{Breakpoint, Provider, StreamEvent, TurnRequest, CANCELLED};
use crate::agent::tools::{self, output::approx_tokens, ToolContext};

/* ─── Compaction ─────────────────────────────────────────────────────────── */

/// How full the window gets before the conversation is summarised, when
/// nothing has been configured.
///
/// Late, and once. `CODE-AGENT.md` is blunt about why: **pruning and
/// compaction both destroy the cache.** Everything after the edited
/// point has to be written again at 1.25×, so the arithmetic is often
/// negative — dropping 20K tokens to save 2K a turn while forfeiting a
/// cache that was saving 25K. Letting it grow with cache behind it and
/// then compacting hard, once, beats trimming continuously.
///
/// A default rather than the rule: `SessionConfig::auto_compact` is what
/// decides, and a person can move it or switch it off.
pub const DEFAULT_COMPACT_PERCENT: u8 = 85;

/// The band a configured threshold is held to.
///
/// Below the floor, a conversation spends its life being summarised:
/// each compaction rewrites the prefix, and one every few turns costs
/// more than the window it is freeing. Above the ceiling there is not
/// enough room left to summarise *in* — the request that does it
/// carries most of the conversation.
///
/// Applied to the stored value rather than only to the form, because
/// the settings file can be edited by hand and a 5% threshold there
/// would be a bill nobody typed.
pub const COMPACT_FLOOR: u8 = 50;
pub const COMPACT_CEILING: u8 = 95;

/// The most breakpoints one request may carry.
///
/// Four is what every endpoint that takes them allows, and it is enough:
/// two that never move, one that moves at a compaction, and one that
/// moves when a message is sent.
const MAX_PINS: usize = 4;

/// User turns kept verbatim at the end. Everything before them, except
/// the first request, becomes a summary.
const KEEP_RECENT_TURNS: usize = 2;

/// Steps kept verbatim when there are not enough turns to split between.
///
/// One request and seventy steps of tool work is this agent's ordinary
/// shape, and counted in turns such a conversation has no middle at all
/// — the first request *is* the last request. It had none that could be
/// compacted, however large it grew, and the modal said "nothing to
/// summarise yet" over eleven thousand tokens of tool results.
///
/// Four rather than two, because a step is a much smaller thing than an
/// exchange: the model is mid-task here, and what it did four calls ago
/// is often why it is doing this one.
const KEEP_RECENT_STEPS: usize = 4;

/// Roughly what a summary comes back as.
///
/// A figure that has to be assumed, because the plan is drawn before
/// the model has written anything and the window shows the plan. The
/// prompt asks for notes rather than a retelling, and the ones it
/// produces land near this; the screen calls everything around it an
/// estimate for the same reason.
pub const SUMMARY_TOKENS: usize = 1_200;

/// The least a compaction may reclaim to be worth making, as a fraction
/// of what the conversation weighs.
///
/// **Proportional, because both sides of the trade move.** The request
/// that writes the summary carries the part being summarised, so a
/// conversation twice the size costs twice as much to compact — a
/// fixed bar in tokens would wave through the exact trade this exists
/// to refuse: spending a 180,000-token request to get 20,000 back.
///
/// This is also what stops compaction running every turn for the rest
/// of a session. A conversation whose weight sits in the two turns
/// kept verbatim is over the threshold *after* compacting, so the next
/// task boundary asks again; what is left in the middle by then is one
/// summary line, the reclaim is a rounding error, and without a bar
/// proportional to the cost it would pay for a model call every turn
/// to move it.
const RECLAIM_SHARE: usize = 5;

/// And a floor under that, so a small conversation is left alone.
const MIN_RECLAIM: usize = 4_000;

/// Lines of a tool result the summarising request carries.
///
/// The request is made at the one moment the conversation is nearly as
/// large as the window, so the margin it needs cannot be left unstated.
/// Head and tail, because that is the shape of a useful cut: a build
/// log says what it was doing at the top and what went wrong at the
/// bottom, and the summary needs "the build failed on a type error in
/// `session.rs`" rather than two thousand lines of it.
///
/// **In the request only.** The history is append-only and is not
/// touched by this; what the model is asked to summarise is a smaller
/// copy of what stays on disk until the moment it is replaced.
const SUMMARY_RESULT_HEAD: usize = 20;
const SUMMARY_RESULT_TAIL: usize = 20;

/// What the model is asked for, and the one request in the app that is
/// not the user's task.
///
/// Headings, rather than the single sentence this used to be. A summary
/// is read back by a model that has lost everything else, and the
/// difference between prose and notes under headings is the difference
/// between an agent that knows it already rejected an approach and one
/// that proposes it again on the next turn.
const SUMMARISE: &str = "Summarise everything above for your own use, as notes to pick \
    the work back up from. Use these headings, and leave out any that have nothing \
    under them:\n\
    \n\
    - Asked — what the person wants, in their words where the words matter.\n\
    - Learned — what you found out about this codebase: paths, symbols, how the \
    pieces fit. Keep every file path and symbol name exactly as it is.\n\
    - Changed — what you have already edited, created or run, and what came of it.\n\
    - Decided — choices made and why, including what was rejected, so it is not \
    reopened.\n\
    - Outstanding — what is left, and what you were about to do next.\n\
    \n\
    Leave out anything you would not need in order to carry on. Do not pad a heading \
    to fill it, and do not describe the conversation — write what you know.";

/// What marks the summary inside the history.
///
/// The window looks for this when a compacted conversation is resumed:
/// the summary is an assistant message like any other on the way back
/// in, and without the marker it is drawn as something the agent said
/// rather than as the thing standing in for what is gone.
///
/// Copied into `figycode-session.ts`, which cannot import it. Changing
/// it here alone makes a resumed conversation show the marker as prose
/// — pinned by `the_summary_is_marked_where_the_window_can_find_it`.
pub const SUMMARY_MARKER: &str = "[Earlier turns, summarised]";

/// Why a conversation cannot usefully be summarised right now.
///
/// Reported rather than returned as a plain `false`, because the two
/// reasons want different words on screen and one of them is advice:
/// a conversation whose weight is all in the most recent work is not
/// going to be helped by compacting, and saying so is more use than a
/// button that quietly does nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Blocked {
    /// The first request plus the kept tail is the whole of it.
    TooShort,
    /// What would be reclaimed is not worth what reclaiming it costs.
    NotWorthIt,
}

/// What compacting would do, worked out without asking the model.
///
/// Every figure is `approx_tokens` — characters over four — which is
/// what the context screen shows and labels the same way. It is drawn
/// before anything is sent so that the window can show the trade and
/// the turn loop can decline it, from one piece of arithmetic that
/// cannot disagree with itself.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactionPlan {
    /// Where the kept tail starts.
    pub split: usize,
    /// Messages the summary would stand for.
    pub summarised: usize,
    /// Messages left untouched: the first request, plus the tail.
    pub kept: usize,
    /// What the next request carries now.
    pub before: usize,
    /// What it would carry afterwards.
    pub after: usize,
    /// The difference, which is the whole benefit.
    pub reclaim: usize,
    /// What `reclaim` has to beat for this to be worth doing.
    pub worth_it_above: usize,
    /// The part of `before` compacting cannot reach: tool definitions
    /// and the system prompt, rebuilt in full in front of every
    /// request.
    ///
    /// Here so the modal can tell two refusals apart. "Almost all of
    /// the weight is in the most recent work" is the right thing to
    /// say about a conversation whose last two turns are enormous, and
    /// the wrong thing to say about a two-thousand-token conversation
    /// sitting behind six thousand tokens of tool schemas — which is
    /// the one somebody is more likely to be staring at, because the
    /// window says it is full.
    pub fixed: usize,
    /// Set when this should not run, and why.
    pub blocked: Option<Blocked>,
}

impl CompactionPlan {
    /// Whether there is anything to do.
    pub fn runnable(&self) -> bool {
        self.blocked.is_none()
    }
}

/// What a compaction did.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Compacted {
    /// Messages the summary now stands for.
    pub summarised: u32,
    /// Messages in the conversation afterwards.
    pub messages: u32,
    /// Tokens the window got back, estimated.
    pub reclaimed: u32,
    /// What the model wrote, as it went into the history.
    ///
    /// Carried out to the window rather than left in the transcript
    /// the model can see and the person cannot. Compaction is the one
    /// thing here that throws something away, and what replaced it is
    /// the only evidence of whether anything was lost — "18 messages
    /// were summarised" is not something anybody can check, and this
    /// is.
    pub summary: String,
}

/// What one message weighs, estimated.
///
/// `breakdown` splits this same arithmetic into parts because it
/// answers a different question — *where* the window is going, for a
/// screen — and this one answers what a slice of history weighs, for a
/// decision. Both are characters over four, and a picture is the flat
/// figure `IMAGE_TOKENS` explains.
fn weigh(message: &Message) -> usize {
    approx_tokens(&message.content)
        + message
            .tool_calls
            .iter()
            .map(|call| approx_tokens(&call.arguments) + approx_tokens(&call.name))
            .sum::<usize>()
        + message.images.len() * IMAGE_TOKENS
}

fn weight_of(messages: &[Message]) -> usize {
    messages.iter().map(weigh).sum()
}

/// A copy of a message as the summarising request carries it.
///
/// Tool results only. A person's own words are left whole: they are a
/// small share of any conversation that is near its window — the
/// heaviest list on the context screen is tool results, every time —
/// and clipping the sentence that said what the task was, in the one
/// request whose job is to remember what the task was, trades the
/// wrong thing for the space.
fn clip_for_summary(message: &Message) -> Message {
    if message.role != Role::Tool {
        return message.clone();
    }
    let lines: Vec<String> = message.content.lines().map(str::to_string).collect();
    let (mut kept, dropped) =
        tools::bash::head_and_tail(&lines, SUMMARY_RESULT_HEAD, SUMMARY_RESULT_TAIL);
    if dropped == 0 {
        return message.clone();
    }
    // Between the two halves, where the cut is, rather than at the end
    // where it would read as part of the tail.
    kept.insert(
        SUMMARY_RESULT_HEAD,
        tools::output::truncation_note(dropped, "line", "summarise what it showed"),
    );
    let mut clipped = message.clone();
    clipped.content = kept.join("\n");
    clipped
}

/// What a tool call gets as its result when the turn was stopped.
///
/// A result rather than nothing: the assistant message above carries
/// the call, and a call with no result is a conversation every provider
/// rejects outright.
const INTERRUPTED: &str = "Interrupted by the user.";

/// Where the kept tail of a conversation begins, or `None` when there
/// is not enough history to be worth summarising.
///
/// Three rules, and each one is a thing that goes wrong without it:
///
/// - **The split never lands on a tool result.** Cutting between an
///   assistant's tool calls and their results leaves an orphaned call,
///   which every provider rejects outright.
/// - **The first request is never summarised** — it is what the whole
///   conversation is for, and a summary of it is a worse version of a
///   sentence that was already short.
/// - **The most recent work stays verbatim.** It is what the model is
///   working on; a summary of the thing in progress is how an agent
///   loses its place.
///
/// Turns first, steps when there are not enough of them. A whole
/// exchange is the better thing to cut on — it is a unit of work with
/// an outcome, and a summary of it has a shape. But a session where
/// somebody asked once and the agent ran seventy steps has exactly one
/// turn, no middle by that measure, and all of its weight in the
/// results of those steps. Splitting it on `KEEP_RECENT_STEPS` is the
/// same three-part rebuild with a smaller unit.
pub fn compaction_split(history: &[Message], keep_turns: usize) -> Option<usize> {
    let user_turns: Vec<usize> = history
        .iter()
        .enumerate()
        .filter(|(_, m)| m.role == Role::User)
        .map(|(i, _)| i)
        .collect();

    // The first, plus the kept tail, plus at least one in between worth
    // summarising.
    if user_turns.len() >= keep_turns + 2 {
        let split = user_turns[user_turns.len() - keep_turns];
        // Never before the first request, and never the whole history.
        if split > user_turns[0] {
            return Some(split);
        }
    }

    step_split(history, KEEP_RECENT_STEPS)
}

/// Where the kept tail begins when the conversation is one long turn.
///
/// A cut point is any message that is not a tool result: a result
/// severed from the call above it is the orphan the turn rule exists to
/// avoid, and *every* other message is a safe place to cut, because a
/// message following an assistant that made calls can only be one.
fn step_split(history: &[Message], keep_steps: usize) -> Option<usize> {
    let cuts: Vec<usize> = (1..history.len())
        .filter(|&i| history[i].role != Role::Tool)
        .collect();

    // The kept tail, plus at least one step in front of it to summarise.
    if cuts.len() < keep_steps + 1 {
        return None;
    }
    Some(cuts[cuts.len() - keep_steps])
}

/*
  `MAX_STEPS` was here: forty model round trips per user message,
  described as a bill rail rather than a safety one.

  A real task outgrew it more often than a runaway hit it, and what
  the ceiling did on the way past was stop mid-work and say "say what
  to do next" — handing back a half-finished job and charging for the
  forty steps anyway. A limit that fires on the legitimate case more
  often than the pathological one is not protecting anybody.

  What is left in its place is better suited to each job. `budget_usd`
  is checked before every request, which is the actual bill rail and
  stops the spending rather than counting it. `esc` interrupts, and
  does so at once. And `delegate.rs` still passes `max_steps: Some(12)`
  for a sub-agent, where a cap is right: nobody is watching that loop,
  so nobody can stop it.
*/

/// The one argument worth putting on a row beside the verb.
///
/// The window works this out too, from the same arguments, and
/// having it here as well is deliberate rather than an oversight:
/// this is what the row shows *before* anything has happened, and
/// the window's copy is what it shows afterwards from the tool's own
/// `detail`. They agree because they are reading the same fields.
///
/// `command` sits beside `cmd` because `bash.rs` accepts both — see
/// its `arg_str_any(args, &["cmd", "command"], …)`. A model that
/// spells it the long way runs fine and produced a row reading
/// `Bash` with nothing next to it, which is the one case where the
/// row has to carry the subject: while a card is asking about it,
/// there is no result yet for the window's own copy to read.
/// As much of a message as is worth sending to have it named.
///
/// Counted in `char`s, which is both what keeps the cost honest for a
/// prompt written in Bengali and what stops the slice landing in the
/// middle of one. The opening is what carries the subject — a question
/// says what it is about in its first sentence, and the forty lines of
/// pasted log underneath it do not.
fn clip_for_name(message: &str, chars: usize) -> String {
    let trimmed = message.trim();
    if trimmed.chars().count() <= chars {
        return trimmed.to_string();
    }
    trimmed.chars().take(chars).collect::<String>().trim_end().to_string()
}

/// A model's answer, made safe to put in a list.
///
/// Models asked for a bare title hand one back wrapped in quotes,
/// prefixed with `Title:`, or as a paragraph beginning "Sure — how
/// about…". The first is cosmetic, the second is cosmetic, and the
/// third is the one that matters: a sentence where a name was asked
/// for is not a name, and it is better to keep the first thing the
/// person typed than to put the model's chatter in the list.
///
/// So: first line only, stripped of the wrappers, and rejected if what
/// is left is empty or too long to be a title at all.
fn tidy_name(answer: &str) -> Option<String> {
    let line = answer.lines().map(str::trim).find(|line| !line.is_empty())?;
    let line = line
        .trim_start_matches("Title:")
        .trim_start_matches("title:")
        .trim()
        .trim_matches(|c| c == '"' || c == '\'' || c == '`' || c == '*')
        .trim_end_matches('.')
        .trim();
    /*
      Two bars, and the second one was bought by a test.

      Eight words is a little over the six that were asked for: slack
      for a model that padded the answer, tight enough that a sentence
      does not become the name of the conversation. It started at
      twelve, and twelve let `Sure! Here are some names you might
      consider for this conversation:` through at eleven.

      So also: a name does not end in a colon. That is the shape of a
      lead-in to a list — the commonest way this answer goes wrong —
      and no title anybody would type ends that way.
    */
    if line.is_empty() || line.ends_with(':') || line.split_whitespace().count() > 8 {
        return None;
    }
    Some(line.to_string())
}

/// The two ways a model spells the argument to `bash`.
///
/// `bash.rs` accepts both — `arg_str_any(args, &["cmd", "command"], …)` —
/// and every reader of that argument has to accept both or it is asking
/// a different question from the one the tool answers.
///
/// A constant rather than two string literals per site, because the
/// literals have now been wrong in three separate places: the row's
/// subject said `Bash` with nothing beside it, the permission card
/// showed no command, and the approval key fell back to the bare tool
/// name — so "don't ask again" was never offered and the same command
/// was asked about on every call.
pub const COMMAND_KEYS: [&str; 2] = ["cmd", "command"];

/// The command a call is about, whichever way it was spelled.
fn command_of(arguments: &Value) -> Option<&str> {
    COMMAND_KEYS
        .iter()
        .find_map(|key| arguments.get(key).and_then(Value::as_str))
        .filter(|command| !command.trim().is_empty())
}

fn subject_of(arguments: &Value) -> String {
    for key in [
        "cmd", "command", "path", "pattern", "url", "query", "prompt", "from", "id",
    ] {
        if let Some(found) = arguments.get(key).and_then(Value::as_str) {
            let flat = found.split_whitespace().collect::<Vec<_>>().join(" ");
            if !flat.is_empty() {
                return flat;
            }
        }
    }
    String::new()
}

/// Where a call would put something, when that is a second path.
///
/// Only `move` has one, and without this the floor sees only what is being
/// moved: `move(from: notes.txt, to: .env)` would create the file the floor
/// spends the rest of its existence refusing to read.
fn destination_of(arguments: &Value) -> String {
    arguments
        .get("to")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// What a named tool does to the world, if the registry has it.
///
/// A lookup rather than a table kept beside this one: `ToolSpec` is
/// where a tool's class is declared, and a second copy of that
/// mapping is a second thing to forget.
/// The model's calls, split into the groups that may happen at once.
///
/// **Only reads batch, and only consecutive ones.** Two reads in a row
/// have no order between them — neither can see what the other did — so
/// running them together costs nothing and saves the whole of the
/// second one's wall time. Everything else is a batch of one, in the
/// order the model asked:
///
/// - A `write` between two reads still happens between them, because
///   the run ends at the write and a new one starts after it. Merging
///   across it would let a read see a file before or after an edit
///   depending on which thread got there first.
/// - `exec` and `net` are serial for the same reason and one more: they
///   ask. Two approval cards in flight at once is a question nobody can
///   answer, and a batch of one is what keeps that impossible.
/// - A name no tool has is not a read. It is an error, answered in
///   order with everything else.
///
/// Returns slices of the original list, so nothing is cloned and the
/// order of the whole is the order it arrived in.
fn batches(calls: &[ToolCall]) -> Vec<&[ToolCall]> {
    let reads = |call: &ToolCall| class_of(&call.name) == Some(tools::Class::Read);

    let mut out = Vec::new();
    let mut start = 0;
    while start < calls.len() {
        if !reads(&calls[start]) {
            out.push(&calls[start..start + 1]);
            start += 1;
            continue;
        }
        let mut end = start;
        while end < calls.len() && reads(&calls[end]) {
            end += 1;
        }
        out.push(&calls[start..end]);
        start = end;
    }
    out
}

fn class_of(name: &str) -> Option<tools::Class> {
    tools::specs()
        .into_iter()
        .find(|spec| spec.name == name)
        .map(|spec| spec.class)
}

/// What one tool call left behind.
///
/// Three things rather than two, because the headline has to reach the
/// history as well as the window: a resumed conversation is rebuilt
/// from stored messages, and without it the transcript falls back to
/// guessing that line 1 is the summary — the guess that opened a
/// ten-commit `git_log` to nine.
///
/// `headline` is `None` for everything that is not a tool's own answer:
/// a refusal, an interruption, a tool that failed, a name that does not
/// exist. Those are one line already, and the row has its own way of
/// drawing each of them.
struct Ran {
    /// What goes into the history, which is what the model re-reads.
    text: String,
    headline: Option<String>,
    /// Dollars the tool itself spent, if it spends any.
    charged: f64,
    /// What this call did to the project's files, for the map of what
    /// the conversation is already holding.
    ///
    /// Carried back rather than applied in place because `run` has only
    /// `&self` — a batch of reads runs concurrently, and the map is
    /// written in the loop that collects them, one at a time and in the
    /// order the model asked.
    touched: Option<Touched>,
}

/// What a finished call means for [`files::Files`].
enum Touched {
    /// These lines of this file are now in the conversation.
    Read {
        path: String,
        from: usize,
        to: usize,
        /// How long the file was, so a later request running past the
        /// end of it is still recognised as held.
        total: usize,
        stamp: files::Stamp,
    },
    /// This file was changed, so whatever was held of it is stale.
    Wrote { path: String },
}

impl Ran {
    /// A result that is one sentence and cost nothing: an error, a
    /// refusal, an interruption.
    fn said(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            headline: None,
            charged: 0.0,
            touched: None,
        }
    }
}

/// Forwards a running tool's output to the window, as the call it
/// belongs to.
///
/// The channel is unbounded and the send is fire-and-forget: a window
/// that has gone away is not a reason to stop a build, and a dropped
/// receiver fails the send rather than blocking the shell's wait loop.
struct Reporter {
    id: String,
    events: UnboundedSender<TurnEvent>,
}

impl tools::Progress for Reporter {
    fn line(&self, text: &str) {
        let _ = self.events.send(TurnEvent::ToolProgress {
            id: self.id.clone(),
            line: text.to_string(),
        });
    }

    fn spent(&self, steps: u32, output: u32, cost_usd: f64) {
        let _ = self.events.send(TurnEvent::Delegated {
            id: self.id.clone(),
            steps,
            output,
            cost_usd,
        });
    }
}

/// What a picker answers with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Pick {
    /// Tool names. The session turns these into the schema, which is
    /// what lets it tell "the same set" from "a different set" — the
    /// distinction the whole cache depends on.
    pub names: Vec<String>,
    /// What the picking itself cost, if it cost anything. Goes into
    /// the turn's row the same way Exa's does: a router nobody can see
    /// the price of is exactly what the ledger exists to prevent.
    pub cost_usd: f64,
    /// One line about what just happened, for `/context` to show.
    ///
    /// `None` from a picker that is a constant — there is nothing to
    /// say about a set that was never in question. A router sets it
    /// whether it worked or not, because "it narrowed to seven" and
    /// "it could not be reached, so everything" are the two answers
    /// somebody is looking for and they are indistinguishable from
    /// the transcript.
    pub note: Option<String>,
}

impl Pick {
    pub fn free(names: Vec<String>) -> Self {
        Self {
            names,
            cost_usd: 0.0,
            note: None,
        }
    }
}

/// Decides which tools the model is offered.
///
/// **Async, and boxed.** Both halves of that were learned the hard way.
///
/// Async because the only implementation that is not a constant is an
/// HTTP call, and this is called from inside the turn — which is async
/// code on a runtime worker. A synchronous version that reached for
/// `Handle::block_on` panicked with "cannot start a runtime from
/// within a runtime", took the whole turn's task with it, and left a
/// window waiting for an event that was never coming. Tools get away
/// with blocking clients because they are dispatched through
/// `spawn_blocking`; the picker is not.
///
/// Boxed because the choice between implementations is a *setting*, so
/// the caller holds `&dyn Picker`, and `async fn` in a trait is not
/// object safe. One allocation per message, against a round trip.
pub trait Picker: Send + Sync {
    /// See the warning in the module docs about narrowing this per
    /// turn, and [`Session::offer`] for what the session does with an
    /// answer that changes.
    fn tools_for<'a>(&'a self, prompt: &'a str) -> BoxFuture<'a, Pick>;
}

/// What a `Picker` answers with, before it has answered.
pub type BoxFuture<'a, T> = Pin<Box<dyn std::future::Future<Output = T> + Send + 'a>>;

/// Every tool this surface has, every turn. The cache-stable default.
///
/// Both surfaces are offered the whole registry. It goes through
/// `specs_for` rather than `specs` because that is where a surface's set
/// is decided, and the panel was narrowed there once —
/// `tools::PANEL_TOOLS_WAS` holds that argument and why it was dropped.
pub struct OfferEverything(pub Surface);

impl Picker for OfferEverything {
    fn tools_for<'a>(&'a self, _prompt: &'a str) -> BoxFuture<'a, Pick> {
        let names = tools::specs_for(self.0)
            .into_iter()
            .map(|spec| spec.name.to_string())
            .collect();
        Box::pin(async move { Pick::free(names) })
    }
}

/// What a stretch of work has come to, while it is still coming to it.
///
/// Tokens and money in one place because they are read in one place: the
/// meter on screen shows the first and the row under it shows the
/// second, and two structs would let them come to describe two
/// different stretches of work.
///
/// `cached` is `None` until something reports one, and stays `None` for
/// a whole message if nothing ever does — a message half of whose steps
/// reported a cache count is not a message that cached half as well.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Spend {
    pub input: u32,
    pub cached: Option<u32>,
    pub output: u32,
    pub cost_usd: f64,
}

impl Spend {
    /// Folds one round trip in.
    fn add(&mut self, usage: &Usage, cost_usd: f64) {
        self.input += usage.input;
        self.output += usage.output;
        self.cost_usd += cost_usd;
        /*
          A known count joins what is known; an unknown one is simply
          not added.

          The alternative — unknown poisons the message — would throw
          away a figure that was measured because a later step was not,
          and the common case for that is one endpoint, one step, one
          spelling nobody has added yet.
        */
        if let Some(count) = usage.cached {
            *self.cached.get_or_insert(0) += count;
        }
    }
}

/// What the window is told as a turn proceeds.
///
/// A superset of the provider's stream: the provider knows about text and
/// tool calls, and only the loop knows what a tool *returned*, what was
/// refused, and what the turn cost.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum TurnEvent {
    Text {
        text: String,
    },
    ToolStarted {
        id: String,
        name: String,
        /// What this tool does to the world: `read`, `write`, `exec`
        /// or `net`.
        ///
        /// Sent so the row can be drawn correctly the moment it
        /// appears. The window kept its own name-to-shape table and
        /// defaulted anything it did not recognise to "this changed
        /// something" — which was wrong for twelve of twenty-six
        /// tools, every git read and both language-server lookups
        /// among them. The spec has known the answer all along; it
        /// was simply never asked on this path.
        ///
        /// `None` for a tool the registry does not have, which is a
        /// model inventing one. The row says so rather than guessing.
        class: Option<tools::Class>,
    },
    ToolFinished {
        id: String,
        name: String,
        /// The result's first line, which is also the row's summary.
        ///
        /// Carried rather than sliced off `text` at the other end. The
        /// window did that for a year and it works only while every
        /// tool opens with a summary — five of them did not, and their
        /// first line was content the row quoted and the body then
        /// skipped. `ToolOutput` has the argument in full.
        headline: String,
        /// The whole result, headline included: what the model is
        /// handed and pays for on every remaining turn.
        text: String,
        detail: Option<Value>,
        /// What this result will cost on every remaining turn of the
        /// session, which is the number that makes a bad tool obvious.
        tokens: usize,
    },
    /// The arguments are in, and the tool is about to run.
    ///
    /// Separate from `ToolStarted` because that one comes off the
    /// stream the moment the model names a tool — before it has
    /// finished saying what to do with it. So the row appears
    /// immediately with a verb and nothing else, and this is what
    /// fills it in: what it is acting on, and, where the tool asks
    /// for one, why.
    ToolRunning {
        id: String,
        /// Carried again because the row may have to be rebuilt: an
        /// approved call had its row taken away while the permission
        /// card stood in its place.
        name: String,
        target: String,
        why: String,
        /// The grant that let this run without asking, if one did.
        ///
        /// A call nobody was ever asked about and a call allowed by
        /// something said twenty minutes ago looked identical — which
        /// is the wrong way round, because the second is the one worth
        /// knowing about. The window draws a quiet badge carrying this
        /// key, so the grant can be read and taken back from the row
        /// it is acting on.
        ///
        /// `None` whenever the call would have been allowed anyway.
        #[serde(skip_serializing_if = "Option::is_none")]
        allowed_by: Option<String>,
    },
    /// A piece of a tool call's arguments, while the model is still
    /// writing them.
    ///
    /// For the one case where the tool is instant and the *call* is
    /// not: `write` with two hundred lines of content takes half a
    /// minute to say and a moment to do, so the window used to show
    /// a spinner for the whole of the interesting part. What the
    /// window does with a half-finished JSON fragment is its own
    /// business; what matters here is that it is given one.
    ToolArguments {
        id: String,
        delta: String,
    },
    /// A line from a tool that is still running.
    ///
    /// Only `bash` sends these, and only because a two-minute build
    /// used to show a spinner and then two hundred lines at once. The
    /// output existed the whole time and the window had no way to be
    /// handed it. None of this reaches the model, which still gets
    /// the whole thing once, at the end.
    ToolProgress {
        id: String,
        line: String,
    },
    /*
      What a sub-agent has spent so far, as the call it is running in.

      Running totals, never increments: this fires once per round trip
      of a conversation the person cannot see, and a window that added
      them up would be wrong for the rest of the session the first
      time one went missing.

      Only the numbers cross. A sub-agent's reading must not reach the
      parent's context and its tool calls must not be drawn as the
      parent's own work — but what it is spending is the parent's
      money, against the parent's ceiling, and there is nothing in a
      token count that could be mistaken for something the parent read.
    */
    Delegated {
        id: String,
        steps: u32,
        output: u32,
        cost_usd: f64,
    },
    ToolFailed {
        id: String,
        name: String,
        error: String,
    },
    /// A tool the mode would not allow. Not a failure — an answer.
    ToolRefused {
        id: String,
        name: String,
        reason: String,
    },
    /// A tool that needs the user, before it can run.
    NeedsApproval {
        id: String,
        name: String,
        arguments: Value,
        /// What the row says while the card waits on an answer.
        ///
        /// The same `subject_of` the `ToolRunning` event uses, sent
        /// here because the row has to name the call *before* it is
        /// allowed to run — `ToolRunning` only fires after a yes, so
        /// until this existed the window had a row saying `Bash` with
        /// nothing beside it and had to delete it and let the card
        /// carry the command instead.
        ///
        /// Derived here rather than in the window, though the window
        /// is sent the arguments and could: the key order in
        /// `subject_of` is the definition of what a call's subject
        /// is, and a second copy of it in TypeScript is a second
        /// thing to forget.
        target: String,
    },
    /// A question of the model's own, with the answers it will accept.
    ///
    /// Not emitted by the loop: `ask_user` goes out through its own desk
    /// in `agent/ask.rs`, on this channel, so the window has one stream
    /// to render rather than two to interleave. It is in this enum
    /// because this enum *is* the window's vocabulary.
    AskingUser {
        id: String,
        question: String,
        options: Vec<String>,
        /// A plan's steps, when that is what is being asked about.
        steps: Vec<String>,
    },
    /// The provider would not take it, and this is the wait. A silent
    /// thirty-second pause is indistinguishable from a hang.
    Retrying {
        attempt: u32,
        total: u32,
        seconds: u64,
        reason: String,
    },
    Turn {
        input: u32,
        /// `None` where the endpoint reported a cache in words this does
        /// not read — which the window draws as `—`, not as `0%`.
        cached: Option<u32>,
        output: u32,
        cost_usd: f64,
        /// Everything this **message** has cost so far, across all of
        /// its round trips.
        ///
        /// Sent rather than summed on the other side. This event fires
        /// once per round trip, so a message with twelve tool steps
        /// sends a dozen — and a window adding them up is a window that
        /// is wrong for good if it ever misses one. The session already
        /// does this arithmetic to check the budget; doing it twice
        /// invites the two answers to differ.
        message: Spend,
        /// The whole session's spend, asides included.
        ///
        /// The status bar used to accumulate `cost_usd`, which left it
        /// short by whatever summarising had cost until somebody opened
        /// `/usage`.
        spent: f64,
        hit_rate: Option<u8>,
        /// Whether these numbers were measured or worked out.
        ///
        /// The endpoint reported no usage, so the tokens were charged and
        /// nobody counted them. The window may show the figure; it may
        /// not show it as a reading.
        estimated: bool,
        /// How full the window is, when its size is known.
        context_percent: Option<u8>,
    },
    /// The conversation is being summarised. Worth saying: it is a
    /// model call, so there is a pause with nothing streaming.
    Compacting,
    Compacted {
        messages: u32,
        /// Tokens the window got back, estimated. The whole benefit,
        /// and the only part of it a person can check afterwards:
        /// "18 messages were replaced" says what happened, and this
        /// says whether it was worth happening.
        reclaimed: u32,
        /// The summary itself, so the transcript can show what now
        /// stands for the part that is gone.
        summary: String,
    },
    /// The turn is ending and the plan still has steps in it.
    ///
    /// Sent just before `Finished`, and only when there is a plan with
    /// something open in it. Nothing used to look: the model wrote a
    /// list, worked down it, answered "done" — and the list on screen
    /// still said `2 of 5`, because the only thing that ever updates it
    /// is the model remembering to. Over twenty turns, remembering
    /// every time is not something to design around.
    ///
    /// It is a statement about the plan, not a failure: a turn that
    /// stops to ask a question leaves steps open too. What the window
    /// does with it is show the state honestly and offer to carry on —
    /// which is a decision for the person, because carrying on costs a
    /// turn.
    PlanOpen {
        open: u32,
        /// The first step still open, so the window can say which.
        first: String,
    },
    Finished {
        reason: String,
    },
    Failed {
        error: String,
    },
}

/// Answers "may this run?" — the window, or a test.
///
/// `approve` is a future because the real implementation is a person: the
/// window draws the permission card and the loop waits, for as long as it
/// takes. A synchronous version of this trait would have forced the answer
/// to be known in advance, which is the one thing it never is.
pub trait Approver: Send + Sync {
    /// Called only when the policy says to ask. `true` runs it.
    fn approve(
        &self,
        call: &ToolCall,
        arguments: &Value,
    ) -> impl std::future::Future<Output = bool> + Send;
    /// Whether this command has already been approved for the session.
    fn remembered(&self, key: &str) -> bool;

    /// What the standing rules say, before the mode is consulted at all.
    ///
    /// Separate from [`Self::remembered`] because the two answer different
    /// questions: that one is "did you say yes to this twenty minutes ago",
    /// and this is "is there a rule about it" — written down, surviving the
    /// session, and able to say *no* as well as yes. See
    /// `agent/permissions.rs`.
    ///
    /// Defaulted so a test approver can ignore it: a harness that cares
    /// about the mode should not have to restate that it has no rules.
    fn ruling(&self, _tool: &str, _subject: &str) -> Verdict {
        Verdict::NoOpinion
    }
}

/// Everything a turn needs that is not the conversation.
///
/// Grouped rather than passed as five more arguments, and the grouping says
/// something true: these are the four collaborators a turn is run *against*
/// — where the model is, which tools it may see, who answers for the user,
/// and which folder it all happens in. Swapping any of them is how this is
/// tested.
/// `K` is `?Sized` so a caller can hold `&dyn Picker` and decide
/// between two implementations at runtime, which is what a router that
/// is a *setting* requires. The other two stay monomorphised: there is
/// only ever one provider and one approver per turn, and they are on
/// the hot path.
pub struct Turn<'a, P: Provider, K: Picker + ?Sized, A: Approver> {
    pub provider: &'a P,
    pub picker: &'a K,
    pub approver: &'a A,
    pub ctx: &'a ToolContext,
    pub ledger: Option<&'a Ledger>,
}

/// Roughly what one picture costs a request.
///
/// A flat figure, and flat is the only honest option: providers
/// charge by tile and the tiling depends on the dimensions, which
/// are inside the base64 and not worth decoding for a number the
/// breakdown already calls an estimate. A screenshot lands near
/// enough to this.
///
/// What it must *not* be is `approx_tokens` of the data. That is
/// characters over four over a megabyte of base64 — about 250,000
/// tokens for one screenshot, which would read as a full window,
/// fire compaction on the next message and summarise a conversation
/// that had barely started.
pub const IMAGE_TOKENS: usize = 1_100;

/// Where the context window is going, as `/context` draws it.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Breakdown {
    pub model: String,
    /// The window, when it is configured. Nothing on the wire says it.
    pub window: Option<u32>,
    /// The provider's own count for the last turn. The exact one.
    pub measured: u32,
    /// Everything below is `approx_tokens` — characters over four.
    pub system: usize,
    pub tools: usize,
    pub user: usize,
    pub assistant: usize,
    pub tool_results: usize,
    pub messages: u32,
    pub turns: u32,
    /// Pictures in the conversation, and roughly what they cost.
    /// Counted apart because they are the one thing in here that
    /// cannot be trimmed: a long tool result can be re-run smaller,
    /// and an image is the size it is for the rest of the session.
    pub images: u32,
    pub image_tokens: usize,
    /// Tools on the table, and how many this surface has. They differ
    /// only when a router has narrowed the set.
    pub tools_offered: usize,
    pub tools_total: usize,
    /// What the picker did on the last message, when there is a
    /// picker. The only place a silent fallback is visible.
    pub picker: Option<String>,
    /// The five largest tool results, which is where a window usually
    /// goes. Each one is re-sent on every later turn of the session.
    pub heaviest: Vec<ToolWeight>,
    /// What this model's endpoint does about caching, and when that was
    /// last measured.
    ///
    /// **Filled by the command, not here.** It is a fact about the
    /// endpoint rather than about the conversation, and a session that
    /// looked it up would be a session reading settings — which is how
    /// the model's own name came to be stored in three places. The
    /// session leaves it `None`; `agent_context` puts the chosen
    /// model's row on it.
    ///
    /// It belongs on this screen because this screen is where somebody
    /// reads what the conversation is costing, and whether the prefix
    /// behind it is being charged at full price is the largest term in
    /// that answer.
    pub cache_verdict: Option<CacheVerdict>,
    pub cache_checked_at: Option<u64>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolWeight {
    pub name: String,
    pub tokens: usize,
}

/// What a session needs to know that is not the conversation.
pub struct SessionConfig {
    pub session_id: String,
    pub surface: Surface,
    pub model: String,
    pub price: Price,
    pub mode: Mode,
    /// The model's context window, in tokens.
    ///
    /// A configuration value beside the model name, because nothing on
    /// the wire says it: the provider reports how many tokens a request
    /// used and never how many it was allowed. Without it, nothing can
    /// know how close a conversation is to its limit — which is the
    /// number compaction, and the warning before it, are decided on.
    pub context_window: Option<u32>,
    /// How many model round trips one message may take, when the
    /// default is wrong for this session.
    ///
    /// A sub-agent's. Forty is right for a person's task and far too
    /// many for one the model set itself: nothing can interrupt a
    /// sub-agent, so the step limit is the only ceiling on how long one
    /// can hold the turn it is running inside.
    pub max_steps: Option<usize>,
    /// How full the window gets before the conversation is summarised
    /// on its own, as a percentage of `context_window`.
    ///
    /// `None` is off, and off is a thing somebody chose: a conversation
    /// then grows until the provider refuses it, which is their call to
    /// make and `/compact` is how they make it by hand.
    ///
    /// Not derived from the model, because it is a judgement about the
    /// work rather than about the endpoint — the same model doing
    /// something long and exploratory and something short and precise
    /// wants the line in different places.
    pub auto_compact: Option<u8>,
    /// Dollars this session may spend before it stops and says so.
    ///
    /// `CODE-AGENT.md`: "an agent looping on a broken test spends real
    /// money fast, and 'a few cents a turn' stops being true at turn
    /// 200." The ledger could always answer *how much*; this is the
    /// first thing that acts on the answer.
    pub budget_usd: Option<f64>,
}

pub struct Session {
    config: SessionConfig,
    /// Shared with whoever answers the cards: an approved plan and
    /// "allow all edits this session" both change what the rest of
    /// *this* turn may do.
    mode: ModeCell,
    /// Every tool this session has offered, ever. See [`Session::offer`]
    /// for why it never shrinks.
    offered: BTreeSet<String>,
    /// The schema built from it, rebuilt only when the names change —
    /// which is the difference between a cached prefix and a rewritten
    /// one.
    tools: Option<Value>,
    /// What the picker said it did, last message. Shown by `/context`,
    /// which is the only place a silent fallback can be seen.
    last_pick: Option<String>,
    /// What this session has spent, against `budget_usd`.
    spent: f64,
    /// What the message being worked on has cost so far.
    ///
    /// Reset by `send`, so it spans every round trip one message takes —
    /// which is the figure anybody watching a turn actually wants. The
    /// per-step numbers answer *what did the model just do*; this
    /// answers *what is this costing me*, and only the second is worth
    /// a meter that moves.
    message: Spend,
    /// The last turn's input count, which is the best estimate of how
    /// full the window is: the next request re-sends all of it.
    context_used: u32,
    /// Built once. Nothing in this file writes to it again — see the module
    /// docs on the frozen prefix.
    system: String,
    /// Facts that are true right now and will not be true for long: the
    /// branch, how fresh the index is, what the project looks like today.
    ///
    /// Attached to the **first** user message and then dropped, which is the
    /// whole point of it existing as a field rather than being concatenated
    /// into `system` by the caller. Past the breakpoint it costs one message;
    /// in the prefix it would cost every byte of every request for the rest
    /// of the session, and the cost would be invisible.
    ///
    /// Dropped after one use rather than repeated per turn: history is
    /// append-only, so a line re-sent on every message would leave turn
    /// thirty carrying thirty freshness lines, most of them contradicting
    /// each other.
    seed: Option<String>,
    /// What this conversation is called. See `Snapshot::name`.
    ///
    /// Set from the first thing asked the moment it is asked, so a
    /// conversation that crashes in its first turn is still something
    /// you can find in the list; replaced by `name_it` once the model
    /// has an exchange to name, and by a person typing one whenever
    /// they like.
    name: Option<String>,
    /// Whether the model has already been asked for a name, so a turn
    /// that fails to produce one does not ask again on every turn after
    /// it. Not stored: a conversation reaches this once, in its first
    /// turn, and a resumed one is past it by definition.
    named: bool,
    history: Vec<Message>,
    /// How many messages this conversation has carried.
    ///
    /// Moved out of the step loop, where it had been counting round
    /// trips under a name that said messages. Nothing read it, so
    /// nothing was wrong on screen — but the first thing to read it
    /// would have found every message exactly one step long.
    turn: u32,
    /// Which round trip of the message in flight, from 1.
    ///
    /// Not persisted: a resumed conversation has no message in flight,
    /// and the one it was resumed from finished long ago.
    step: u32,
    /// Which lines of which files this conversation already holds.
    ///
    /// Not persisted either, and that is the conservative direction: a
    /// resumed conversation carries the text in its history but starts
    /// this map empty, so the first read of a file it already holds is
    /// paid for again. The other way round — a map claiming lines that
    /// a restored history turned out not to have — would hand the model
    /// a sentence where it needed the code.
    files: files::Files,
    /// Whether `offer` has grown the tool set since the last row was
    /// written, so the row that carries the new schema is the one marked.
    ///
    /// Taken rather than read: the rewrite happens on one request, and a
    /// flag left set would mark every step after it as a rewrite too.
    tools_changed: bool,
}

impl Session {
    /// `system` is frozen here. Volatile facts — the branch, the time, the
    /// open file — belong in the first user message instead.
    pub fn new(config: SessionConfig, system: impl Into<String>) -> Self {
        Self {
            mode: ModeCell::new(config.mode),
            config,
            system: system.into(),
            seed: None,
            name: None,
            named: false,
            tools_changed: false,
            files: files::Files::default(),
            history: Vec::new(),
            offered: BTreeSet::new(),
            tools: None,
            last_pick: None,
            spent: 0.0,
            message: Spend::default(),
            context_used: 0,
            turn: 0,
            step: 0,
        }
    }

    /// Volatile facts for the first user message. See the field.
    ///
    /// Deliberately not a parameter of [`Self::new`]: the two are opposites —
    /// one is the thing that must never move, the other is the thing that
    /// always does — and a constructor taking both invites somebody to pass
    /// the moving one to the frozen one.
    pub fn with_seed(mut self, seed: impl Into<String>) -> Self {
        let seed = seed.into();
        self.seed = (!seed.trim().is_empty()).then_some(seed);
        self
    }

    /// The conversation as something that can be written to disk.
    ///
    /// The root is passed in rather than held: a session knows what was
    /// said and the workspace knows where, and duplicating the second
    /// into the first would be two answers to one question.
    pub fn snapshot(&self, root: impl Into<String>) -> Snapshot {
        Snapshot {
            session_id: self.config.session_id.clone(),
            surface: self.config.surface,
            root: root.into(),
            model: self.config.model.clone(),
            system: self.system.clone(),
            history: self.history.clone(),
            turn: self.turn,
            spent: self.spent,
            context_used: self.context_used,
            name: self.name.clone(),
        }
    }

    /// A conversation picked back up.
    ///
    /// The id, the surface and the **system prompt** come from the row;
    /// everything else — the model, the prices, the mode, the window
    /// size, the budget — comes from the settings as they are now. That
    /// split is deliberate. The prompt is part of the cached prefix and
    /// of what the model was told it was doing, so changing it on the
    /// way back in would be rewriting history; a price that has changed
    /// since yesterday is just a price that has changed.
    ///
    /// `spent` comes back with it, so a budget is a budget for the
    /// conversation rather than for each sitting at it.
    pub fn resume(mut config: SessionConfig, snapshot: Snapshot) -> Self {
        config.session_id = snapshot.session_id;
        config.surface = snapshot.surface;
        Self {
            mode: ModeCell::new(config.mode),
            config,
            offered: BTreeSet::new(),
            tools: None,
            last_pick: None,
            files: files::Files::default(),
            system: snapshot.system,
            // A resumed conversation builds its tool schema again from
            // scratch, so the first request after it carries one nothing
            // was holding. That is not a prefix being rewritten — there
            // was no prefix to rewrite — and marking it would put a
            // thrash on the chart at the start of every resumed session.
            tools_changed: false,
            // A resumed conversation already had its first user message, so
            // there is nothing for a seed to attach to. Re-seeding on resume
            // would also put today's branch in the middle of a conversation
            // held yesterday, dated as if it had been there all along.
            seed: None,
            // Unlike the seed, this one does come back: a name is a
            // fact about the conversation rather than about the day it
            // was held, and a resumed session that forgot it would
            // write the first line of the first message over it on the
            // next save.
            name: snapshot.name,
            // A conversation on its way back in has had its first turn
            // and whatever name came of it. Asking again would spend a
            // request to rename something somebody may have renamed on
            // purpose.
            named: true,
            history: snapshot.history,
            spent: snapshot.spent,
            // A resumed conversation has no message in flight, and the
            // one it was resumed from finished long ago.
            message: Spend::default(),
            context_used: snapshot.context_used,
            turn: snapshot.turn,
            step: 0,
        }
    }

    /// What the **next** request will weigh, in tokens.
    ///
    /// The larger of two figures that answer different questions, and
    /// the larger is the only safe one to act on:
    ///
    /// - `context_used` is the provider's own count for the last
    ///   request. Exact, and **a turn out of date** — a turn that read
    ///   four files and ran a build appends all of it *after* that
    ///   measurement, so a conversation can sit over the line for a
    ///   whole turn before the number that decides notices. The turn
    ///   that notices is then the expensive one.
    /// - The estimate is what is in the history right now, at four
    ///   characters a token. Current, and approximate.
    ///
    /// Taking the maximum means the estimate can only ever bring the
    /// decision *forward*, never push a measured figure down.
    pub fn fill(&self) -> u32 {
        self.context_used.max(self.estimated() as u32)
    }

    /// The conversation's weight, estimated — the same sum `/context`
    /// draws, by construction.
    ///
    /// It is `breakdown`'s parts added together, so the figure that
    /// decides when to compact and the figure on the screen that
    /// explains it cannot drift apart. Two separate walks of the
    /// history would have been two answers to one question.
    ///
    /// This session's offered schemas where a turn has built them, and
    /// the surface's whole set where none has.
    ///
    /// `self.tools` is filled by `offer`, which only runs inside a
    /// turn, and the fallback used to be zero — on the grounds that
    /// nothing had been offered yet so nothing could matter. A resumed
    /// conversation breaks that: it has its whole history back and no
    /// schema until it next sends something, so it reported itself
    /// several thousand tokens lighter than `/context` said it was,
    /// and `should_compact` read the same low figure.
    pub fn estimated(&self) -> usize {
        let tools = match self.tools.as_ref() {
            Some(schema) => approx_tokens(&schema.to_string()),
            None => approx_tokens(&tools::openai_tools_for(self.config.surface).to_string()),
        };
        let parts = self.breakdown(tools);
        parts.system
            + parts.tools
            + parts.user
            + parts.assistant
            + parts.tool_results
            + parts.image_tokens
    }

    /// How full the context window is, 0–100, or `None` when the window
    /// size was never configured.
    pub fn context_percent(&self) -> Option<u8> {
        let window = self.config.context_window.filter(|w| *w > 0)?;
        Some(((self.fill() as f64 / window as f64) * 100.0).round().min(100.0) as u8)
    }

    pub fn spent(&self) -> f64 {
        self.spent
    }

    /// A cap on the round trips one message may take, if anything set one.
    ///
    /// `None` for a session somebody is sitting in front of: they can
    /// see what it is doing and `esc` stops it. `Some` only where
    /// `delegate.rs` asks for it, for a sub-agent nobody is watching.
    fn max_steps(&self) -> Option<usize> {
        self.config.max_steps
    }

    /// The permission mode, for the turn about to start.
    ///
    /// Set per message rather than at construction. The mode was frozen
    /// into `SessionConfig` when a session was made, which meant
    /// shift+tab moved a label on screen and nothing else: the second
    /// message of a conversation ran under whatever the first one did.
    ///
    /// Within a turn it stays put, which is the honest behaviour —
    /// a run that changes what it is allowed to do half-way through is a
    /// run nobody can reason about afterwards.
    pub fn set_mode(&mut self, mode: Mode) {
        self.config.mode = mode;
        self.mode.set(mode);
    }

    /// The cell the window writes to when an answer changes what is
    /// allowed. Held for the length of a turn and dropped after it.
    pub fn mode_cell(&self) -> ModeCell {
        self.mode.clone()
    }

    /// Which model this conversation is talking to now.
    ///
    /// Set per message, like the mode, because the model is a setting
    /// and the person can change it mid-conversation. The provider was
    /// already rebuilt from the settings on every turn; what was not,
    /// and should have been, is **what the turn is costed at** — a
    /// session that switched from a cheap model to an expensive one
    /// went on reporting the cheap one's prices for the rest of its
    /// life, which is the exact failure the ledger exists to prevent.
    ///
    /// Switching is not free and nothing here hides it: the next
    /// request re-sends the whole conversation to a provider that has
    /// never seen it, so there is no cache behind it.
    pub fn use_model(&mut self, model: String, price: Price, context_window: Option<u32>) {
        self.config.model = model;
        self.config.price = price;
        self.config.context_window = context_window;
    }

    /// Where the line is for summarising on its own, as it stands now.
    ///
    /// Set per message, like the mode and the model, and for the same
    /// reason: it is a setting, the dialog that changes it is open over
    /// a live conversation, and a threshold frozen at session start
    /// would mean moving it did nothing until the next conversation.
    pub fn set_auto_compact(&mut self, percent: Option<u8>) {
        self.config.auto_compact = percent;
    }

    /// Whether the session has spent what it was allowed.
    ///
    /// Checked before a request rather than after: the point is not to
    /// report the overspend, it is not to make it.
    fn over_budget(&self) -> bool {
        self.config
            .budget_usd
            .is_some_and(|budget| budget > 0.0 && self.spent >= budget)
    }

    pub fn history(&self) -> &[Message] {
        &self.history
    }

    /// Where the context window is going.
    ///
    /// Two kinds of number, and the difference is the whole reason
    /// this is worth drawing. `measured` is the provider's own count
    /// from the last turn and is exact; every other figure here is
    /// `approx_tokens`, which is characters over four. They will not
    /// add up, and saying so is better than scaling the parts until
    /// they do — the parts are what tells you *what* is filling the
    /// window, and the total is what tells you how full it is.
    ///
    /// `tools` is passed in because the set belongs to the surface
    /// rather than to the session, and because it is the one piece
    /// that is paid for on every turn before anybody has said
    /// anything.
    pub fn breakdown(&self, tool_tokens: usize) -> Breakdown {
        /*
          Which tool produced which result.

          A tool result is a permanent subscription — it is re-sent on
          every later turn until the session ends — so the useful
          question is not "how much is in tool results" but "which
          call is costing me this". The id is on the assistant message
          that asked for it, and the text is on the message after.
        */
        let mut names: HashMap<&str, &str> = HashMap::new();
        for message in &self.history {
            for call in &message.tool_calls {
                names.insert(call.id.as_str(), call.name.as_str());
            }
        }

        let mut out = Breakdown {
            model: self.config.model.clone(),
            window: self.config.context_window,
            measured: self.context_used,
            system: approx_tokens(&self.system),
            tools: tool_tokens,
            messages: self.history.len() as u32,
            tools_offered: self.offered.len(),
            tools_total: tools::specs_for(self.config.surface).len(),
            picker: self.last_pick.clone(),
            ..Breakdown::default()
        };

        let mut results: Vec<ToolWeight> = Vec::new();
        for message in &self.history {
            let tokens = approx_tokens(&message.content);
            match message.role {
                Role::User => {
                    out.user += tokens;
                    out.turns += 1;
                    out.images += message.images.len() as u32;
                    out.image_tokens += message.images.len() * IMAGE_TOKENS;
                }
                Role::Assistant => {
                    out.assistant += tokens;
                    // The arguments travel with the call and are
                    // re-sent with it, so they are not free either.
                    out.assistant += message
                        .tool_calls
                        .iter()
                        .map(|call| approx_tokens(&call.arguments) + approx_tokens(&call.name))
                        .sum::<usize>();
                }
                Role::Tool => {
                    out.tool_results += tokens;
                    results.push(ToolWeight {
                        name: message
                            .tool_call_id
                            .as_deref()
                            .and_then(|id| names.get(id).copied())
                            .unwrap_or("tool")
                            .to_string(),
                        tokens,
                    });
                }
                Role::System => out.system += tokens,
            }
        }

        // Biggest first: the one worth knowing about is the one that
        // will be re-sent for the rest of the session.
        results.sort_by_key(|weight| std::cmp::Reverse(weight.tokens));
        results.truncate(5);
        out.heaviest = results;
        out
    }

    /// Whether the conversation is close enough to the window's edge to
    /// be worth the cost of summarising it.
    ///
    /// Three ways this is false, and they are not the same thing. The
    /// threshold is off, which somebody chose. The conversation has
    /// room. Or **no window is configured for this model**, which is
    /// neither: it is a model that can never compact at any setting,
    /// and the one place that difference can be said out loud is the
    /// settings row, because nothing on the wire reports a window.
    pub fn should_compact(&self) -> bool {
        let Some(threshold) = self.config.auto_compact else {
            return false;
        };
        self.context_percent()
            .is_some_and(|percent| percent >= threshold)
    }

    /// What compacting would do, before anything is sent.
    ///
    /// The one piece of arithmetic behind both the modal that asks and
    /// the loop that decides, so a conversation the window says is
    /// worth compacting is one the loop will compact, and a plan the
    /// loop declines is one the window can explain.
    pub fn plan(&self) -> CompactionPlan {
        let before = self.estimated();
        let worth_it_above = (before / RECLAIM_SHARE).max(MIN_RECLAIM);
        let fixed = before - self.conversation_weight();

        let Some(split) = compaction_split(&self.history, KEEP_RECENT_TURNS) else {
            return CompactionPlan {
                before,
                after: before,
                worth_it_above,
                fixed,
                kept: self.history.len(),
                blocked: Some(Blocked::TooShort),
                ..CompactionPlan::default()
            };
        };

        /*
          From one, not from zero: the first request is kept verbatim in
          front of the summary, so it is not part of what is reclaimed.
          Counting it here would overstate the benefit of every
          compaction by the length of the thing that was asked.
        */
        let replaced = &self.history[1..split];
        let reclaim = weight_of(replaced).saturating_sub(SUMMARY_TOKENS);

        CompactionPlan {
            split,
            summarised: replaced.len(),
            kept: self.history.len() - replaced.len(),
            before,
            after: before.saturating_sub(reclaim),
            reclaim,
            worth_it_above,
            fixed,
            blocked: (reclaim < worth_it_above).then_some(Blocked::NotWorthIt),
        }
    }

    /// What the conversation itself weighs — the only part compacting
    /// can move.
    fn conversation_weight(&self) -> usize {
        let parts = self.breakdown(0);
        parts.user + parts.assistant + parts.tool_results + parts.image_tokens
    }

    /// Replaces the middle of the conversation with a summary of it.
    ///
    /// Asked of the model itself, in a request of its own — this is the
    /// one place the agent talks to the provider about something other
    /// than the user's task, and it is deliberately a separate call
    /// rather than an instruction bolted onto a turn.
    ///
    /// Called **at a task boundary**, never mid-edit: the loop does it
    /// after a turn that asked for no tools, which is the only moment
    /// the model is not holding something half-finished.
    ///
    /// `focus` is what a person typed into the modal and wants kept in
    /// full. Nothing, where nothing was typed: an empty box must leave
    /// the prompt the bytes it already was.
    ///
    /// `ledger` because **this is the most expensive single request the
    /// harness makes** and it used to leave no trace. It fires at 85% of
    /// the window by design — late and once, which is the right policy —
    /// so it carries nearly the whole conversation, and its `usage` was
    /// read for one field and dropped. The one mechanism whose entire
    /// purpose is controlling cost was the one request nobody had ever
    /// seen the price of.
    pub async fn compact(
        &mut self,
        provider: &impl Provider,
        focus: Option<&str>,
        ledger: Option<&Ledger>,
    ) -> Result<Option<Compacted>, String> {
        let plan = self.plan();
        if !plan.runnable() {
            return Ok(None);
        }
        let split = plan.split;

        let (events, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel, cancel_rx) = oneshot::channel();

        /*
          A smaller copy of the history to summarise from.

          The request is made at the one moment the conversation is
          nearly as big as the window it has to fit inside, and a
          summarise request that will not fit fails the turn it was
          supposed to rescue. The history itself is untouched — see
          `clip_for_summary`.
        */
        let mut ask: Vec<Message> = self.history[..split].iter().map(clip_for_summary).collect();
        ask.push(Message::user(match focus.map(str::trim).filter(|f| !f.is_empty()) {
            Some(focus) => format!(
                "{SUMMARISE}\n\nKeep this in full detail, whatever else you leave out: {focus}"
            ),
            None => SUMMARISE.to_string(),
        }));

        let started = Instant::now();
        let summary = provider
            .complete(
                TurnRequest {
                    messages: ask.clone(),
                    // No tools: this is not a turn, and offering them
                    // invites the model to go and look things up again.
                    tools: Value::Array(Vec::new()),
                    // And no breakpoints. An aside is one request with
                    // its own messages; there is no prefix here that a
                    // later request will ask for again.
                    pins: Vec::new(),
                },
                events,
                cancel_rx,
            )
            .await?;

        /*
          Written down before the answer is judged.

          A summary that came back empty was still paid for, and
          returning here without recording would reopen the hole this
          whole change is closing — in the one place where the request
          is at its most expensive and has nothing to show for it.
        */
        self.record_aside(
            ledger,
            Kind::Summarise,
            &summary,
            &ask,
            started.elapsed().as_millis() as u32,
        );

        if summary.content.trim().is_empty() {
            return Ok(None);
        }

        /*
          Rebuilt in one go rather than edited in place.

          The first request stays at the front, the summary stands for
          everything between, and the last turns are untouched. Note
          what this costs: every byte after the system prompt has
          changed, so the next request writes the whole prefix again.
          That is the price, it is paid once, and it is why the
          threshold is late rather than halfway.
        */
        let first = self.history[0].clone();
        let tail = self.history[split..].to_vec();
        let carried = self.carry_plan(split);
        let mut rebuilt = Vec::with_capacity(tail.len() + 4);
        rebuilt.push(first);
        rebuilt.push(Message::assistant(format!(
            "{SUMMARY_MARKER}\n{}",
            summary.content.trim()
        )));
        if let Some((call, result)) = carried {
            rebuilt.push(call);
            rebuilt.push(result);
        }
        rebuilt.extend(tail);
        self.history = rebuilt;

        /*
          And the conversation no longer holds the files it held.

          The reads that were in the middle are a summary now. A map
          still claiming those lines would answer the next read of them
          with "you have this already" about text that has been
          summarised away — the one failure this whole map has to be
          incapable of.

          All of it, rather than the part before the split: working out
          which spans survived in the tail is arithmetic to save a
          handful of reads at the exact moment the conversation is
          being thrown away, and getting it wrong costs far more than
          the reads do.
        */
        self.files.clear();

        /*
          Re-estimated, not zeroed.

          The old figure describes a conversation that no longer
          exists — but so does zero, and zero is the one that is
          believed. Until the next turn was measured, the status bar
          read empty, `/context` read empty, and `should_compact` was
          deciding from a placeholder: a second compaction could not be
          reasoned about because the number it reasons from was made
          up. The rebuilt history is right here to be weighed.
        */
        self.context_used = self.estimated() as u32;
        Ok(Some(Compacted {
            summarised: plan.summarised as u32,
            messages: self.history.len() as u32,
            reclaimed: plan.before.saturating_sub(self.context_used as usize) as u32,
            summary: summary.content.trim().to_string(),
        }))
    }

    /// The to-do list, carried across a compaction.
    ///
    /// `plan_open` reads the last `todo_write` result out of the
    /// history, so summarising the turn that wrote the list loses it —
    /// and loses it silently, which is the part that matters: the model
    /// stops being reminded of steps it never did, and nothing on
    /// screen says the list went away.
    ///
    /// Carried as state rather than trusted to the prose. The summary
    /// is asked for what is outstanding and usually says, but "usually"
    /// is not what a checklist is for.
    ///
    /// A fresh pair rather than the original messages: the assistant
    /// message that wrote the list may have asked for three other tools
    /// in the same breath, and cloning it whole would carry calls whose
    /// results are being summarised away — an orphaned call, which
    /// every provider rejects outright.
    fn carry_plan(&self, split: usize) -> Option<(Message, Message)> {
        // Already in the part that stays: nothing to carry.
        if self.history[split..]
            .iter()
            .any(|m| m.tool_calls.iter().any(|c| c.name == "todo_write"))
        {
            return None;
        }

        let replaced = &self.history[..split];
        let written: Vec<&ToolCall> = replaced
            .iter()
            .flat_map(|m| m.tool_calls.iter())
            .filter(|call| call.name == "todo_write")
            .collect();
        let last = written.last()?;
        let result = replaced
            .iter()
            .find(|m| m.tool_call_id.as_deref() == Some(last.id.as_str()))?;

        Some((
            Message::assistant_calling("", vec![(*last).clone()]),
            Message::tool_result(last.id.clone(), result.content.clone()),
        ))
    }

    /// What this conversation is called, as it stands.
    pub fn name(&self) -> Option<&str> {
        self.name.as_deref()
    }

    /// Gives it the name a person typed.
    pub fn rename(&mut self, title: &str) {
        let title = title.trim();
        if !title.is_empty() {
            self.name = Some(title.to_string());
        }
    }

    /// Whether the model has yet to be asked for a name.
    ///
    /// One user message is the moment: there is an exchange to name and
    /// there has only ever been one, so this is true exactly once per
    /// conversation and the caller does not have to remember whether it
    /// has already asked.
    pub fn wants_a_name(&self) -> bool {
        !self.named && self.history.iter().filter(|m| m.role == Role::User).count() == 1
    }

    /// Asks the model what this conversation should be called.
    ///
    /// The second place the agent talks to the provider about something
    /// other than the user's task — `compact` is the first, and this is
    /// written the same way and for the same reason: a separate request
    /// with no tools, rather than an instruction bolted onto a turn
    /// where it would end up in the transcript and in the cached prefix
    /// of every request after it.
    ///
    /// **What it costs.** One request, once per conversation, carrying
    /// a clipped copy of two messages rather than the history — a few
    /// hundred tokens and no tool definitions, which is the cheapest
    /// request this app makes. It buys a list somebody can read: the
    /// alternative is eighteen rows of `fix the thing in the panel` and
    /// `now the other one`, which is what the first line of a first
    /// message usually is.
    ///
    /// Failure is silent on purpose. The conversation already has a
    /// name — the first thing asked — so there is nothing to tell
    /// anybody and nothing to retry: a provider that was down when the
    /// first turn ended has no bearing on a list of old conversations.
    ///
    /// Recorded all the same. "The cheapest request this app makes" is
    /// true and was an estimate, and a cost nobody has measured is a
    /// cost nobody can be surprised by later.
    pub async fn name_it(
        &mut self,
        provider: &impl Provider,
        ledger: Option<&Ledger>,
    ) -> Option<String> {
        self.named = true;

        let asked = self
            .history
            .iter()
            .find(|m| m.role == Role::User)
            .map(|m| clip_for_name(&m.content, 800))?;
        let answered = self
            .history
            .iter()
            .find(|m| m.role == Role::Assistant && !m.content.trim().is_empty())
            .map(|m| clip_for_name(&m.content, 400))
            .unwrap_or_default();

        let (events, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel, cancel_rx) = oneshot::channel();
        let ask = vec![Message::user(format!(
            "Name this conversation so somebody can find it in a list later.\n\n\
             Asked:\n{asked}\n\nAnswered:\n{answered}\n\n\
             Reply with the name and nothing else: at most six words, no quotes, \
             no trailing full stop, no prefix like \"Title:\". Name the work, not \
             the exchange — \"Fix the resume list titles\", not \"A question about \
             titles\"."
        ))];
        let started = Instant::now();
        let answer = provider
            .complete(
                TurnRequest {
                    messages: ask.clone(),
                    // No tools. This is not a turn, and offering them
                    // invites the model to go and look at the project
                    // before answering a question about two messages.
                    tools: Value::Array(Vec::new()),
                    pins: Vec::new(),
                },
                events,
                cancel_rx,
            )
            .await
            .ok()?;

        // Before `tidy_name`, which can reject the answer. A name that
        // came back unusable was paid for exactly like one that did not.
        self.record_aside(
            ledger,
            Kind::Name,
            &answer,
            &ask,
            started.elapsed().as_millis() as u32,
        );

        let title = tidy_name(&answer.content)?;
        self.name = Some(title.clone());
        Some(title)
    }

    /// Answers any tool call left hanging, so the conversation can
    /// still be sent.
    ///
    /// For the one case the loop's own exits do not cover: something
    /// went wrong between a model asking for tools and the results
    /// being written. Every planned exit already pairs them — an
    /// interrupt answers every remaining call for exactly this reason
    /// — and this is the net under a panic, which is unplanned by
    /// definition.
    ///
    /// Returns how many it had to answer, which is zero on every path
    /// that did not go wrong.
    pub fn seal(&mut self) -> usize {
        let answered: std::collections::HashSet<String> = self
            .history
            .iter()
            .filter_map(|message| message.tool_call_id.clone())
            .collect();
        let dangling: Vec<String> = self
            .history
            .iter()
            .flat_map(|message| message.tool_calls.iter())
            .map(|call| call.id.clone())
            .filter(|id| !answered.contains(id))
            .collect();

        for id in &dangling {
            self.history
                .push(Message::tool_result(id, "This did not finish."));
        }
        dangling.len()
    }

    /// What the ledger's rows are keyed by.
    pub fn id(&self) -> &str {
        &self.config.session_id
    }

    /// The tool schema for this message, given what the picker chose.
    ///
    /// **The offered set only ever grows.** Three things fall out of
    /// that one rule, and all three are the cache:
    ///
    /// - A pick that matches what is already offered rebuilds nothing.
    ///   The bytes are identical, so the prefix is identical, so the
    ///   whole conversation behind it is still cached. A router whose
    ///   answers are stable costs one round trip and nothing else.
    /// - A pick that adds something — `bash`, on message five of a
    ///   session that started by reading — rewrites the prefix once.
    ///   Once, because it is in the set from then on.
    /// - A pick that *drops* something changes nothing. Shrinking would
    ///   thrash the cache, and worse, would take away a tool the model
    ///   has already seen and may be mid-way through reasoning about.
    ///
    /// The floor is **not** applied here. It belongs to the thing that
    /// narrows — `tools::FLOOR` is unioned into a router's answer by
    /// the router — because a picker that states its set exactly, like
    /// the sub-agent's, means it exactly. A sub-agent handed `ask_user`
    /// because a constant in this function said so would be a
    /// conversation nobody can see, waiting on a card nobody can
    /// answer.
    fn offer(&mut self, picked: Vec<String>) -> Value {
        let available: Vec<String> = tools::specs_for(self.config.surface)
            .into_iter()
            .map(|spec| spec.name.to_string())
            .collect();

        let mut grew = false;
        for name in picked {
            // A name the surface does not have is a router answering
            // about a tool that is not on the table. Ignored rather
            // than passed on: the schema is built from the registry.
            if !available.contains(&name) || self.offered.contains(&name) {
                continue;
            }
            self.offered.insert(name);
            grew = true;
        }

        /*
          A rewrite needs something to rewrite.

          The first schema of a session is the prefix being built, not a
          change to it, and marking it would put a rewrite on the first
          row of every conversation — which would bury the signal this
          exists for, a *run* of them on consecutive messages.
        */
        self.tools_changed = grew && self.tools.is_some();

        if grew || self.tools.is_none() {
            let names: Vec<&str> = available
                .iter()
                .filter(|name| self.offered.contains(*name))
                .map(String::as_str)
                .collect();
            self.tools = Some(tools::openai_tools_named(&names));
        }
        self.tools.clone().unwrap_or_else(|| Value::Array(Vec::new()))
    }

    /// How many tools are on the table, out of how many this surface
    /// has. What `/context` shows, so a narrowed session says so.
    pub fn offered(&self) -> (usize, usize) {
        (
            self.offered.len(),
            tools::specs_for(self.config.surface).len(),
        )
    }

    /// Where this conversation would like the prefix pinned.
    ///
    /// Indices into [`Self::messages`], so the system prompt is 0 and
    /// the history begins at 1. Four at the very most, and each one is
    /// a boundary that holds still for a reason:
    ///
    /// 1. **Through the system prompt.** Tool definitions and the
    ///    preamble, which includes the project's rules and the repo
    ///    card. Frozen when the session was made and never touched
    ///    again, so this one is free for the life of the conversation.
    /// 2. **Through the first user message.** The seed — the branch,
    ///    how fresh the index is — is on it, and it is written once.
    /// 3. **Through the last compaction boundary**, where there has
    ///    been one. The summary replaced everything before it exactly
    ///    once, and the prefix has been stable since.
    /// 4. **Through everything before the message in flight.** The
    ///    rolling one.
    ///
    /// **The rolling pin moves on a user message and never on a tool
    /// round trip**, and that is the rule the whole arrangement rests
    /// on. A pin that advanced mid-turn would pay a cache write per
    /// tool call and read each one once, which is how explicit caching
    /// ends up costing more than none at all. It is defined off the
    /// last user message's position, and no user message arrives in the
    /// middle of a turn, so it cannot move until the turn is over.
    ///
    /// Its position is the boundary *before* the message in flight,
    /// rather than two messages back as first sketched. Two back leaves
    /// a whole message of tool results outside the pin, paid at full
    /// rate on every step of this one; one back is the largest prefix
    /// that is stable for the whole message, which is the thing worth
    /// having.
    fn pins(&self) -> Vec<Breakpoint> {
        let mut at: Vec<usize> = vec![0];

        // Offset by one: `messages()` puts the system prompt in front.
        let user_turns: Vec<usize> = self
            .history
            .iter()
            .enumerate()
            .filter(|(_, message)| message.role == Role::User)
            .map(|(i, _)| i + 1)
            .collect();

        if let Some(first) = user_turns.first() {
            at.push(*first);
        }
        if let Some(boundary) = self
            .history
            .iter()
            .rposition(|message| message.content.starts_with(SUMMARY_MARKER))
        {
            at.push(boundary + 1);
        }
        /*
          Everything before the message in flight.

          `len() >= 2` because with one user message this is the pin
          above it, and a conversation does not need two breakpoints in
          the same place.
        */
        if user_turns.len() >= 2 {
            if let Some(head) = user_turns.last() {
                at.push(head.saturating_sub(1));
            }
        }

        /*
          Sorted, deduplicated, and the first two are never given up.

          Four is the ceiling every endpoint that takes these imposes,
          and the two frozen ones are worth more than any moving one —
          so if a conversation ever produced five positions, the one
          nearest the head is the one to lose. Sorting makes that the
          truncation it looks like.
        */
        at.sort_unstable();
        at.dedup();
        at.truncate(MAX_PINS);
        at.into_iter().map(|after| Breakpoint { after }).collect()
    }

    /// The messages for a request: the frozen system prompt, then everything
    /// that has happened, in order, unmodified.
    fn messages(&self) -> Vec<Message> {
        let mut out = Vec::with_capacity(self.history.len() + 1);
        out.push(Message::system(self.system.clone()));
        out.extend(self.history.iter().cloned());
        out
    }

    /// One user message, carried to the end of whatever it sets off.
    ///
    /// Returns when the model stops asking for tools, the step limit is
    /// reached, the user cancels, or the provider fails. Every exit leaves
    /// the history consistent: a tool call in it always has its result after
    /// it, because a dangling call is a request every later turn rejects.
    ///
    /// `images` are pictures attached to *this* message, and they are
    /// a parameter for a reason worth keeping. The first version took
    /// them as far as the command, checked them against the model's
    /// `vision` flag, and then built the user message without them.
    /// Everything looked right — the chip was in the transcript, the
    /// attachment was in the request object, the model said it could
    /// not see anything — and the compiler was no help, because the
    /// check counted as a use.
    pub async fn send<P: Provider, K: Picker + ?Sized, A: Approver>(
        &mut self,
        prompt: &str,
        images: Vec<Image>,
        turn: Turn<'_, P, K, A>,
        events: UnboundedSender<TurnEvent>,
        mut cancel: oneshot::Receiver<()>,
    ) -> Result<(), String> {
        let Turn { provider, picker, approver, ctx, ledger } = turn;
        // A message begins: what it has cost, how many requests it has
        // taken, and which message it is. All three move together,
        // because all three are facts about the same thing.
        self.message = Spend::default();
        self.turn += 1;
        self.step = 0;

        /*
          The seed goes on the front of the first user message, once.

          Above the person's own words rather than below them, so the last
          thing the model reads is what was actually asked. `take()` is what
          makes it once: the second message has no seed, and a resumed
          conversation never had one.

          The *picker* is given the unseeded prompt. It routes on what the
          person asked for, and "atlas: 1,204 files · indexed 4 min ago" is
          not something anybody asked for — a router that saw it would be
          picking tools for the wrong question.
        */
        let seeded = match self.seed.take() {
            Some(seed) => format!("{seed}\n\n{prompt}"),
            None => prompt.to_string(),
        };
        /*
          Named from the unseeded prompt, here, before anything can go
          wrong with the turn.

          The same mistake the seed caused in the resume list is
          avoidable twice over: the list used to read the first line of
          the stored message — which is the seed's first line, the
          branch — and now the name is taken from `prompt`, which is
          the person's own words and has never had the seed on it.

          Taken at the first message rather than at the end of the
          turn, because a turn that crashes, is interrupted or runs out
          of budget still produces a conversation in the list, and `git:
          on main` is no better a name for that one than for any other.
          `name_it` improves on it a moment later.
        */
        if self.name.is_none() {
            let first = prompt
                .lines()
                .map(str::trim)
                .find(|line| !line.is_empty())
                .unwrap_or("");
            self.name = (!first.is_empty()).then(|| first.to_string());
        }
        self.history.push(Message::user_seeing(seeded, images));
        let pick = picker.tools_for(prompt).await;
        let mut picker_cost = pick.cost_usd;
        self.last_pick = pick.note;
        let tools = self.offer(pick.names);

        /*
          Unbounded, unless a sub-agent asked for a bound.

          `0..` rather than `0..n`: a task that genuinely needs sixty
          calls now gets sixty. What stops a runaway is `budget_usd`,
          checked at the top of this loop before the request goes out,
          and `esc`, which is why the cap only applies where nobody is
          watching.
        */
        let max_steps = self.max_steps();
        for step in 0.. {
            /*
              The ceiling, checked before the request rather than after.

              The point is not to report the overspend but to not make
              it — and the place a runaway shows up is the next request,
              not the last one.
            */
            if self.over_budget() {
                let budget = self.config.budget_usd.unwrap_or(0.0);
                let note = format!(
                    "Stopped: this session has spent ${:.2} of its ${budget:.2} budget. \
                     The work so far is kept — raise the budget or start a new \
                     conversation.",
                    self.spent
                );
                self.history.push(Message::assistant(note));
                let _ = events.send(TurnEvent::Finished {
                    reason: "budget".into(),
                });
                return Ok(());
            }

            self.step += 1;
            let started = Instant::now();

            // The provider's events are forwarded as the loop's own, so the
            // window has one stream to render rather than two to interleave.
            let (raw, mut rx) = tokio::sync::mpsc::unbounded_channel::<StreamEvent>();
            let forward = events.clone();
            let pump = tokio::spawn(async move {
                while let Some(event) = rx.recv().await {
                    let out = match event {
                        StreamEvent::Text { text } => Some(TurnEvent::Text { text }),
                        StreamEvent::ToolCallStarted { id, name } => {
                            let class = class_of(&name);
                            Some(TurnEvent::ToolStarted { id, name, class })
                        }
                        StreamEvent::ToolCallArguments { id, delta } => {
                            Some(TurnEvent::ToolArguments { id, delta })
                        }
                        StreamEvent::Done { .. } => None,
                        StreamEvent::Retrying {
                            attempt,
                            total,
                            seconds,
                            reason,
                        } => Some(TurnEvent::Retrying {
                            attempt,
                            total,
                            seconds,
                            reason,
                        }),
                    };
                    if let Some(out) = out {
                        let _ = forward.send(out);
                    }
                }
            });

            let (inner_cancel, inner_rx) = oneshot::channel();
            let request = TurnRequest {
                messages: self.messages(),
                tools: tools.clone(),
                pins: self.pins(),
            };

            let outcome = tokio::select! {
                biased;
                _ = &mut cancel => {
                    let _ = inner_cancel.send(());
                    Err(CANCELLED.to_string())
                }
                result = provider.complete(request, raw, inner_rx) => result,
            };
            pump.abort();

            let completion = match outcome {
                Ok(completion) => completion,
                Err(error) => {
                    /*
                      Charged for, so written down.

                      The request was accepted and the input was billed
                      the moment it was: whether the answer arrived, and
                      whether somebody pressed escape half-way through
                      it, changes nothing about that. This used to
                      return here, so an escaped turn reached neither
                      `/usage` nor the budget — and escape is pressed
                      often in agent work, which makes this the gap that
                      grew fastest on exactly the sessions somebody was
                      watching closely enough to interrupt.

                      No usage came back, so the figures are worked out
                      and the row says so. Output is left at zero: what
                      streamed before the stream stopped was shown, but
                      nothing here counted it, and a guess at it would
                      be a guess wearing a measurement's clothes.
                    */
                    self.charge(
                        ledger,
                        Kind::Turn,
                        Usage {
                            input: self.estimated() as u32,
                            output: 0,
                            cached: None,
                            write: None,
                        },
                        true,
                        0,
                        0,
                        take(&mut picker_cost),
                        started.elapsed().as_millis() as u32,
                    );
                    let _ = events.send(TurnEvent::Failed {
                        error: error.clone(),
                    });
                    return Err(error);
                }
            };

            // Measured around the model call alone. Mixing the tools' time
            // into it would hide which half of a slow turn was slow, and
            // they are slow for entirely different reasons.
            let model_ms = started.elapsed().as_millis() as u32;

            if completion.tool_calls.is_empty() {
                // The router's bill, if there was one, goes on the
                // first turn it paid for and then stops — it is
                // charged once per message, not once per step.
                self.record(ledger, &completion, model_ms, 0, take(&mut picker_cost), &events);
                self.history.push(Message::assistant(completion.content));

                /*
                  A task boundary: the model asked for no tools, so it is
                  not holding anything half-finished. The only safe
                  moment to rewrite the conversation underneath it, and
                  the reason compaction lives here rather than in a
                  timer.
                */
                /*
                  The plan is drawn before the spinner, not after it.

                  A conversation whose weight is in the two turns kept
                  verbatim stays over the threshold after compacting,
                  so `should_compact` is true again at the next
                  boundary, and the one after that. Announcing first
                  and finding out second would put "Summarising the
                  conversation so far…" on screen every turn for the
                  rest of the session, each time followed by nothing.
                */
                if self.should_compact() && self.plan().runnable() {
                    let _ = events.send(TurnEvent::Compacting);
                    // A summary that could not be made is not a failed
                    // turn: the answer above it is still the answer, and
                    // the next turn is merely expensive.
                    if let Ok(Some(done)) = self.compact(provider, None, ledger).await {
                        let _ = events.send(TurnEvent::Compacted {
                            messages: done.messages,
                            reclaimed: done.reclaimed,
                            summary: done.summary,
                        });
                    }
                }

                /*
                  The plan, checked at the one moment it is worth
                  checking: the model has stopped asking for tools, so
                  whatever it was going to do about the list, it has
                  done.
                */
                let open = self.plan_open();
                if let Some(first) = open.first() {
                    let _ = events.send(TurnEvent::PlanOpen {
                        open: open.len() as u32,
                        first: first.clone(),
                    });
                }

                let _ = events.send(TurnEvent::Finished {
                    reason: completion.finish_reason,
                });
                return Ok(());
            }

            self.history.push(Message::assistant_calling(
                completion.content.clone(),
                completion.tool_calls.clone(),
            ));

            let mut biggest = 0u32;
            // Exa bills per call, and so does the router. Summed here
            // because this is the only place that sees every charge in
            // a turn.
            let mut tool_cost = take(&mut picker_cost);
            /*
              Escape has to land during a tool, not only between two.

              This used to check `cancel` before each call and then
              await the call itself with nothing watching, so pressing
              Escape during `npm test` did nothing for two minutes —
              the window said it had interrupted and the agent carried
              on. A `select` on the same receiver makes the wait
              interruptible.

              What it does **not** do is reach into the tool: an
              abandoned `bash` keeps running until it finishes or the
              window closes, because the child belongs to the shell and
              not to this loop. The turn stops waiting for it, which is
              the half that was broken.
            */
            let mut interrupted = cancel.try_recv().is_ok();
            for batch in batches(&completion.tool_calls) {
                if interrupted {
                    /*
                      Every remaining call is answered, not just the one
                      that was in flight.

                      The assistant message above carries all of them,
                      and a call with no result is a message every
                      provider rejects — so interrupting a turn with
                      three tool calls in it used to leave a
                      conversation that could not be continued at all.
                    */
                    for call in batch {
                        self.history.push(Message::tool_result(&call.id, INTERRUPTED));
                    }
                    continue;
                }

                /*
                  One batch, awaited together.

                  A batch is one call in every case but a run of reads,
                  so this is the loop it replaced for everything that
                  writes, runs or asks. `join_all` keeps the results in
                  the order they were asked for, whatever order they
                  finish in — and that order is the history, which is
                  the cache prefix, so a conversation ordered by a race
                  would be a prefix that differs between two runs of the
                  same work.
                */
                let outcomes: Vec<Ran> = tokio::select! {
                    biased;
                    _ = &mut cancel => {
                        interrupted = true;
                        batch.iter().map(|_| Ran::said(INTERRUPTED)).collect()
                    }
                    done = join_all(
                        batch.iter().map(|call| self.run(call, approver, ctx, &events))
                    ) => done,
                };

                for (call, ran) in batch.iter().zip(outcomes) {
                    if interrupted {
                        // The row is still spinning in the window: say what
                        // became of it rather than leaving it there.
                        let _ = events.send(TurnEvent::ToolRefused {
                            id: call.id.clone(),
                            name: call.name.clone(),
                            reason: "Interrupted by you".into(),
                        });
                    }
                    tool_cost += ran.charged;
                    biggest = biggest.max(approx_tokens(&ran.text) as u32);
                    /*
                      The map, written here rather than inside the call.

                      One at a time and in the order the model asked,
                      which is the order the results go into the
                      history — so what the map says the conversation
                      holds is what the conversation holds, whatever
                      order a batch finished in.
                    */
                    match ran.touched {
                        Some(Touched::Read { ref path, from, to, total, stamp }) => {
                            self.files.saw(path, from, to, total, stamp)
                        }
                        Some(Touched::Wrote { ref path }) => self.files.forget(path),
                        None => {}
                    }
                    /*
                      The headline rides along into the history.

                      `as_openai` does not write it, so the request is the
                      same request. It is here for the *next* time this
                      conversation is opened: a resumed transcript draws
                      its rows from stored messages, and this is the one
                      thing it was missing to draw them the way a live
                      turn does.
                    */
                    let result = Message::tool_result(&call.id, ran.text);
                    self.history.push(match ran.headline {
                        Some(headline) => result.with_headline(headline),
                        None => result,
                    });
                }
            }

            if interrupted {
                self.record(ledger, &completion, model_ms, biggest, tool_cost, &events);
                let _ = events.send(TurnEvent::Failed {
                    error: CANCELLED.into(),
                });
                return Err(CANCELLED.into());
            }

            /*
              Written once the results are in, because `largest_tool_result`
              is the early warning this row exists for — a spike in it is a
              tool misbehaving, and it is only knowable after the tools have
              run.
            */
            self.record(ledger, &completion, model_ms, biggest, tool_cost, &events);

            if let Some(cap) = max_steps {
                if step + 1 == cap {
                    let note = format!(
                        "Stopped after {cap} steps without finishing. The work so far is \
                         kept — say what to do next."
                    );
                    self.history.push(Message::assistant(note.clone()));
                    let _ = events.send(TurnEvent::Finished {
                        reason: "step_limit".into(),
                    });
                    return Ok(());
                }
            }
        }
        Ok(())
    }

    /// The real tool a made-up name was probably reaching for.
    ///
    /// Asked of the registry rather than of a table, so a tool added
    /// tomorrow is a candidate tomorrow and nothing here has to know
    /// its name.
    ///
    /// The ledger's misses are all one of two shapes: a stem of a real
    /// name (`globbing` for `glob`), or a plain synonym (`search` for
    /// `grep`, `browse` for `fetch_url`). So both are tried — prefix
    /// either way first, then a single edit — and anything further off
    /// than that gets no guess at all. A confident wrong suggestion
    /// sends the model somewhere worse than no suggestion does.
    fn nearest(name: &str) -> Option<&'static str> {
        let want = name.trim().to_ascii_lowercase();
        if want.is_empty() {
            return None;
        }
        let names: Vec<&'static str> = tools::specs().into_iter().map(|s| s.name).collect();

        // One is a stem of the other, in whichever direction.
        if let Some(hit) = names
            .iter()
            .filter(|real| real.starts_with(&want) || want.starts_with(**real))
            .min_by_key(|real| real.len().abs_diff(want.len()))
        {
            return Some(hit);
        }

        // Or one typo away. Beyond one it is guessing, so it stops.
        names
            .into_iter()
            .find(|real| Self::within_one_edit(&want, real))
    }

    /// Whether one insertion, deletion or substitution turns `a` into `b`.
    ///
    /// Not a full edit distance, because the answer is only ever used as
    /// a yes or a no at a threshold of one, and the whole table is work
    /// to compute a number that is then thrown away.
    fn within_one_edit(a: &str, b: &str) -> bool {
        let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
        if a.len().abs_diff(b.len()) > 1 {
            return false;
        }
        let (mut i, mut j, mut slipped) = (0usize, 0usize, false);
        while i < a.len() && j < b.len() {
            if a[i] == b[j] {
                i += 1;
                j += 1;
                continue;
            }
            if slipped {
                return false;
            }
            slipped = true;
            // Substitution if they are the same length, otherwise step
            // the longer one on and try to line them up again.
            match a.len().cmp(&b.len()) {
                std::cmp::Ordering::Equal => {
                    i += 1;
                    j += 1;
                }
                std::cmp::Ordering::Greater => i += 1,
                std::cmp::Ordering::Less => j += 1,
            }
        }
        // Whatever is left over is the one edit, if one is still going.
        !slipped || (i >= a.len() && j >= b.len())
    }

    /// What the plan still has open, from the conversation itself.
    ///
    /// The tool keeps no state — each call carries the whole list and the
    /// last one wins — so the last `todo_write` result in the history *is*
    /// the plan. Reading it back from there rather than keeping a copy on
    /// the session is what makes this true after a resume, after a retried
    /// turn, and after anything else that rebuilds the conversation: there
    /// is one plan, and it is the one the model is reading.
    ///
    /// Empty when there is no plan, when every step is done, and after a
    /// compaction has summarised the list away — the last of which fails
    /// quietly, which is the right way for this to fail.
    fn plan_open(&self) -> Vec<String> {
        /* Which call id was a `todo_write`, since the result only quotes an id. */
        let mut plans: BTreeSet<&str> = BTreeSet::new();
        let mut written: Option<&str> = None;
        for message in &self.history {
            for call in &message.tool_calls {
                if call.name == "todo_write" {
                    plans.insert(call.id.as_str());
                }
            }
            if let Some(id) = message.tool_call_id.as_deref() {
                if plans.contains(id) {
                    written = Some(message.content.as_str());
                }
            }
        }
        written.map(tools::todo::open_steps).unwrap_or_default()
    }

    /// One tool call: the policy, then the tool, then the event.
    ///
    /// Every path returns a string for the history, including the refusals
    /// and the failures. A tool call with no result is a malformed
    /// conversation that the next request rejects outright, so "nothing
    /// happened" still has to be said out loud.
    async fn run(
        &self,
        call: &ToolCall,
        approver: &impl Approver,
        ctx: &ToolContext,
        events: &UnboundedSender<TurnEvent>,
    ) -> Ran {
        /*
          Which tool, before whether its arguments parse.

          The other order was the obvious one and it was wrong. A model
          that asks for a tool that does not exist usually sends
          arguments to match, and those did not parse either — so the
          turn reported `browse: the arguments were not valid JSON`,
          which sends the model off to fix its JSON for a tool it is
          never going to be allowed to call. The name is the error; the
          arguments are a detail of an error that has already happened.
        */
        let Some(spec) = tools::specs().into_iter().find(|s| s.name == call.name) else {
            let error = match Self::nearest(&call.name) {
                Some(near) => format!(
                    "no tool called `{}` — did you mean `{near}`? Call one of the tools you \
                     were given; there are no others.",
                    call.name
                ),
                None => format!(
                    "no tool called `{}`. Call one of the tools you were given; there are \
                     no others.",
                    call.name
                ),
            };
            let _ = events.send(TurnEvent::ToolFailed {
                id: call.id.clone(),
                name: call.name.clone(),
                error: error.clone(),
            });
            return Ran::said(error);
        };

        let arguments = match call.parsed() {
            Ok(value) => value,
            Err(error) => {
                let _ = events.send(TurnEvent::ToolFailed {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    error: error.clone(),
                });
                return Ran::said(error);
            }
        };

        /*
          Both spellings, or this is the bug twice.

          It read `cmd` alone. A model that wrote `command` — which
          `bash.rs` accepts, and which is why `subject_of` reads both
          — produced `None` here, so the key was the bare tool name
          `bash` rather than `bash:lsof :3000`. Two things followed
          from that, and both of them are what being asked the same
          question over and over looks like: the window's key and the
          backend's key never matched, so a grant could not be found
          again; and a grant stored under `bash` would have been a
          grant covering *every* command, which is the worse of the
          two outcomes and the reason this is not fixed by keying on
          the tool name and moving on.
        */
        let command = command_of(&arguments);
        let key = approval_key(spec.name, command);

        /*
          The standing rules, which outrank everything below them.

          Three outcomes, and only one of them is new work. A `Deny` ends
          the call here — including the built-in refusal of `.env` and the
          rest, which is the whole reason this sits *above* the mode rather
          than beside it: reads are allowed in every mode, so a check that
          ran after `decide` would never have been reached for the one tool
          that most needed it.

          An `Allow` is folded into `remembered` rather than short-circuiting,
          and that is deliberate. It means "do not ask me about this", not
          "do it whatever the mode says" — so plan mode still refuses to
          write, and a rule cannot quietly undo the key somebody is holding
          down. See the header of `permissions.rs`.
        */
        let subject = subject_of(&arguments);

        /*
          The floor first, and here rather than inside the approver.

          `Approver` is a trait, and `ruling` has a default so a test harness
          need not restate that it has no rules — which means an implementor
          can decline to consult the rules at all. That is fine for *stored*
          rules, which are the user's own business, and it is not fine for
          the built-in refusal of `.env` and private keys: the first test
          written against this used an approver that said yes to everything,
          and the secret was read. Enforcement an implementor can forget is
          enforcement that gets forgotten, so this call does not go through
          the trait.
        */
        let destination = destination_of(&arguments);
        let floored: Vec<&str> = [subject.as_str(), destination.as_str()]
            .into_iter()
            .filter(|s| !s.is_empty())
            .collect();
        if let Some(why) = crate::agent::permissions::floor(spec.name, &floored) {
            let _ = events.send(TurnEvent::ToolRefused {
                id: call.id.clone(),
                name: call.name.clone(),
                reason: why.clone(),
            });
            return Ran::said(why);
        }

        let ruling = approver.ruling(spec.name, &subject);
        if let Verdict::Deny(why) = ruling {
            let _ = events.send(TurnEvent::ToolRefused {
                id: call.id.clone(),
                name: call.name.clone(),
                reason: why.clone(),
            });
            return Ran::said(why);
        }

        let remembered = approver.remembered(&key) || ruling == Verdict::Allow;

        /*
          Which grant allowed this, when one did.

          Not simply "there is a grant": the badge means *this call
          would have asked, and did not, because of something you
          said earlier*. A `read` is allowed in every mode, so a grant
          matching it changed nothing and claiming credit for it would
          make the badge noise — and the badge is only worth drawing
          while it is rare enough to notice.
        */
        let allowed_by = (remembered
            && decide(self.mode.get(), spec.class, false) == Decision::Ask)
            .then(|| key.clone());

        /*
          A rule that says `ask` has to be able to raise a card for a class
          that is normally silent — which is `read`, and which is the point
          of being able to write one. Only the `Allow` arm is rewritten: a
          refusal stays a refusal, and an `Ask` is already asking.
        */
        let decision = match decide(self.mode.get(), spec.class, remembered) {
            Decision::Allow if ruling == Verdict::Ask => Decision::Ask,
            settled => settled,
        };

        match decision {
            Decision::Allow => {}
            Decision::Refuse(why) => {
                let _ = events.send(TurnEvent::ToolRefused {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    reason: why.clone(),
                });
                return Ran::said(why);
            }
            Decision::Ask => {
                let _ = events.send(TurnEvent::NeedsApproval {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    arguments: arguments.clone(),
                    target: subject_of(&arguments),
                });
                if !approver.approve(call, &arguments).await {
                    let refused =
                        "The user declined this. Ask what to do instead, or try another way."
                            .to_string();
                    let _ = events.send(TurnEvent::ToolRefused {
                        id: call.id.clone(),
                        name: call.name.clone(),
                        reason: refused.clone(),
                    });
                    return Ran::said(refused);
                }
            }
        }

        /*
          Off the async thread.

          Every tool here does blocking work — a walk, a write, a process,
          and now a round trip to the window's language server that can
          wait thirty seconds for a cold `rust-analyzer`. Running that on a
          runtime worker would stall every other task in the process,
          including the command that delivers the answer it is waiting for,
          which deadlocks rather than merely stalling.
        */
        /*
          What it is about to do, now that the arguments have arrived.

          The row has been on screen since the model said "bash",
          with a verb and nothing beside it. For a command that runs
          for two minutes that is two minutes of a spinner that could
          have been saying what it is building and why.
        */
        let _ = events.send(TurnEvent::ToolRunning {
            id: call.id.clone(),
            name: call.name.clone(),
            target: subject_of(&arguments),
            why: arguments
                .get("why")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .trim()
                .to_string(),
            allowed_by,
        });

        /*
          Already here, and still true?

          A tool result is re-sent on every later turn until the session
          ends, so a file read twice is two copies of the same text in
          every request from then on. The second copy answers nothing
          the first did not — unless the file has moved, which is what
          the stamp is for.

          Below the policy rather than above it: everything that would
          refuse this call still refuses it, and a range the model has
          already been shown is not a way around `.env`.
        */
        if let Some(held) = self.held(ctx, spec.name, &arguments) {
            let _ = events.send(TurnEvent::ToolFinished {
                id: call.id.clone(),
                name: call.name.clone(),
                headline: held.headline.clone().unwrap_or_default(),
                text: held.text.clone(),
                detail: None,
                tokens: approx_tokens(&held.text),
            });
            return held;
        }

        let dispatch = {
            /*
              The context, plus somewhere to put output as it appears.

              Bound per call because it carries the call's id: the
              window has to know which row a line belongs to, and the
              tool knows nothing about rows.
            */
            let ctx = ctx.clone().with_progress(Arc::new(Reporter {
                id: call.id.clone(),
                events: events.clone(),
            }));
            let name = call.name.clone();
            let arguments = arguments.clone();
            tokio::task::spawn_blocking(move || tools::call(&ctx, &name, &arguments)).await
        };
        let outcome = match dispatch {
            Ok(result) => result,
            Err(error) => Err(format!("{}: the tool did not finish ({error})", call.name)),
        };

        match outcome {
            Ok(out) => {
                let text = out.text();
                let _ = events.send(TurnEvent::ToolFinished {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    /*
                      Which line of `text` is the summary, said rather
                      than left to be worked out.

                      The window used to take the first line for the row
                      and start the body at the second, which is right
                      for a tool that opens with a summary and silently
                      deletes a line from the five that do not.
                    */
                    headline: out.headline.clone(),
                    text: text.clone(),
                    detail: out.detail.clone(),
                    tokens: approx_tokens(&text),
                });
                /* What the tool itself charged, if it charges. */
                let charged = out
                    .detail
                    .as_ref()
                    .and_then(|d| d.get("costUsd"))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.0);
                let touched = Self::touched(&call.name, ctx, &arguments, &out);
                Ran {
                    text,
                    headline: Some(out.headline),
                    charged,
                    touched,
                }
            }
            Err(error) => {
                let _ = events.send(TurnEvent::ToolFailed {
                    id: call.id.clone(),
                    name: call.name.clone(),
                    error: error.clone(),
                });
                Ran::said(error)
            }
        }
    }

    /// The answer to a read this conversation can already answer, or
    /// `None` if it cannot.
    ///
    /// Only `read` is deduplicated, and deliberately only `read`. A
    /// `grep` answers a question rather than handing over a range, and
    /// `ls` describes a folder that anything at all may have changed;
    /// neither has a stamp that means what this one means.
    ///
    /// The sentence costs about twenty tokens against the eight hundred
    /// a two-hundred-line read costs — and it saves them on every turn
    /// after this one too, which is where almost all of the money is.
    fn held(&self, ctx: &ToolContext, name: &str, arguments: &Value) -> Option<Ran> {
        if name != "read" {
            return None;
        }
        let raw = arguments.get("path").and_then(Value::as_str)?;
        let path = ctx.resolve(raw).ok()?;
        let shown = ctx.display(&path);
        let stamp = files::Stamp::of(&path)?;

        /*
          The same default the tool itself applies, imported rather
          than restated.

          Two copies of it would drift, and one direction of that drift
          is dangerous: a smaller number here than there would answer
          "you already have this" to a call asking for more than the
          conversation holds.
        */
        let from = arguments
            .get("offset")
            .and_then(Value::as_u64)
            .unwrap_or(1)
            .max(1) as usize;
        let limit = arguments
            .get("limit")
            .and_then(Value::as_u64)
            .unwrap_or(tools::read::DEFAULT_LIMIT as u64) as usize;
        let to = from.saturating_add(limit).saturating_sub(1);

        let (start, end) = self.files.already(&shown, from, to, stamp)?;
        let text = format!(
            "read: {shown} lines {start}–{end} are already in this conversation, unchanged. \
             Look above rather than reading them again."
        );
        Some(Ran {
            headline: Some(format!("{shown} already in context")),
            text,
            charged: 0.0,
            touched: None,
        })
    }

    /// What a finished call did to the files the conversation holds.
    ///
    /// Read from the tool's own `detail` rather than worked out again
    /// here: `read` already knows which lines it returned, and a second
    /// calculation of that is a second thing to get wrong — it would
    /// have to repeat the clamping, the end-of-file truncation and the
    /// defaults, and a map that disagreed with the tool by one line
    /// would hand the model a sentence where it wanted the code.
    fn touched(name: &str, ctx: &ToolContext, arguments: &Value, out: &tools::ToolOutput) -> Option<Touched> {
        let class = class_of(name)?;
        if class == tools::Class::Read {
            if name != "read" {
                return None;
            }
            let detail = out.detail.as_ref()?;
            let path = detail.get("path").and_then(Value::as_str)?.to_string();
            let from = detail.get("from").and_then(Value::as_u64)? as usize;
            let to = detail.get("to").and_then(Value::as_u64)? as usize;
            let total = detail.get("total").and_then(Value::as_u64)? as usize;
            let stamp = files::Stamp::of(&ctx.resolve(&path).ok()?)?;
            return Some(Touched::Read { path, from, to, total, stamp });
        }

        /*
          Everything that is not a read may have changed a file, and the
          ones that name a path say which.

          `bash` does not, and that is the case the stamp exists for —
          `sed -i` moves the modified time, and the next read finds a
          file it no longer recognises. This half is for the change too
          quick and too neat for a stamp to catch: an `edit` inside one
          millisecond that leaves the length alone.
        */
        let path = arguments.get("path").and_then(Value::as_str)?;
        Some(Touched::Wrote {
            path: ctx.display(&ctx.resolve(path).ok()?),
        })
    }

    /// Writes the turn down and tells the window what it cost.
    fn record(
        &mut self,
        ledger: Option<&Ledger>,
        completion: &crate::agent::provider::Completion,
        wall_ms: u32,
        largest_tool_result: u32,
        tool_cost_usd: f64,
        events: &UnboundedSender<TurnEvent>,
    ) {
        /*
          An endpoint that reported nothing still charged for the turn.

          So the figures are worked out here rather than left at zero,
          and the row says they were. The estimate is deliberately the
          same `approx_tokens` walk `/context` draws — one arithmetic for
          what the conversation weighs, so the guess and the picture
          cannot disagree — plus what this turn's answer came to.

          It is a floor, not a reading. Tool schemas and the system
          prompt are in `estimated()`; what is not is whatever the
          endpoint adds that nobody can see.
        */
        let (usage, estimated) = match completion.usage {
            Some(measured) => (measured, false),
            None => (
                Usage {
                    input: self.estimated() as u32,
                    output: approx_tokens(&completion.content) as u32
                        + completion
                            .tool_calls
                            .iter()
                            .map(|call| approx_tokens(&call.arguments) + approx_tokens(&call.name))
                            .sum::<usize>() as u32,
                    // Not `Some(0)`: nothing measured whether it cached.
                    cached: None,
                    write: None,
                },
                true,
            ),
        };

        // Both before the event, so what the window is told and what the
        // budget check reads are the same numbers.
        self.context_used = usage.input + usage.output;
        let cost = self.charge(
            ledger,
            Kind::Turn,
            usage,
            estimated,
            completion.tool_calls.len() as u32,
            largest_tool_result,
            tool_cost_usd,
            wall_ms,
        );

        let _ = events.send(TurnEvent::Turn {
            input: usage.input,
            cached: usage.cached,
            output: usage.output,
            cost_usd: cost,
            message: self.message,
            spent: self.spent,
            hit_rate: usage.hit_rate(),
            estimated,
            context_percent: self.context_percent(),
        });
    }

    /// The one place a row is written and `spent` moves.
    ///
    /// Three callers, and only one of them is a turn. The other two —
    /// summarising and naming — were making full model requests and
    /// throwing the answer's `usage` away, so they reached neither
    /// `/usage` nor the budget. Shared rather than copied because the
    /// failure they had in common was *being forgotten*, and a second
    /// copy of this is a fourth caller waiting to forget again.
    ///
    /// Returns the cost, which the caller reports however it reports
    /// things.
    #[allow(clippy::too_many_arguments)]
    fn charge(
        &mut self,
        ledger: Option<&Ledger>,
        kind: Kind,
        usage: Usage,
        estimated: bool,
        tool_calls: u32,
        largest_tool_result: u32,
        tool_cost_usd: f64,
        wall_ms: u32,
    ) -> f64 {
        /*
          Only a turn has a step number.

          A summary is not the third round trip of anything — it is its
          own request, made between messages — and numbering it would
          put it in the middle of a count it does not belong to.
        */
        let step = matches!(kind, Kind::Turn).then_some(self.step);
        let cost = ledger
            .and_then(|ledger| {
                ledger
                    .record(
                        &TurnRecord {
                            session_id: self.config.session_id.clone(),
                            surface: self.config.surface,
                            turn: self.turn,
                            step,
                            model: self.config.model.clone(),
                            kind,
                            usage,
                            estimated,
                            tool_calls,
                            tool_cost_usd,
                            largest_tool_result,
                            wall_ms,
                            /*
                              Spent here, and only by a turn.

                              The request that carried the new schema is
                              the one that paid to write the prefix again.
                              A summary in between must not take the flag
                              off it — summaries carry their own messages,
                              not this session's tools — so the `&&`
                              short-circuits and leaves it for the turn.
                            */
                            tools_changed: matches!(kind, Kind::Turn)
                                && take(&mut self.tools_changed),
                        },
                        self.config.price,
                    )
                    .ok()
            })
            .unwrap_or_else(|| self.config.price.cost(&usage));

        /*
          `spent` moves whether or not there is a ledger.

          It is what `over_budget` reads, and a budget that only works
          on installations with a writable database is not a budget.
        */
        self.spent += cost + tool_cost_usd;
        /*
          The message's own running total, which includes the asides it
          caused.

          A compaction fires because *this* message filled the window,
          so its price belongs to this message. Folding it in here is
          what lets the meter stay honest through the one pause in a
          turn that costs real money and shows nothing happening.
        */
        self.message.add(&usage, cost + tool_cost_usd);
        cost
    }

    /// Writes down a request that was not a turn.
    ///
    /// `sent` is what went up, for the case where the endpoint reported
    /// nothing back: these requests carry a clipped copy of the history
    /// rather than the history itself, so `estimated()` would be the
    /// wrong figure and the message list is the right one.
    fn record_aside(
        &mut self,
        ledger: Option<&Ledger>,
        kind: Kind,
        completion: &crate::agent::provider::Completion,
        sent: &[Message],
        wall_ms: u32,
    ) {
        let (usage, estimated) = match completion.usage {
            Some(measured) => (measured, false),
            None => (
                Usage {
                    input: weight_of(sent) as u32,
                    output: approx_tokens(&completion.content) as u32,
                    cached: None,
                    write: None,
                },
                true,
            ),
        };
        self.charge(ledger, kind, usage, estimated, 0, 0, 0.0, wall_ms);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::agent::provider::Completion;
    use serde_json::json;

    #[test]
    fn a_stem_of_a_real_name_is_pointed_at_the_real_one() {
        // From the ledger: the model asked for `globbing`.
        assert_eq!(Session::nearest("globbing"), Some("glob"));
        assert_eq!(Session::nearest("read_file"), Some("read"));
    }

    #[test]
    fn one_typo_away_is_still_a_guess_worth_making() {
        assert_eq!(Session::nearest("grap"), Some("grep"));
        assert_eq!(Session::nearest("wrte"), Some("write"));
    }

    #[test]
    fn something_nothing_like_a_tool_gets_no_guess() {
        /*
          `browse` was a real one, and there is no honest suggestion
          for it — `fetch_url` is three quarters of a different word.
          A confident wrong suggestion sends the model somewhere worse
          than no suggestion does, so past one edit it stops.
        */
        assert_eq!(Session::nearest("browse"), None);
        assert_eq!(Session::nearest("teleport"), None);
        assert_eq!(Session::nearest(""), None);
    }

    #[test]
    fn the_suggestion_comes_from_the_registry_and_not_from_a_list() {
        // A tool added tomorrow is a candidate tomorrow, with nothing
        // here needing to learn its name.
        let real: Vec<&str> = crate::agent::tools::specs().into_iter().map(|s| s.name).collect();
        for name in real {
            assert_eq!(
                Session::nearest(name),
                Some(name),
                "{name} does not find itself"
            );
        }
    }
    use std::path::PathBuf;

    /// The row's colour, answered where it is declared.
    ///
    /// The window used to work this out from a table of its own and
    /// default anything it did not recognise to "this changed
    /// something" — wrong for twelve of twenty-six tools. It is read
    /// off `ToolSpec` now, so the transcript and the permission card
    /// cannot disagree about what a call does.
    #[test]
    fn a_tool_is_classed_by_its_own_spec() {
        assert_eq!(class_of("git_log"), Some(tools::Class::Read));
        assert_eq!(class_of("edit"), Some(tools::Class::Write));
        assert_eq!(class_of("bash"), Some(tools::Class::Exec));
        assert_eq!(class_of("fetch_url"), Some(tools::Class::Net));
        // A model inventing one. The row says so rather than guessing.
        assert_eq!(class_of("summon"), None);
    }

    /// And it goes on the wire in the shape the window reads.
    #[test]
    fn the_class_is_serialised_as_the_window_spells_it() {
        let event = TurnEvent::ToolStarted {
            id: "c1".into(),
            name: "fetch_url".into(),
            class: class_of("fetch_url"),
        };
        let json = serde_json::to_value(&event).unwrap();
        assert_eq!(json["kind"], "toolStarted");
        assert_eq!(json["class"], "net");
    }
    use std::sync::Mutex;

    /// A provider that replays prepared answers, so the loop can be tested
    /// without a model — and so the awkward cases (a tool call, then a
    /// sentence) are reproducible rather than hoped for.
    struct Scripted {
        answers: Mutex<Vec<Completion>>,
        /// Every request it was handed, to assert on the prefix.
        seen: Mutex<Vec<Vec<Message>>>,
        /// And where each one asked for the prefix to be pinned.
        pinned: Mutex<Vec<Vec<Breakpoint>>>,
    }

    impl Scripted {
        fn new(answers: Vec<Completion>) -> Self {
            Self {
                answers: Mutex::new(answers),
                seen: Mutex::new(Vec::new()),
                pinned: Mutex::new(Vec::new()),
            }
        }
    }

    impl Provider for Scripted {
        async fn complete(
            &self,
            request: TurnRequest,
            _events: UnboundedSender<StreamEvent>,
            _cancel: oneshot::Receiver<()>,
        ) -> Result<Completion, String> {
            self.pinned.lock().unwrap().push(request.pins);
            self.seen.lock().unwrap().push(request.messages);
            let mut answers = self.answers.lock().unwrap();
            if answers.is_empty() {
                return Ok(Completion {
                    content: "done".into(),
                    finish_reason: "stop".into(),
                    ..Completion::default()
                });
            }
            Ok(answers.remove(0))
        }
    }

    struct Yes;
    impl Approver for Yes {
        async fn approve(&self, _call: &ToolCall, _args: &Value) -> bool {
            true
        }
        fn remembered(&self, _key: &str) -> bool {
            false
        }
    }

    struct No;
    impl Approver for No {
        async fn approve(&self, _call: &ToolCall, _args: &Value) -> bool {
            false
        }
        fn remembered(&self, _key: &str) -> bool {
            false
        }
    }

    /// Says yes to every card, and consults a real set of rules first.
    ///
    /// `Yes` with the default `ruling` is the *old* approver, and both are
    /// worth having: a test that passes with `Yes` and fails with this one
    /// has found a rule that is not being applied, which is the whole of
    /// what can go wrong here.
    struct Ruled {
        project: Vec<crate::agent::permissions::Rule>,
    }

    impl Approver for Ruled {
        async fn approve(&self, _call: &ToolCall, _args: &Value) -> bool {
            true
        }
        fn remembered(&self, _key: &str) -> bool {
            false
        }
        fn ruling(&self, tool: &str, subject: &str) -> Verdict {
            crate::agent::permissions::consult(tool, &[subject], &self.project, &[])
        }
    }

    fn scratch(name: &str) -> ToolContext {
        let dir = std::env::temp_dir().join(format!("figy-session-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/main.rs"), "fn main() {}\n").unwrap();
        ToolContext::new(std::fs::canonicalize(&dir).unwrap())
            .with_shell(std::sync::Arc::new(crate::agent::shell::SystemShell::new()))
    }

    fn config(mode: Mode) -> SessionConfig {
        SessionConfig {
            session_id: "s1".into(),
            surface: Surface::Window,
            model: "test".into(),
            price: Price { input: 3.0, cached_input: 0.3, output: 15.0 },
            mode,
            context_window: Some(200_000),
            auto_compact: Some(DEFAULT_COMPACT_PERCENT),
            budget_usd: None,
            max_steps: None,
        }
    }

    fn session(mode: Mode) -> Session {
        Session::new(config(mode), "You are a coding agent.")
    }

    fn call(name: &str, args: Value) -> ToolCall {
        ToolCall {
            id: format!("call_{name}"),
            name: name.into(),
            arguments: args.to_string(),
        }
    }

    fn answers(completions: Vec<Completion>) -> Scripted {
        Scripted::new(completions)
    }

    fn tool_turn(calls: Vec<ToolCall>) -> Completion {
        Completion {
            content: String::new(),
            tool_calls: calls,
            usage: Some(Usage { input: 1000, output: 20, cached: Some(800), write: None }),
            finish_reason: "tool_calls".into(),
        }
    }

    fn text_turn(text: &str) -> Completion {
        Completion {
            content: text.into(),
            tool_calls: Vec::new(),
            usage: Some(Usage { input: 1200, output: 40, cached: Some(1000), write: None }),
            finish_reason: "stop".into(),
        }
    }

    async fn run(
        session: &mut Session,
        provider: &Scripted,
        approver: &impl Approver,
        ctx: &ToolContext,
        ledger: Option<&Ledger>,
    ) -> (Result<(), String>, Vec<TurnEvent>) {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        let result = session
            .send(
                "do the thing",
                Vec::new(),
                Turn { provider, picker: &OfferEverything(Surface::Window), approver, ctx, ledger },
                tx,
                cancel_rx,
            )
            .await;
        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        (result, events)
    }

    #[tokio::test]
    async fn a_turn_with_no_tool_calls_ends_after_one_round_trip() {
        let ctx = scratch("plain");
        let provider = answers(vec![text_turn("Here is the answer.")]);
        let mut session = session(Mode::Ask);

        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());
        assert_eq!(provider.seen.lock().unwrap().len(), 1);
        assert!(events
            .iter()
            .any(|e| matches!(e, TurnEvent::Finished { reason } if reason == "stop")));
    }

    #[tokio::test]
    async fn a_dotenv_is_refused_even_though_reads_are_never_asked_about() {
        /*
          The bug this closes, end to end.

          `decide` allows every `read` in every mode — deliberately, because
          a card on every file read is a card nobody looks at. So the atlas
          would not embed your `.env` and the agent would read it straight
          into a request, and nothing in the window said a word. The refusal
          has to come *before* the mode is consulted, and this is the test
          that it does.
        */
        let ctx = scratch("dotenv");
        std::fs::write(ctx.root().join(".env"), "STRIPE_SECRET=sk_live_xyz\n").unwrap();

        let path = ctx.root().join(".env").to_string_lossy().to_string();
        let provider = answers(vec![
            tool_turn(vec![call("read", json!({ "path": path }))]),
            text_turn("I cannot read that one."),
        ]);
        let mut session = session(Mode::Ask);

        // `Yes` — a user who would have said yes to anything. The refusal is
        // not a card they declined; it is never put to them.
        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());

        assert!(
            events.iter().any(|e| matches!(
                e,
                TurnEvent::ToolRefused { reason, .. } if reason.contains("credentials")
            )),
            "reading .env was not refused"
        );
        assert!(
            !events.iter().any(|e| matches!(e, TurnEvent::NeedsApproval { .. })),
            "the floor is a refusal, not a question"
        );
        // And the secret never reached the conversation that gets sent.
        assert!(
            !session.history().iter().any(|m| m.content.contains("sk_live_xyz")),
            "the contents of .env reached the history"
        );
    }

    #[tokio::test]
    async fn the_example_beside_a_dotenv_can_be_read_and_written() {
        // The other side of the floor, and the one a false positive costs:
        // `.env.example` is in the repository on purpose, and adding a
        // variable to the code means adding it to the template.
        let ctx = scratch("dotenv-example");
        let path = ctx.root().join(".env.example").to_string_lossy().to_string();
        std::fs::write(&path, "STRIPE_SECRET=\n").unwrap();

        let provider = answers(vec![
            tool_turn(vec![
                call("read", json!({ "path": path })),
                call(
                    "write",
                    json!({
                        "path": path,
                        "content": "STRIPE_SECRET=\nSENTRY_DSN=\n",
                        "overwrite": true,
                    }),
                ),
            ]),
            text_turn("Added the new variable to the template."),
        ]);
        let mut session = session(Mode::AcceptEdits);

        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());
        assert!(
            !events.iter().any(|e| matches!(e, TurnEvent::ToolRefused { .. })),
            "a template was treated as a secret"
        );
        assert!(std::fs::read_to_string(ctx.root().join(".env.example"))
            .unwrap()
            .contains("SENTRY_DSN"));
    }

    #[tokio::test]
    async fn grep_does_not_quote_back_a_file_read_is_refused() {
        /*
          `grep` is the one tool the floor cannot check by its argument: it is
          given a regex, not a path, and it opens whatever the walk reaches.
          Hidden and ignored files are already skipped, which covers `.env` —
          but a `credentials.json` that somebody committed is neither, and a
          hit is a matched *line*. The filter has to be in the walk.
        */
        let ctx = scratch("grep-floor");
        std::fs::write(ctx.root().join("credentials.json"), "{\"token\":\"live_xyz\"}\n").unwrap();
        std::fs::write(ctx.root().join("server.pem"), "token = live_xyz\n").unwrap();
        std::fs::write(ctx.root().join("notes.md"), "the token is in there\n").unwrap();

        // A word in all three, so the walk reaches every one of them and the
        // only thing deciding what comes back is the floor.
        let provider = answers(vec![
            tool_turn(vec![call("grep", json!({ "pattern": "token" }))]),
            text_turn("One file."),
        ]);
        let mut session = session(Mode::Ask);

        let (result, _) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());

        let seen = session.history().iter().map(|m| m.content.clone()).collect::<String>();
        assert!(seen.contains("notes.md"), "the ordinary file was not searched");
        assert!(!seen.contains("credentials.json"), "credentials.json was quoted back");
        assert!(!seen.contains("server.pem"), "server.pem was quoted back");
    }

    #[tokio::test]
    async fn a_file_cannot_be_moved_into_being_a_dotenv() {
        // The floor reads the path a tool was given, and `move` is given two.
        // Checking only the first leaves a way to create the very file the
        // rest of this refuses to open.
        let ctx = scratch("move-to-dotenv");
        std::fs::write(ctx.root().join("notes.txt"), "ours\n").unwrap();

        let provider = answers(vec![
            tool_turn(vec![call("move", json!({ "from": "notes.txt", "to": ".env" }))]),
            text_turn("I cannot put it there."),
        ]);
        let mut session = session(Mode::Ask);

        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());
        assert!(
            events
                .iter()
                .any(|e| matches!(e, TurnEvent::ToolRefused { .. })),
            "moving a file onto .env was not refused"
        );
        assert!(!ctx.root().join(".env").exists(), "the move happened anyway");
    }

    #[tokio::test]
    async fn a_rule_that_says_ask_puts_a_card_in_front_of_a_read() {
        // The other half of being able to write a rule about reads: `ask`
        // has to be able to raise a card for a class that is normally silent.
        let ctx = scratch("ask-read");
        std::fs::create_dir_all(ctx.root().join("private")).unwrap();
        std::fs::write(ctx.root().join("private/notes.md"), "ours\n").unwrap();

        let path = ctx.root().join("private/notes.md").to_string_lossy().to_string();
        let approver = Ruled {
            project: vec![crate::agent::permissions::Rule {
                id: 1,
                tool: "read".into(),
                pattern: "**/private/**".into(),
                effect: crate::agent::permissions::Effect::Ask,
                note: None,
            }],
        };

        let provider = answers(vec![
            tool_turn(vec![call("read", json!({ "path": path }))]),
            text_turn("Read it."),
        ]);
        let mut session = session(Mode::Ask);

        let (result, events) = run(&mut session, &provider, &approver, &ctx, None).await;
        assert!(result.is_ok());
        assert!(
            events.iter().any(|e| matches!(e, TurnEvent::NeedsApproval { .. })),
            "a rule saying ask did not raise a card"
        );
    }

    #[tokio::test]
    async fn an_allow_rule_does_not_override_plan_mode() {
        /*
          An `allow` means "do not ask me about this", not "do it whatever
          the mode says". Plan mode is a key somebody is holding down, and a
          live decision beats a stored one — otherwise a rule written weeks
          ago quietly turns plan mode into a mode that writes.
        */
        let ctx = scratch("allow-vs-plan");
        let approver = Ruled {
            project: vec![crate::agent::permissions::Rule {
                id: 1,
                tool: "write".into(),
                pattern: "**".into(),
                effect: crate::agent::permissions::Effect::Allow,
                note: None,
            }],
        };

        let path = ctx.root().join("new.txt").to_string_lossy().to_string();
        let provider = answers(vec![
            tool_turn(vec![call("write", json!({ "path": path, "content": "x" }))]),
            text_turn("Planning only."),
        ]);
        let mut session = session(Mode::Plan);

        let (result, events) = run(&mut session, &provider, &approver, &ctx, None).await;
        assert!(result.is_ok());
        assert!(
            events.iter().any(|e| matches!(
                e,
                TurnEvent::ToolRefused { reason, .. } if reason.contains("Plan mode")
            )),
            "an allow rule let a write through in plan mode"
        );
        assert!(!ctx.root().join("new.txt").exists(), "plan mode wrote a file");
    }

    #[test]
    fn a_model_that_answers_with_a_title_and_nothing_else_is_taken_as_it_is() {
        assert_eq!(tidy_name("Fix the resume list titles").unwrap(), "Fix the resume list titles");
    }

    #[test]
    fn the_wrappers_a_model_puts_round_a_title_come_off() {
        assert_eq!(tidy_name("\"Fix the resume list\"").unwrap(), "Fix the resume list");
        assert_eq!(tidy_name("Title: Fix the resume list").unwrap(), "Fix the resume list");
        assert_eq!(tidy_name("**Fix the resume list**").unwrap(), "Fix the resume list");
        assert_eq!(tidy_name("Fix the resume list.").unwrap(), "Fix the resume list");
    }

    #[test]
    fn a_sentence_where_a_title_was_asked_for_is_not_a_title() {
        /*
          The case that matters: a model that opens with "Sure, here
          are a few ideas…" would otherwise become the name of the
          conversation, which is worse than the first thing the person
          typed. Refused, and the caller keeps what it had.
        */
        assert!(tidy_name(
            "Sure! Here are a few options you might like for naming this conversation:"
        )
        .is_none());
        assert!(tidy_name("   ").is_none());
        assert!(tidy_name("").is_none());
    }

    #[tokio::test]
    async fn the_first_thing_asked_names_the_conversation_before_the_turn_can_fail() {
        let ctx = scratch("named-early");
        let provider = answers(vec![text_turn("Here is the answer.")]);
        let mut session = session(Mode::Ask);

        let (result, _) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());
        assert_eq!(session.name(), Some("do the thing"));
    }

    #[tokio::test]
    async fn the_model_is_asked_for_a_name_once_and_its_answer_is_kept() {
        let ctx = scratch("named-by-model");
        let provider = answers(vec![
            text_turn("Here is the answer."),
            // The naming request, which is the second thing this
            // provider is asked for.
            text_turn("Fix the resume list titles"),
        ]);
        let mut session = session(Mode::Ask);

        let (result, _) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());

        assert!(session.wants_a_name(), "one user message in, nothing has named it yet");
        session.name_it(&provider, None).await;
        assert_eq!(session.name(), Some("Fix the resume list titles"));

        // And not again: the flag is what stops a failed naming
        // request being retried on every turn for the rest of the
        // conversation.
        assert!(!session.wants_a_name());
    }

    #[tokio::test]
    async fn a_name_the_model_will_not_give_leaves_the_one_it_had() {
        let ctx = scratch("named-badly");
        let provider = answers(vec![
            text_turn("Here is the answer."),
            text_turn("Sure! Here are some names you might consider for this conversation:"),
        ]);
        let mut session = session(Mode::Ask);

        let (result, _) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());
        session.name_it(&provider, None).await;

        assert_eq!(session.name(), Some("do the thing"));
    }

    #[tokio::test]
    async fn a_name_somebody_typed_is_the_one_that_is_kept() {
        let ctx = scratch("renamed");
        let provider = answers(vec![text_turn("Here is the answer.")]);
        let mut session = session(Mode::Ask);
        let (_, _) = run(&mut session, &provider, &Yes, &ctx, None).await;

        session.rename("  The Linux build  ");
        assert_eq!(session.name(), Some("The Linux build"));
        assert_eq!(session.snapshot("/repo").title(), "The Linux build");

        // Blank is not a rename. The way back to the old name is not a
        // row with nothing on it.
        session.rename("   ");
        assert_eq!(session.name(), Some("The Linux build"));
    }

    #[tokio::test]
    async fn a_tool_call_runs_and_the_loop_goes_round_again() {
        let ctx = scratch("tool");
        let provider = answers(vec![
            tool_turn(vec![call("read", json!({ "path": "src/main.rs" }))]),
            text_turn("It is an empty main."),
        ]);
        let mut session = session(Mode::Ask);

        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());
        assert_eq!(provider.seen.lock().unwrap().len(), 2);
        assert!(events.iter().any(|e| matches!(
            e,
            TurnEvent::ToolFinished { name, text, .. } if name == "read" && text.contains("fn main")
        )));
    }

    /// The to-do bug, from the loop's side: the model writes a plan, works
    /// part of the way down it, and answers. Nothing used to look at the
    /// list again, so the window went on showing a plan the work had moved
    /// past.
    #[tokio::test]
    async fn a_turn_that_ends_with_steps_open_says_so_before_it_finishes() {
        let ctx = scratch("plan-open");
        let provider = answers(vec![
            tool_turn(vec![call(
                "todo_write",
                json!({ "items": [
                    { "text": "read the handler", "status": "done" },
                    { "text": "add the timeout", "status": "running" },
                    { "text": "test it", "status": "pending" },
                ] }),
            )]),
            text_turn("Done — the timeout is in."),
        ]);
        let mut session = session(Mode::Ask);

        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());

        let open = events
            .iter()
            .find_map(|e| match e {
                TurnEvent::PlanOpen { open, first } => Some((*open, first.clone())),
                _ => None,
            })
            .expect("a plan with two steps left in it should say so");
        assert_eq!(open, (2, "add the timeout".to_string()));

        // Before `Finished`, so the window marks the plan it is about to
        // stop drawing a spinner over.
        let order: Vec<&str> = events
            .iter()
            .filter_map(|e| match e {
                TurnEvent::PlanOpen { .. } => Some("open"),
                TurnEvent::Finished { .. } => Some("finished"),
                _ => None,
            })
            .collect();
        assert_eq!(order, vec!["open", "finished"]);
    }

    #[tokio::test]
    async fn a_plan_the_model_finished_says_nothing_at_the_end_of_the_turn() {
        let ctx = scratch("plan-done");
        let provider = answers(vec![
            tool_turn(vec![call(
                "todo_write",
                json!({ "items": [{ "text": "read the handler", "status": "done" }] }),
            )]),
            text_turn("That was all of it."),
        ]);
        let mut session = session(Mode::Ask);

        let (_, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(!events.iter().any(|e| matches!(e, TurnEvent::PlanOpen { .. })));
    }

    #[tokio::test]
    async fn a_turn_with_no_plan_at_all_says_nothing_about_one() {
        let ctx = scratch("no-plan");
        let provider = answers(vec![text_turn("It is an empty main.")]);
        let mut session = session(Mode::Ask);

        let (_, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(!events.iter().any(|e| matches!(e, TurnEvent::PlanOpen { .. })));
    }

    /// The last list wins, because that is what the tool promises.
    #[tokio::test]
    async fn the_plan_that_is_read_is_the_last_one_written() {
        let ctx = scratch("plan-latest");
        let provider = answers(vec![
            tool_turn(vec![call(
                "todo_write",
                json!({ "items": [
                    { "text": "one", "status": "running" },
                    { "text": "two", "status": "pending" },
                ] }),
            )]),
            tool_turn(vec![call(
                "todo_write",
                json!({ "items": [
                    { "text": "one", "status": "done" },
                    { "text": "two", "status": "running" },
                ] }),
            )]),
            text_turn("Nearly there."),
        ]);
        let mut session = session(Mode::Ask);

        let (_, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        let open = events.iter().find_map(|e| match e {
            TurnEvent::PlanOpen { open, first } => Some((*open, first.clone())),
            _ => None,
        });
        assert_eq!(open, Some((1, "two".to_string())));
    }

    #[tokio::test]
    async fn every_tool_call_gets_a_result_in_the_history() {
        // A call with no result is a conversation the next request rejects,
        // so refusals and failures are still answers.
        let ctx = scratch("paired");
        let provider = answers(vec![
            tool_turn(vec![
                call("read", json!({ "path": "src/nope.rs" })),
                call("edit", json!({ "path": "src/main.rs", "old": "x", "new": "y" })),
            ]),
            text_turn("Neither worked."),
        ]);
        let mut session = session(Mode::Ask);
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let calls: usize = session
            .history()
            .iter()
            .map(|m| m.tool_calls.len())
            .sum();
        let results = session
            .history()
            .iter()
            .filter(|m| m.role == Role::Tool)
            .count();
        assert_eq!(calls, results, "every call must have exactly one result");
    }

    #[tokio::test]
    async fn plan_mode_refuses_an_edit_without_asking_and_without_writing() {
        let ctx = scratch("plan");
        let before = std::fs::read_to_string(ctx.root().join("src/main.rs")).unwrap();
        let provider = answers(vec![
            tool_turn(vec![call(
                "edit",
                json!({ "path": "src/main.rs", "old": "fn main", "new": "fn nope" }),
            )]),
            text_turn("Here is the plan instead."),
        ]);
        let mut session = session(Mode::Plan);

        let (_, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolRefused { reason, .. } if reason.contains("Plan mode"))));
        assert_eq!(
            std::fs::read_to_string(ctx.root().join("src/main.rs")).unwrap(),
            before
        );
    }

    /*
      Switching model mid-conversation changes what a turn costs.

      The provider was always rebuilt from the settings each turn, so
      the *answers* came from the new model straight away. The prices
      did not follow, and a session that moved from a cheap model to an
      expensive one went on reporting the cheap one's numbers — the
      exact failure the ledger exists to catch.
    */
    #[tokio::test]
    async fn a_session_switched_to_another_model_is_costed_at_the_new_one() {
        let ctx = scratch("switch");
        let ledger = Ledger::in_memory().unwrap();
        let mut session = session(Mode::Ask);

        let cheap = answers(vec![text_turn("one")]);
        run(&mut session, &cheap, &Yes, &ctx, Some(&ledger)).await.0.unwrap();
        let after_cheap = session.spent();
        let against_the_old = session.context_percent().unwrap();

        session.use_model(
            "expensive".into(),
            Price { input: 300.0, cached_input: 30.0, output: 1500.0 },
            Some(400_000),
        );
        // The same conversation, against a window twice the size, reads
        // as half as full. Asserted as a comparison rather than as a
        // figure: what this test is about is that the window moved with
        // the model, and pinning a percentage here would pin the fake
        // provider's invented usage instead.
        let against_the_new = session.context_percent().unwrap();
        assert!(
            against_the_new < against_the_old,
            "the window it is measured against is the new model's \
             ({against_the_old}% of 200k, {against_the_new}% of 400k)"
        );
        let dear = answers(vec![text_turn("two")]);
        run(&mut session, &dear, &Yes, &ctx, Some(&ledger)).await.0.unwrap();

        let second = session.spent() - after_cheap;
        assert!(
            second > after_cheap * 50.0,
            "the second turn is costed at the new model's prices, not the old ones"
        );
    }

    /*
      A conversation survives the process it was had in.

      The snapshot is what goes to disk and the resume is what comes
      back; what this asserts is the join between them. The system
      prompt comes from the row rather than from the caller, because it
      is both part of the cached prefix and part of what the model was
      told it was doing — rewriting it on the way back in would be
      editing history.
    */
    /*
      The test that was missing, which is why this shipped broken.

      Pictures reached the command, were checked against the model's
      `vision` flag, and were then dropped: the user message was
      built from the words alone. Every surface of it looked right —
      the chip was in the transcript, the attachment was in the
      request — and the only symptom was a model saying it could not
      see an image that was, as far as anybody could tell, attached.

      So this asserts the end of the chain rather than the middle:
      what the provider is actually handed.
    */
    #[tokio::test]
    async fn a_picture_attached_to_a_message_reaches_the_provider() {
        let ctx = scratch("images");
        let provider = answers(vec![text_turn("A login form.")]);
        let mut session = session(Mode::Ask);

        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_cancel, cancel_rx) = oneshot::channel();
        session
            .send(
                "summarise this",
                vec![Image {
                    mime: "image/png".into(),
                    data: "iVBORw0KGgo=".into(),
                }],
                Turn {
                    provider: &provider,
                    picker: &OfferEverything(Surface::Window),
                    approver: &Yes,
                    ctx: &ctx,
                    ledger: None,
                },
                tx,
                cancel_rx,
            )
            .await
            .unwrap();

        // In the history, so it is re-sent on every later turn.
        let asked = &session.history()[0];
        assert_eq!(asked.images.len(), 1);

        // And on the wire, which is the part that was broken: the
        // parts array rather than a bare string.
        let sent = provider.seen.lock().unwrap().clone();
        let user = sent[0]
            .iter()
            .find(|m| m.role == Role::User)
            .expect("a user message")
            .as_openai();
        let parts = user["content"]
            .as_array()
            .expect("an array — a string here is the bug this exists for");
        assert_eq!(parts[0]["type"], "text");
        assert_eq!(parts[1]["image_url"]["url"], "data:image/png;base64,iVBORw0KGgo=");
    }

    #[tokio::test]
    async fn a_resumed_session_carries_its_history_its_prompt_and_its_spend() {
        let ctx = scratch("resume");
        let provider = answers(vec![
            tool_turn(vec![call("read", json!({ "path": "src/main.rs" }))]),
            text_turn("It prints nothing."),
        ]);
        let mut session = session(Mode::AcceptEdits);
        let ledger = Ledger::in_memory().unwrap();
        let (result, _) = run(&mut session, &provider, &Yes, &ctx, Some(&ledger)).await;
        result.unwrap();

        let snapshot = session.snapshot("/repo");
        assert!(snapshot.spent > 0.0, "the turn cost something");
        assert_eq!(snapshot.root, "/repo");

        // A different prompt and a different price, as a later launch
        // would have: the row's prompt must win, the new price must.
        let resumed = Session::resume(
            SessionConfig {
                session_id: "ignored".into(),
                surface: Surface::Panel,
                model: "test".into(),
                price: Price { input: 1.0, cached_input: 0.1, output: 5.0 },
                mode: Mode::Ask,
                context_window: Some(200_000),
                auto_compact: Some(DEFAULT_COMPACT_PERCENT),
                budget_usd: Some(10.0),
                max_steps: None,
            },
            snapshot.clone(),
        );

        assert_eq!(resumed.history(), session.history());
        assert_eq!(resumed.spent(), session.spent());
        assert_eq!(resumed.id(), "s1", "the row's id, not the caller's");
        assert_eq!(
            resumed.messages()[0],
            Message::system("You are a coding agent."),
            "the prompt the conversation actually ran under"
        );
    }

    /*
      The mode is the window's, read fresh each message.

      It used to be read once, at construction, so a conversation that
      began in `ask` stayed in `ask` for ever and shift+tab moved a
      label and nothing else. The test switches a live session into plan
      mode and expects the next edit to be refused.
    */
    #[tokio::test]
    async fn a_mode_set_after_the_session_began_is_the_one_that_applies() {
        let ctx = scratch("mode-change");
        let before = std::fs::read_to_string(ctx.root().join("src/main.rs")).unwrap();
        let provider = answers(vec![
            tool_turn(vec![call(
                "edit",
                json!({ "path": "src/main.rs", "old": "fn main", "new": "fn nope" }),
            )]),
            text_turn("Here is the plan instead."),
        ]);
        let mut session = session(Mode::AcceptEdits);
        session.set_mode(Mode::Plan);

        let (_, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(events
            .iter()
            .any(|e| matches!(e, TurnEvent::ToolRefused { reason, .. } if reason.contains("Plan mode"))));
        assert_eq!(
            std::fs::read_to_string(ctx.root().join("src/main.rs")).unwrap(),
            before
        );
    }

    #[tokio::test]
    async fn a_declined_edit_changes_nothing_and_tells_the_model_so() {
        let ctx = scratch("declined");
        let before = std::fs::read_to_string(ctx.root().join("src/main.rs")).unwrap();
        let provider = answers(vec![
            tool_turn(vec![call(
                "edit",
                json!({ "path": "src/main.rs", "old": "fn main", "new": "fn other" }),
            )]),
            text_turn("Understood."),
        ]);
        let mut session = session(Mode::Ask);

        let (_, events) = run(&mut session, &provider, &No, &ctx, None).await;
        assert!(events.iter().any(|e| matches!(e, TurnEvent::NeedsApproval { .. })));
        assert!(events.iter().any(|e| matches!(e, TurnEvent::ToolRefused { .. })));
        assert_eq!(
            std::fs::read_to_string(ctx.root().join("src/main.rs")).unwrap(),
            before
        );
    }

    #[tokio::test]
    async fn reading_is_never_put_to_the_user() {
        let ctx = scratch("silent-read");
        let provider = answers(vec![
            tool_turn(vec![call("read", json!({ "path": "src/main.rs" }))]),
            text_turn("ok"),
        ]);
        let mut session = session(Mode::Ask);

        let (_, events) = run(&mut session, &provider, &No, &ctx, None).await;
        assert!(!events.iter().any(|e| matches!(e, TurnEvent::NeedsApproval { .. })));
    }

    #[tokio::test]
    async fn the_system_prompt_is_the_same_bytes_on_every_turn() {
        // The cache is a prefix match. This test is the whole argument.
        let ctx = scratch("prefix");
        let provider = answers(vec![
            tool_turn(vec![call("read", json!({ "path": "src/main.rs" }))]),
            tool_turn(vec![call("grep", json!({ "pattern": "main" }))]),
            text_turn("done"),
        ]);
        let mut session = session(Mode::Ask);
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let seen = provider.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        let first = seen[0][0].clone();
        for request in seen.iter() {
            assert_eq!(request[0], first, "the system message moved");
        }
    }

    #[tokio::test]
    async fn the_seed_rides_on_the_first_user_message_and_not_in_the_prefix() {
        /*
          The map seed's cache-prefix guard, and the one most likely to catch
          a mistake that is otherwise invisible.

          "indexed 4 min ago" is a different string every minute. In the
          system prompt it would invalidate the whole cached prefix on every
          turn, and nothing on screen would ever say so — the only symptom is
          a bill. So it goes past the breakpoint, in the first user message,
          and this asserts both halves of that.
        */
        let ctx = scratch("seed");
        let provider = answers(vec![
            tool_turn(vec![call("read", json!({ "path": "src/main.rs" }))]),
            text_turn("done"),
        ]);
        let mut session = session(Mode::Ask).with_seed("atlas: 1,204 files · indexed 4 min ago");
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let seen = provider.seen.lock().unwrap();
        for request in seen.iter() {
            assert!(
                !request[0].content.contains("indexed"),
                "a volatile fact reached the frozen prefix: {:?}",
                request[0].content
            );
        }
        // And it did arrive, above the person's own words.
        let user = &seen[0][1];
        assert_eq!(user.role, Role::User);
        assert!(user.content.starts_with("atlas: 1,204 files"), "{:?}", user.content);
        assert!(user.content.ends_with("do the thing"), "{:?}", user.content);
    }

    #[tokio::test]
    async fn ten_turns_with_a_card_and_a_seed_still_cache_on_every_one() {
        /*
          The measurable form of "the hit rate is unchanged".

          A cache hit is a byte-for-byte prefix match, so what has to hold
          across ten turns is that the system message never moves and that
          nothing volatile gets into it. The card is in the prefix because it
          is structural; the seed is not, because it is not. This asserts
          both over a session long enough that a per-turn mistake would have
          shown up nine times.
        */
        let card = "## This project\n\nfigy-term — 496 files.\nLanguages   rust 198 · typescript 142\n";
        let ctx = scratch("ten-turns");
        let mut answers_script = Vec::new();
        for _ in 0..9 {
            answers_script.push(tool_turn(vec![call(
                "read",
                json!({ "path": "src/main.rs" }),
            )]));
        }
        answers_script.push(text_turn("done"));

        let provider = answers(answers_script);
        let mut session = Session::new(
            SessionConfig {
                session_id: "s1".into(),
                surface: Surface::Window,
                model: "test".into(),
                price: Price { input: 3.0, cached_input: 0.3, output: 15.0 },
                mode: Mode::Ask,
                context_window: Some(200_000),
                auto_compact: Some(DEFAULT_COMPACT_PERCENT),
                budget_usd: None,
                max_steps: Some(12),
            },
            format!("You are a coding agent.\n\n---\n\n{card}"),
        )
        .with_seed("git: on main\natlas: 496 files · 5,242 symbols · indexed 4 min ago");

        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let seen = provider.seen.lock().unwrap();
        assert_eq!(seen.len(), 10, "the script did not run ten turns");

        let prefix = seen[0][0].clone();
        for (turn, request) in seen.iter().enumerate() {
            assert_eq!(request[0], prefix, "the prefix moved on turn {turn}");
            assert!(
                request[0].content.contains("figy-term — 496 files"),
                "the card fell out of the prefix on turn {turn}"
            );
            assert!(
                !request[0].content.contains("ago") && !request[0].content.contains("on main"),
                "a volatile fact reached the prefix on turn {turn}"
            );
        }

        // Exactly one message in the whole conversation carries the seed.
        let carrying = seen
            .last()
            .unwrap()
            .iter()
            .filter(|message| message.content.contains("indexed 4 min ago"))
            .count();
        assert_eq!(carrying, 1, "{carrying} messages carry the seed");
    }

    #[tokio::test]
    async fn the_seed_is_attached_once_and_not_to_every_message() {
        // History is append-only, so a seed re-sent per turn would leave a
        // long conversation carrying a dozen freshness lines, most of them
        // contradicting each other.
        let ctx = scratch("seed-once");
        let provider = answers(vec![text_turn("one"), text_turn("two")]);
        let mut session = session(Mode::Ask).with_seed("atlas: indexed 4 min ago");

        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let seen = provider.seen.lock().unwrap();
        let seeds = seen
            .last()
            .unwrap()
            .iter()
            .filter(|message| message.content.contains("atlas:"))
            .count();
        assert_eq!(seeds, 1, "the seed was attached {seeds} times");
    }

    #[tokio::test]
    async fn an_empty_seed_adds_nothing_at_all() {
        // A project with no index must not produce a user message that opens
        // with a blank line.
        let ctx = scratch("seed-empty");
        let provider = answers(vec![text_turn("ok")]);
        let mut session = session(Mode::Ask).with_seed("   ");
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let seen = provider.seen.lock().unwrap();
        assert_eq!(seen[0][1].content, "do the thing");
    }

    #[tokio::test]
    async fn history_only_ever_grows_and_earlier_messages_are_untouched() {
        let ctx = scratch("append");
        let provider = answers(vec![
            tool_turn(vec![call("read", json!({ "path": "src/main.rs" }))]),
            text_turn("done"),
        ]);
        let mut session = session(Mode::Ask);
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let seen = provider.seen.lock().unwrap();
        let (first, second) = (&seen[0], &seen[1]);
        assert!(second.len() > first.len());
        for (a, b) in first.iter().zip(second.iter()) {
            assert_eq!(a, b, "an earlier message was rewritten");
        }
    }

    #[tokio::test]
    async fn a_malformed_tool_call_is_answered_rather_than_fatal() {
        let ctx = scratch("malformed");
        let bad = ToolCall {
            id: "c1".into(),
            name: "read".into(),
            arguments: "{not json".into(),
        };
        let provider = answers(vec![tool_turn(vec![bad]), text_turn("I will try again.")]);
        let mut session = session(Mode::Ask);

        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());
        assert!(events.iter().any(|e| matches!(e, TurnEvent::ToolFailed { .. })));
    }

    /*
      The meter's figure is the message's, not the last step's.

      `TurnEvent::Turn` fires once per round trip. The window used to
      take the latest and show it, so a message that made twelve
      requests displayed the twelfth — which on a long tool run is a
      number that goes *down* as the work goes on, because the last
      request is usually the shortest.
    */
    #[tokio::test]
    async fn the_running_totals_are_the_whole_message_rather_than_its_last_step() {
        let ctx = scratch("message-totals");
        let provider = answers(vec![
            tool_turn(vec![call("ls", json!({ "path": "." }))]),
            tool_turn(vec![call("ls", json!({ "path": "src" }))]),
            text_turn("Done."),
        ]);
        let mut session = session(Mode::Ask);

        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());

        let reported: Vec<(u32, Spend)> = events
            .iter()
            .filter_map(|event| match event {
                TurnEvent::Turn { output, message, .. } => Some((*output, *message)),
                _ => None,
            })
            .collect();
        assert_eq!(reported.len(), 3, "one per round trip");

        for pair in reported.windows(2) {
            assert!(
                pair[1].1.output >= pair[0].1.output && pair[1].1.cost_usd >= pair[0].1.cost_usd,
                "a running total only ever runs forwards: {:?} then {:?}",
                pair[0].1,
                pair[1].1
            );
        }
        let last = reported.last().unwrap().1;
        assert_eq!(
            last.output,
            reported.iter().map(|(step, _)| step).sum::<u32>(),
            "the running figure is every step added up, not the latest one"
        );
        assert!((last.cost_usd - session.spent).abs() < 1e-9, "and it agrees with the budget");
    }

    /*
      A cache count nobody reported does not make a message that cached
      nothing.
    */
    #[test]
    fn a_step_with_no_cache_count_leaves_the_message_unknown_rather_than_zero() {
        let mut spend = Spend::default();
        spend.add(&Usage { input: 100, output: 10, cached: None, write: None }, 0.01);
        assert_eq!(spend.cached, None);
        assert_eq!(spend.input, 100, "the tokens were still counted");

        spend.add(&Usage { input: 100, output: 10, cached: Some(80), write: None }, 0.01);
        assert_eq!(
            spend.cached,
            Some(80),
            "and a step that did report one is not thrown away because an earlier one did not"
        );
    }

    /*
      `turn` numbers the message; `step` numbers the round trip.

      They were one field, incremented inside the step loop, so a
      three-step message wrote three rows with three different turn
      numbers — and `COUNT(*) GROUP BY turn`, which is how anything
      would ask "how many requests does a message take here", answered
      one every time. Nothing read it yet, which is the only reason
      this was never a visible fault.
    */
    #[tokio::test]
    async fn a_message_is_one_turn_however_many_requests_it_takes() {
        let ctx = scratch("turn-numbering");
        let ledger = Ledger::in_memory().unwrap();
        let mut session = session(Mode::Ask);

        let first = answers(vec![
            tool_turn(vec![call("ls", json!({ "path": "." }))]),
            tool_turn(vec![call("ls", json!({ "path": "src" }))]),
            text_turn("Done."),
        ]);
        run(&mut session, &first, &Yes, &ctx, Some(&ledger)).await.0.unwrap();

        let second = answers(vec![text_turn("And again.")]);
        run(&mut session, &second, &Yes, &ctx, Some(&ledger)).await.0.unwrap();

        let rows = ledger.steps_of("s1").unwrap();
        assert_eq!(
            rows,
            vec![(1, Some(1)), (1, Some(2)), (1, Some(3)), (2, Some(1))],
            "three requests under one message, then a new message starting over"
        );
    }

    /*
      A summary is not the third round trip of anything.
    */
    #[tokio::test]
    async fn an_aside_is_numbered_as_a_message_but_not_as_a_step() {
        let ledger = Ledger::in_memory().unwrap();
        let provider = answers(vec![text_turn("A summary.")]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);

        session.compact(&provider, None, Some(&ledger)).await.unwrap();

        let rows = ledger.steps_of("s1").unwrap();
        assert_eq!(rows, vec![(0, None)], "no step, because it is a step of nothing");
    }

    /*
      A turn that failed was still charged for.

      The request was accepted and the input was billed the moment it
      was; whether the answer arrived changes nothing. This used to
      return without recording, so an escaped turn reached neither
      `/usage` nor the budget — and escape is pressed often enough in
      agent work that the gap grew fastest on the sessions somebody was
      watching closely enough to interrupt.
    */
    #[tokio::test]
    async fn a_turn_that_failed_is_still_written_down_and_marked_as_worked_out() {
        struct Broken;
        impl Provider for Broken {
            async fn complete(
                &self,
                _request: TurnRequest,
                _events: UnboundedSender<StreamEvent>,
                _cancel: oneshot::Receiver<()>,
            ) -> Result<Completion, String> {
                Err("the connection went away".into())
            }
        }

        let ctx = scratch("failed-is-charged");
        let ledger = Ledger::in_memory().unwrap();
        let mut session = session(Mode::Ask);
        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (_c, cancel_rx) = oneshot::channel();
        let result = session
            .send(
                "do the thing",
                Vec::new(),
                Turn {
                    provider: &Broken,
                    picker: &OfferEverything(Surface::Window),
                    approver: &Yes,
                    ctx: &ctx,
                    ledger: Some(&ledger),
                },
                tx,
                cancel_rx,
            )
            .await;
        assert!(result.is_err());

        let totals = ledger.totals("s1").unwrap();
        assert_eq!(totals.turns, 1, "the turn happened, and was paid for");
        assert_eq!(totals.estimated_turns, 1, "and nobody measured it");
        assert!(totals.input > 0, "a charged turn is never recorded as free");
        assert!(session.spent() > 0.0, "which is what the budget reads");
    }

    /*
      The most expensive single request the harness makes, and it used
      to leave no trace at all.
    */
    #[tokio::test]
    async fn a_compaction_is_written_down_against_its_own_kind() {
        let ledger = Ledger::in_memory().unwrap();
        let provider = answers(vec![text_turn("Here is a summary of everything above.")]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);

        let done = session.compact(&provider, None, Some(&ledger)).await.unwrap();
        assert!(done.is_some());

        let totals = ledger.totals("s1").unwrap();
        assert_eq!(totals.turns, 0, "a summary is not a turn and must not be counted as one");
        assert_eq!(totals.asides.len(), 1);

        let aside = &totals.asides[0];
        assert_eq!(aside.kind, Kind::Summarise);
        assert_eq!(aside.requests, 1);
        assert!(aside.cost_usd > 0.0, "and it has a price somebody can read");
        assert!((totals.cost_usd - aside.cost_usd).abs() < 1e-9);
    }

    #[tokio::test]
    async fn naming_a_conversation_is_written_down_too() {
        let ledger = Ledger::in_memory().unwrap();
        let provider = answers(vec![text_turn("Fix the resume list titles")]);
        let mut session = session(Mode::Ask);
        session.history.push(Message::user("the titles are wrong"));
        session.history.push(Message::assistant("I will look."));

        session.name_it(&provider, Some(&ledger)).await;

        let totals = ledger.totals("s1").unwrap();
        assert_eq!(totals.turns, 0);
        assert_eq!(totals.asides.len(), 1);
        assert_eq!(totals.asides[0].kind, Kind::Name);
    }

    /*
      A budget that ignores the most expensive request in the system is
      not a ceiling.

      The compaction is checked *before* the next request rather than
      after it, which is the existing policy and the right one: the
      point is not to report the overspend but not to make it.
    */
    #[tokio::test]
    async fn the_budget_sees_what_the_compaction_spent() {
        let ledger = Ledger::in_memory().unwrap();
        let provider = answers(vec![text_turn("A summary.")]);
        let mut config = config(Mode::Ask);
        // Smaller than one summarising request at this price.
        config.budget_usd = Some(0.000_001);
        let mut session = Session::new(config, "You are a coding agent.");
        session.history = conversation(6);

        assert!(!session.over_budget(), "nothing has been spent yet");
        session.compact(&provider, None, Some(&ledger)).await.unwrap();
        assert!(
            session.over_budget(),
            "the summary's cost reaches the ceiling, so the next request does not go out"
        );
    }

    #[tokio::test]
    async fn a_provider_failure_ends_the_turn_and_says_so() {
        struct Broken;
        impl Provider for Broken {
            async fn complete(
                &self,
                _request: TurnRequest,
                _events: UnboundedSender<StreamEvent>,
                _cancel: oneshot::Receiver<()>,
            ) -> Result<Completion, String> {
                Err("Rate limited by the provider (429)".into())
            }
        }

        let ctx = scratch("broken");
        let mut session = session(Mode::Ask);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let (_c, cancel_rx) = oneshot::channel();
        let result = session
            .send(
                "hi",
                Vec::new(),
                Turn {
                    provider: &Broken,
                    picker: &OfferEverything(Surface::Window),
                    approver: &Yes,
                    ctx: &ctx,
                    ledger: None,
                },
                tx,
                cancel_rx,
            )
            .await;

        assert!(result.is_err());
        let mut failed = false;
        while let Ok(event) = rx.try_recv() {
            if matches!(&event, TurnEvent::Failed { error } if error.contains("429")) {
                failed = true;
            }
        }
        assert!(failed);
    }

    #[tokio::test]
    async fn what_a_turn_cost_is_written_down_and_announced() {
        let ctx = scratch("ledger");
        let ledger = Ledger::in_memory().unwrap();
        let provider = answers(vec![text_turn("done")]);
        let mut session = session(Mode::Ask);

        let (_, events) = run(&mut session, &provider, &Yes, &ctx, Some(&ledger)).await;
        let totals = ledger.totals("s1").unwrap();
        assert_eq!(totals.turns, 1);
        assert_eq!(totals.input, 1200);
        assert_eq!(totals.hit_rate, Some(83));
        assert!(events.iter().any(|e| matches!(
            e,
            TurnEvent::Turn { hit_rate, cost_usd, .. } if *hit_rate == Some(83) && *cost_usd > 0.0
        )));
    }

    #[tokio::test]
    async fn a_session_stops_when_it_has_spent_its_budget() {
        // The ceiling is about not making the overspend, so it is
        // checked before the request rather than reported after it.
        let ctx = scratch("budget");
        let provider = answers(vec![text_turn("one"), text_turn("two")]);
        let mut session = Session::new(
            SessionConfig {
                session_id: "s1".into(),
                surface: Surface::Window,
                model: "test".into(),
                // A price that makes one turn blow a tiny budget.
                price: Price { input: 1000.0, cached_input: 1000.0, output: 1000.0 },
                mode: Mode::Ask,
                context_window: Some(200_000),
                auto_compact: Some(DEFAULT_COMPACT_PERCENT),
                budget_usd: Some(0.001),
                max_steps: None,
            },
            "system",
        );

        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();
        let spent_after_one = session.spent();
        assert!(spent_after_one > 0.001, "the first turn went over");

        let (_, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(
            events
                .iter()
                .any(|e| matches!(e, TurnEvent::Finished { reason } if reason == "budget")),
            "the second message should have been refused"
        );
        assert_eq!(
            session.spent(),
            spent_after_one,
            "nothing more should have been spent"
        );
    }

    #[tokio::test]
    async fn how_full_the_window_is_rides_on_every_turn() {
        let ctx = scratch("context");
        let provider = answers(vec![text_turn("done")]);
        let mut session = session(Mode::Ask);
        let (_, events) = run(&mut session, &provider, &Yes, &ctx, None).await;

        let reported = events.iter().find_map(|event| match event {
            TurnEvent::Turn { context_percent, .. } => *context_percent,
            _ => None,
        });
        /*
          The figure on the turn is the figure the session acts on.

          Not a number pinned here: the fake provider reports a usage it
          invented, and the real one reports the tool schemas and the
          cached prefix as well. What matters is that the status line
          and `should_compact` cannot be reading two different things.
        */
        assert_eq!(reported, session.context_percent());
        assert!(reported.unwrap() > 0, "a turn has happened, so the window has something in it");
    }

    #[test]
    fn with_no_window_configured_there_is_no_percentage_to_invent() {
        let mut config = SessionConfig {
            session_id: "s".into(),
            surface: Surface::Window,
            model: "m".into(),
            price: Price { input: 0.0, cached_input: 0.0, output: 0.0 },
            mode: Mode::Ask,
            context_window: None,
            auto_compact: Some(DEFAULT_COMPACT_PERCENT),
            budget_usd: None,
            max_steps: None,
        };
        assert_eq!(Session::new(config, "s").context_percent(), None);

        config = SessionConfig {
            session_id: "s".into(),
            surface: Surface::Window,
            model: "m".into(),
            price: Price { input: 0.0, cached_input: 0.0, output: 0.0 },
            mode: Mode::Ask,
            // Zero is "not configured" rather than "divide by zero".
            context_window: Some(0),
            auto_compact: Some(DEFAULT_COMPACT_PERCENT),
            budget_usd: None,
            max_steps: None,
        };
        assert_eq!(Session::new(config, "s").context_percent(), None);
    }

    #[tokio::test]
    async fn a_sub_agent_that_will_not_stop_is_stopped() {
        /*
          The cap is `delegate.rs`'s now, not every session's. A
          sub-agent loops where nobody can see it and nobody can press
          `esc`, so it still gets one.
        */
        const CAP: usize = 12;
        let ctx = scratch("runaway");
        let forever: Vec<Completion> = (0..CAP + 5)
            .map(|_| tool_turn(vec![call("read", json!({ "path": "src/main.rs" }))]))
            .collect();
        let provider = answers(forever);
        let mut capped = config(Mode::Ask);
        capped.max_steps = Some(CAP);
        let mut session = Session::new(capped, "You are a coding agent.");

        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());
        assert_eq!(provider.seen.lock().unwrap().len(), CAP);
        assert!(events
            .iter()
            .any(|e| matches!(e, TurnEvent::Finished { reason } if reason == "step_limit")));
    }

    #[tokio::test]
    async fn a_session_somebody_is_watching_has_no_step_ceiling() {
        /*
          Forty used to stop a turn here, mid-work, and say "say what
          to do next" — which fired on the real long task far more
          often than on a runaway, and charged for the forty steps on
          the way past. `budget_usd` and `esc` are what hold the line.
        */
        let ctx = scratch("long-task");
        let mut answers_: Vec<Completion> = (0..60)
            .map(|_| tool_turn(vec![call("read", json!({ "path": "src/main.rs" }))]))
            .collect();
        answers_.push(text_turn("done"));
        let provider = answers(answers_);
        let mut session = session(Mode::Ask);

        let (result, events) = run(&mut session, &provider, &Yes, &ctx, None).await;
        assert!(result.is_ok());
        assert_eq!(provider.seen.lock().unwrap().len(), 61, "all sixty-one, not forty");
        assert!(
            !events
                .iter()
                .any(|e| matches!(e, TurnEvent::Finished { reason } if reason == "step_limit")),
            "and no ceiling to report hitting"
        );
    }

    #[tokio::test]
    async fn cancelling_before_the_first_answer_leaves_no_half_turn() {
        let ctx = scratch("cancel");
        let provider = answers(vec![text_turn("never seen")]);
        let mut session = session(Mode::Ask);

        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        cancel_tx.send(()).unwrap();

        let result = session
            .send(
                "hi",
                Vec::new(),
                Turn {
                    provider: &provider,
                    picker: &OfferEverything(Surface::Window),
                    approver: &Yes,
                    ctx: &ctx,
                    ledger: None,
                },
                tx,
                cancel_rx,
            )
            .await;
        assert_eq!(result.unwrap_err(), CANCELLED);
    }

    /*
      Interrupting a turn with several tool calls in it.

      Two things used to go wrong here, and the second is the worse
      one. The cancel was only checked *between* calls, so Escape
      during a two-minute `bash` did nothing until it finished — the
      window said "interrupted" and the agent carried on. And the
      remaining calls were never answered, which leaves an assistant
      message carrying three calls and two results: a conversation
      every provider rejects outright, so the interrupted session could
      not be continued at all.
    */
    #[tokio::test(flavor = "multi_thread")]
    async fn interrupting_a_turn_answers_every_call_it_had_started() {
        let ctx = scratch("cancel-tools");
        // The first one takes three seconds; Escape arrives after a
        // tenth of one. The gap between those is the whole test — the
        // runtime still waits for the abandoned command on the way
        // out, which is why it is three and not thirty.
        let provider = answers(vec![tool_turn(vec![
            call("bash", json!({ "cmd": "sleep 3" })),
            call("ls", json!({})),
        ])]);
        let mut session = session(Mode::Ask);

        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let _ = cancel_tx.send(());
        });

        let started = Instant::now();
        let result = session
            .send(
                "run the tests",
                Vec::new(),
                Turn {
                    provider: &provider,
                    picker: &OfferEverything(Surface::Window),
                    approver: &Yes,
                    ctx: &ctx,
                    ledger: None,
                },
                tx,
                cancel_rx,
            )
            .await;

        assert_eq!(result.unwrap_err(), CANCELLED);
        assert!(
            started.elapsed() < std::time::Duration::from_secs(1),
            "Escape lands during the tool, not after it"
        );

        let calls: usize = session.history().iter().map(|m| m.tool_calls.len()).sum();
        let results = session
            .history()
            .iter()
            .filter(|m| m.role == Role::Tool)
            .count();
        assert_eq!(calls, 2);
        assert_eq!(
            results, calls,
            "an interrupted turn still leaves a conversation that can be sent"
        );
    }


    /* ─── Recorded weights ───────────────────────────────────────────── */

    /*
      Read off a passing run, and here so that a change has to move them
      on purpose.
    */
    const WEIGH_ASK: usize = 14;
    const WEIGH_EDIT: usize = 263;
    const WEIGH_EDIT_RESULTS: usize = 250;
    const WEIGH_SEARCH: usize = 976;
    const WEIGH_SEARCH_RESULTS: usize = 960;

    /* ─── The replay ─────────────────────────────────────────────────── */

    /*
      A fixed task, run against a scripted endpoint, weighed.

      The point is not that these numbers are right. It is that they are
      written down: a change that adds a paragraph to a tool result or a
      round trip to a turn shows up here as a number that moved, in the
      same `cargo test` that catches a broken one.

      Every figure below was read off a passing run. To move one on
      purpose, run the test, read the number it reports, and put it
      here with the reason in the commit.
    */

    /// What one replayed task cost, in the only units a test can see.
    #[derive(Debug, PartialEq, Eq)]
    struct Weighed {
        /// Round trips. The thing phase 3 set out to reduce.
        requests: usize,
        /// Tokens of tool results in the finished conversation — the
        /// part that is re-sent on every later turn.
        results: usize,
        /// Reads answered from what the conversation already held.
        deduped: usize,
        /// The whole conversation, system prompt included.
        total: usize,
    }

    async fn replay(ctx: &ToolContext, mut session: Session, provider: &Scripted) -> Weighed {
        run(&mut session, provider, &Yes, ctx, None).await.0.unwrap();

        let results: Vec<&Message> = session
            .history
            .iter()
            .filter(|m| m.role == Role::Tool)
            .collect();

        Weighed {
            requests: provider.seen.lock().unwrap().len(),
            results: results.iter().map(|m| approx_tokens(&m.content)).sum(),
            deduped: results
                .iter()
                .filter(|m| m.content.contains("already in this conversation"))
                .count(),
            total: session
                .messages()
                .iter()
                .map(|m| approx_tokens(&m.content))
                .sum(),
        }
    }

    /// A question with no tools in it: the floor of what a message costs.
    #[tokio::test(flavor = "multi_thread")]
    async fn replay_a_question_that_needs_nothing_looked_up() {
        let ctx = scratch("replay-ask");
        let provider = answers(vec![text_turn("It is the turn loop.")]);

        let weighed = replay(&ctx, session(Mode::Ask), &provider).await;

        assert_eq!(
            weighed,
            Weighed { requests: 1, results: 0, deduped: 0, total: WEIGH_ASK },
            "the cost of answering a question changed"
        );
    }

    /// Two files read and both edited, which is most real work.
    #[tokio::test(flavor = "multi_thread")]
    async fn replay_a_two_file_edit() {
        let ctx = scratch("replay-edit");
        for name in ["a.txt", "b.txt"] {
            std::fs::write(
                ctx.root().join(name),
                (1..=30).map(|n| format!("line {n}\n")).collect::<String>(),
            )
            .unwrap();
        }

        let provider = answers(vec![
            // Asked for together, so they run together.
            tool_turn(vec![
                with_id("r1", "read", json!({ "path": "a.txt" })),
                with_id("r2", "read", json!({ "path": "b.txt" })),
            ]),
            tool_turn(vec![
                with_id("e1", "edit", json!({ "path": "a.txt", "old": "line 1\n", "new": "LINE 1\n" })),
            ]),
            tool_turn(vec![
                with_id("e2", "edit", json!({ "path": "b.txt", "old": "line 1\n", "new": "LINE 1\n" })),
            ]),
            text_turn("Both changed."),
        ]);

        let weighed = replay(&ctx, session(Mode::AcceptEdits), &provider).await;

        assert_eq!(
            weighed,
            Weighed {
                requests: 4,
                results: WEIGH_EDIT_RESULTS,
                deduped: 0,
                total: WEIGH_EDIT,
            },
            "the cost of a two-file edit changed"
        );
    }

    /// A search that reads the same file twice, which is what phase 4
    /// was built for: the second read is a sentence.
    #[tokio::test(flavor = "multi_thread")]
    async fn replay_a_search_that_circles_back_to_a_file() {
        let ctx = scratch("replay-search");
        std::fs::write(
            ctx.root().join("big.txt"),
            (1..=120).map(|n| format!("line {n} of the file\n")).collect::<String>(),
        )
        .unwrap();

        let provider = answers(vec![
            tool_turn(vec![with_id("r1", "read", json!({ "path": "big.txt" }))]),
            tool_turn(vec![with_id("g1", "grep", json!({ "pattern": "line 7" }))]),
            // Back to a file it already has.
            tool_turn(vec![with_id("r2", "read", json!({ "path": "big.txt" }))]),
            text_turn("Line 7 is where you thought."),
        ]);

        let weighed = replay(&ctx, session(Mode::Ask), &provider).await;

        assert_eq!(
            weighed.deduped, 1,
            "the second read of an unchanged file should have been answered from context"
        );
        assert_eq!(
            weighed,
            Weighed {
                requests: 4,
                results: WEIGH_SEARCH_RESULTS,
                deduped: 1,
                total: WEIGH_SEARCH,
            },
            "the cost of a search that revisits a file changed"
        );
    }

    /* ─── Where the prefix is pinned ─────────────────────────────────── */

    /*
      The rule the arrangement rests on.

      A breakpoint that advanced between tool calls would pay a cache
      write on every step of a turn and read each one back once — which
      is how telling an endpoint what to cache ends up dearer than not
      telling it anything.
    */
    #[tokio::test(flavor = "multi_thread")]
    async fn the_pins_do_not_move_between_the_steps_of_one_message() {
        let ctx = scratch("pins-steady");
        std::fs::write(ctx.root().join("a.txt"), "a\n").unwrap();
        std::fs::write(ctx.root().join("b.txt"), "b\n").unwrap();

        let mut session = session(Mode::Ask);
        session.history.push(Message::user("earlier"));
        session.history.push(Message::assistant("earlier answer"));

        let provider = answers(vec![
            tool_turn(vec![with_id("r1", "read", json!({ "path": "a.txt" }))]),
            tool_turn(vec![with_id("r2", "read", json!({ "path": "b.txt" }))]),
            text_turn("Both read."),
        ]);

        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let pinned = provider.pinned.lock().unwrap().clone();
        assert_eq!(pinned.len(), 3, "three requests: two tool rounds and the answer");
        assert!(
            pinned.windows(2).all(|pair| pair[0] == pair[1]),
            "a turn's tool calls moved a breakpoint, which is a cache write per step: {pinned:?}"
        );
    }

    #[test]
    fn a_new_message_moves_the_rolling_pin_and_leaves_the_frozen_ones_alone() {
        let mut session = session(Mode::Ask);
        session.history.push(Message::user("first"));
        session.history.push(Message::assistant("answer"));
        let one = session.pins();

        session.history.push(Message::user("second"));
        let two = session.pins();

        assert_eq!(one[0], Breakpoint { after: 0 }, "the system prompt, always");
        assert_eq!(two[0], Breakpoint { after: 0 });
        assert_eq!(one[1], two[1], "the first user message, once it exists");
        assert!(
            two.len() > one.len() || two.last() != one.last(),
            "the second message should have brought a rolling pin with it"
        );
        assert_eq!(
            two.last(),
            Some(&Breakpoint { after: 2 }),
            "everything before the message in flight"
        );
    }

    /*
      Four is the ceiling every endpoint that takes these imposes, and
      the two frozen ones are worth more than any moving one: they are
      read on every request for the life of the session.
    */
    #[test]
    fn there_are_never_more_than_four_and_the_frozen_ones_are_kept() {
        let mut session = session(Mode::Ask);
        session.history.push(Message::user("first"));
        session.history.push(Message::assistant(format!("{SUMMARY_MARKER}\nearlier")));
        for n in 0..6 {
            session.history.push(Message::user(format!("message {n}")));
            session.history.push(Message::assistant("answer"));
        }

        let pins = session.pins();
        assert!(pins.len() <= MAX_PINS, "{} pins is more than any endpoint takes", pins.len());
        assert_eq!(pins[0], Breakpoint { after: 0 }, "the system prompt survives");
        assert_eq!(pins[1], Breakpoint { after: 1 }, "the first user message survives");
        let mut sorted = pins.clone();
        sorted.sort_by_key(|pin| pin.after);
        assert_eq!(pins, sorted, "in order, so the truncation drops the newest");
    }

    #[test]
    fn one_place_is_not_pinned_twice() {
        // A conversation of a single message puts the rolling pin where
        // a frozen one already is.
        let mut session = session(Mode::Ask);
        session.history.push(Message::user("only"));

        let pins = session.pins();
        let mut unique = pins.clone();
        unique.dedup();
        assert_eq!(pins, unique);
        assert_eq!(pins.len(), 2, "the system prompt and the one message: {pins:?}");
    }

    /* ─── What the conversation already holds ────────────────────────── */

    /*
      The same range twice is bought once.

      A tool result is re-sent on every later turn until the session
      ends, so the second copy is not one wasted call — it is one
      wasted call plus its weight in every request after it.
    */
    #[tokio::test(flavor = "multi_thread")]
    async fn a_range_already_in_the_conversation_is_answered_with_a_sentence() {
        let ctx = scratch("held-read");
        std::fs::write(
            ctx.root().join("notes.txt"),
            (1..=40).map(|n| format!("line {n}\n")).collect::<String>(),
        )
        .unwrap();

        let provider = answers(vec![
            tool_turn(vec![with_id("r1", "read", json!({ "path": "notes.txt" }))]),
            tool_turn(vec![with_id("r2", "read", json!({ "path": "notes.txt" }))]),
            text_turn("Read once."),
        ]);
        let mut session = session(Mode::Ask);
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let results: Vec<&str> = session
            .history()
            .iter()
            .filter(|m| m.role == Role::Tool)
            .map(|m| m.content.as_str())
            .collect();
        assert_eq!(results.len(), 2, "both calls are answered");
        assert!(results[0].contains("line 40"), "the first one is the file");
        assert!(
            results[1].contains("already in this conversation"),
            "the second should not be the file again: {}",
            results[1]
        );
        assert!(
            approx_tokens(results[1]) < 40,
            "a sentence, not a file: {} tokens",
            approx_tokens(results[1])
        );
        assert!(approx_tokens(results[1]) * 4 < approx_tokens(results[0]));
    }

    /*
      And a file that changed in between is read again, in full.

      This is the half that makes the other half safe. An agent told it
      already has a file it has just edited is an agent reasoning about
      text that is no longer there, which costs more than the read it
      saved.
    */
    #[tokio::test(flavor = "multi_thread")]
    async fn a_file_that_changed_between_two_reads_is_read_again() {
        let ctx = scratch("held-stale");
        let path = ctx.root().join("notes.txt");
        std::fs::write(&path, "before\n").unwrap();

        let provider = answers(vec![
            tool_turn(vec![with_id("r1", "read", json!({ "path": "notes.txt" }))]),
            tool_turn(vec![with_id(
                "w1",
                "write",
                json!({ "path": "notes.txt", "content": "after the edit\n", "overwrite": true }),
            )]),
            tool_turn(vec![with_id("r2", "read", json!({ "path": "notes.txt" }))]),
            text_turn("Changed it."),
        ]);
        let mut session = session(Mode::AcceptEdits);
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let last = session
            .history()
            .iter()
            .filter(|m| m.role == Role::Tool)
            .next_back()
            .expect("the second read was answered");
        assert!(
            last.content.contains("after the edit"),
            "the file moved, so the read is a read: {}",
            last.content
        );
    }

    /*
      A sub-agent's reading is not the parent's.

      The map is on the `Session`, and a sub-agent has its own —
      its conversation is thrown away when it answers, so a parent
      believing it had been handed those lines would be a parent
      missing a file it was told it had.
    */
    #[test]
    fn a_sub_agent_reads_into_its_own_conversation_and_not_the_parent_s() {
        let parent = session(Mode::Ask);
        let child = session(Mode::Plan);

        assert_eq!(parent.files.len(), 0);
        assert_eq!(child.files.len(), 0);

        // They are separate values on separate sessions; the type
        // system is the enforcement, and this is the assertion that
        // says so out loud if `ToolContext` is ever tempted to carry it.
        let mut parent = parent;
        parent
            .files
            .saw("src/main.rs", 1, 40, 40, files::Stamp { modified_ms: 1, size: 2 });
        assert_eq!(parent.files.len(), 1);
        assert_eq!(child.files.len(), 0);
    }

    /* ─── What may happen at once ────────────────────────────────────── */

    fn with_id(id: &str, name: &str, args: Value) -> ToolCall {
        ToolCall { id: id.into(), name: name.into(), arguments: args.to_string() }
    }

    /*
      Reads have no order between them; everything else does.

      Two reads in one message cannot see each other's work, so running
      them together costs nothing. A write in the middle is the case
      this function exists to get right: merging across it would let a
      read see the file before or after the edit depending on which
      thread arrived first, which is a conversation that cannot be
      reproduced.
    */
    #[test]
    fn a_run_of_reads_is_one_batch_and_anything_that_writes_breaks_it() {
        fn names(calls: &[ToolCall]) -> Vec<Vec<&str>> {
            batches(calls)
                .iter()
                .map(|batch| batch.iter().map(|c| c.name.as_str()).collect())
                .collect()
        }

        let reads = vec![
            with_id("a", "read", json!({ "path": "one.rs" })),
            with_id("b", "read", json!({ "path": "two.rs" })),
            with_id("c", "grep", json!({ "pattern": "fn" })),
        ];
        assert_eq!(names(&reads), vec![vec!["read", "read", "grep"]]);

        let mixed = vec![
            with_id("a", "read", json!({ "path": "one.rs" })),
            with_id("b", "write", json!({ "path": "one.rs", "content": "x" })),
            with_id("c", "read", json!({ "path": "one.rs" })),
        ];
        assert_eq!(names(&mixed), vec![vec!["read"], vec!["write"], vec!["read"]]);

        // Asking and running are serial for the second reason as well:
        // two approval cards at once is a question nobody can answer.
        let asks = vec![
            with_id("a", "bash", json!({ "cmd": "ls" })),
            with_id("b", "bash", json!({ "cmd": "pwd" })),
        ];
        assert_eq!(names(&asks), vec![vec!["bash"], vec!["bash"]]);

        // A name no tool has is an error, answered in its own place.
        let unknown = vec![
            with_id("a", "read", json!({ "path": "one.rs" })),
            with_id("b", "summon", json!({})),
            with_id("c", "read", json!({ "path": "two.rs" })),
        ];
        assert_eq!(names(&unknown), vec![vec!["read"], vec!["summon"], vec!["read"]]);

        assert!(batches(&[]).is_empty());
    }

    /*
      The batch is in flight together, not one after another.

      Every call in it announces itself before any of them can finish,
      because each `run` reaches its `spawn_blocking` and yields before
      the next is polled. That ordering is structural rather than a
      matter of timing, which is why it can be asserted at all — and
      serially it would read Running, Finished, Running, Finished.
    */
    #[tokio::test(flavor = "multi_thread")]
    async fn every_read_in_a_batch_starts_before_any_of_them_finishes() {
        let ctx = scratch("batch-together");
        std::fs::write(ctx.root().join("one.txt"), "first\n").unwrap();
        std::fs::write(ctx.root().join("two.txt"), "second\n").unwrap();

        let provider = answers(vec![
            tool_turn(vec![
                with_id("r1", "read", json!({ "path": "one.txt" })),
                with_id("r2", "read", json!({ "path": "two.txt" })),
                with_id("r3", "ls", json!({})),
            ]),
            text_turn("Read them."),
        ]);
        let mut session = session(Mode::Ask);
        let (_, events) = run(&mut session, &provider, &Yes, &ctx, None).await;

        let order: Vec<&str> = events
            .iter()
            .filter_map(|event| match event {
                TurnEvent::ToolRunning { id, .. } => Some(id.as_str()),
                TurnEvent::ToolFinished { id, .. } => Some(id.as_str()),
                _ => None,
            })
            .collect();
        let first_finish = events
            .iter()
            .position(|e| matches!(e, TurnEvent::ToolFinished { .. }))
            .expect("they all finished");
        let last_start = events
            .iter()
            .rposition(|e| matches!(e, TurnEvent::ToolRunning { .. }))
            .expect("they all started");

        assert!(
            last_start < first_finish,
            "all three were asked for at once, so all three should be running at once: {order:?}"
        );
    }

    /*
      And the results go into the history in the order the model asked
      for them, whichever order they come back in.

      The history is the cache prefix. Ordered by completion it would
      differ between two runs of the same work, so every later turn
      would be charged for a prefix the endpoint has never seen.
    */
    #[tokio::test(flavor = "multi_thread")]
    async fn a_batch_lands_in_the_history_in_the_order_it_was_asked_for() {
        let ctx = scratch("batch-order");
        std::fs::write(ctx.root().join("one.txt"), "first\n").unwrap();
        std::fs::write(ctx.root().join("two.txt"), "second\n").unwrap();
        std::fs::write(ctx.root().join("three.txt"), "third\n").unwrap();

        let provider = answers(vec![
            tool_turn(vec![
                with_id("r1", "read", json!({ "path": "one.txt" })),
                with_id("r2", "read", json!({ "path": "two.txt" })),
                with_id("r3", "read", json!({ "path": "three.txt" })),
            ]),
            text_turn("All three."),
        ]);
        let mut session = session(Mode::Ask);
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let answered: Vec<&str> = session
            .history()
            .iter()
            .filter_map(|m| m.tool_call_id.as_deref())
            .collect();
        assert_eq!(answered, vec!["r1", "r2", "r3"]);

        // And each answer is the file its call asked for, rather than
        // whichever one landed first.
        let said: Vec<&str> = session
            .history()
            .iter()
            .filter(|m| m.role == Role::Tool)
            .map(|m| m.content.as_str())
            .collect();
        assert!(said[0].contains("first"), "{said:?}");
        assert!(said[1].contains("second"), "{said:?}");
        assert!(said[2].contains("third"), "{said:?}");
    }

    /*
      Escape during an earlier call still answers a batch that never ran.

      The batch path answers its own calls, and a call with no result is
      a message every provider rejects — so this is the same rule as the
      serial one, enforced in the other loop.
    */
    #[tokio::test(flavor = "multi_thread")]
    async fn a_batch_that_never_ran_is_still_answered_when_the_turn_is_interrupted() {
        let ctx = scratch("batch-cancel");
        std::fs::write(ctx.root().join("one.txt"), "first\n").unwrap();
        let provider = answers(vec![tool_turn(vec![
            with_id("slow", "bash", json!({ "cmd": "sleep 3" })),
            with_id("r1", "read", json!({ "path": "one.txt" })),
            with_id("r2", "read", json!({ "path": "one.txt" })),
        ])]);
        let mut session = session(Mode::Ask);

        let (tx, _rx) = tokio::sync::mpsc::unbounded_channel();
        let (cancel_tx, cancel_rx) = oneshot::channel();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(100)).await;
            let _ = cancel_tx.send(());
        });

        let result = session
            .send(
                "read them",
                Vec::new(),
                Turn {
                    provider: &provider,
                    picker: &OfferEverything(Surface::Window),
                    approver: &Yes,
                    ctx: &ctx,
                    ledger: None,
                },
                tx,
                cancel_rx,
            )
            .await;

        assert_eq!(result.unwrap_err(), CANCELLED);
        let answered: Vec<&str> = session
            .history()
            .iter()
            .filter_map(|m| m.tool_call_id.as_deref())
            .collect();
        assert_eq!(answered, vec!["slow", "r1", "r2"], "all three, in order");
    }

    /*
      What `/context` draws.

      The useful half is `heaviest`: a tool result is re-sent on every
      later turn until the session ends, so "which call is costing me
      this" is the question somebody opens that dialog to answer, and
      it cannot be answered from the totals.
    */
    #[tokio::test]
    async fn the_breakdown_says_what_is_filling_the_window() {
        let ctx = scratch("breakdown");
        std::fs::write(ctx.root().join("big.txt"), "x".repeat(8000)).unwrap();
        let provider = answers(vec![
            tool_turn(vec![
                call("read", json!({ "path": "big.txt" })),
                call("ls", json!({})),
            ]),
            text_turn("That file is mostly x."),
        ]);
        let mut session = session(Mode::Ask);
        run(&mut session, &provider, &Yes, &ctx, None).await.0.unwrap();

        let out = session.breakdown(1234);
        assert_eq!(out.tools, 1234, "the set is paid for before anybody speaks");
        assert!(out.system > 0);
        assert_eq!(out.turns, 1);
        assert!(out.user > 0 && out.assistant > 0);

        // The `read` dwarfs the `ls`, and that is the point of the list.
        assert_eq!(out.heaviest.len(), 2);
        assert_eq!(out.heaviest[0].name, "read");
        assert!(out.heaviest[0].tokens > out.heaviest[1].tokens);
        assert_eq!(
            out.tool_results,
            out.heaviest.iter().map(|w| w.tokens).sum::<usize>(),
            "every result is in the list while there are fewer than five"
        );
        assert_eq!(out.window, Some(200_000));
    }

    /*
      The net under a panic.

      Every planned exit pairs calls with results already. This is for
      the unplanned one, and what it protects is not the turn that
      failed — that turn is lost either way — but the *next* message:
      an assistant message carrying a call with no result is a
      conversation every provider rejects outright.
    */
    #[test]
    fn sealing_answers_a_call_that_never_finished() {
        let mut session = session(Mode::Ask);
        session.history = vec![
            Message::user("do two things"),
            Message::assistant_calling(
                String::new(),
                vec![
                    ToolCall { id: "a".into(), name: "read".into(), arguments: "{}".into() },
                    ToolCall { id: "b".into(), name: "ls".into(), arguments: "{}".into() },
                ],
            ),
            Message::tool_result("a", "the file"),
        ];

        assert_eq!(session.seal(), 1);
        assert_eq!(session.seal(), 0, "a sealed conversation is already sealed");

        let calls: usize = session.history().iter().map(|m| m.tool_calls.len()).sum();
        let results = session
            .history()
            .iter()
            .filter(|m| m.role == Role::Tool)
            .count();
        assert_eq!(calls, results);
    }

    #[test]
    fn a_conversation_with_nothing_in_it_still_costs_its_prefix() {
        // The tools and the preamble are in every request from the
        // first, which is the number people are surprised by.
        let session = session(Mode::Ask);
        let out = session.breakdown(2000);
        assert_eq!(out.tools, 2000);
        assert!(out.system > 0);
        assert_eq!(out.messages, 0);
        assert_eq!(out.measured, 0, "nothing has been sent, so nothing is measured");
        assert!(out.heaviest.is_empty());
    }

    /*
      The rule the whole router rests on.

      Tools are the first bytes of the request, so a set that changes
      rewrites every byte after it. Growing-only turns that from a cost
      per message into a cost per *new tool*: a stable answer produces
      identical bytes and the cache holds, and a turn that needs `bash`
      on message five pays once and never again.
    */
    #[test]
    fn the_offered_set_grows_and_never_shrinks() {
        let mut session = session(Mode::Ask);

        let first = session.offer(vec!["read".into(), "grep".into()]);
        assert_eq!(names_in(&first), vec!["read", "grep"]);
        assert_eq!(session.offered(), (2, tools::specs().len()));

        // The same answer again is the same bytes, which is the whole
        // point: an unchanged prefix is a cached one.
        let again = session.offer(vec!["grep".into(), "read".into()]);
        assert_eq!(first, again);

        // A narrower answer takes nothing away. The model has already
        // seen these, and shrinking would thrash the cache for nothing.
        let narrower = session.offer(vec!["read".into()]);
        assert_eq!(first, narrower);

        // A wider one grows, once.
        let wider = session.offer(vec!["bash".into()]);
        assert_eq!(names_in(&wider), vec!["read", "grep", "bash"]);
        assert_eq!(session.offered().0, 3);
    }

    /*
      Growing the set rewrites the prefix, and the row says so.

      Once or twice in a session is the design. The reading that matters
      is the other one: a mark on turn after turn is a router paying to
      write the whole conversation into the cache again every message,
      which is otherwise visible only on a bill.
    */
    #[test]
    fn the_prefix_being_rewritten_is_marked_on_the_request_that_rewrote_it() {
        let mut session = session(Mode::Ask);

        session.offer(vec!["read".into()]);
        assert!(
            !session.tools_changed,
            "the first schema is the prefix being built, not a rewrite of one"
        );

        // An answer that adds nothing changes no bytes, so there is
        // nothing to mark.
        session.offer(vec!["read".into()]);
        assert!(!session.tools_changed);

        session.offer(vec!["bash".into()]);
        assert!(session.tools_changed, "a tool that was not there is a new schema");

        // And it is spent by the row that carried it, exactly once: a
        // flag left set would mark every step after it too.
        assert!(take(&mut session.tools_changed));
        assert!(!session.tools_changed);
    }

    #[test]
    fn a_name_the_surface_does_not_have_is_ignored() {
        // A router answering about a tool that is not on the table, or
        // about one this surface is not given. The schema is built
        // from the registry, so there is nothing to put in it.
        let mut session = session(Mode::Ask);
        let offered = session.offer(vec!["read".into(), "summon".into()]);
        assert_eq!(names_in(&offered), vec!["read"]);
    }

    /// In registry order, which is what keeps two sessions sharing a
    /// prefix: a set assembled in the order a router happened to
    /// mention things would be different bytes for the same tools.
    #[test]
    fn the_schema_is_in_registry_order_whatever_order_it_was_picked_in() {
        let mut backwards = session(Mode::Ask);
        let mut forwards = session(Mode::Ask);
        assert_eq!(
            backwards.offer(vec!["bash".into(), "edit".into(), "read".into()]),
            forwards.offer(vec!["read".into(), "edit".into(), "bash".into()])
        );
    }

    fn names_in(schema: &Value) -> Vec<String> {
        schema
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_string))
            .collect()
    }

    #[tokio::test]
    async fn the_default_picker_offers_the_whole_registry_unchanged() {
        // Narrowing per turn would change the first bytes of the request,
        // which is the worst place to change bytes.
        let picker = OfferEverything(Surface::Window);
        let first = picker.tools_for("anything").await;
        let second = picker.tools_for("something else").await;
        assert_eq!(first, second);
        assert_eq!(first.names.len(), tools::specs().len());
        assert_eq!(first.cost_usd, 0.0, "the default picker is a constant");
    }

    #[tokio::test]
    async fn a_panel_session_is_offered_the_same_tools_as_the_window() {
        /*
          It used to be offered seven of them, and the symptom was a
          sidebar that answered "I cannot run commands — open the
          FigyCode window", which made the person do the routing.
        */
        let panel = OfferEverything(Surface::Panel).tools_for("fix this").await;
        let window = OfferEverything(Surface::Window).tools_for("fix this").await;
        assert_eq!(panel.names, window.names);
        assert_eq!(panel.names.len(), tools::specs().len());
    }

    /// A conversation of `turns` exchanges, weighing what one weighs.
    ///
    /// The size of the tool results is load-bearing, not decoration.
    /// Compaction declines a conversation whose middle is a few hundred
    /// characters — the reclaim would not pay for the request that
    /// makes it — so a fixture with nine-character results would be
    /// testing the refusal while claiming to test the mechanics.
    /// Eight thousand characters is an ordinary `read`.
    fn conversation(turns: usize) -> Vec<Message> {
        let mut history = Vec::new();
        for i in 0..turns {
            history.push(Message::user(format!("ask {i}")));
            history.push(Message::assistant_calling(
                "",
                vec![ToolCall {
                    id: format!("c{i}"),
                    name: "read".into(),
                    arguments: "{}".into(),
                }],
            ));
            history.push(Message::tool_result(
                format!("c{i}"),
                format!("a result\n{}", "line of a file\n".repeat(530)),
            ));
            history.push(Message::assistant(format!("answer {i}")));
        }
        history
    }

    /// One request, `steps` tool calls, no second request.
    ///
    /// This agent's ordinary shape, and the one the turn rule could not
    /// see a middle in. The results are the same size as the ones in
    /// `conversation`, for the same reason: the reclaim guard refuses
    /// toy histories, correctly.
    fn one_long_turn(steps: usize) -> Vec<Message> {
        let mut history = vec![Message::user("find why the build is slow")];
        for i in 0..steps {
            history.push(Message::assistant_calling(
                "",
                vec![ToolCall {
                    id: format!("s{i}"),
                    name: "read".into(),
                    arguments: "{}".into(),
                }],
            ));
            history.push(Message::tool_result(
                format!("s{i}"),
                format!("a result\n{}", "line of a file\n".repeat(530)),
            ));
        }
        history.push(Message::assistant("the build is slow because of X"));
        history
    }

    #[tokio::test]
    async fn the_context_screen_sees_the_conversation_a_compaction_left() {
        // `/context` draws `breakdown`, the modal draws `plan`, and both
        // read the live session. A compaction that the screen somebody
        // opens next cannot see would be indistinguishable from one that
        // did not happen.
        let provider = answers(vec![Completion {
            content: "notes on the first five turns".into(),
            ..Completion::default()
        }]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);

        let before = session.breakdown(0);
        session.compact(&provider, None, None).await.unwrap().unwrap();
        let after = session.breakdown(0);

        assert!(after.messages < before.messages, "fewer messages");
        assert!(
            after.tool_results < before.tool_results,
            "and the weight that was in them is gone: {} then {}",
            before.tool_results,
            after.tool_results
        );
    }

    #[test]
    fn a_resumed_conversation_counts_the_tool_schemas_it_is_about_to_send() {
        /*
          `self.tools` is built by `offer`, which only runs inside a
          turn — so a conversation picked back up from disk has its
          whole history and no schema, and used to report itself
          several thousand tokens lighter than `/context` said it was.
          The modal showed one total and the window another, about the
          same conversation, and `should_compact` believed the low one.
        */
        let mut session = session(Mode::Ask);
        session.history = conversation(6);
        assert!(session.tools.is_none(), "nothing has been offered yet");

        let schemas = approx_tokens(&tools::openai_tools_for(session.config.surface).to_string());
        assert!(schemas > 0, "the surface has tools, or this proves nothing");
        assert!(
            session.estimated() >= schemas,
            "the estimate carries what the next request will carry"
        );

        // The figure `/context` draws, by construction, from the same parts.
        let parts = session.breakdown(schemas);
        assert_eq!(
            session.estimated(),
            parts.system
                + parts.tools
                + parts.user
                + parts.assistant
                + parts.tool_results
                + parts.image_tokens
        );
    }

    #[test]
    fn a_short_conversation_is_not_worth_summarising() {
        // Nothing in the middle: the first request plus the kept tail is
        // the whole of it.
        assert_eq!(compaction_split(&conversation(1), 2), None);
        assert_eq!(compaction_split(&[], 2), None);
    }

    #[test]
    fn one_long_turn_has_a_middle_even_though_it_has_no_second_turn() {
        /*
          The bug this rule exists for. Counted in turns, a session
          where somebody asked once and the agent ran thirty steps is
          the first request and nothing else — so the modal said there
          was nothing to summarise over eleven thousand tokens of tool
          results, and said it however large the session grew.
        */
        let history = one_long_turn(30);
        assert_eq!(history.iter().filter(|m| m.role == Role::User).count(), 1);

        let split = compaction_split(&history, KEEP_RECENT_TURNS)
            .expect("thirty steps of tool results is a middle");
        assert!(split > 0, "the request itself is never summarised");
        assert!(split < history.len() - 1, "and something is kept");
    }

    #[test]
    fn the_split_never_lands_on_a_tool_result() {
        // A result severed from the call above it is an orphan, which
        // every provider rejects outright. The only unsafe cut there is.
        for history in [conversation(6), conversation(3), one_long_turn(30)] {
            let split = compaction_split(&history, 2).expect("worth compacting");
            assert_ne!(history[split].role, Role::Tool);
        }
    }

    #[test]
    fn a_conversation_with_turns_is_still_cut_on_turns() {
        // The better unit where there is one: an exchange is a piece of
        // work with an outcome, and a summary of it has a shape.
        let history = conversation(6);
        let split = compaction_split(&history, 2).expect("six turns is worth compacting");
        assert_eq!(history[split].role, Role::User);
    }

    #[test]
    fn the_last_turns_stay_verbatim() {
        let history = conversation(6);
        let split = compaction_split(&history, 2).unwrap();
        let kept_users = history[split..].iter().filter(|m| m.role == Role::User).count();
        assert_eq!(kept_users, 2);
    }

    #[test]
    fn the_first_request_is_never_inside_the_summarised_part() {
        // It is what the conversation is for, and a summary of it is a
        // worse version of a sentence that was already short.
        let history = conversation(6);
        let split = compaction_split(&history, 2).unwrap();
        assert!(split > 0, "the split must leave the original request in front");
    }

    #[tokio::test]
    async fn compacting_keeps_the_ends_and_replaces_the_middle() {
        let provider = answers(vec![Completion {
            content: "Earlier: looked at the parser, changed two files.".into(),
            ..Completion::default()
        }]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);
        let before = session.history.len();

        assert!(session.compact(&provider, None, None).await.unwrap().is_some());
        let after = session.history();

        assert!(after.len() < before);
        assert_eq!(after[0].content, "ask 0", "the original request survives");
        assert!(after[1].content.contains("Earlier: looked at the parser"));
        assert!(
            after.last().unwrap().content.contains("answer 5"),
            "the last turn survives verbatim"
        );
    }

    #[tokio::test]
    async fn a_summary_that_comes_back_empty_changes_nothing() {
        // Better an expensive next turn than a conversation with its
        // middle replaced by nothing.
        let provider = answers(vec![Completion::default()]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);
        let before = session.history.clone();

        assert!(session.compact(&provider, None, None).await.unwrap().is_none());
        assert_eq!(session.history(), before.as_slice());
    }

    #[tokio::test]
    async fn the_summary_is_marked_where_the_window_can_find_it() {
        /*
          Half of a constant that lives in two languages.

          `figycode-session.ts` keeps its own copy, because a resumed
          conversation arrives as plain messages and the summary has to
          be told apart from something the agent said. Nothing can make
          the two agree at compile time; what this does is fail here
          when the marker moves, which is the moment somebody is
          reading this file anyway.
        */
        let provider = answers(vec![Completion {
            content: "Earlier: read some files.".into(),
            ..Completion::default()
        }]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);
        session.compact(&provider, None, None).await.unwrap().unwrap();

        assert!(
            session.history[1].content.starts_with(SUMMARY_MARKER),
            "the window finds the summary by this prefix: {SUMMARY_MARKER}"
        );
    }

    #[test]
    fn the_plan_splits_where_the_split_does() {
        // Two callers, one rule. A plan that cut somewhere else would
        // show the window one trade and make another.
        for turns in [1, 3, 4, 6, 12] {
            let mut session = session(Mode::Ask);
            session.history = conversation(turns);
            let plan = session.plan();
            match compaction_split(&session.history, KEEP_RECENT_TURNS) {
                Some(split) => {
                    assert_eq!(plan.split, split, "{turns} turns");
                    assert_ne!(session.history[plan.split].role, Role::Tool);
                }
                None => assert_eq!(plan.blocked, Some(Blocked::TooShort), "{turns} turns"),
            }
        }
    }

    #[test]
    fn the_first_request_is_not_counted_as_reclaimed() {
        // It is kept verbatim in front of the summary. Counting it
        // would overstate the benefit of every compaction by the
        // length of the thing that was asked.
        let mut session = session(Mode::Ask);
        session.history = conversation(6);
        let plan = session.plan();

        assert_eq!(plan.summarised, plan.split - 1);
        assert_eq!(plan.kept, session.history.len() - plan.summarised);
    }

    #[tokio::test]
    async fn a_conversation_whose_weight_is_in_the_kept_turns_is_left_alone() {
        /*
          The loop this closes, and it is a real bill rather than a
          tidiness point.

          Everything before the last two turns is small; the last two
          hold a hundred thousand tokens of tool results. The window is
          full, so `should_compact` is true — and summarising the
          middle would reclaim almost nothing, leave the conversation
          just as full, and be true again at the next task boundary.
          Without a bar proportional to the cost, that is one model
          call per turn for the rest of the session, each one carrying
          the whole conversation.
        */
        let mut session = session(Mode::Ask);
        session.history = vec![
            Message::user("the first request"),
            Message::assistant("a short answer"),
            Message::user("ask two"),
            Message::assistant("another short answer"),
            Message::user("ask three"),
            Message::tool_result("c1", "x".repeat(400_000)),
            Message::user("ask four"),
            Message::tool_result("c2", "x".repeat(400_000)),
        ];

        assert!(session.should_compact(), "the window is full");
        let plan = session.plan();
        assert_eq!(plan.blocked, Some(Blocked::NotWorthIt));
        assert!(
            plan.reclaim < plan.worth_it_above,
            "reclaiming {} is not worth a request carrying {}",
            plan.reclaim,
            plan.before
        );

        // And the point of all of it: nothing is sent.
        let provider = answers(Vec::new());
        assert!(session.compact(&provider, None, None).await.unwrap().is_none());
        assert!(
            provider.seen.lock().unwrap().is_empty(),
            "the model was asked for a summary that was not worth paying for"
        );
    }

    #[tokio::test]
    async fn a_second_compaction_does_not_pay_for_a_summary_of_a_summary() {
        // The same guard, from the other side: straight after a
        // compaction the middle *is* the summary, and summarising that
        // again reclaims nothing.
        let provider = answers(vec![Completion {
            content: "Earlier: read some files.".into(),
            ..Completion::default()
        }]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);

        assert!(session.compact(&provider, None, None).await.unwrap().is_some());
        assert!(!session.plan().runnable(), "there is nothing left to reclaim");
    }

    #[tokio::test]
    async fn what_the_window_is_told_afterwards_is_the_conversation_that_exists() {
        // Zeroing it read as an empty window until the next turn was
        // measured — on the status bar, in `/context`, and in the
        // figure `should_compact` decides from.
        let provider = answers(vec![Completion {
            content: "Earlier: read some files.".into(),
            ..Completion::default()
        }]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);
        session.context_used = 180_000;

        let done = session.compact(&provider, None, None).await.unwrap().unwrap();

        assert_eq!(session.context_used, session.estimated() as u32);
        assert!(session.context_used > 0, "the conversation did not vanish");
        assert!(done.reclaimed > 0, "and the window got something back");
        assert!(session.context_used < 180_000);
    }

    #[tokio::test]
    async fn the_request_that_summarises_is_smaller_than_what_it_summarises() {
        /*
          Made at the one moment the conversation is nearly as large as
          the window it has to fit inside, so the margin cannot be left
          to luck. Tool results are clipped head and tail **in the
          request**; the history is not touched until the moment it is
          replaced.
        */
        let provider = answers(vec![Completion {
            content: "a summary".into(),
            ..Completion::default()
        }]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);
        let untouched = session.history.clone();
        let split = session.plan().split;

        session.compact(&provider, None, None).await.unwrap();

        let asked = provider.seen.lock().unwrap();
        let sent: usize = asked[0].iter().map(weigh).sum();
        let whole = weight_of(&untouched[..split]);
        assert!(sent < whole / 2, "the request carried {sent} of {whole}");
        assert!(
            asked[0].iter().any(|m| m.content.contains("more lines")),
            "and it says where it cut"
        );
    }

    #[tokio::test]
    async fn an_empty_focus_leaves_the_prompt_the_bytes_it_already_was() {
        async fn prompt(focus: Option<&str>) -> String {
            let provider = answers(vec![Completion {
                content: "a summary".into(),
                ..Completion::default()
            }]);
            let mut session = session(Mode::Ask);
            session.history = conversation(6);
            session.compact(&provider, focus, None).await.unwrap();
            let asked = provider.seen.lock().unwrap();
            asked[0].last().unwrap().content.clone()
        }

        let plain = prompt(None).await;
        assert_eq!(prompt(Some("   ")).await, plain);
        assert_eq!(prompt(Some("")).await, plain);

        let focused = prompt(Some("the Milvus schema decisions")).await;
        assert!(focused.starts_with(&plain), "the default prompt is still in front");
        assert!(focused.contains("the Milvus schema decisions"));
    }

    #[tokio::test]
    async fn an_open_to_do_list_survives_being_summarised_away() {
        /*
          The list is state, not prose. The summary is asked what is
          outstanding and usually says — but a checklist that is
          *usually* carried is not a checklist, and losing it is
          silent: the model simply stops being reminded of steps it
          never did.
        */
        let plan_call = ToolCall {
            id: "t1".into(),
            name: "todo_write".into(),
            arguments: r#"{"steps":[]}"#.into(),
            };
        let steps = "1. [ ] wire the preview\n2. [x] read the settings\n3. [ ] write the tests";

        let provider = answers(vec![Completion {
            content: "Earlier: started the work.".into(),
            ..Completion::default()
        }]);
        let mut session = session(Mode::Ask);
        let mut history = conversation(6);
        // Written early, where compaction will summarise it away, and
        // beside another call whose result is not carried.
        history.insert(
            2,
            Message::assistant_calling(
                "",
                vec![
                    plan_call.clone(),
                    ToolCall { id: "t2".into(), name: "read".into(), arguments: "{}".into() },
                ],
            ),
        );
        history.insert(3, Message::tool_result("t1", steps));
        history.insert(4, Message::tool_result("t2", "a file"));
        session.history = history;

        assert!(session.compact(&provider, None, None).await.unwrap().is_some());

        let after = session.history();
        assert!(
            after.iter().any(|m| m.content == steps),
            "the list came through the compaction"
        );
        // And the call it answers came with it, with the orphaned one
        // left behind: a result with no call is as malformed as a call
        // with no result.
        let calls: Vec<&str> = after
            .iter()
            .flat_map(|m| m.tool_calls.iter())
            .map(|c| c.id.as_str())
            .collect();
        assert!(calls.contains(&"t1"));
        assert!(!calls.contains(&"t2"));
    }

    #[tokio::test]
    async fn the_summary_is_asked_for_without_tools() {
        // Offering them invites the model to go and look things up
        // again, which is the opposite of the point.
        let provider = answers(vec![Completion {
            content: "a summary".into(),
            ..Completion::default()
        }]);
        let mut session = session(Mode::Ask);
        session.history = conversation(6);
        session.compact(&provider, None, None).await.unwrap();

        let asked = provider.seen.lock().unwrap();
        assert_eq!(asked.len(), 1);
        assert!(asked[0].last().unwrap().content.contains("Summarise everything above"));
    }

    #[test]
    fn compaction_waits_until_the_window_is_nearly_full() {
        let mut session = session(Mode::Ask);
        session.context_used = 100_000; // half of 200,000
        assert!(!session.should_compact());
        session.context_used = 180_000;
        assert!(session.should_compact());
    }

    #[test]
    fn a_threshold_switched_off_never_compacts() {
        // Off is a decision, and a conversation that then runs into the
        // provider's limit ran into it because somebody chose that.
        let mut session = session(Mode::Ask);
        session.set_auto_compact(None);
        session.context_used = 199_999;
        assert!(!session.should_compact());
    }

    #[test]
    fn a_threshold_moved_down_compacts_sooner() {
        let mut session = session(Mode::Ask);
        session.context_used = 120_000; // 60% of 200,000
        assert!(!session.should_compact(), "85% is not reached");
        session.set_auto_compact(Some(60));
        assert!(session.should_compact());
    }

    #[test]
    fn a_model_with_no_window_configured_cannot_compact_at_any_threshold() {
        /*
          Not the same thing as off, and the difference is the whole
          reason the settings row says so out loud: nothing on the wire
          reports a context window, so a model set up without one grows
          until the provider refuses it — at 50%, at 85%, at any
          setting, with nothing on screen to say why.
        */
        let mut config = config(Mode::Ask);
        config.context_window = None;
        let mut session = Session::new(config, "s");
        session.set_auto_compact(Some(COMPACT_FLOOR));
        session.context_used = 10_000_000;
        assert!(!session.should_compact());
    }

    #[test]
    fn how_full_the_window_is_counts_what_is_there_now_not_what_was_measured() {
        /*
          The lag this closes, as it happens: a turn reads four files and
          runs a build, all of which lands in the history *after* the
          provider counted the request that asked for it. On the measured
          figure alone the conversation is 0% full and the next turn —
          the one that carries all of it — is the one that finds out.
        */
        let mut session = session(Mode::Ask);
        session.history = vec![
            Message::user("ask"),
            // 700,000 characters is ~175,000 tokens: 87% of the window.
            Message::tool_result("c0", "x".repeat(700_000)),
        ];
        assert_eq!(session.context_used, 0, "nothing has been measured yet");

        assert!(session.context_percent().unwrap() >= 85);
        assert!(session.should_compact());
    }

    #[test]
    fn the_measurement_still_wins_when_it_is_the_larger_of_the_two() {
        // The estimate can bring the decision forward. It must not be
        // able to push a figure the provider measured back down —
        // characters over four is an estimate, and the cached prefix,
        // the images and the tool schemas are all things it reads low.
        let mut session = session(Mode::Ask);
        session.context_used = 180_000;
        session.history = vec![Message::user("one short question")];
        assert!(session.should_compact());
    }

    #[test]
    fn the_wire_names_are_the_ones_typescript_reads() {
        // The window matches on these strings. A serde default that
        // produced `cost_usd` here would leave the status bar reading
        // `undefined` with nothing in the build to say why.
        let turn = serde_json::to_value(TurnEvent::Turn {
            input: 10,
            cached: Some(5),
            output: 2,
            cost_usd: 0.01,
            message: Spend { input: 30, cached: Some(5), output: 7, cost_usd: 0.04 },
            spent: 0.09,
            hit_rate: Some(50),
            estimated: false,
            context_percent: Some(12),
        })
        .unwrap();
        assert_eq!(turn["kind"], "turn");
        assert!(turn.get("costUsd").is_some());
        assert!(turn.get("hitRate").is_some());
        assert_eq!(turn["contextPercent"], 12);
        assert_eq!(turn["estimated"], false);
        // The message's running totals, under the names the window reads.
        assert_eq!(turn["message"]["output"], 7);
        assert_eq!(turn["message"]["costUsd"], 0.04);
        assert_eq!(turn["spent"], 0.09);

        /*
          An unknown figure crosses the wire as `null`, never as `0`.

          The window has to be able to draw `cache —`, and it can only do
          that if "nobody could read it" survives serialisation. A serde
          attribute that skipped these would have them arrive as
          `undefined`, which reads as zero in the arithmetic on the other
          side.
        */
        let unread = serde_json::to_value(TurnEvent::Turn {
            input: 10,
            cached: None,
            output: 2,
            cost_usd: 0.01,
            message: Spend { input: 30, cached: None, output: 7, cost_usd: 0.04 },
            spent: 0.09,
            hit_rate: None,
            estimated: true,
            context_percent: None,
        })
        .unwrap();
        assert_eq!(unread["cached"], Value::Null);
        assert_eq!(unread["hitRate"], Value::Null);
        assert_eq!(
            unread["message"]["cached"],
            Value::Null,
            "and a message nothing reported a cache for is unknown, not uncached"
        );
        assert_eq!(unread["estimated"], true);

        let finished = serde_json::to_value(TurnEvent::Finished {
            reason: "stop".into(),
        })
        .unwrap();
        assert_eq!(finished["kind"], "finished");

        let arguments = json!({ "cmd": "ls" });
        let asked = serde_json::to_value(TurnEvent::NeedsApproval {
            id: "c1".into(),
            name: "bash".into(),
            target: subject_of(&arguments),
            arguments,
        })
        .unwrap();
        assert_eq!(asked["kind"], "needsApproval");
        assert_eq!(asked["arguments"]["cmd"], "ls");
        // The row names the call while the card waits, so it has to
        // arrive with the question rather than with the result.
        assert_eq!(asked["target"], "ls");
    }

    #[test]
    fn a_command_is_found_under_either_name_the_bash_tool_takes() {
        // `bash.rs` reads `&["cmd", "command"]`, so a model that
        // spells it the long way runs — and used to leave the row
        // reading `Bash` with nothing beside it.
        assert_eq!(subject_of(&json!({ "cmd": "tree -a" })), "tree -a");
        assert_eq!(subject_of(&json!({ "command": "tree -a" })), "tree -a");
    }

    #[test]
    fn the_grant_is_the_same_whichever_way_the_command_was_spelled() {
        /*
          The other half of that bug, and the expensive half.

          The approval key read `cmd` alone. A model that wrote
          `command` keyed on the bare tool name — so the grant the
          window stored (`bash:lsof :3000`) was never the grant the
          backend looked for, and the same question came back on every
          single call with no way to stop it.

          A grant under plain `bash` would have been worse than the
          nagging: one yes to one command, and every command after it
          waved through.
        */
        let spelled_out = json!({ "command": "lsof -i :3000" });
        let shortened = json!({ "cmd": "lsof -i :3000" });
        let long = command_of(&spelled_out);
        let short = command_of(&shortened);
        assert_eq!(long, short);
        assert_eq!(
            approval_key("bash", long),
            approval_key("bash", short),
            "the same command must key the same way whichever name it arrived under"
        );
        assert_eq!(approval_key("bash", long), "bash:lsof :3000");
        assert_ne!(approval_key("bash", long), "bash");
    }

    #[test]
    fn an_empty_command_is_no_command_rather_than_a_grant_over_everything() {
        // Whitespace is not a command, and keying on it would store a
        // grant under `bash:` that nothing could ever match — or, with
        // the old `None`, one under `bash` that matched everything.
        let blank = json!({ "cmd": "   " });
        let nothing = json!({});
        assert_eq!(command_of(&blank), None);
        assert_eq!(command_of(&nothing), None);
    }

    #[test]
    fn a_subject_is_one_line_however_it_arrived() {
        // Rows are one line. A heredoc or a wrapped argument that
        // keeps its newlines makes the row as tall as the command.
        assert_eq!(
            subject_of(&json!({ "cmd": "git commit -m 'one\n\ntwo'" })),
            "git commit -m 'one two'"
        );
        // Blank is not an answer: the next key gets its turn.
        assert_eq!(subject_of(&json!({ "cmd": "  ", "path": "src/a.rs" })), "src/a.rs");
        assert_eq!(subject_of(&json!({ "why": "because" })), "");
    }

    #[test]
    fn a_session_starts_with_nothing_but_its_system_prompt() {
        let session = session(Mode::Ask);
        assert!(session.history().is_empty());
        assert_eq!(session.messages().len(), 1);
        assert_eq!(session.messages()[0].role, Role::System);
    }

    #[test]
    fn the_context_a_tool_gets_is_only_the_root() {
        let ctx = ToolContext::new(PathBuf::from("/tmp"));
        assert_eq!(ctx.root(), PathBuf::from("/tmp"));
    }
}
