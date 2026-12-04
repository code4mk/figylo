//! The gate: whether any of the rest of this was worth building.
//!
//! Phases 1–4 are local and cost nothing, so they stand on their own.
//! Phases 5–7 are a bet — a vector database, an embedding bill, a second
//! TLS stack and a tool in every request's prefix — and a retrieval system
//! without an evaluation is a matter of opinion. claude-context publishes
//! one. This is ours.
//!
//! ## What is measured, and what it is measured against
//!
//! Twenty questions in [`questions.json`], taken verbatim out of the
//! transcripts of building this app. Each carries the commit that answered
//! it at the time, and the files that commit changed are the answer. That
//! ordering is the whole guarantee: the answers were fixed before the index
//! existed, so no question here can have been quietly shaped around what
//! the index happens to return.
//!
//! The measure is **the answer in the top three**. Not in the top ten,
//! because a model that has to read ten results has not been helped much,
//! and not the top one, because two files can both be a fair answer to
//! "where would I go for this".
//!
//! ## Four legs, and why the fusion gate needs three of them
//!
//! - [`Leg::Symbol`] — `atlas_symbol` over SQLite. The free half, and the
//!   control: whatever the paid half does, it has to beat this.
//! - [`Leg::Dense`] — the embedding vector alone.
//! - [`Leg::Sparse`] — Milvus's own BM25 alone.
//! - [`Leg::Hybrid`] — the two fused by RRF, which is what ships.
//!
//! **If hybrid does not beat both of the single legs, the fusion is wrong**
//! and phase 7's ranking is the thing to change. The sparse leg is Milvus's
//! BM25 and not SQLite's FTS5, even though FTS5 is right here and free to
//! run: they are different tokenisers over differently chunked text, so a
//! fusion gate against FTS5 would be comparing three things that differ in
//! more than the fusion.
//!
//! ## A leg that did not run is not a leg that passed
//!
//! Three of the four need a Milvus and a funded key, which CI has neither
//! of. So an unavailable leg reports [`Outcome::Unavailable`] with the
//! reason, the fusion gate returns [`Verdict::NotMeasured`], and
//! [`Verdict::passed`] is false for it. The one failure mode this file
//! exists to prevent is a green check mark that means "we did not look".
//!
//! ## What runs in CI, then
//!
//! The symbol leg, every time, against this repository — which is checked
//! in, so the input is the same on every machine — compared against the
//! counts recorded in [`baseline.json`]. A count that drops is a
//! regression and fails the build. The counts are integers rather than
//! percentages because a float that drifts in its last bit is not a
//! regression and should not be able to look like one.
//!
//! ## The second measurement, which is not about ranking at all
//!
//! Good answers are not the point; cheaper tasks are. [`Comparison`] is
//! the ledger side of the gate: the same tasks with the atlas and without,
//! on dollars per task, turns to the first edit, and the cached-read hit
//! rate. Two rules there are worth more than any ranking number:
//!
//! - **If the hit rate falls, it is a net loss however good the answers
//!   look.** A tool in the prefix that invalidates the cache costs every
//!   turn of every session, including the ones that never search.
//! - **A model that searches and then greps anyway has paid for both.**
//!   [`paid_twice`] names it from the transcript, and it is the first
//!   thing to look at when the answers improved and the bill did not.
//!
//! [`questions.json`]: https://github.com/code4mk/figylo/blob/main/src-tauri/evaluation/questions.json
//! [`baseline.json`]: https://github.com/code4mk/figylo/blob/main/src-tauri/evaluation/baseline.json

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::db::Db;
use crate::agent::message::Message;

/// The question set, compiled in.
///
/// `include_str!` rather than a path read at runtime: the evaluation has to
/// run from a test binary, from CI, and from a packaged build, and a
/// relative path means something different in each of those.
pub const QUESTIONS_JSON: &str = include_str!("../../../evaluation/questions.json");

/// The recorded scores a run is compared against.
pub const BASELINE_JSON: &str = include_str!("../../../evaluation/baseline.json");

/// How far down the list still counts as an answer.
pub const TOP: usize = 3;

/// One question, with its answer known in advance.
#[derive(Debug, Clone, Deserialize)]
pub struct Question {
    pub id: String,
    /// As somebody typed it, including the spelling.
    pub ask: String,
    /// The commit that answered it. The audit trail for "not invented".
    pub answered_by: String,
    /// The paths that commit changed to answer it. A hit is any of them.
    pub expect: Vec<String>,
    #[serde(default)]
    pub note: String,
}

#[derive(Debug, Deserialize)]
struct Set {
    questions: Vec<Question>,
}

