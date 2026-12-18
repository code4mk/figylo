//! The tool registry: what the model is offered, and what runs when it picks
//! one.
//!
//! Every tool is one implementation of [`Tool`], which answers two questions
//! and nothing else — *how do I describe myself to a model* and *what happens
//! when I am called*. The registry turns the first into the JSON the provider
//! wants and the second into a dispatch by name.
//!
//! ## The wire format is OpenAI's
//!
//! ```json
//! { "type": "function",
//!   "function": { "name": "read", "description": "…", "parameters": { … } } }
//! ```
//!
//! Not because it is the best shape, but because it is the one every provider
//! and every router speaks. **The model does its own tool picking**, which
//! is what this format is for; a router choosing on its behalf would consume
//! the same schema through the same seam, and `TASKS.md` section 3 has the
//! arithmetic for why none does. The short version is that this whole block
//! is 3.8K tokens read from cache at a tenth of a cent, and anything that
//! varies it per turn pays full price for it and for every byte after it.
//!
//! ## Two things about the spec that are easy to get wrong
//!
//! **The description is the API.** The model never sees the implementation,
//! so a parameter with no description is a parameter that gets guessed. The
//! other half of that: every byte of every description sits in the cached
//! prefix of every request for the whole session, so a three-paragraph
//! description is three paragraphs paid for on every turn.
//!
//! **The set must be decided once per session and then frozen.** Order on the
//! wire is `tools → system → messages`, and caching is a prefix match: any
//! byte that changes invalidates everything after it. A registry that grew a
//! tool when a language server came up would rewrite the cache on the turn it
//! happened, which is a bill nobody can trace back to the cause.

pub mod atlas;
pub mod bash;
pub mod edit;
pub mod fsops;
pub mod git;
pub mod glob;
pub mod grep;
pub mod ls;
pub mod lsp;
pub mod output;
pub mod plan;
pub mod ask;
pub mod read;
pub mod task;
pub mod todo;
pub mod web;
pub mod write;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use serde_json::{json, Value};

use crate::agent::ledger::Surface;

/// What a tool does to the world, which is what a permission prompt is about.
///
/// Not a severity. It decides which question the window asks and what
/// "accept edits for this session" actually accepts — a mode that silently
/// also accepted `exec` would be a mode nobody could grant safely.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    /// Reads the project. Never asks.
    Read,
    /// Changes a file. Asks, unless the session says otherwise.
    Write,
    /// Runs a program. Asks every time until told otherwise per command.
    Exec,
    /// Leaves the machine. Asks every time, with the URL shown.
    Net,
}

/// How a tool presents itself to the model.
#[derive(Debug, Clone, Serialize)]
pub struct ToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    /// JSON Schema for the arguments, as the provider expects it.
    pub parameters: Value,
    pub class: Class,
}

impl ToolSpec {
    /// The OpenAI-compatible form, which is what goes on the wire.
    pub fn as_openai(&self) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": self.name,
                "description": self.description,
                "parameters": with_why(self.parameters.clone()),
            }
        })
    }
}

/// Every tool takes a `why`, added here rather than written out
/// twenty-four times.
///
/// A transcript of `Read`, `Grep`, `Read`, `Bash` says what happened
/// and not what for, and the row the person is looking at the
/// longest — a two-minute build — is the one that says least. So the
/// model names its own reason, in four or five words, and the window
/// shows that where it would have shown a path.
///
/// **It is not free**, and the measurement is why the sentence below
/// is as short as it is. Written out properly — what to put in it,
/// with examples — it cost 1,631 tokens of prefix across twenty-four
/// schemas, which is a 43% increase in the block that is re-sent on
/// every request of the session. Said tersely here and explained
/// once in the system prompt: 659.
///
/// That is the whole principle for anything that goes in a schema: a
/// line here is paid per tool, a line in the preamble is paid once,
/// and the two read identically to the model.
///
/// Optional, always. A tool call that arrives without one still runs;
/// the row falls back to the path or the command, which is what it
/// showed before this existed.
fn with_why(mut parameters: Value) -> Value {
    let Some(object) = parameters.as_object_mut() else {
        return parameters;
    };
    let Some(properties) = object.get_mut("properties").and_then(Value::as_object_mut) else {
        return parameters;
    };
    properties.insert(
        "why".to_string(),
        json!({
            "type": "string",
            "description": "Four or five words on what this call is for, for the person watching."
        }),
    );
    parameters
}

/// What a tool is given, and nothing more.
///
/// Deliberately not the window, the app handle or the store. A tool that can
/// reach the rest of the process is a tool whose blast radius is the rest of
/// the process, and every one of them would have to be read with that in
/// mind. Anything a tool genuinely needs is added here, explicitly, once —
/// which so far is two things.
///
/// The shell is optional, and that is how the editor panel gets a narrower
/// tool set: not by remembering to leave `bash` out of a list, but by having
/// nowhere to run it. A tool that needs one and has none says so and stops.
/// The bridge to the language server is the same arrangement, for a
/// different reason: it needs a live window on the other end.
/// Somewhere to put a line while a tool is still running.
///
/// A build takes two minutes and used to show nothing at all until it
/// was over — a spinner, and then two hundred lines at once. The
/// output existed the whole time; the window simply had no way to be
/// handed it, because a tool answers once and answers at the end.
///
/// So tools that produce output as they go take this and use it. It
/// is not the result: nothing sent here reaches the model, which
/// still gets the whole thing in one piece when the tool returns.
/// This is for the person watching.
pub trait Progress: Send + Sync {
    fn line(&self, text: &str);

    /*
      Numbers from a conversation the person is not shown.

      A sub-agent is a whole conversation inside one tool call, and the
      firewall around it is the point of the thing: its reading must
      not reach the parent's context, and its tool calls must not be
      drawn as the parent's own work. None of that is a reason to hide
      what it is *spending*, which is the parent's money and counts
      against the parent's ceiling.

      So the totals cross and the text does not. Tokens and a price are
      not a transcript: there is nothing in a step count that could be
      mistaken for something the parent read, and the alternative was a
      minute of a frozen meter during the most expensive call the
      agent can make.

      Default empty, because every other tool has nothing to say here.
    */
    fn spent(&self, _steps: u32, _output: u32, _cost_usd: f64) {}
}

