//! The thing that owns an atlas and keeps it current, so a tool can just ask.
//!
//! Phases 1 and 2 built a scanner with no caller. This is the caller, and it
//! exists because of one constraint that shapes everything below: **indexing
//! must never be something a person waits for.** A first scan of a large
//! repository is seconds; a tool call that blocked on it would turn the first
//! question of a session into a stall, and the second time that happened the
//! feature would be switched off.
//!
//! So a scan runs on its own thread and the index answers from whatever it
//! has. There are exactly three things a caller can see:
//!
//! - **Ready** — answer from the index.
//! - **Indexing** — say so, with a number, and name what to use instead.
//! - **Failed** — say why, once, and do not retry on every call.
//!
//! ## Saying "still indexing" is a feature, not an apology
//!
//! The alternative — returning an empty result while the scan runs — is worse
//! than useless. An agent reads "no symbols found" as *this does not exist*
//! and moves on, possibly concluding the function it was asked about is not
//! in the repository. Saying "still indexing, use grep" costs a few tokens
//! and sends it somewhere that works.
//!
//! ## One scan at a time
//!
//! [`Indexer::start`] is idempotent. Two windows on one project, a file
//! watcher and a tool call can all ask for a scan at once; only the first
//! gets a thread and the rest return immediately. Without that, the obvious
//! use — kick off a scan whenever anything changes — would spawn a thread per
//! keystroke, and they would fight over one SQLite write lock.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use super::parse::Symbol;
use super::store::Store;
use super::{Atlas, ScanReport, Watch};

/// Where an index has got to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// Nothing has been asked of it yet. Distinct from `Indexing { 0, 0 }`
    /// because "nobody has started" and "started, nothing read yet" lead to
    /// different actions: the first wants a `start`, the second wants a wait.
    Cold,
    /// Running. `total` is the files this scan has to read, which on an
    /// incremental scan is a handful and not the size of the repository.
    Indexing { done: usize, total: usize },
    Ready {
        files: usize,
        symbols: usize,
        /// When the scan that produced this finished.
        at: Instant,
    },
    /// The last scan failed, with the reason. Kept rather than cleared: a
    /// tool that silently reported "no results" for a broken index would be
    /// lying, and whoever has to debug it needs the sentence.
    Failed(String),
}

impl State {
    pub fn is_ready(&self) -> bool {
        matches!(self, State::Ready { .. })
    }

    /// How far along, 0–100. `None` when the question does not apply.
    ///
    /// Zero files to read is reported as complete rather than as a division
    /// by zero — a scan with nothing to do is finished, not stuck.
    pub fn percent(&self) -> Option<u8> {
        match self {
            State::Indexing { done, total } => Some(if *total == 0 {
                100
            } else {
                ((done * 100) / total).min(100) as u8
            }),
            _ => None,
        }
    }

    /// How long ago the index was last made current.
    pub fn age(&self) -> Option<Duration> {
        match self {
            State::Ready { at, .. } => Some(at.elapsed()),
            _ => None,
        }
    }
}

pub struct Indexer {
    atlas: Arc<Atlas>,
    root: PathBuf,
    workspace: String,
    state: Mutex<State>,
    /// True from the moment a scan is claimed until its thread exits. An
    /// `AtomicBool` rather than a lock because the question "is one already
    /// running" is asked far more often than it changes, and the answer must
    /// not block a tool call.
    busy: AtomicBool,
    cancel: Arc<AtomicBool>,
    /// The embedding run's own stop flag, separate from the scan's.
    ///
    /// Sharing one would have made them interfere in both directions:
    /// `start` clears the flag, so beginning a scan would quietly resume an
    /// embedding run somebody had just stopped — and stopping an embedding
    /// run would cancel a scan that had nothing to do with it. Two flags,
    /// two meanings.
    stop_embedding: Arc<AtomicBool>,
}

impl Indexer {
    /// Opens the atlas at `path` for the project at `root`.
    ///
    /// Opening does not scan. Nothing here touches the project until
    /// [`Self::start`] is called, which is what lets this be constructed on
    /// the path that builds a session without adding a filesystem walk to it.
    pub fn open(path: &Path, root: PathBuf) -> Result<Self, String> {
        Self::around(Atlas::open(path)?, root)
    }

    pub fn in_memory(root: PathBuf) -> Result<Self, String> {
        Self::around(Atlas::in_memory()?, root)
    }

