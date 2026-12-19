//! A sub-agent: a whole conversation that happens inside one tool call.
//!
//! `TOOLS.md` calls this **the cost lever hiding in group E**, and the
//! arithmetic is the clearest in the whole document. "Which file handles
//! the retry, and does it respect the timeout?" is answered by reading
//! twenty files and returning one sentence. Asked on the main thread,
//! those twenty files enter the prefix and are re-sent on every turn for
//! the rest of the session. Asked here, they enter a context that is
//! thrown away, and what comes back is the sentence.
//!
//! The same document names the other half: this is **the only safe place
//! for a cheaper model**. It is off the main thread, so it forfeits no
//! cache — the parent's prefix is untouched while it runs. That is not
//! wired up yet; the sub-agent uses the one provider there is.
//!
//! ## What it is allowed to do
//!
//! Read, and nothing else. `tools::SUB_TOOLS` is the list and it is read
//! only on purpose:
//!
//! - **Nothing it changes could be reviewed.** Its conversation is
//!   discarded, so an edit it made would appear in the parent's history
//!   as a sentence claiming an edit was made, with no diff, no path and
//!   no row in the transcript to open.
//! - **Nobody can be asked.** `ask_user` and `plan` put a card on screen
//!   and wait; a card from a conversation the person cannot see is a card
//!   they cannot answer.
//! - **No `task`.** A sub-agent that can spawn one is a tree with no
//!   bottom and a bill with no ceiling.
//!
//! ## What it costs, and who pays
//!
//! Its turns are written to the same ledger under the parent's session
//! id, so `/usage` counts them. Its total comes back as `costUsd` on the
//! tool result, which is the hook `session.rs` already reads for Exa — so
//! the parent's budget covers a sub-agent, and a runaway one trips the
//! same ceiling rather than a separate invisible one.
//!
//! **It cannot be interrupted.** The tool is synchronous by construction;
//! Escape cancels the parent's turn and this keeps going underneath it.
//! The step limit is the whole of the protection, which is why it is low.

use std::sync::Arc;

use serde_json::Value;
use tokio::sync::oneshot;

use crate::agent::ledger::{Ledger, Price, Surface};
use crate::agent::message::ToolCall;
use crate::agent::policy::Mode;
use crate::agent::provider::Provider;
use crate::agent::session::{BoxFuture, Approver, Pick, Picker, Session, SessionConfig, Turn, TurnEvent};
use crate::agent::tools::{self, ToolContext};

/// Short, because nothing can interrupt it.
///
/// A sub-task that has not answered in twelve round trips is not about
/// to: it is lost, and the honest thing is to hand back what it has and
/// let the model that asked decide.
pub const MAX_STEPS: usize = 12;

/// What a sub-agent came back with.
#[derive(Debug, Clone)]
pub struct Outcome {
    pub answer: String,
    pub cost_usd: f64,
}

/// What the `task` tool calls. A trait so the tool can be tested with a
/// scripted one rather than a provider.
pub trait Delegate: Send + Sync {
    /// Blocking: tools are dispatched on a blocking thread.
    ///
    /// `watcher` is where the running totals go. The caller has one
    /// because the tool it is running in has a row on screen; a
    /// sub-agent run without one simply reports to nobody.
    fn run(&self, prompt: &str, watcher: Option<&dyn tools::Progress>) -> Result<Outcome, String>;
}

/// The preamble a sub-agent is given.
///
/// Frozen, like every other one, and short for a reason that is not
/// style: a sub-agent's whole value is the ratio between what it reads
/// and what it says, and half of that is telling it plainly that a
/// paragraph is the deliverable.
pub const SUB_SYSTEM: &str = "\
You are a sub-agent inside Figy Harness, Figylo's coding agent, answering one \
question for the agent that called you. You can read the project — files, \
searches, the language server — and you cannot change anything or ask anyone a \
question.

Answer in a few hundred words at most. What you read is thrown away when you \
finish; only your answer is kept, so it has to stand on its own. Name files and \
lines exactly, say what you did not manage to find out, and do not describe how \
you looked.";

/// Hands the model only what a sub-agent may use.
struct ReadOnly;

impl Picker for ReadOnly {
    fn tools_for<'a>(&'a self, _prompt: &'a str) -> BoxFuture<'a, Pick> {
        Box::pin(async {
            Pick::free(tools::SUB_TOOLS.iter().map(|name| name.to_string()).collect())
        })
    }
}

/// Says no, because nobody is there to say yes.
///
/// With a read-only tool set nothing should ever reach it. It exists so
/// that a tool added to `SUB_TOOLS` carelessly is refused rather than
/// silently allowed.
struct NobodyHome;