/// The twenty questions.
///
/// Panics on a malformed file, because the file is checked in beside this
/// one and a test reads it: there is no runtime in which a bad parse here
/// is a condition to recover from rather than a thing to fix.
pub fn questions() -> Vec<Question> {
    let set: Set = serde_json::from_str(QUESTIONS_JSON)
        .unwrap_or_else(|e| panic!("evaluation/questions.json does not parse: {e}"));
    set.questions
}

/// Which retrieval is being measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Leg {
    /// `atlas_symbol` over SQLite. Free, local, and the control.
    Symbol,
    /// The embedding vector alone.
    Dense,
    /// Milvus's BM25 alone.
    Sparse,
    /// The two fused by RRF. What ships.
    Hybrid,
}

impl Leg {
    pub const ALL: [Leg; 4] = [Leg::Symbol, Leg::Dense, Leg::Sparse, Leg::Hybrid];

    pub fn name(self) -> &'static str {
        match self {
            Leg::Symbol => "symbol",
            Leg::Dense => "dense",
            Leg::Sparse => "sparse",
            Leg::Hybrid => "hybrid",
        }
    }

    /// Whether running it costs money and needs a server.
    pub fn needs_server(self) -> bool {
        !matches!(self, Leg::Symbol)
    }
}

/// Where the first right answer was, if it was anywhere.
///
/// Zero-based, so a rank of 0 is the top result. Paths are compared
/// exactly: the expected paths come out of `git show --stat`, the found
/// ones out of the index, and both are repository-relative with forward
/// slashes. A looser comparison — suffix, basename — would let
/// `src/services/git.ts` answer a question about `src-tauri/src/git/`.
pub fn rank_of(found: &[String], expect: &[String]) -> Option<usize> {
    found
        .iter()
        .position(|path| expect.iter().any(|wanted| wanted == path))
}

/// One leg's result over the whole set.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Score {
    pub asked: usize,
    /// Answered by the first result.
    pub top1: usize,
    /// Answered within [`TOP`]. The headline.
    pub top3: usize,
    /// Answered anywhere in the list it was given.
    pub found: usize,
    /// Sum of 1/(rank+1). Carried so a near miss at four is visible as
    /// movement even in a run where `top3` did not change.
    pub reciprocal: f64,
}

impl Score {
    pub fn tally(&mut self, rank: Option<usize>) {
        self.asked += 1;
        let Some(rank) = rank else { return };
        self.found += 1;
        self.reciprocal += 1.0 / (rank as f64 + 1.0);
        if rank < TOP {
            self.top3 += 1;
        }
        if rank == 0 {
            self.top1 += 1;
        }
    }

    /// The headline, 0.0–1.0.
    pub fn at3(&self) -> f64 {
        if self.asked == 0 {
            return 0.0;
        }
        self.top3 as f64 / self.asked as f64
    }

    pub fn mrr(&self) -> f64 {
        if self.asked == 0 {
            return 0.0;
        }
        self.reciprocal / self.asked as f64
    }

    pub fn line(&self) -> String {
        format!(
            "{}/{} in top {TOP}, {}/{} first, MRR {:.2}",
            self.top3,
            self.asked,
            self.top1,
            self.asked,
            self.mrr()
        )
    }
}

/// A leg either ran or it did not, and the difference is never hidden.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome {
    Measured(Score),
    /// With the reason in the words somebody would need to act on it.
    Unavailable(String),
}

impl Outcome {
    pub fn score(&self) -> Option<&Score> {
        match self {
            Outcome::Measured(score) => Some(score),
            Outcome::Unavailable(_) => None,
        }
    }
}

/// Run one leg over the set.
///
/// `find` is given the question as typed and the number of results to
/// return, and answers with paths in rank order. An error from it ends the
/// leg as [`Outcome::Unavailable`] rather than scoring the rest: a leg that
/// broke halfway is not a leg that scored badly, and averaging the two is
/// how a broken index comes to look like a mediocre one.
pub fn measure<F>(questions: &[Question], limit: usize, mut find: F) -> Outcome
where
    F: FnMut(&str, usize) -> Result<Vec<String>, String>,
{
    let mut score = Score::default();
    for question in questions {
        match find(&question.ask, limit) {
            Ok(found) => score.tally(rank_of(&found, &question.expect)),
            Err(error) => return Outcome::Unavailable(error),
        }
    }
    Outcome::Measured(score)
}

/// The symbol leg: what the free half answers, with no network call.
pub fn symbol_leg(db: &Db, workspace: &str, questions: &[Question], limit: usize) -> Outcome {
    measure(questions, limit, |ask, limit| {
        Ok(db
            .search_symbols(workspace, ask, None, limit)?
            .into_iter()
            .map(|(path, _)| path)
            .collect())
    })
}