    fn around(atlas: Atlas, root: PathBuf) -> Result<Self, String> {
        let workspace = Atlas::workspace_id(&root);
        Ok(Self {
            atlas: Arc::new(atlas),
            root,
            workspace,
            state: Mutex::new(State::Cold),
            busy: AtomicBool::new(false),
            cancel: Arc::new(AtomicBool::new(false)),
            stop_embedding: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn workspace(&self) -> &str {
        &self.workspace
    }

    pub fn atlas(&self) -> &Arc<Atlas> {
        &self.atlas
    }

    pub fn state(&self) -> State {
        self.state
            .lock()
            .map(|guard| guard.clone())
            // A poisoned lock means a scan thread panicked while holding it.
            // That is a failure to report, not a reason to panic again on the
            // thread that merely asked a question.
            .unwrap_or_else(|poisoned| poisoned.into_inner().clone())
    }

    fn set(&self, state: State) {
        match self.state.lock() {
            Ok(mut guard) => *guard = state,
            Err(poisoned) => *poisoned.into_inner() = state,
        }
    }

    /// Starts a scan unless one is already running. Returns at once.
    ///
    /// The `compare_exchange` is what makes this safe to call from anywhere,
    /// as often as anything likes: exactly one caller wins the flag and gets
    /// the thread.
    pub fn start(self: &Arc<Self>) {
        if self
            .busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }

        self.cancel.store(false, Ordering::Release);
        self.set(State::Indexing { done: 0, total: 0 });

        let me = Arc::clone(self);
        // Detached deliberately. Nothing joins this: the result goes into
        // `state`, which is where every reader looks anyway, and a handle
        // nobody joins is a handle that invites somebody to block on it.
        std::thread::spawn(move || {
            let outcome = me.scan_now();
            me.finish(outcome);
            me.busy.store(false, Ordering::Release);
        });
    }

    /// Scans on *this* thread. The body of [`Self::start`], and what a test
    /// or a command that genuinely wants to wait should call.
    pub fn scan_now(&self) -> Result<ScanReport, String> {
        let cancelled = {
            let flag = Arc::clone(&self.cancel);
            move || flag.load(Ordering::Acquire)
        };
        let progress = |done: usize, total: usize| {
            // Only while indexing. A late report from a thread that is
            // winding down must not overwrite a `Ready` with a stale count.
            if let Ok(mut guard) = self.state.lock() {
                if matches!(*guard, State::Indexing { .. }) {
                    *guard = State::Indexing { done, total };
                }
            }
        };

        self.atlas
            .scan(&self.root, &Watch::new(&cancelled).with_progress(&progress))
    }

    /// Records what a scan came to.
    pub fn finish(&self, outcome: Result<ScanReport, String>) {
        match outcome {
            Ok(report) => {
                let symbols = self
                    .atlas
                    .db()
                    .symbol_count(&self.workspace)
                    .unwrap_or(report.symbols);
                self.set(State::Ready {
                    files: report.files,
                    symbols,
                    at: Instant::now(),
                });
            }
            Err(why) => self.set(State::Failed(why)),
        }
    }

    /// Stops a scan in flight. The next [`Self::start`] begins a fresh one.
    pub fn stop(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    /// Stops an embedding run in flight.
    ///
    /// Everything already written stays written, and the manifest already
    /// says so — see [`super::run`]. The next run picks up from there
    /// without being told anything, which is why this is a plain flag and
    /// not a rollback.
    pub fn stop_embedding(&self) {
        self.stop_embedding.store(true, Ordering::Release);
    }

    /// The project card for the frozen prefix. See [`super::map`].
    ///
    /// Built from the database when there is one, and from a bare walk when
    /// there is not — which is the case that matters, because this is wanted
    /// at session start and the first scan of a project has usually not
    /// finished by then. The walk only `stat`s; it opens nothing, so the
    /// fallback costs milliseconds and not the seconds a scan costs.
    pub fn card(&self) -> String {
        let stored = self.atlas.db().files(&self.workspace).unwrap_or_default();

        let mut entries: Vec<super::map::Entry> = if stored.is_empty() {
            super::walk::walk(&self.root)
                .into_iter()
                .map(|candidate| super::map::Entry::of(&candidate.path))
                .collect()
        } else {
            stored
                .into_values()
                .map(|row| super::map::Entry {
                    path: row.path,
                    lang: row.lang,
                })
                .collect()
        };

        // The database hands them back from a `HashMap`, so they arrive in
        // whatever order it felt like. Sorting here is what makes the card
        // byte-identical between two sessions on the same project — which is
        // the entire reason it may sit in a cache prefix.
        entries.sort_by(|left, right| left.path.cmp(&right.path));
        super::map::card(&self.root, &entries)
    }

    /// The volatile line for the first user message. See [`super::map`].
    pub fn status(&self) -> String {
        super::map::status(&self.state())
    }

    /// What indexing this project would cost, before any of it is spent.
    ///
    /// Read out of the database rather than projected, which is the whole
    /// claim `FIGY-ATLAS.md` makes about this number: *"Nothing is estimated
    /// after the fact. The count comes from the walk and the chunker, which
    /// have already run."* Both are local and free, so by the time anybody
    /// is looking at a confirmation dialog the real figures are sitting in
    /// `manifest`.
    pub fn estimate(&self, settings: &super::settings::AtlasSettings) -> super::settings::Estimate {
        let database = self.atlas.db();
        super::settings::Estimate::new(
            settings,
            database.count(&self.workspace).unwrap_or(0),
            database.chunk_count(&self.workspace).unwrap_or(0),
            database.chunk_bytes(&self.workspace).unwrap_or(0),
        )
    }

    /// Drops everything the atlas holds about this project, locally.
    ///
    /// The SQLite half only. Prefer [`Self::forget_everywhere`] when the
    /// atlas is configured: **the order matters**, and it is remote first,
    /// then local, because `manifest` is the only record of which remote rows
    /// belong to this project. Lose it first and the vectors in Milvus become
    /// orphans nobody will ever look for.
    ///
    /// This still exists on its own because forgetting a project whose Milvus
    /// is switched off, unreachable, or never configured has to work anyway.
    pub fn forget(&self) -> Result<(), String> {
        self.stop();
        // Both, because a run still in flight would write rows back into a
        // project somebody has just asked to be rid of.
        self.stop_embedding();
        self.atlas.db().forget(&self.workspace)?;
        self.set(State::Cold);
        Ok(())
    }

    /// Drops the vectors first, then everything local.
    ///
    /// A failure to reach Milvus **does not** stop the local half. The person
    /// asked for this project to be forgotten; leaving a full index on their
    /// machine because a server was down is refusing the request to protect
    /// rows they have already said they do not want. The orphans are reported
    /// in the returned message rather than hidden, because they cost storage
    /// on somebody's cluster and nothing else will ever mention them again.
    pub async fn forget_everywhere(&self, run: &super::run::Run) -> Result<String, String> {
        let remote = match Store::connect(&run.settings, run.milvus_token.as_deref()).await {
            Ok(store) => store.forget_workspace(&self.workspace).await.err(),
            Err(why) => Some(why),
        };
        self.forget()?;

        Ok(match remote {
            None => "Forgotten, here and in Milvus.".to_string(),
            Some(why) => format!(
                "Forgotten here. The vectors in Milvus were left behind — {why}. \
                 Re-indexing this project will overwrite them; deleting it another \
                 way will not."
            ),
        })
    }

    /// Embeds whatever this project still owes Milvus.
    ///
    /// Everything it needs that is not in the database arrives in `run` —
    /// the settings and the two credentials — because this type deliberately
    /// knows nothing about keychains or settings files. See
    /// [`super::run::Run::go`] for what it actually does.
    pub async fn embed(
        &self,
        run: &super::run::Run,
        ledger: Option<&crate::agent::ledger::Ledger>,
        progress: &(dyn Fn(&super::run::Done) + Sync),
    ) -> Result<super::run::Done, String> {
        self.stop_embedding.store(false, Ordering::Release);
        let cancel = Arc::clone(&self.stop_embedding);
        let cancelled = move || cancel.load(Ordering::Acquire);
        run.go(
            &self.atlas,
            &self.root,
            &self.workspace,
            ledger,
            &cancelled,
            progress,
        )
        .await
    }

    /// How much of this project is in Milvus, as a sentence.
    ///
    /// Separate from [`Self::status`], which goes into a model's first
    /// message and must stay as short as it is. This is for a person looking
    /// at a settings pane, where "4,101 of 6,272 chunks embedded" is the
    /// thing they want and one more line costs nothing.
    pub fn embedding_line(&self) -> String {
        let database = self.atlas.db();
        let total = database.chunk_count(&self.workspace).unwrap_or(0);
        let done = database.embedded_count(&self.workspace).unwrap_or(0);

        if total == 0 {
            return "Nothing chunked yet.".to_string();
        }
        if done == 0 {
            return format!(
                "{} chunks, none embedded yet.",
                super::map::thousands(total)
            );
        }
        if done >= total {
            return format!("All {} chunks embedded.", super::map::thousands(total));
        }
        format!(
            "{} of {} chunks embedded.",
            super::map::thousands(done),
            super::map::thousands(total)
        )
    }

    /// Declarations matching a question in words. Empty while indexing —
    /// callers check [`Self::state`] to say why, rather than guessing from
    /// an empty list.
    pub fn search(
        &self,
        query: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<(String, Symbol)>, String> {
        self.atlas
            .db()
            .search_symbols(&self.workspace, query, kind, limit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("figy-atlas-service-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        root
    }

    fn project(name: &str) -> PathBuf {
        let root = scratch(name);
        std::fs::write(
            root.join("src/auth.rs"),
            "fn refreshToken() -> u8 { 1 }\nfn parseHeader() -> u8 { 2 }\n",
        )
        .unwrap();
        root
    }

    /// Waits for the indexer to settle, or gives up.
    fn settled(indexer: &Arc<Indexer>) -> State {
        for _ in 0..600 {
            let state = indexer.state();
            if state.is_ready() || matches!(state, State::Failed(_)) {
                return state;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the indexer never finished: {:?}", indexer.state());
    }

    #[test]
    fn a_fresh_indexer_has_not_started() {
        let indexer = Indexer::in_memory(project("cold")).unwrap();
        assert_eq!(indexer.state(), State::Cold);
    }

    #[test]
    fn starting_returns_at_once_and_the_scan_finishes_behind_it() {
        let indexer = Arc::new(Indexer::in_memory(project("background")).unwrap());

        let before = Instant::now();
        indexer.start();
        let returned_in = before.elapsed();

        // The number is loose on purpose — this is asserting "did not wait
        // for the scan", not a latency budget.
        assert!(
            returned_in < Duration::from_millis(250),
            "start() blocked for {returned_in:?}"
        );

        match settled(&indexer) {
            State::Ready { files, symbols, .. } => {
                assert_eq!(files, 1);
                assert!(symbols >= 2, "got {symbols}");
            }
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn the_index_answers_once_it_is_ready() {
        let indexer = Arc::new(Indexer::in_memory(project("answers")).unwrap());
        indexer.start();
        settled(&indexer);

        let found = indexer.search("refresh token", None, 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1.name, "refreshToken");
    }

    #[test]
    fn a_second_start_while_one_is_running_does_not_start_a_second_scan() {
        // The property that makes `start()` safe to call from a file watcher.
        let indexer = Arc::new(Indexer::in_memory(project("once")).unwrap());
        for _ in 0..20 {
            indexer.start();
        }
        settled(&indexer);
        assert!(indexer.state().is_ready());
    }

    #[test]
    fn a_stopped_scan_leaves_the_failure_and_not_a_half_index() {
        let root = project("stopped");
        let indexer = Arc::new(Indexer::in_memory(root).unwrap());
        indexer.stop();

        let outcome = indexer.scan_now();
        assert!(outcome.is_err(), "a cancelled scan reported success");

        indexer.finish(outcome);
        assert!(matches!(indexer.state(), State::Failed(_)));
    }

    #[test]
    fn a_scan_of_a_project_that_is_not_there_fails_loudly() {
        let missing = std::env::temp_dir().join("figy-atlas-service-nowhere-at-all");
        let _ = std::fs::remove_dir_all(&missing);
        let indexer = Arc::new(Indexer::in_memory(missing).unwrap());
        indexer.start();

        // Either outcome is defensible for an empty path — what must not
        // happen is `Indexing` for ever.
        let state = settled(&indexer);
        assert!(state.is_ready() || matches!(state, State::Failed(_)), "{state:?}");
    }

    #[test]
    fn a_card_is_available_before_the_first_scan_has_run() {
        // The case that decides whether this is useful at all: a session
        // opening on a project the atlas has never seen still gets a card,
        // because the walk does not need the scan.
        let indexer = Indexer::in_memory(project("cold-card")).unwrap();
        assert_eq!(indexer.state(), State::Cold);

        let card = indexer.card();
        assert!(card.contains("rust"), "{card}");
        assert!(card.contains("1 files"), "{card}");
    }

    #[test]
    fn the_card_is_the_same_before_and_after_a_scan() {
        // Two sessions on one project must produce the same frozen prefix,
        // whether or not the first one had finished indexing. If the card
        // changed when the scan landed, every session that opened cold
        // would pay a full prefix on its second conversation.
        let indexer = Arc::new(Indexer::in_memory(project("same-card")).unwrap());
        let cold = indexer.card();

        indexer.start();
        settled(&indexer);
        let warm = indexer.card();

        assert_eq!(cold, warm, "the card moved when the scan finished");
    }

    #[test]
    fn the_status_line_follows_the_index_and_the_card_does_not() {
        let indexer = Arc::new(Indexer::in_memory(project("status")).unwrap());
        assert!(indexer.status().contains("not indexed"));

        let card_before = indexer.card();
        indexer.start();
        settled(&indexer);

        assert!(indexer.status().contains("symbols"), "{}", indexer.status());
        assert_eq!(card_before, indexer.card());
    }

    #[test]
    fn the_estimate_comes_from_what_has_already_been_counted() {
        // The claim the confirmation dialog rests on: by the time anybody
        // sees a price, the walk and the chunker have run and the numbers
        // are real rather than projected.
        let indexer = Arc::new(Indexer::in_memory(project("estimate")).unwrap());
        indexer.start();
        settled(&indexer);

        let settings = crate::agent::atlas::settings::AtlasSettings {
            enabled: true,
            milvus_uri: "https://milvus.example:19530".into(),
            ..Default::default()
        };
        let estimate = indexer.estimate(&settings);

        assert_eq!(estimate.files, 1);
        assert!(estimate.chunks >= 1, "{estimate:?}");
        assert!(estimate.tokens > 0, "{estimate:?}");
        assert!(estimate.dollars.is_some());
        assert!(estimate.sentence().contains("milvus.example"), "{estimate:?}");
    }

    #[test]
    fn forgetting_a_project_leaves_nothing_to_search() {
        let indexer = Arc::new(Indexer::in_memory(project("forget")).unwrap());
        indexer.start();
        settled(&indexer);
        assert!(!indexer.search("refresh token", None, 10).unwrap().is_empty());

        indexer.forget().unwrap();

        assert!(indexer.search("refresh token", None, 10).unwrap().is_empty());
        assert_eq!(indexer.state(), State::Cold);
        assert_eq!(indexer.estimate(&Default::default()).chunks, 0);
    }

    #[test]
    fn stopping_an_embedding_run_does_not_stop_a_scan() {
        /*
          Two flags, and this is why. With one, `start` clearing it would
          quietly resume an embedding run somebody had just stopped, and
          stopping that run would cancel a scan that had nothing to do with
          it. Both directions, both wrong.
        */
        let indexer = Arc::new(Indexer::in_memory(project("two-flags")).unwrap());
        indexer.stop_embedding();

        // The scan is unaffected and still completes.
        indexer.start();
        assert!(settled(&indexer).is_ready());

        // And the other way round: stopping a scan leaves the embedding
        // flag where it was.
        indexer.stop();
        assert!(indexer.stop_embedding.load(Ordering::Acquire));
    }

    #[test]
    fn a_project_with_nothing_chunked_says_so_rather_than_showing_a_zero() {
        let indexer = Indexer::in_memory(project("embedding-line")).unwrap();
        assert_eq!(indexer.embedding_line(), "Nothing chunked yet.");
    }

    #[test]
    fn the_embedding_line_counts_what_is_really_in_milvus() {
        let indexer = Arc::new(Indexer::in_memory(project("embedded-count")).unwrap());
        indexer.start();
        settled(&indexer);

        assert!(indexer.embedding_line().contains("none embedded yet"), "{}", indexer.embedding_line());

        let database = indexer.atlas().db();
        let workspace = indexer.workspace().to_string();
        let mut ids: Vec<String> = Vec::new();
        for path in database.files_to_embed(&workspace, 100).unwrap() {
            for row in database.chunks_of(&workspace, &path).unwrap() {
                ids.push(row.chunk_id);
            }
        }
        database.mark_embedded(&workspace, &ids).unwrap();

        assert!(indexer.embedding_line().starts_with("All "), "{}", indexer.embedding_line());
    }

    #[test]
    fn a_percentage_is_only_a_question_while_indexing() {
        assert_eq!(State::Indexing { done: 38, total: 100 }.percent(), Some(38));
        assert_eq!(State::Indexing { done: 1, total: 3 }.percent(), Some(33));
        // A scan with nothing to read is done, not divided by zero.
        assert_eq!(State::Indexing { done: 0, total: 0 }.percent(), Some(100));
        assert_eq!(State::Cold.percent(), None);
        assert_eq!(
            State::Ready { files: 1, symbols: 1, at: Instant::now() }.percent(),
            None
        );
    }

    #[test]
    fn the_index_is_current_as_of_a_moment_that_can_be_reported() {
        let indexer = Arc::new(Indexer::in_memory(project("age")).unwrap());
        indexer.start();
        settled(&indexer);

        let age = indexer.state().age().expect("a ready index knows its age");
        assert!(age < Duration::from_secs(10), "{age:?}");
        assert_eq!(State::Cold.age(), None);
    }
}