#[derive(Clone)]
pub struct ToolContext {
    pub root: PathBuf,
    /// Folders the window may also reach. See `workspace.rs` — these
    /// were a label in the settings and nothing in the enforcement
    /// for a while, which is the worst way for a permission to exist.
    pub extra: Vec<PathBuf>,
    pub shell: Option<Arc<dyn crate::agent::shell::Shell>>,
    pub lsp: Option<Arc<dyn crate::agent::code::Lsp>>,
    pub web: Option<Arc<dyn crate::agent::web::Web>>,
    pub asker: Option<Arc<dyn crate::agent::ask::Asker>>,
    pub delegate: Option<Arc<dyn crate::agent::delegate::Delegate>>,
    /// The project's symbol index, where one has been opened.
    ///
    /// A concrete type rather than a trait object, unlike the four above.
    /// Those are seams across a boundary — a process, a window, a network —
    /// and each has a test double. This is a SQLite file and a thread; there
    /// is nothing on the other side of it to stand in for, and an
    /// `Indexer::in_memory` *is* the double.
    pub atlas: Option<Arc<crate::agent::atlas::service::Indexer>>,
    /// The paid half of the atlas: an embedding provider and Milvus.
    ///
    /// A trait object where `atlas` is concrete, and the asymmetry is the
    /// rule stated above rather than an exception to it. There *is*
    /// something on the other side of this one — two network services — so
    /// it gets a seam and a double, exactly as `web` does.
    ///
    /// `None` whenever the feature is off, which is also when
    /// `atlas_search` is not in the registry at all. Two locks on one door,
    /// because the thing behind it spends money.
    pub search: Option<Arc<dyn crate::agent::atlas::search::Searcher>>,
    /// Where a long tool puts its output while it is still going.
    /// Bound per call by the loop, because it carries the call's id.
    pub progress: Option<Arc<dyn Progress>>,
    /// Which surface this turn belongs to — `"window"` or `"panel"`.
    ///
    /// Only background jobs use it, and only to record who started
    /// one: both surfaces watch the same shell, so without an owner
    /// both would report the same finished build to their own model.
    pub surface: String,
}