/// Every leg's outcome, and the two verdicts that can be read off them.
#[derive(Debug, Clone, Default)]
pub struct Report {
    pub legs: BTreeMap<&'static str, Outcome>,
}

impl Report {
    pub fn record(&mut self, leg: Leg, outcome: Outcome) {
        self.legs.insert(leg.name(), outcome);
    }

    pub fn get(&self, leg: Leg) -> Option<&Outcome> {
        self.legs.get(leg.name())
    }

    fn score(&self, leg: Leg) -> Option<&Score> {
        self.get(leg).and_then(Outcome::score)
    }

    /// **Does the fusion earn its place?**
    ///
    /// Hybrid has to beat dense-only *and* sparse-only on the headline. Not
    /// tie: a fusion that matches its best input is two searches and a
    /// rerank bought for nothing, and the honest thing to do with it is
    /// ship the single leg.
    pub fn fusion(&self) -> Verdict {
        let missing: Vec<&str> = [Leg::Dense, Leg::Sparse, Leg::Hybrid]
            .into_iter()
            .filter(|leg| self.score(*leg).is_none())
            .map(Leg::name)
            .collect();
        if !missing.is_empty() {
            return Verdict::NotMeasured(format!(
                "the fusion gate needs dense, sparse and hybrid; {} did not run",
                missing.join(" and ")
            ));
        }

        let hybrid = self.score(Leg::Hybrid).expect("checked above");
        let dense = self.score(Leg::Dense).expect("checked above");
        let sparse = self.score(Leg::Sparse).expect("checked above");

        if hybrid.top3 > dense.top3 && hybrid.top3 > sparse.top3 {
            Verdict::Passed(format!(
                "hybrid {} beats dense {} and sparse {} in the top {TOP}",
                hybrid.top3, dense.top3, sparse.top3
            ))
        } else {
            Verdict::Failed(format!(
                "hybrid {} does not beat dense {} and sparse {} — the fusion is wrong, \
                 and phase 7's ranking is what to change",
                hybrid.top3, dense.top3, sparse.top3
            ))
        }
    }

    /// **Has anything that used to work stopped working?**
    ///
    /// Only legs that both ran and have a recorded baseline are compared. A
    /// leg nobody has a baseline for is new, and new is not a regression;
    /// it is a reason to record one.
    pub fn against(&self, baseline: &Baseline) -> Verdict {
        let mut fell = Vec::new();
        let mut checked = 0;
        for (name, outcome) in &self.legs {
            let (Some(score), Some(was)) = (outcome.score(), baseline.legs.get(*name)) else {
                continue;
            };
            checked += 1;
            if score.top3 < was.top3 {
                fell.push(format!(
                    "{name} answered {} of {} and used to answer {}",
                    score.top3, score.asked, was.top3
                ));
            }
        }
        if checked == 0 {
            return Verdict::NotMeasured("no leg both ran and has a recorded score".into());
        }
        if fell.is_empty() {
            Verdict::Passed(format!("{checked} leg(s) at or above the recorded score"))
        } else {
            Verdict::Failed(fell.join("; "))
        }
    }

    pub fn render(&self) -> String {
        let mut lines = Vec::new();
        for leg in Leg::ALL {
            match self.get(leg) {
                Some(Outcome::Measured(score)) => {
                    lines.push(format!("{:<7} {}", leg.name(), score.line()));
                }
                Some(Outcome::Unavailable(why)) => {
                    lines.push(format!("{:<7} not run — {why}", leg.name()));
                }
                None => lines.push(format!("{:<7} not run", leg.name())),
            }
        }
        lines.join("\n")
    }
}

/// Passed, failed, or nobody looked — and the third is not the first.
#[derive(Debug, Clone, PartialEq)]
pub enum Verdict {
    Passed(String),
    Failed(String),
    /// The measurement could not be taken. **Never treat this as a pass.**
    NotMeasured(String),
}

impl Verdict {
    /// True only for [`Verdict::Passed`].
    pub fn passed(&self) -> bool {
        matches!(self, Verdict::Passed(_))
    }

    /// True when the build should go red: a failure, and nothing else.
    /// An unmeasured gate blocks a *phase*; it does not break a *build*,
    /// because CI has no Milvus and never will have one.
    pub fn failed(&self) -> bool {
        matches!(self, Verdict::Failed(_))
    }

    pub fn says(&self) -> &str {
        match self {
            Verdict::Passed(text) | Verdict::Failed(text) | Verdict::NotMeasured(text) => text,
        }
    }
}