impl Approver for NobodyHome {
    async fn approve(&self, _call: &ToolCall, _arguments: &Value) -> bool {
        false
    }

    fn remembered(&self, _key: &str) -> bool {
        false
    }
}

/// A sub-agent that runs against the same provider as its parent.
pub struct SubAgent<P: Provider> {
    handle: tokio::runtime::Handle,
    provider: Arc<P>,
    /// The parent's, so a sub-agent's turns land in the same `/usage`.
    session_id: String,
    surface: Surface,
    model: String,
    price: Price,
    context_window: Option<u32>,
    /// The parent's ceiling, applied again here. Not the parent's
    /// *remaining* budget, which the tool has no way to know — a looser
    /// bound than the ideal one, and still a bound.
    budget_usd: Option<f64>,
    ledger: Option<Arc<Ledger>>,
    /// Built fresh per run: the sub-agent gets the project and the
    /// language server, never the shell and never the person.
    root: std::path::PathBuf,
    lsp: Option<Arc<dyn crate::agent::code::Lsp>>,
}

impl<P: Provider> SubAgent<P> {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        handle: tokio::runtime::Handle,
        provider: Arc<P>,
        session_id: String,
        surface: Surface,
        model: String,
        price: Price,
        root: std::path::PathBuf,
    ) -> Self {
        Self {
            handle,
            provider,
            session_id,
            surface,
            model,
            price,
            context_window: None,
            budget_usd: None,
            ledger: None,
            root,
            lsp: None,
        }
    }

    pub fn with_limits(mut self, context_window: Option<u32>, budget_usd: Option<f64>) -> Self {
        self.context_window = context_window;
        self.budget_usd = budget_usd;
        self
    }

    pub fn with_ledger(mut self, ledger: Option<Arc<Ledger>>) -> Self {
        self.ledger = ledger;
        self
    }

    pub fn with_lsp(mut self, lsp: Arc<dyn crate::agent::code::Lsp>) -> Self {
        self.lsp = Some(lsp);
        self
    }
}