impl ToolContext {
    /// A context that can read and write, and cannot run or ask anything.
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            extra: Vec::new(),
            shell: None,
            lsp: None,
            web: None,
            asker: None,
            delegate: None,
            atlas: None,
            search: None,
            progress: None,
            // The window unless told otherwise, which is what a test
            // and a one-off `agent_call_tool` both are.
            surface: "window".into(),
        }
    }

    /// Which surface this turn is for. See the field.
    pub fn with_surface(mut self, surface: &str) -> Self {
        self.surface = surface.to_string();
        self
    }

    pub fn with_extra(mut self, extra: Vec<PathBuf>) -> Self {
        self.extra = extra;
        self
    }

    pub fn with_shell(mut self, shell: Arc<dyn crate::agent::shell::Shell>) -> Self {
        self.shell = Some(shell);
        self
    }

    pub fn with_lsp(mut self, lsp: Arc<dyn crate::agent::code::Lsp>) -> Self {
        self.lsp = Some(lsp);
        self
    }

    pub fn with_web(mut self, web: Arc<dyn crate::agent::web::Web>) -> Self {
        self.web = Some(web);
        self
    }

    pub fn with_asker(mut self, asker: Arc<dyn crate::agent::ask::Asker>) -> Self {
        self.asker = Some(asker);
        self
    }

    pub fn with_delegate(mut self, delegate: Arc<dyn crate::agent::delegate::Delegate>) -> Self {
        self.delegate = Some(delegate);
        self
    }

    pub fn with_atlas(mut self, atlas: Arc<crate::agent::atlas::service::Indexer>) -> Self {
        self.atlas = Some(atlas);
        self
    }

    pub fn with_search(
        mut self,
        search: Arc<dyn crate::agent::atlas::search::Searcher>,
    ) -> Self {
        self.search = Some(search);
        self
    }

    pub fn with_progress(mut self, progress: Arc<dyn Progress>) -> Self {
        self.progress = Some(progress);
        self
    }

    /// Reports a line, if anybody is listening. Tools call this
    /// freely: with no listener it costs a branch.
    pub fn progress(&self, line: &str) {
        if let Some(progress) = &self.progress {
            progress.line(line);
        }
    }

    /// Reports what a sub-conversation has spent so far. Running
    /// totals, not an increment: see `Progress::spent`.
    pub fn spent(&self, steps: u32, output: u32, cost_usd: f64) {
        if let Some(progress) = &self.progress {
            progress.spent(steps, output, cost_usd);
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Everything this context may touch: the root, then the extras.
    pub fn roots(&self) -> Vec<PathBuf> {
        let mut all = vec![self.root.clone()];
        all.extend(self.extra.iter().cloned());
        all
    }

    /// A tool's path argument, turned into one it may act on.
    ///
    /// Every file tool goes through this rather than through
    /// `resolve_in(ctx.root(), …)`, which is what they all used to do
    /// and what made the extra folders unreachable: the check was
    /// against one folder because the context only had one.
    pub fn resolve(&self, raw: &str) -> Result<PathBuf, ToolError> {
        if self.extra.is_empty() {
            return crate::agent::workspace::resolve_in(&self.root, raw);
        }
        crate::agent::workspace::resolve_within(&self.roots(), raw)
    }

    /// What to call a path in a result: relative to the project, or
    /// prefixed with the extra folder's name.
    pub fn display(&self, path: &Path) -> String {
        if self.extra.is_empty() {
            return crate::agent::workspace::display_path(&self.root, path);
        }
        crate::agent::workspace::display_within(&self.roots(), path)
    }

    /// The shell, or the sentence a tool returns when there is none.
    ///
    /// Each of these five takes the calling tool's name, for one
    /// reason: an error is a tool result, and a turn with four calls
    /// in it produces four of them. `no language server is available`
    /// does not say which call stopped, and the model has to guess —
    /// so every error in this module reads `<tool>: <what> — <what to
    /// do instead>`, the shape `read` and `grep` already used.
    pub fn shell(&self, tool: &str) -> Result<&dyn crate::agent::shell::Shell, ToolError> {
        self.shell
            .as_deref()
            .ok_or_else(|| format!("{tool}: commands cannot be run from here"))
    }

    /// The language-server bridge, or the reason there is not one.
    ///
    /// Phrased as a fact about this session rather than as a failure: the
    /// model should fall back to `grep` and carry on, not retry.
    pub fn lsp(&self, tool: &str) -> Result<&dyn crate::agent::code::Lsp, ToolError> {
        self.lsp.as_deref().ok_or_else(|| {
            format!("{tool}: no language server in this session — use grep instead")
        })
    }

    /// The symbol index, or the reason there is not one.
    ///
    /// Phrased, like `lsp`, as a fact about this session with somewhere else
    /// to go. The model should fall back and carry on, not retry.
    pub fn atlas(
        &self,
        tool: &str,
    ) -> Result<&Arc<crate::agent::atlas::service::Indexer>, ToolError> {
        self.atlas
            .as_ref()
            .ok_or_else(|| format!("{tool}: no index in this session — use grep instead"))
    }

    /// The vector search, or why there is not one.
    pub fn searcher(
        &self,
        tool: &str,
    ) -> Result<&dyn crate::agent::atlas::search::Searcher, ToolError> {
        self.search.as_deref().ok_or_else(|| {
            format!("{tool}: the atlas is switched off — use atlas_symbol or grep")
        })
    }

    /// The search provider, or why there is not one.
    pub fn web(&self, tool: &str) -> Result<&dyn crate::agent::web::Web, ToolError> {
        self.web
            .as_deref()
            .ok_or_else(|| format!("{tool}: no Exa key is set, so the web is unreachable"))
    }

    /// The sub-agent, or why there is not one.
    ///
    /// Absent inside a sub-agent, which is the point: a tree of them has
    /// no bottom and the bill has no ceiling.
    pub fn delegate(
        &self,
        tool: &str,
    ) -> Result<&dyn crate::agent::delegate::Delegate, ToolError> {
        self.delegate.as_deref().ok_or_else(|| {
            format!("{tool}: no sub-agent is available here — read the project yourself")
        })
    }

    /// The person, or the reason they cannot be reached.
    ///
    /// Phrased as what to do instead: a model told "ask in your answer"
    /// ends the turn with a question, which is the fallback this tool
    /// exists to improve on rather than replace.
    pub fn asker(&self, tool: &str) -> Result<&dyn crate::agent::ask::Asker, ToolError> {
        self.asker.as_deref().ok_or_else(|| {
            format!("{tool}: nobody can be asked from here — put the question in your answer")
        })
    }
}

/// What a call produced.
///
/// `text()` is what the model is shown and pays for. `detail` is for the
/// window — a diff to render, the matches to list — and never crosses into
/// the conversation, which is the whole reason the two are separate.
///
/// ## Why the headline is a field
///
/// A result's first line does two jobs: it is the sentence the model reads
/// first, and it is the sentence the transcript puts on the row. For a
/// while that was a convention — every tool was *supposed* to open with a
/// summary — and the window implemented it by taking line 1 for the row
/// and starting the body at line 2.
///
/// Five tools never got the memo. `git_log` opened with its newest commit,
/// `git_diff` with `diff --git …`, `definition` with the location it had
/// found. Those lines were content, so the row quoted them and the body
/// dropped them: ten commits in, nine commits out.
///
/// A convention that half the registry can break silently is not a
/// contract. This is: a tool states its headline and its body, the two are
/// joined for the provider exactly as they were before, and the window is
/// *told* which is which instead of inferring it. A tool that forgets no
/// longer compiles.
#[derive(Debug, Clone, Serialize)]
pub struct ToolOutput {
    /// One line, naming what the call was about and what happened to it.
    /// Never empty — see the type's own documentation.
    pub headline: String,
    /// Everything under it. Does not repeat the headline, and may be empty
    /// when the headline is the whole answer.
    pub body: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
}

impl ToolOutput {
    /// A result that is one line: the headline is the whole of it.
    pub fn line(headline: impl Into<String>) -> Self {
        Self {
            headline: headline.into(),
            body: String::new(),
            detail: None,
        }
    }

    /// A headline and what sits under it.
    pub fn new(headline: impl Into<String>, body: impl Into<String>) -> Self {
        Self {
            headline: headline.into(),
            body: body.into(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: Value) -> Self {
        self.detail = Some(detail);
        self
    }

    /// What goes to the model, and into the conversation it pays for on
    /// every remaining turn.
    ///
    /// The join is exactly the one the tools used to write by hand, so
    /// this refactor moved no bytes: a test asserts that per tool.
    pub fn text(&self) -> String {
        if self.body.is_empty() {
            return self.headline.clone();
        }
        format!("{}\n{}", self.headline, self.body)
    }
}

/// The grammar, checked.
///
/// Every tool's own tests call this on every result they produce. That
/// is the whole enforcement mechanism, and it is deliberately not a
/// runtime check: a headline that breaks the shape is a thing somebody
/// wrote, not a thing that happens, so it should fail where it was
/// written rather than in front of a user.
///
/// A convention with no test is a convention that lasts until the next
/// tool. This file has the argument for the shape; this function is
/// the part that survives it.
#[cfg(test)]
pub fn assert_headline(out: &ToolOutput) {
    let line = &out.headline;
    assert!(!line.is_empty(), "a result with no headline");
    assert!(
        !line.contains('\n'),
        "a headline is one line, and this is not: {line:?}"
    );
    assert!(
        line.chars().count() <= output::MAX_HEADLINE,
        "a headline over {} characters: {line:?}",
        output::MAX_HEADLINE
    );
    assert!(
        !line.ends_with('.'),
        "a headline is a label, not a sentence — drop the stop: {line:?}"
    );
    assert!(
        line.contains(" — "),
        "a headline is `<subject> — <outcome>[, <scale>]`, and this has no \
         subject: {line:?}"
    );
    assert_eq!(line.trim(), line, "a headline with space around it: {line:?}");
    assert!(
        out.text().starts_with(line),
        "a result whose text does not open with its headline: {line:?}"
    );
    assert!(
        !out.body.starts_with(line),
        "a result that says its headline twice: {line:?}"
    );
}

/// A failure, phrased for the model.
///
/// It goes back as the tool result, so it is one short line and, where there
/// is one, a next step: `no such file: src/mian.rs — did you mean
/// src/main.rs?` beats fifty lines of backtrace and costs one percent of it.
pub type ToolError = String;

pub trait Tool: Send + Sync {
    fn spec(&self) -> ToolSpec;
    fn call(&self, ctx: &ToolContext, args: &Value) -> Result<ToolOutput, ToolError>;
}

/// The editor panel's old tool set, kept as a record of a decision that
/// was reversed.
///
/// `TOOLS.md` argued the panel was a different product from the window
/// rather than a smaller copy: "fix *this*, here" in one to five turns,
/// against "do this across the repo" in twenty to sixty. So it was given
/// seven tools — read, grep, edit, the three language-server ones and
/// `ask_user` — and no `bash`, no git, nothing on the network.
///
/// The argument was not wrong about what a *panel* is. It was wrong about
/// who decides. In practice the panel is where somebody already has the
/// file open, and the question that starts there does not stay inside the
/// buffer: "why does this test fail" needs to run the test, and a panel
/// that answers "open the FigyCode window and ask again" has made the
/// person do the routing. The cost it was protecting — a two-minute wait
/// in a sidebar — is a cost they can see and stop with Escape.
///
/// What actually keeps the panel cheap was never this list. It is the
/// seed: the open file and the selection go in the first message, so the
/// panel's turns start with the context the window spends a round trip
/// discovering. That is still true, and it is in `figycode-panel.ts`.
///
/// Left here because the next person to wonder "why does the panel have
/// `git_commit`" deserves the whole argument rather than its conclusion.
/// Nothing reads it.
#[allow(dead_code)]
pub const PANEL_TOOLS_WAS: &[&str] = &[
    "read",
    "grep",
    "edit",
    "definition",
    "references",
    "diagnostics",
    "ask_user",
];

/// The tools a session is always offered, however it was narrowed.
///
/// A router answers about the message in front of it, and a session is
/// longer than one message. Somebody who opens with "explain this
/// file" will ask a second question, and a set picked from the first
/// one that could not read a second file would be a cage rather than a
/// saving.
///
/// So: reading, searching, and the two that are about the conversation
/// rather than the project. They are also the cheap ones — the floor
/// is about a third of the registry's tokens, not a third of its
/// power.
pub const FLOOR: &[&str] = &[
    "read",
    "grep",
    "glob",
    "ls",
    // In the floor because it is the cheapest way to answer the question a
    // session most often opens with — *where is the thing that does X* — and
    // because a narrowed set that could not ask it would push the model to
    // `grep` a whole repository instead, which costs more than this tool's
    // schema does for the entire session.
    "atlas_symbol",
    "todo_write",
    "ask_user",
];

/// What a sub-agent may use.
///
/// Read, and nothing else. `delegate.rs` has the argument in full; the
/// short version is that a sub-agent's conversation is thrown away, so
/// anything it changed would reach the parent as a sentence claiming a
/// change — no diff, no path, no row to open. It also has nobody to ask
/// and must not be able to spawn another of itself.
pub const SUB_TOOLS: &[&str] = &[
    "read",
    "grep",
    "glob",
    "ls",
    "definition",
    "references",
    "diagnostics",
    // Read-only, local, and the one most likely to save a sub-agent from
    // reading four files to find out which one it wanted.
    "atlas_symbol",
];

/// The atlas tools that are offered unconditionally, because they cost
/// nothing to run.
///
/// This list exists to settle a conflict between two phases of the atlas
/// plan. Phase 5 asks that "the three tools are not in `registry()` at all"
/// when the atlas feature is off; phase 3 had already shipped `atlas_symbol`
/// in [`FLOOR`], and the plan says in as many words that **phases 1–4 are
/// useful on their own whether or not anyone ever switches the rest on.**
///
/// Both are right about different tools. The distinction the gate should
/// draw is not "is it an atlas tool" but **does it reach the network**:
///
/// - `atlas_symbol` reads a local SQLite file. So will `atlas_impact`. They
///   cost nothing, send nothing, and work with the feature off. Gating them
///   behind a Milvus URI would mean a user who never wants to spend a penny
///   loses the free half of the feature too.
/// - `atlas_search` needs an embedding of the query and a Milvus round trip.
///   It is the one that must not exist when the feature is off, and it
///   arrives in phase 7.
///
/// So: anything named `atlas_*` and not in this list is network-dependent
/// and must be added to the registry conditionally. The test below enforces
/// that, and it is the reason phase 7 cannot quietly get this wrong.
pub const LOCAL_ATLAS_TOOLS: &[&str] = &["atlas_symbol"];

/// Whether `atlas_search` is on offer this session.
///
/// A process-wide switch, set once when a session is built, and the reason it
/// is global rather than threaded through is worth stating plainly:
/// `specs_for` is called from nine places that have no business knowing about
/// Milvus, and the value is **one setting for the whole app** — the atlas
/// settings are not per-project.
///
/// It is also exactly as frozen as the comment on `specs_for` says the tool
/// list has to be. The tool list is the first thing in the request and
/// caching is a prefix match, so a set that varied mid-session would rewrite
/// the cache on the turn it varied.
///
/// Defaults to **off**, which is what makes a test that forgets about it
/// still assert the honest thing.
static ATLAS_SEARCH: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Says whether the paid half of the atlas is configured. Call it once, when
/// the settings are read.
pub fn offer_atlas_search(on: bool) {
    ATLAS_SEARCH.store(on, std::sync::atomic::Ordering::Release);
}

pub fn atlas_search_offered() -> bool {
    ATLAS_SEARCH.load(std::sync::atomic::Ordering::Acquire)
}

/// Every tool, in a fixed order.
///
/// The order is part of the cache prefix, so it is the declaration order here
/// and never a sort by anything that could change.
pub fn registry() -> Vec<Box<dyn Tool>> {
    registry_with(atlas_search_offered())
}

/// The registry as it would be with the atlas feature on or off.
///
/// Explicit rather than reading the switch, so a test can assert both sets
/// without touching a global that other tests are reading at the same time.
pub fn registry_with(atlas_search: bool) -> Vec<Box<dyn Tool>> {
    let mut tools: Vec<Box<dyn Tool>> = vec![
        Box::new(read::Read),
        Box::new(grep::Grep),
        // Beside `grep`, because the two are the same question asked
        // of two different things: what a file is called, and what is
        // written inside it.
        Box::new(glob::Glob),
        Box::new(edit::Edit),
        Box::new(write::Write),
        Box::new(ls::Ls),
        Box::new(fsops::Move),
        Box::new(fsops::Delete),
        Box::new(bash::Bash),
        Box::new(bash::BashOutput),
        // Beside the one it replaces in practice: `bash_output` is a
        // glance and this is the wait, and a model that has both stops
        // polling.
        Box::new(bash::BashWait),
        Box::new(bash::BashKill),
        Box::new(lsp::Definition),
        Box::new(lsp::References),
        Box::new(lsp::Diagnostics),
        // After the language-server three and before the network, because
        // that is where it sits in the model's choice: it answers the same
        // sort of question, without needing a server or a position. Its
        // position here is part of the cache prefix — moving it rewrites the
        // whole block for every session.
        Box::new(atlas::AtlasSymbol),
        Box::new(web::SearchWeb),
        Box::new(web::FetchUrl),
        Box::new(git::Status),
        Box::new(git::Diff),
        Box::new(git::Log),
        Box::new(git::Blame),
        Box::new(git::Show),
        Box::new(git::Commit),
        Box::new(todo::TodoWrite),
        Box::new(ask::AskUser),
        Box::new(plan::Plan),
        Box::new(task::Task),
    ];

    /*
      Appended rather than slotted in beside `atlas_symbol`.

      Beside it would read better, and it would move every tool after it
      whenever somebody switched the feature on — and the tool list is the
      first thing in the request, so a shifted position past the first
      difference costs nothing while a shifted position *before* one costs
      the whole prefix. At the end, the two sets share every byte up to the
      point they differ, so turning the atlas on mid-project reuses the
      cache for everything above it.
    */
    if atlas_search {
        tools.push(Box::new(atlas::AtlasSearch));
    }
    tools
}

pub fn specs() -> Vec<ToolSpec> {
    registry().iter().map(|tool| tool.spec()).collect()
}

/// The specs as they would be with the atlas feature on or off.
pub fn specs_with(atlas_search: bool) -> Vec<ToolSpec> {
    registry_with(atlas_search)
        .iter()
        .map(|tool| tool.spec())
        .collect()
}

/// What this surface is offered, in the registry's order.
///
/// Every surface gets everything. The panel was once given seven of
/// these — `PANEL_TOOLS_WAS` has that argument and why it was dropped.
///
/// The function stays rather than collapsing into `specs()`, and not out
/// of sentiment: it is the one place a surface's set is decided, every
/// caller goes through it, and the *next* reason to narrow a set will not
/// be the last one. It is also the seam the tool picker's fallback uses.
///
/// Decided once, at session start, and then frozen — the tool list is the
/// *first* thing in the request and caching is a prefix match, so a set
/// that varied per turn would rewrite the cache on the turn it varied.
pub fn specs_for(_surface: Surface) -> Vec<ToolSpec> {
    specs()
}

/// The whole set as the provider wants it.
pub fn openai_tools() -> Value {
    Value::Array(specs().iter().map(ToolSpec::as_openai).collect())
}

/// A named subset, in the registry's order.
///
/// For the sub-agent, which is not a surface: it is a different
/// conversation with a different prefix, and the order still has to be
/// the registry's so two sub-agents in one session share a cache.
pub fn openai_tools_named(names: &[&str]) -> Value {
    Value::Array(
        specs()
            .iter()
            .filter(|spec| names.contains(&spec.name))
            .map(ToolSpec::as_openai)
            .collect(),
    )
}

pub fn openai_tools_for(surface: Surface) -> Value {
    Value::Array(specs_for(surface).iter().map(ToolSpec::as_openai).collect())
}

/// Runs the tool the model asked for.
///
/// An unknown name is a tool result rather than a hard error: a model that
/// invents a tool should be told so in the conversation, where it can try
/// something else, rather than having the turn fail underneath it.
pub fn call(ctx: &ToolContext, name: &str, args: &Value) -> Result<ToolOutput, ToolError> {
    for tool in registry() {
        if tool.spec().name == name {
            return tool.call(ctx, args);
        }
    }
    Err(format!(
        "no tool called `{name}`. Available: {}",
        specs()
            .iter()
            .map(|s| s.name)
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/* ─── Argument helpers ───────────────────────────────────────────────────── */

/// A required string argument.
///
/// Phrased as advice rather than as a type error, because the reader is a
/// model that is about to try again: `read: "path" is required` is actionable
/// where `invalid type: null, expected a string` is a stack trace.
pub fn arg_str(args: &Value, key: &str, tool: &str) -> Result<String, ToolError> {
    match args.get(key) {
        Some(Value::String(s)) if !s.trim().is_empty() => Ok(s.clone()),
        Some(Value::String(_)) | None => Err(format!("{tool}: `{key}` is required")),
        Some(other) => Err(format!(
            "{tool}: `{key}` must be a string, not {}",
            kind_of(other)
        )),
    }
}

/// The same, under the first of several names the model might use.
///
/// Liberal in what it accepts, and only where the ledger says it has to
/// be. A model that sends `command` for `bash` has not made a mistake
/// worth a round trip — it has used the obvious synonym for the field,
/// and the round trip costs a whole re-send of the conversation to say
/// "call it `cmd`". In 115 conversations that happened **38 times** for
/// `bash` alone, and 11 more between `edit`'s two fields.
///
/// The first name is the real one and the only one in the schema. The
/// rest are what turned up. Adding one is cheap; what is not cheap is
/// adding one on a hunch, so a name goes in this list when a transcript
/// shows a model using it, and not before.
pub fn arg_str_any(args: &Value, names: &[&str], tool: &str) -> Result<String, ToolError> {
    for name in names {
        if let Some(Value::String(s)) = args.get(name) {
            if !s.trim().is_empty() {
                return Ok(s.clone());
            }
        }
    }
    // Reported under the real name, never the alias it was asked by:
    // the model has to end up at the schema, not at whichever synonym
    // it happened to try.
    arg_str(args, names[0], tool)
}

/// A string argument that **may be whitespace**, because sometimes
/// whitespace is the point.
///
/// [`arg_str`] trims before deciding whether a value is there, which
/// is right for a path and wrong for the text of an edit. `old: "    "`
/// is a model replacing an indent, and `pattern: "\t"` is a search for
/// tabs; both came back as "`old` is required", which says the field
/// was missing when it was present and meant exactly what it said.
/// Three of those in the ledger.
///
/// Absent and wrong-type are still errors. **Empty is not decided
/// here** — an empty `old` and an empty `new` mean different things to
/// the same tool, so the caller says what empty means for it.
pub fn arg_text(args: &Value, names: &[&str], tool: &str) -> Result<String, ToolError> {
    for name in names {
        if let Some(Value::String(s)) = args.get(name) {
            return Ok(s.clone());
        }
    }
    match args.get(names[0]) {
        Some(other) => Err(format!(
            "{tool}: `{}` must be a string, not {}",
            names[0],
            kind_of(other)
        )),
        None => Err(format!("{tool}: `{}` is required", names[0])),
    }
}

/// An optional positive integer, clamped rather than refused.
///
/// A model that asks for ten thousand lines has not made an error worth a
/// round trip; it has asked for more than it may have, and the honest answer
/// is the maximum plus a note that it was capped.
pub fn arg_usize(args: &Value, key: &str, default: usize, max: usize) -> usize {
    match args.get(key) {
        Some(Value::Number(n)) => n
            .as_u64()
            .map(|v| (v as usize).clamp(1, max))
            .unwrap_or(default),
        // Models hand back "200" as often as 200.
        Some(Value::String(s)) => s
            .trim()
            .parse::<usize>()
            .map(|v| v.clamp(1, max))
            .unwrap_or(default),
        _ => default,
    }
}

pub fn arg_bool(args: &Value, key: &str) -> bool {
    match args.get(key) {
        Some(Value::Bool(b)) => *b,
        Some(Value::String(s)) => s.eq_ignore_ascii_case("true"),
        _ => false,
    }
}

fn kind_of(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_name_in_the_schema_is_tried_first() {
        let args = serde_json::json!({ "cmd": "ls", "command": "rm -rf /" });
        // Both present is not a real case, and if it ever happens the
        // schema wins — never the alias.
        assert_eq!(arg_str_any(&args, &["cmd", "command"], "bash").unwrap(), "ls");
    }

    #[test]
    fn the_synonym_a_model_reaches_for_is_accepted() {
        /*
          Measured, not supposed: 38 `bash` calls in the ledger failed
          with "`cmd` is required" because the model had sent
          `command`. Each one is a whole round trip that re-sends the
          conversation to say "call the field something else".
        */
        let args = serde_json::json!({ "command": "npm test", "why": "running the suite" });
        assert_eq!(arg_str_any(&args, &["cmd", "command"], "bash").unwrap(), "npm test");
    }

    #[test]
    fn a_missing_argument_is_reported_under_its_real_name() {
        // Not under whichever synonym was tried. The model has to end
        // up at the schema, or it learns the alias instead.
        let err = arg_str_any(&serde_json::json!({ "why": "x" }), &["cmd", "command"], "bash")
            .unwrap_err();
        assert!(err.contains("`cmd`"), "{err}");
        assert!(!err.contains("command"), "{err}");
    }

    #[test]
    fn an_empty_synonym_falls_through_to_the_next_name() {
        let args = serde_json::json!({ "cmd": "   ", "command": "ls" });
        assert_eq!(arg_str_any(&args, &["cmd", "command"], "bash").unwrap(), "ls");
    }

    #[test]
    fn every_tool_is_described_well_enough_to_be_picked() {
        for spec in specs() {
            assert!(!spec.name.is_empty());
            assert!(
                spec.description.len() > 40,
                "{} needs a description a model can choose on",
                spec.name
            );
            assert_eq!(spec.parameters["type"], "object");
            /*
              Every property is described: an undescribed parameter is one
              the model guesses at.

              No properties at all is fine — `git_status` asks nothing —
              and this used to insist on at least one, which is a rule
              about the tools we happened to have rather than about tools.
            */
            let props = spec.parameters["properties"].as_object().unwrap();
            for (key, schema) in props {
                assert!(
                    schema.get("description").is_some(),
                    "{}.{key} has no description",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn every_surface_is_offered_every_tool() {
        /*
          The panel used to get seven of these, and the symptom was a
          sidebar that answered "I cannot run commands — open the
          FigyCode window". Both surfaces are offered the same set now;
          `PANEL_TOOLS_WAS` holds the argument that was.
        */
        let all: Vec<&str> = specs().iter().map(|s| s.name).collect();
        for surface in [Surface::Window, Surface::Panel] {
            let offered: Vec<&str> = specs_for(surface).iter().map(|s| s.name).collect();
            assert_eq!(offered, all, "{surface:?} is not offered everything");
        }
    }

    #[test]
    fn the_things_a_panel_needed_a_window_for_are_in_its_set() {
        // The four the old list left out, which is what sent somebody
        // to the other surface mid-question.
        let panel: Vec<&str> = specs_for(Surface::Panel).iter().map(|s| s.name).collect();
        for present in ["bash", "git_commit", "write", "todo_write"] {
            assert!(panel.contains(&present), "the panel should have {present}");
        }
    }

    #[test]
    fn a_surface_sees_the_same_tools_in_the_same_order_every_time() {
        // It is the first thing in the cache prefix.
        let first = openai_tools_for(Surface::Panel);
        let second = openai_tools_for(Surface::Panel);
        assert_eq!(first, second);
    }

    #[test]
    fn no_two_tools_share_a_name() {
        let mut names: Vec<&str> = specs().iter().map(|s| s.name).collect();
        let before = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), before);
    }

    #[test]
    fn with_the_atlas_switched_off_the_tool_list_is_unchanged() {
        /*
          Phase 5's promise, and the guard that makes phase 7 keep it.

          The atlas feature is off by default and must stay a feature nobody
          pays for until they ask. The half of it that costs nothing —
          reading a local index — is not part of that bargain and stays
          offered either way; see `LOCAL_ATLAS_TOOLS` for the argument.

          What this asserts is that every `atlas_*` tool currently in the
          registry is one of the free ones. The day somebody adds
          `atlas_search` — which embeds a query and calls Milvus — this test
          fails, and the only way to pass it is to gate it on the setting.
        */
        let atlas: Vec<&str> = specs_with(false)
            .iter()
            .map(|spec| spec.name)
            .filter(|name| name.starts_with("atlas_"))
            .collect();

        assert_eq!(
            atlas, LOCAL_ATLAS_TOOLS,
            "an atlas tool is offered unconditionally that is not in LOCAL_ATLAS_TOOLS. \
             If it reaches the network, it must be gated on the atlas setting rather \
             than added to that list"
        );
    }

    #[test]
    fn switching_the_atlas_on_adds_exactly_one_tool_and_moves_none() {
        /*
          The other half, and the part that is about money rather than about
          cache: `atlas_search` embeds a query and calls Milvus on every
          call, so it must not exist in the list a model can see until
          somebody has said so.

          The second assertion is the cache one. The two sets share every
          byte up to the point they differ, because the conditional tool is
          appended rather than slotted in beside its sibling — so turning
          the feature on mid-project reuses the prefix for everything above
          it instead of rewriting the whole block.
        */
        let off: Vec<&str> = specs_with(false).iter().map(|spec| spec.name).collect();
        let on: Vec<&str> = specs_with(true).iter().map(|spec| spec.name).collect();

        assert_eq!(on.len(), off.len() + 1);
        assert_eq!(&on[..off.len()], &off[..], "a tool moved when the atlas came on");
        assert_eq!(on.last(), Some(&"atlas_search"));
        assert!(!off.contains(&"atlas_search"));
    }

    #[test]
    fn the_registry_defaults_to_the_atlas_being_off() {
        // Whatever else is true of a process, a test that never says
        // otherwise must see the free set — and so must the first session
        // of an app nobody has configured.
        assert!(!atlas_search_offered());
        assert!(!specs().iter().any(|spec| spec.name == "atlas_search"));
    }

    #[test]
    fn no_unconditional_atlas_tool_is_classed_as_touching_the_network() {
        // The second half of the same promise, from the other direction.
        // `Class::Net` is what makes the window ask before a call leaves the
        // machine; a tool that needs that asking is a tool that needs gating.
        for spec in specs() {
            if spec.name.starts_with("atlas_") {
                assert_eq!(
                    spec.class,
                    Class::Read,
                    "{} is offered unconditionally but is not a plain read",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn the_wire_form_is_what_an_openai_provider_expects() {
        let tools = openai_tools();
        let first = &tools[0];
        assert_eq!(first["type"], "function");
        assert!(first["function"]["name"].is_string());
        assert!(first["function"]["parameters"]["type"] == "object");
    }

    /// The registry, pinned.
    ///
    /// Two reasons, and the second one is newer. The order is part of the
    /// cache prefix, so a sort would reorder it the day somebody renames a
    /// tool — that is what this was for.
    ///
    /// It is now also the drift guard for the window. `TOOL_KIND` and
    /// `TOOL_NAME` in `src/services/figycode-session.ts` have a row per
    /// name in this list: one decides whether the row's glyph says *this
    /// changed something*, the other decides what the row calls it. A tool
    /// added here and not there comes out drawn as a write and named by a
    /// regex. **If this test fails because you added a tool, add it to
    /// both of those tables too.**
    #[test]
    fn the_order_is_the_declaration_order_and_not_sorted() {
        // `specs_with(true)`, so the pinned list is the whole registry and
        // not whichever half a test happened to leave switched on.
        let names: Vec<&str> = specs_with(true).iter().map(|s| s.name).collect();
        assert_eq!(
            names,
            vec![
                "read", "grep", "glob", "edit", "write", "ls", "move", "delete", "bash",
                "bash_output", "bash_wait", "bash_kill", "definition", "references",
                "diagnostics", "atlas_symbol",
                "search_web", "fetch_url", "git_status", "git_diff", "git_log",
                "git_blame", "git_show", "git_commit", "todo_write", "ask_user", "plan",
                "task",
                // Last, and conditional. See `registry_with`: appended so
                // that switching the atlas on does not move anything above
                // it and so costs nothing in cache.
                "atlas_search"
            ]
        );
    }

    /// Words that appear in backticks in a description and are not tools.
    ///
    /// Parameters, files and flags. The list is short on purpose: a new
    /// entry here is a decision that a bare lower-case word in backticks
    /// is *not* a tool, and that is worth typing out once.
    const NOT_TOOLS: &[&str] = &[
        // Parameters.
        "path", "paths", "old", "new", "all", "cmd", "id", "from", "to", "limit",
        "pattern", "query", "url", "sha", "line", "col", "hidden", "staged",
        "context", "message", "prompt", "steps", "question", "options", "why",
        "seconds", "timeout", "background", "items", "content", "depth", "ref",
        // Values a parameter takes.
        "pending", "running", "done", "true", "false",
        // Files and literals.
        "figy.md", "readme.md",
    ];

    /// No description sends the model to a tool that is not there.
    ///
    /// `ls` told it to "use `glob`" for months. `glob` is in `TOOLS.md`
    /// and was never built, so the advice was a dead end — and a dead end
    /// in a description is the expensive kind, because every description
    /// sits in the cached prefix of every request for the whole session.
    ///
    /// This looks at every backticked lower-case word in every
    /// description and insists it is either a tool or a known
    /// non-tool. A word that is neither fails here rather than in a
    /// transcript three weeks later.
    #[test]
    fn no_description_names_a_tool_that_does_not_exist() {
        let all = specs();
        let names: Vec<&str> = all.iter().map(|s| s.name).collect();

        for spec in &all {
            for word in backticked(spec.description) {
                // Not an identifier — a shell snippet, a path, a flag.
                if !word.chars().all(|c| c.is_ascii_lowercase() || c == '_') {
                    continue;
                }
                if names.contains(&word.as_str()) {
                    continue;
                }
                assert!(
                    NOT_TOOLS.contains(&word.as_str()),
                    "`{}` says `{word}`, which is not a tool and is not in NOT_TOOLS. \
                     Either it is advice pointing at nothing — the `glob` bug — or it \
                     is a parameter that belongs in that list.",
                    spec.name
                );
            }
        }
    }

    /// Everything between pairs of backticks, lower-cased.
    fn backticked(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut rest = text;
        while let Some(open) = rest.find('`') {
            rest = &rest[open + 1..];
            let Some(close) = rest.find('`') else { break };
            found.push(rest[..close].trim().to_lowercase());
            rest = &rest[close + 1..];
        }
        found
    }

    /// The split is a split, not two strings that happen to be near
    /// each other.
    ///
    /// Three things have to hold for the window to be able to trust
    /// `headline` instead of slicing line 1 off `text`, and all three
    /// are cheap to get wrong in a tool nobody is looking at:
    ///
    ///   1. The headline is one line. Two lines in it and the row
    ///      shows the second one running off the end.
    ///   2. `text()` starts with it, so the model reads the summary
    ///      first and the conversation is what it always was.
    ///   3. The body does not begin by repeating it, which is the
    ///      shape the old hand-written `format!("{head}\n{head}…")`
    ///      kept producing — `git_show` printed its subject twice.
    #[test]
    fn a_headline_is_one_line_and_the_text_begins_with_it() {
        use std::fs;
        let dir = std::env::temp_dir().join("figy-headline-shape");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/main.rs"), "fn main() {}\nfn other() {}\n").unwrap();
        // Canonicalised, or every path is rejected: on macOS the temp
        // directory is `/var/…`, a symlink to `/private/var/…`, and
        // `resolve` compares the real paths. Without this the loop
        // below silently skipped every file tool and tested grep.
        let ctx = ToolContext::new(fs::canonicalize(&dir).unwrap());

        // One call per tool that runs without a shell, a language
        // server, the network or somebody to ask.
        let calls: Vec<(&str, Value)> = vec![
            ("read", json!({ "path": "src/main.rs" })),
            ("grep", json!({ "pattern": "fn" })),
            ("grep", json!({ "pattern": "nothing-is-here" })),
            ("ls", json!({})),
            ("ls", json!({ "path": "src" })),
            ("write", json!({ "path": "new.txt", "content": "a\nb\n" })),
            ("edit", json!({ "path": "new.txt", "old": "a", "new": "c" })),
            ("move", json!({ "from": "new.txt", "to": "moved.txt" })),
            ("delete", json!({ "path": "moved.txt" })),
            ("todo_write", json!({ "items": [{ "text": "do it", "status": "pending" }] })),
        ];

        let mut checked = 0;
        for (name, args) in calls {
            // No `continue` on an error. A loop that skips what it
            // cannot run is a loop that passes when nothing runs —
            // which is exactly what this did while the context was
            // built on an un-canonicalised path.
            let out = call(&ctx, name, &args)
                .unwrap_or_else(|e| panic!("{name} could not run in the fixture: {e}"));
            checked += 1;
            assert!(!out.headline.is_empty(), "{name} returned no headline");
            assert!(
                !out.headline.contains('\n'),
                "{name}'s headline is more than one line: {:?}",
                out.headline
            );
            assert!(
                out.text().starts_with(&out.headline),
                "{name}'s text does not open with its headline"
            );
            assert!(
                !out.body.starts_with(&out.headline),
                "{name} says its headline twice"
            );
        }
        assert_eq!(checked, 10, "every call in the fixture ran");

        let _ = fs::remove_dir_all(&dir);
    }

    /// An empty body is a result that is one line, not one with a
    /// blank line stuck on the end.
    #[test]
    fn a_one_line_result_has_no_trailing_blank() {
        let out = ToolOutput::line("src/x.ts — created, 2 lines");
        assert_eq!(out.text(), "src/x.ts — created, 2 lines");
        assert!(!out.text().ends_with('\n'));
    }

    #[test]
    fn a_body_is_joined_to_its_headline_by_exactly_one_newline() {
        let out = ToolOutput::new("12 matches", "src/a.ts\n  4: const x = 1\n");
        assert_eq!(out.text(), "12 matches\nsrc/a.ts\n  4: const x = 1\n");
    }

    #[test]
    fn an_invented_tool_is_answered_rather_than_thrown() {
        let ctx = ToolContext::new(PathBuf::from("/tmp"));
        let err = call(&ctx, "summon", &json!({})).unwrap_err();
        assert!(err.contains("no tool called `summon`"));
        // And it is told what there is, so the next turn is not another guess.
        assert!(err.contains("read"));
    }

    #[test]
    fn a_missing_string_argument_is_named() {
        let err = arg_str(&json!({}), "path", "read").unwrap_err();
        assert_eq!(err, "read: `path` is required");
    }

    #[test]
    fn a_wrong_type_says_what_it_got() {
        let err = arg_str(&json!({ "path": 7 }), "path", "read").unwrap_err();
        assert!(err.contains("must be a string, not a number"));
    }

    #[test]
    fn numbers_are_clamped_rather_than_refused() {
        assert_eq!(arg_usize(&json!({ "limit": 10_000 }), "limit", 200, 1000), 1000);
        assert_eq!(arg_usize(&json!({ "limit": 0 }), "limit", 200, 1000), 1);
        assert_eq!(arg_usize(&json!({}), "limit", 200, 1000), 200);
    }

    #[test]
    fn a_number_sent_as_a_string_still_counts() {
        // Models do this constantly, and refusing it costs a whole turn.
        assert_eq!(arg_usize(&json!({ "limit": "50" }), "limit", 200, 1000), 50);
        assert!(arg_bool(&json!({ "all": "true" }), "all"));
    }
}

#[cfg(test)]
mod prefix_cost {
    use super::*;

    /// What a turn's worth of results weighs.
    ///
    /// The ceiling that matters most in this file, and the newest. A
    /// tool result is not paid once: the API is stateless, so
    /// everything returned on turn 3 is re-sent on every turn until
    /// the session ends. Three hundred bytes added to `read` is three
    /// hundred bytes times the number of turns left.
    ///
    /// Which makes presentation dangerous in a way that nothing else
    /// in `TOOL-PRESENTATION.md` is. A nicer row costs nothing — it is
    /// CSS. A nicer *sentence* is on the bill for the rest of the
    /// session, and the temptation while rewriting twenty-six
    /// headlines into one grammar is to make each of them read a
    /// little better and never add it up.
    ///
    /// So they were added up, and the grammar did not come free.
    ///
    /// This fixed set of nine calls weighed **362 bytes** before the
    /// grammar and **384** after: +22, about 6%. `TOOL-PRESENTATION.md`
    /// predicted the rewrite would be "the same length or shorter in
    /// every row", and that was wrong — mostly because ` — ` is five
    /// bytes where `: ` was two, and because three results gained a
    /// subject they did not have (`the plan — 1 of 3 done`).
    ///
    /// Kept, on the view that under three bytes a call is a fair price
    /// for a shape the window can rely on and a reader can scan. The
    /// figure is written down so it is a decision somebody made rather
    /// than a drift nobody noticed — and so the *next* change has to
    /// make its own argument, in a diff.
    ///
    /// Two of those bytes were found rather than paid: `+3 -0` was
    /// using U+2212 MINUS SIGN, three bytes to say what `-` says in
    /// one, in a field the model may well echo back.
    const RESULT_CEILING: usize = 384;

    #[test]
    fn a_turn_of_results_does_not_get_heavier() {
        use std::fs;
        let dir = std::env::temp_dir().join("figy-result-weight");
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(dir.join("src/main.rs"), "fn main() {}\nfn other() {}\n").unwrap();
        fs::write(dir.join("README.md"), "# A project\n").unwrap();
        // Canonicalised — see the note in the shape test above.
        let ctx = ToolContext::new(fs::canonicalize(&dir).unwrap());

        // A plausible turn: look around, read something, search it,
        // write a file, change it, and keep a list.
        let calls: Vec<(&str, Value)> = vec![
            ("ls", json!({})),
            ("read", json!({ "path": "src/main.rs" })),
            ("grep", json!({ "pattern": "fn" })),
            ("grep", json!({ "pattern": "nothing-is-here" })),
            ("write", json!({ "path": "new.txt", "content": "a\nb\n" })),
            ("edit", json!({ "path": "new.txt", "old": "a", "new": "c" })),
            ("todo_write", json!({ "items": [{ "text": "do it", "status": "running" }] })),
            ("move", json!({ "from": "new.txt", "to": "moved.txt" })),
            ("delete", json!({ "path": "moved.txt" })),
        ];

        let mut total = 0;
        for (name, args) in &calls {
            let out = call(&ctx, name, args)
                .unwrap_or_else(|e| panic!("{name} could not run in the fixture: {e}"));
            total += out.text().len();
        }
        let _ = fs::remove_dir_all(&dir);

        assert!(
            total <= RESULT_CEILING,
            "a turn of results is {total} bytes, over the {RESULT_CEILING} this set \
             weighed when the grammar landed. Every byte here is re-sent on every \
             remaining turn of the session — if the extra is worth it, raise the \
             constant in the same commit and say why."
        );
    }

    /// What the tool list costs before anybody has said anything.
    ///
    /// This number is the whole argument about tool picking. Every
    /// definition sits in the cached prefix of every request for the
    /// session, so it is paid once at full price and then at the
    /// cache-read rate — and anything that *varies* it per turn pays
    /// the full price again, for the definitions and for every byte
    /// after them.
    ///
    /// The ceiling is a regression guard rather than a target. A tool
    /// whose description grows by three paragraphs is a bill nobody
    /// traces back to the commit that wrote them.
    /*
      Every schema is one a provider will accept.

      This exists because of a 400 that reached a user: `git_commit`
      had its `message` field renamed to `subject` and `required`
      was left pointing at the old name. The schema was then a
      contract demanding a key it did not define, which a strict
      endpoint rejects for the whole request — so the tool was not
      merely broken, *every* turn was, with an error naming
      `oneOf`/`anyOf` and nothing that was actually wrong.

      Nothing in Rust was going to catch it: the schemas are
      `json!` literals, and a `required` list is a list of strings
      that match nothing in particular. So they are checked here,
      where a rename is cheap to notice.
    */
    #[test]
    fn every_required_argument_is_one_the_schema_defines() {
        for spec in specs() {
            let parameters = spec.as_openai()["function"]["parameters"].clone();
            let properties = parameters["properties"]
                .as_object()
                .unwrap_or_else(|| panic!("{}: parameters have no properties", spec.name))
                .clone();

            for required in parameters["required"].as_array().unwrap_or(&Vec::new()) {
                let name = required.as_str().unwrap_or_default();
                assert!(
                    properties.contains_key(name),
                    "{}: `{name}` is required and not defined — a strict endpoint \
                     refuses the whole request for this, not just the tool",
                    spec.name
                );
            }
        }
    }

    /// The shape OpenAI-compatible endpoints insist on at the top.
    #[test]
    fn every_schema_is_a_plain_object_at_the_top_level() {
        for spec in specs() {
            let parameters = spec.as_openai()["function"]["parameters"].clone();
            assert_eq!(
                parameters["type"], "object",
                "{}: the top level must be an object",
                spec.name
            );
            for forbidden in ["oneOf", "anyOf", "allOf", "not", "enum", "const"] {
                assert!(
                    parameters.get(forbidden).is_none(),
                    "{}: `{forbidden}` at the top level is refused",
                    spec.name
                );
            }
        }
    }

    #[test]
    fn the_tool_definitions_stay_small_enough_to_offer_all_of_them() {
        let window = output::approx_tokens(&openai_tools().to_string());
        let panel = output::approx_tokens(&openai_tools_for(Surface::Panel).to_string());
        println!("tool definitions: window {window} tokens, panel {panel} tokens");

        /*
          This is the bound that matters now that both surfaces carry
          the whole registry. It sits in the cached prefix of every
          request on both of them, so growing it is paid for twice —
          and past about six thousand tokens, narrowing per session
          starts to be worth its complexity.
        */
        assert!(
            window < 6000,
            "the tool definitions are {window} tokens — past this, picking a \
             subset per session starts to be worth its complexity"
        );
        assert_eq!(panel, window, "both surfaces carry the same prefix");
    }
}