/// What each leg scored when somebody last recorded it.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Baseline {
    /// When, and against which commit, in words. Prose rather than a date
    /// type: it is read by people and compared by nothing.
    #[serde(default)]
    pub recorded: String,
    pub legs: BTreeMap<String, Recorded>,
}

/// One leg's recorded counts. Integers: a regression is a question that
/// stopped being answered, not a number that drifted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct Recorded {
    pub top3: usize,
    pub top1: usize,
}

pub fn baseline() -> Baseline {
    serde_json::from_str(BASELINE_JSON)
        .unwrap_or_else(|e| panic!("evaluation/baseline.json does not parse: {e}"))
}

// ---------------------------------------------------------------------------
// The ledger side: whether the answers made anything cheaper.
// ---------------------------------------------------------------------------

/// The tool whose worth is in question.
pub const SEARCH_TOOL: &str = "atlas_search";

/// The tools that searching was supposed to replace.
///
/// `read` is deliberately not here. Reading a file the search just named is
/// the index working — it said where to go and the model went there. Only a
/// second *search* is a second search.
pub const SEARCH_AGAIN: [&str; 3] = ["grep", "glob", "atlas_symbol"];

/// One tool call, flattened to the part worth comparing.
#[derive(Debug, Clone, PartialEq)]
pub struct Call {
    pub tool: String,
    /// Whichever argument carries the question: `query`, `pattern`,
    /// `command`. Empty when the call has none of them.
    pub query: String,
}

/// Every tool call in order, with the one argument that says what it asked.
pub fn calls_in(history: &[Message]) -> Vec<Call> {
    let mut calls = Vec::new();
    for message in history {
        for call in &message.tool_calls {
            let query = call
                .parsed()
                .ok()
                .and_then(|args| {
                    ["query", "pattern", "command", "path"]
                        .iter()
                        .find_map(|key| args.get(*key)?.as_str().map(str::to_string))
                })
                .unwrap_or_default();
            calls.push(Call {
                tool: call.name.clone(),
                query,
            });
        }
    }
    calls
}

/// A search that was paid for and then not believed.
#[derive(Debug, Clone, PartialEq)]
pub struct PaidTwice {
    pub searched: String,
    pub then_ran: String,
    pub then_asked: String,
    /// The words both asked about. What makes it the same question rather
    /// than a different one that happened to come next.
    pub shared: Vec<String>,
}

/// Searches followed by a second search for the same thing.
///
/// The failure the plan names by name: a model that calls `atlas_search`
/// and then greps anyway has paid for both, and the ledger will not move
/// however good the ranking gets. It is visible in the transcript, which is
/// why it is read out of the transcript rather than guessed at from totals.
///
/// Scoped to the turn: the window ends at the next user message. A grep
/// three turns later is a different question, and counting it would make
/// every long session look wasteful.
pub fn paid_twice(history: &[Message]) -> Vec<PaidTwice> {
    use crate::agent::message::Role;

    let mut found = Vec::new();
    let mut pending: Vec<(String, Vec<String>)> = Vec::new();

    for message in history {
        if message.role == Role::User {
            pending.clear();
        }
        for call in calls_in(std::slice::from_ref(message)) {
            if call.tool == SEARCH_TOOL {
                let words = super::search::query_words(&call.query);
                pending.push((call.query, words));
                continue;
            }
            if !SEARCH_AGAIN.contains(&call.tool.as_str()) {
                continue;
            }
            let again = super::search::query_words(&call.query);
            for (query, words) in &pending {
                let shared: Vec<String> = words
                    .iter()
                    .filter(|word| again.contains(word))
                    .cloned()
                    .collect();
                if !shared.is_empty() {
                    found.push(PaidTwice {
                        searched: query.clone(),
                        then_ran: call.tool.clone(),
                        then_asked: call.query.clone(),
                        shared,
                    });
                }
            }
        }
    }
    found
}

/// How many assistant turns before the first change to a file.
///
/// The measure of whether the index shortened the way in. Counted in
/// assistant turns rather than tool calls, because a turn is what a user
/// waits through and what the provider bills a prefix for.
pub fn turns_to_first_edit(history: &[Message]) -> Option<usize> {
    use crate::agent::message::Role;

    const WRITES: [&str; 4] = ["edit", "write", "fsops", "notebook_edit"];
    let mut turns = 0;
    for message in history {
        if message.role != Role::Assistant {
            continue;
        }
        turns += 1;
        if message
            .tool_calls
            .iter()
            .any(|call| WRITES.contains(&call.name.as_str()))
        {
            return Some(turns);
        }
    }
    None
}