impl<P: Provider> Delegate for SubAgent<P> {
    fn run(&self, prompt: &str, watcher: Option<&dyn tools::Progress>) -> Result<Outcome, String> {
        let mut session = Session::new(
            SessionConfig {
                session_id: self.session_id.clone(),
                surface: self.surface,
                model: self.model.clone(),
                price: self.price,
                // Read-only tools, so the mode decides nothing. `Plan`
                // rather than `Ask` anyway: if something that writes
                // ever reaches this list, the mode refuses it with an
                // explanation instead of hanging on an approver that
                // always says no.
                mode: Mode::Plan,
                context_window: self.context_window,
                /*
                  Off, and the step cap is why.

                  A sub-agent is twelve round trips with nobody
                  watching, which is a different shape of problem from
                  a conversation somebody is having: it cannot outlive
                  its own ceiling, so the window it would compact to
                  save is one it will never reach. What compaction
                  would add is a second model call, unasked for and
                  unseen, inside a task that is already bounded.

                  A sub-agent that genuinely runs out of window should
                  come back and say so, where the parent can read it.
                */
                auto_compact: None,
                budget_usd: self.budget_usd,
                max_steps: Some(MAX_STEPS),
            },
            SUB_SYSTEM,
        );

        let mut ctx = ToolContext::new(self.root.clone());
        if let Some(lsp) = &self.lsp {
            ctx = ctx.with_lsp(Arc::clone(lsp));
        }

        /*
          The events are read for their numbers and thrown away.

          A sub-agent's text and tool calls interleaved into the
          parent's transcript would read as the parent doing them,
          which is the one thing this is not. What the window sees is
          the row for the `task` call itself, open to its answer.

          Its *spending* is a different matter and does cross: it is
          the parent's money, it counts against the parent's ceiling,
          and without it the meter sat frozen for the length of the
          most expensive call the agent can make. The channel used to
          be dropped on the floor, so the numbers were thrown out with
          the messages for want of anywhere to put them.
        */
        let (events, mut watched) = tokio::sync::mpsc::unbounded_channel();
        let (_never, cancel) = oneshot::channel();

        let result = {
            let send = session.send(
                prompt,
                // A sub-agent is handed a question, never a picture: what
                // it reads is thrown away, and an image that reached it
                // would be paid for and then discarded unseen.
                Vec::new(),
                Turn {
                    provider: self.provider.as_ref(),
                    picker: &ReadOnly,
                    approver: &NobodyHome,
                    ctx: &ctx,
                    ledger: self.ledger.as_deref(),
                },
                events,
                cancel,
            );
            tokio::pin!(send);

            /*
              Drained alongside the conversation rather than after it.

              After it would be a report that arrives once there is
              nothing left to report — and the whole complaint this
              answers is a meter that only moves when the work is
              already over. The loop ends with `send`, so whatever is
              still queued is dropped: the figures are cumulative, so
              the last one through is the only one that would have
              been missed, and the tool's own result carries the final
              total anyway.
            */
            self.handle.block_on(async {
                let mut steps = 0;
                let mut report = |event| {
                    if let TurnEvent::Turn { message, .. } = event {
                        steps += 1;
                        if let Some(watcher) = watcher {
                            watcher.spent(steps, message.output, message.cost_usd);
                        }
                    }
                };

                let outcome = loop {
                    tokio::select! {
                        outcome = &mut send => break outcome,
                        Some(event) = watched.recv() => report(event),
                    }
                };

                /*
                  And whatever is still queued.

                  The loop reports as the work happens, which is the
                  point of it — but it only gets to look at the
                  channel when the conversation gives it the chance,
                  and a request that returns without ever yielding
                  gives it none. The figures are owed either way.
                */
                while let Ok(event) = watched.try_recv() {
                    report(event);
                }
                outcome
            })
        };
        result?;

        let answer = session
            .history()
            .iter()
            .rev()
            .find(|message| {
                message.role == crate::agent::message::Role::Assistant
                    && !message.content.trim().is_empty()
            })
            .map(|message| message.content.trim().to_string())
            .unwrap_or_default();

        if answer.is_empty() {
            return Err(
                "the sub-agent stopped without an answer — ask it something narrower, \
                 or look yourself"
                    .into(),
            );
        }

        Ok(Outcome {
            answer,
            cost_usd: session.spent(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::message::Usage;
    use serde_json::json;
    use crate::agent::provider::{Completion, StreamEvent, TurnRequest};
    use std::sync::Mutex;
    use tokio::sync::mpsc::UnboundedSender;

    /// A provider that answers from a script and records what it was
    /// offered, which is how the tool set is checked.
    struct Scripted {
        answers: Mutex<Vec<Completion>>,
        tools: Mutex<Vec<Value>>,
    }

    impl Provider for Scripted {
        async fn complete(
            &self,
            request: TurnRequest,
            _events: UnboundedSender<StreamEvent>,
            _cancel: oneshot::Receiver<()>,
        ) -> Result<Completion, String> {
            self.tools.lock().unwrap().push(request.tools);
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

    fn said(text: &str) -> Completion {
        Completion {
            content: text.into(),
            tool_calls: Vec::new(),
            usage: Some(Usage { input: 4000, output: 100, cached: Some(0), write: None }),
            finish_reason: "stop".into(),
        }
    }

    fn sub(provider: Arc<Scripted>) -> SubAgent<Scripted> {
        SubAgent::new(
            tokio::runtime::Handle::current(),
            provider,
            "s1".into(),
            Surface::Window,
            "test".into(),
            Price { input: 3.0, cached_input: 0.3, output: 15.0 },
            std::env::temp_dir(),
        )
    }

    /// Blocking, inside a runtime, which is how a tool calls it.
    async fn run_on_a_blocking_thread(
        agent: SubAgent<Scripted>,
        prompt: &'static str,
    ) -> Result<Outcome, String> {
        watched_on_a_blocking_thread(agent, prompt, None).await
    }

    async fn watched_on_a_blocking_thread(
        agent: SubAgent<Scripted>,
        prompt: &'static str,
        watcher: Option<Arc<dyn tools::Progress>>,
    ) -> Result<Outcome, String> {
        tokio::task::spawn_blocking(move || agent.run(prompt, watcher.as_deref()))
            .await
            .unwrap()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn what_comes_back_is_the_answer_and_what_it_cost() {
        let provider = Arc::new(Scripted {
            answers: Mutex::new(vec![said("`src/net/api.rs:88` ignores the timeout.")]),
            tools: Mutex::new(Vec::new()),
        });
        let outcome = run_on_a_blocking_thread(sub(Arc::clone(&provider)), "where are retries?")
            .await
            .unwrap();

        assert_eq!(outcome.answer, "`src/net/api.rs:88` ignores the timeout.");
        assert!(
            outcome.cost_usd > 0.0,
            "it reaches the parent's budget as the tool's own charge"
        );
    }

    /// Everything the watcher was told, in order.
    #[derive(Default)]
    struct Watcher {
        lines: Mutex<Vec<String>>,
        spent: Mutex<Vec<(u32, u32, f64)>>,
    }

    impl tools::Progress for Watcher {
        fn line(&self, text: &str) {
            self.lines.lock().unwrap().push(text.to_string());
        }

        fn spent(&self, steps: u32, output: u32, cost_usd: f64) {
            self.spent.lock().unwrap().push((steps, output, cost_usd));
        }
    }

    fn asked(call: &str, args: Value) -> Completion {
        Completion {
            content: String::new(),
            tool_calls: vec![ToolCall {
                id: format!("call_{call}"),
                name: call.into(),
                arguments: args.to_string(),
            }],
            usage: Some(Usage { input: 4000, output: 100, cached: Some(0), write: None }),
            finish_reason: "tool_calls".into(),
        }
    }

    /*
      The meter used to sit still for the length of the most expensive
      call the agent can make.

      A sub-agent is a whole conversation inside one tool call, and its
      events were sent to a channel that was dropped on the floor — so
      its spending went out with its messages, for want of anywhere to
      put it. Twelve round trips could go by with nothing on screen
      moving but the clock.
    */
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sub_agent_reports_what_it_is_spending_while_it_spends_it() {
        let provider = Arc::new(Scripted {
            answers: Mutex::new(vec![
                asked("ls", json!({ "path": "." })),
                asked("ls", json!({ "path": "src" })),
                said("`src/net/api.rs:88` ignores the timeout."),
            ]),
            tools: Mutex::new(Vec::new()),
        });
        let watcher = Arc::new(Watcher::default());

        let outcome = watched_on_a_blocking_thread(
            sub(Arc::clone(&provider)),
            "where are retries?",
            Some(Arc::clone(&watcher) as Arc<dyn tools::Progress>),
        )
        .await
        .unwrap();

        let reported = watcher.spent.lock().unwrap().clone();
        assert_eq!(reported.len(), 3, "once per round trip, not once at the end");
        assert_eq!(
            reported.iter().map(|(steps, ..)| *steps).collect::<Vec<_>>(),
            vec![1, 2, 3]
        );
        for pair in reported.windows(2) {
            assert!(
                pair[1].1 >= pair[0].1 && pair[1].2 >= pair[0].2,
                "running totals, which only run forwards: {:?} then {:?}",
                pair[0],
                pair[1]
            );
        }
        let (_, _, last) = *reported.last().unwrap();
        assert!(
            (last - outcome.cost_usd).abs() < 1e-9,
            "and what was watched is what the parent is charged"
        );
    }

    /*
      The firewall is the whole point of the thing, and a channel that
      now carries something is exactly where it would be breached.
    */
    #[tokio::test(flavor = "multi_thread")]
    async fn the_numbers_cross_and_nothing_it_read_or_said_does() {
        let provider = Arc::new(Scripted {
            answers: Mutex::new(vec![
                asked("ls", json!({ "path": "." })),
                said("a sentence the parent should never be handed verbatim"),
            ]),
            tools: Mutex::new(Vec::new()),
        });
        let watcher = Arc::new(Watcher::default());

        watched_on_a_blocking_thread(
            sub(Arc::clone(&provider)),
            "have a look",
            Some(Arc::clone(&watcher) as Arc<dyn tools::Progress>),
        )
        .await
        .unwrap();

        assert!(
            watcher.lines.lock().unwrap().is_empty(),
            "not one line of its conversation reached the parent's transcript"
        );
        assert!(
            !watcher.spent.lock().unwrap().is_empty(),
            "while the figures did"
        );
    }

    /// The whole argument for a sub-agent is that it cannot change
    /// anything, because nothing it changed could be reviewed.
    #[tokio::test(flavor = "multi_thread")]
    async fn it_is_offered_nothing_that_writes_runs_asks_or_delegates() {
        let provider = Arc::new(Scripted {
            answers: Mutex::new(vec![said("nothing to report")]),
            tools: Mutex::new(Vec::new()),
        });
        run_on_a_blocking_thread(sub(Arc::clone(&provider)), "have a look")
            .await
            .unwrap();

        let offered = provider.tools.lock().unwrap()[0].clone();
        let names: Vec<String> = offered
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["function"]["name"].as_str().map(str::to_string))
            .collect();

        assert!(names.contains(&"read".to_string()));
        assert!(names.contains(&"grep".to_string()));
        for forbidden in ["edit", "write", "bash", "git_commit", "ask_user", "plan", "task"] {
            assert!(
                !names.contains(&forbidden.to_string()),
                "a sub-agent must not be offered {forbidden}"
            );
        }
    }

    /// A model that stops without saying anything has not answered, and
    /// an empty tool result is worse than a sentence saying so.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_sub_agent_that_says_nothing_is_an_error_rather_than_an_empty_answer() {
        let provider = Arc::new(Scripted {
            answers: Mutex::new(vec![said("   ")]),
            tools: Mutex::new(Vec::new()),
        });
        let error = run_on_a_blocking_thread(sub(provider), "look into it")
            .await
            .unwrap_err();
        assert!(error.contains("without an answer"));
    }
}