/// One task, run once, with the atlas on or off.
#[derive(Debug, Clone, PartialEq)]
pub struct Task {
    pub id: String,
    pub with_atlas: bool,
    pub cost_usd: f64,
    /// 0–100, from [`crate::agent::message::Usage::hit_rate`].
    pub hit_rate: u8,
    pub turns_to_first_edit: Option<usize>,
    pub paid_twice: usize,
}

/// One side of the comparison, averaged.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Side {
    pub tasks: usize,
    pub cost_usd: f64,
    pub hit_rate: f64,
    pub turns: f64,
    pub paid_twice: usize,
}

impl Side {
    fn of(tasks: &[Task]) -> Self {
        let count = tasks.len();
        if count == 0 {
            return Self::default();
        }
        let timed: Vec<usize> = tasks.iter().filter_map(|t| t.turns_to_first_edit).collect();
        Self {
            tasks: count,
            cost_usd: tasks.iter().map(|t| t.cost_usd).sum::<f64>() / count as f64,
            hit_rate: tasks.iter().map(|t| t.hit_rate as f64).sum::<f64>() / count as f64,
            turns: if timed.is_empty() {
                0.0
            } else {
                timed.iter().sum::<usize>() as f64 / timed.len() as f64
            },
            paid_twice: tasks.iter().map(|t| t.paid_twice).sum(),
        }
    }
}

/// The same tasks, both ways.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub with: Side,
    pub without: Side,
}

impl Comparison {
    pub fn of(tasks: &[Task]) -> Self {
        let (with, without): (Vec<Task>, Vec<Task>) =
            tasks.iter().cloned().partition(|task| task.with_atlas);
        Self {
            with: Side::of(&with),
            without: Side::of(&without),
        }
    }

    /// **The row that matters.** Dollars per task has to move the right way,
    /// and the cached-read hit rate must not fall.
    ///
    /// The hit rate is checked first and on its own, because a fall there is
    /// a loss on every turn of every session — including the ones that never
    /// search — and no ranking number can buy it back.
    pub fn verdict(&self) -> Verdict {
        if self.with.tasks == 0 || self.without.tasks == 0 {
            return Verdict::NotMeasured(format!(
                "{} task(s) with the atlas and {} without; the comparison needs both",
                self.with.tasks, self.without.tasks
            ));
        }

        if self.with.hit_rate < self.without.hit_rate {
            return Verdict::Failed(format!(
                "the cached-read hit rate fell from {:.0}% to {:.0}% — the prefix is being \
                 invalidated, which is a net loss however good the answers look",
                self.without.hit_rate, self.with.hit_rate
            ));
        }

        if self.with.cost_usd >= self.without.cost_usd {
            let also = if self.with.paid_twice > 0 {
                format!(
                    "; {} search(es) were followed by a grep for the same thing, which is \
                     the first thing to look at",
                    self.with.paid_twice
                )
            } else {
                String::new()
            };
            return Verdict::Failed(format!(
                "${:.4} per task with the atlas against ${:.4} without{also}",
                self.with.cost_usd, self.without.cost_usd
            ));
        }

        Verdict::Passed(format!(
            "${:.4} per task against ${:.4}, hit rate {:.0}% against {:.0}%, \
             first edit at turn {:.1} against {:.1}",
            self.with.cost_usd,
            self.without.cost_usd,
            self.with.hit_rate,
            self.without.hit_rate,
            self.with.turns,
            self.without.turns
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::message::{Message, ToolCall};
    use std::path::{Path, PathBuf};

    fn call(name: &str, args: serde_json::Value) -> ToolCall {
        ToolCall {
            id: format!("call-{name}"),
            name: name.into(),
            arguments: args.to_string(),
        }
    }

    fn calling(calls: Vec<ToolCall>) -> Message {
        Message::assistant_calling("", calls)
    }

    // -- the question set itself ------------------------------------------

    #[test]
    fn there_are_twenty_questions_and_every_one_is_distinct() {
        let questions = questions();
        assert_eq!(questions.len(), 20, "the set is twenty questions");
        let mut ids: Vec<&str> = questions.iter().map(|q| q.id.as_str()).collect();
        ids.sort_unstable();
        let before = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), before, "two questions share an id");
    }

    /// The set rots the moment a file moves, and silently: every question
    /// about that file simply stops being answerable and the score drops
    /// with no explanation. This is the explanation.
    #[test]
    fn every_expected_answer_is_a_file_that_is_still_there() {
        let root = repository();
        for question in questions() {
            assert!(
                !question.expect.is_empty(),
                "{} expects nothing, so nothing can answer it",
                question.id
            );
            for path in &question.expect {
                assert!(
                    root.join(path).exists(),
                    "{} expects {path}, which has moved or gone — find where it went \
                     and update the question, or drop it",
                    question.id
                );
            }
        }
    }

    /// Every question has to be traceable to the commit that answered it.
    /// Without this the file's one claim — that the answers predate the
    /// index — rests on nothing a reader can check.
    #[test]
    fn every_question_names_the_commit_that_answered_it() {
        for question in questions() {
            assert!(
                question.answered_by.len() >= 7
                    && question
                        .answered_by
                        .chars()
                        .all(|c| c.is_ascii_hexdigit()),
                "{} cites {:?}, which is not a commit",
                question.id,
                question.answered_by
            );
            assert!(
                !question.ask.trim().is_empty(),
                "{} asks nothing",
                question.id
            );
        }
    }

    // -- scoring ----------------------------------------------------------

    #[test]
    fn the_rank_is_where_the_first_right_answer_sits() {
        let found = vec!["a.rs".to_string(), "b.rs".to_string(), "c.rs".to_string()];
        assert_eq!(rank_of(&found, &["b.rs".into()]), Some(1));
        assert_eq!(rank_of(&found, &["c.rs".into(), "b.rs".into()]), Some(1));
        assert_eq!(rank_of(&found, &["z.rs".into()]), None);
    }

    #[test]
    fn a_path_that_merely_ends_the_same_way_is_not_an_answer() {
        let found = vec!["src/services/git.ts".to_string()];
        assert_eq!(rank_of(&found, &["src-tauri/src/git/operations.rs".into()]), None);
    }

    #[test]
    fn a_fourth_place_answer_counts_as_found_but_not_as_answered() {
        let mut score = Score::default();
        score.tally(Some(3));
        assert_eq!(score.found, 1);
        assert_eq!(score.top3, 0);
        assert_eq!(score.top1, 0);
        assert!(score.mrr() > 0.0, "a near miss still shows as movement");
    }

    #[test]
    fn a_leg_that_answered_nothing_scores_zero_rather_than_dividing_by_it() {
        let score = Score::default();
        assert_eq!(score.at3(), 0.0);
        assert_eq!(score.mrr(), 0.0);
    }

    #[test]
    fn a_leg_that_broke_halfway_is_unavailable_and_not_a_bad_score() {
        let questions = questions();
        let mut asked = 0;
        let outcome = measure(&questions, 10, |_, _| {
            asked += 1;
            if asked > 3 {
                return Err("Milvus stopped answering".into());
            }
            Ok(vec!["nothing.rs".to_string()])
        });
        assert_eq!(
            outcome,
            Outcome::Unavailable("Milvus stopped answering".into()),
            "a leg that failed partway is not a leg that scored badly"
        );
    }

    // -- the fusion gate --------------------------------------------------

    fn scored(top3: usize) -> Outcome {
        Outcome::Measured(Score {
            asked: 20,
            top3,
            top1: top3 / 2,
            found: top3,
            reciprocal: top3 as f64,
        })
    }

    #[test]
    fn hybrid_has_to_beat_both_single_legs() {
        let mut report = Report::default();
        report.record(Leg::Dense, scored(9));
        report.record(Leg::Sparse, scored(11));
        report.record(Leg::Hybrid, scored(14));
        assert!(report.fusion().passed());
    }

    #[test]
    fn a_fusion_that_only_matches_its_best_input_has_bought_nothing() {
        let mut report = Report::default();
        report.record(Leg::Dense, scored(9));
        report.record(Leg::Sparse, scored(14));
        report.record(Leg::Hybrid, scored(14));
        let verdict = report.fusion();
        assert!(!verdict.passed());
        assert!(verdict.failed());
        assert!(verdict.says().contains("the fusion is wrong"));
    }

    #[test]
    fn a_gate_nobody_could_run_is_not_a_gate_that_passed() {
        let mut report = Report::default();
        report.record(Leg::Symbol, scored(7));
        report.record(
            Leg::Dense,
            Outcome::Unavailable("no embedding key is set".into()),
        );
        let verdict = report.fusion();
        assert!(!verdict.passed(), "an unmeasured gate must never read as a pass");
        assert!(
            !verdict.failed(),
            "and must not fail a build that was never able to run it"
        );
        assert!(matches!(verdict, Verdict::NotMeasured(_)));
        assert!(verdict.says().contains("dense"));
        assert!(verdict.says().contains("sparse"));
        assert!(verdict.says().contains("hybrid"));
    }

    // -- regression against the recorded score -----------------------------

    fn recorded(leg: &str, top3: usize) -> Baseline {
        let mut legs = BTreeMap::new();
        legs.insert(leg.to_string(), Recorded { top3, top1: 0 });
        Baseline {
            recorded: "a test".into(),
            legs,
        }
    }

    #[test]
    fn answering_one_question_fewer_than_last_time_is_a_regression() {
        let mut report = Report::default();
        report.record(Leg::Symbol, scored(6));
        let verdict = report.against(&recorded("symbol", 7));
        assert!(verdict.failed());
        assert!(verdict.says().contains("used to answer 7"));
    }

    #[test]
    fn answering_more_than_last_time_is_not_a_regression() {
        let mut report = Report::default();
        report.record(Leg::Symbol, scored(9));
        assert!(report.against(&recorded("symbol", 7)).passed());
    }

    #[test]
    fn a_leg_with_no_recorded_score_is_new_rather_than_broken() {
        let mut report = Report::default();
        report.record(Leg::Hybrid, scored(14));
        let verdict = report.against(&recorded("symbol", 7));
        assert!(matches!(verdict, Verdict::NotMeasured(_)));
    }

    #[test]
    fn the_recorded_baseline_parses_and_covers_the_leg_that_runs_everywhere() {
        let baseline = baseline();
        assert!(
            baseline.legs.contains_key(Leg::Symbol.name()),
            "the one leg CI can run has to have a recorded score to compare against"
        );
    }

    // -- the leg that actually runs ----------------------------------------

    /// Which questions the leg got wrong, and where it put the answer
    /// instead. The number says whether it regressed; this says what to go
    /// and look at.
    fn misses(db: &Db, workspace: &str, questions: &[Question]) -> String {
        let mut lines = Vec::new();
        for question in questions {
            let found: Vec<String> = db
                .search_symbols(workspace, &question.ask, None, 10)
                .unwrap_or_default()
                .into_iter()
                .map(|(path, _)| path)
                .collect();
            let rank = rank_of(&found, &question.expect);
            let where_it_is = match rank {
                Some(n) if n < TOP => continue,
                Some(n) => format!("at {}", n + 1),
                None => "nowhere in ten".to_string(),
            };
            lines.push(format!(
                "  {:<22} {where_it_is}; first was {}",
                question.id,
                found.first().map(String::as_str).unwrap_or("nothing")
            ));
        }
        if lines.is_empty() {
            return "  every question answered in the top three".into();
        }
        format!("missed:\n{}", lines.join("\n"))
    }

    fn repository() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("src-tauri has a parent")
            .to_path_buf()
    }

    /// The gate itself, over this repository, on every run.
    ///
    /// Slow by the standards of the tests around it — it walks and parses
    /// the project — and that is the price of a gate that measures the real
    /// index rather than a fixture arranged to pass.
    #[test]
    fn the_symbol_leg_still_answers_what_it_used_to() {
        let root = repository();
        let atlas = super::super::Atlas::in_memory().expect("an in-memory atlas");
        atlas
            .scan(&root, &super::super::Watch::none())
            .expect("the repository indexes");
        let workspace = super::super::Atlas::workspace_id(&root);

        let questions = questions();
        let outcome = symbol_leg(atlas.db(), &workspace, &questions, 10);
        let mut report = Report::default();
        report.record(Leg::Symbol, outcome);

        // Printed rather than only asserted on, so that `cargo test --lib
        // eval -- --nocapture` is how somebody re-records the baseline
        // instead of adding a throwaway println to find the numbers.
        println!("{}\n{}", report.render(), misses(atlas.db(), &workspace, &questions));

        let verdict = report.against(&baseline());
        assert!(
            !verdict.failed(),
            "{}\n\n{}\n\nIf this is a deliberate change, re-record \
             evaluation/baseline.json and say in the commit why fewer questions \
             are answered.",
            verdict.says(),
            report.render()
        );
    }

    // -- the transcript measurements ---------------------------------------

    #[test]
    fn a_search_followed_by_a_grep_for_the_same_thing_is_named() {
        let history = vec![
            Message::user("where do we refresh the token"),
            calling(vec![call(SEARCH_TOOL, serde_json::json!({ "query": "refresh token" }))]),
            calling(vec![call("grep", serde_json::json!({ "pattern": "refreshToken" }))]),
        ];
        let twice = paid_twice(&history);
        assert_eq!(twice.len(), 1);
        assert_eq!(twice[0].then_ran, "grep");
        assert!(twice[0].shared.contains(&"refresh".to_string()));
    }

    #[test]
    fn reading_the_file_the_search_named_is_the_index_working() {
        let history = vec![
            calling(vec![call(SEARCH_TOOL, serde_json::json!({ "query": "refresh token" }))]),
            calling(vec![call("read", serde_json::json!({ "path": "src/refresh.rs" }))]),
        ];
        assert!(
            paid_twice(&history).is_empty(),
            "going where the search pointed is the point of the search"
        );
    }

    #[test]
    fn a_grep_about_something_else_is_not_the_same_question_twice() {
        let history = vec![
            calling(vec![call(SEARCH_TOOL, serde_json::json!({ "query": "refresh token" }))]),
            calling(vec![call("grep", serde_json::json!({ "pattern": "window title" }))]),
        ];
        assert!(paid_twice(&history).is_empty());
    }

    #[test]
    fn a_grep_in_a_later_turn_is_a_later_question() {
        let history = vec![
            calling(vec![call(SEARCH_TOOL, serde_json::json!({ "query": "refresh token" }))]),
            Message::user("now something else"),
            calling(vec![call("grep", serde_json::json!({ "pattern": "refresh token" }))]),
        ];
        assert!(
            paid_twice(&history).is_empty(),
            "the window ends at the user's next message"
        );
    }

    #[test]
    fn the_first_edit_is_counted_in_turns_and_not_in_calls() {
        let history = vec![
            Message::user("fix it"),
            calling(vec![
                call("grep", serde_json::json!({ "pattern": "a" })),
                call("read", serde_json::json!({ "path": "b.rs" })),
            ]),
            calling(vec![call("edit", serde_json::json!({ "path": "b.rs" }))]),
        ];
        assert_eq!(turns_to_first_edit(&history), Some(2));
    }

    #[test]
    fn a_conversation_that_never_edited_anything_has_no_first_edit() {
        let history = vec![
            Message::user("explain this"),
            Message::assistant("here is what it does"),
        ];
        assert_eq!(turns_to_first_edit(&history), None);
    }

    // -- the ledger comparison ---------------------------------------------

    fn task(id: &str, with_atlas: bool, cost: f64, hit: u8) -> Task {
        Task {
            id: id.into(),
            with_atlas,
            cost_usd: cost,
            hit_rate: hit,
            turns_to_first_edit: Some(3),
            paid_twice: 0,
        }
    }

    #[test]
    fn cheaper_at_the_same_hit_rate_is_the_result_the_bet_was_for() {
        let comparison = Comparison::of(&[
            task("a", true, 0.08, 80),
            task("a", false, 0.14, 80),
        ]);
        assert!(comparison.verdict().passed());
    }

    #[test]
    fn a_hit_rate_that_fell_blocks_the_phase_even_when_it_got_cheaper() {
        let comparison = Comparison::of(&[
            task("a", true, 0.02, 60),
            task("a", false, 0.14, 85),
        ]);
        let verdict = comparison.verdict();
        assert!(verdict.failed());
        assert!(verdict.says().contains("net loss"));
    }

    #[test]
    fn no_cheaper_and_it_names_the_double_spend_as_the_place_to_look() {
        let mut with = task("a", true, 0.16, 85);
        with.paid_twice = 4;
        let comparison = Comparison::of(&[with, task("a", false, 0.14, 85)]);
        let verdict = comparison.verdict();
        assert!(verdict.failed());
        assert!(verdict.says().contains("followed by a grep"));
    }

    #[test]
    fn one_side_with_no_tasks_is_not_a_comparison() {
        let comparison = Comparison::of(&[task("a", true, 0.08, 80)]);
        assert!(matches!(comparison.verdict(), Verdict::NotMeasured(_)));
        assert!(!comparison.verdict().passed());
    }

    #[test]
    fn a_task_that_never_edited_does_not_drag_the_average_to_zero() {
        let mut never = task("a", true, 0.08, 80);
        never.turns_to_first_edit = None;
        let side = Side::of(&[never, task("b", true, 0.08, 80)]);
        assert_eq!(side.turns, 3.0, "averaged over the tasks that did edit");
    }

    #[test]
    fn the_report_says_which_legs_did_not_run_rather_than_leaving_them_out() {
        let mut report = Report::default();
        report.record(Leg::Symbol, scored(7));
        report.record(Leg::Dense, Outcome::Unavailable("no key".into()));
        let rendered = report.render();
        assert!(rendered.contains("dense   not run — no key"));
        assert!(rendered.contains("sparse  not run"));
        assert!(rendered.contains("hybrid  not run"));
    }

    #[test]
    fn only_the_symbol_leg_runs_without_a_server() {
        assert!(!Leg::Symbol.needs_server());
        for leg in [Leg::Dense, Leg::Sparse, Leg::Hybrid] {
            assert!(leg.needs_server(), "{} needs a server", leg.name());
        }
    }
}
