//! The agent's IPC surface.
//!
//! The loop lives in `agent/session.rs` and dispatches tools in-process; a
//! turn is a dozen calls and a round trip through IPC per call would be
//! latency for nothing. What crosses the boundary is four things: configure
//! it, send a message, answer a permission question, stop.
//!
//! Everything the window needs to draw goes out as one event stream,
//! `agent://event`, rather than as return values. A turn produces text as it
//! is generated, tool calls as they start and finish, and a cost line per
//! round trip — none of which can wait for the call to return.
//!
//! `agent_call_tool` stays from before the loop existed. It is the
//! development surface: a way to ask "what does `grep` actually return for
//! that?" without a model in the way.

use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::panic::AssertUnwindSafe;

use futures_util::future::FutureExt;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager, State, Window};
use tokio::sync::oneshot;

use crate::agent::ask::{Asker, Desk, Question};
use crate::agent::cache::{self, CacheVerdict};
use crate::agent::atlas::probe;
use crate::agent::atlas::service::Indexer;
use crate::agent::atlas::run as atlas_run;
use crate::agent::atlas::settings::{AtlasSettings, Estimate};
use crate::secrets::{self, Credential, ATLAS_ACCOUNT};
use crate::agent::code::{Ask, Bridge, Lsp};
use crate::agent::delegate::{Delegate, SubAgent};
use crate::agent::lane::Lane;
use crate::agent::ledger::{Ledger, Price, Totals};
use crate::agent::message::{Image, ToolCall, Usage};
use crate::agent::permissions;
use crate::agent::policy::{Mode, ModeCell};
use crate::agent::picker::Jev;
use crate::agent::provider::{OpenAiProvider, ProviderConfig};
use crate::agent::rules;
use crate::agent::shell::{Shell, SystemShell};
use crate::agent::web::{Exa, Web};
use crate::agent::session::{
    Approver, Breakdown, Compacted, CompactionPlan, OfferEverything, Picker, Session,
    SessionConfig, Turn, TurnEvent, COMPACT_CEILING, COMPACT_FLOOR, DEFAULT_COMPACT_PERCENT,
    SUMMARY_TOKENS,
};
use crate::agent::store::{Conversation, Store};
use crate::agent::tools::{self, ToolContext};
use crate::agent::workspace::Workspace;

/// The event every turn is narrated through.
/// The event every turn is narrated through — **per surface**.
///
/// The editor panel and the FigyCode window are two React trees in
/// one Tauri window, so a single channel is one both of them hear:
/// the panel would draw the window's tool rows and the window would
/// draw the panel's, each of them applying events for a
/// conversation it is not having. A name per surface is the whole
/// fix, and it is cheaper than a field every listener has to
/// remember to check.
pub fn agent_event(lane: Lane) -> String {
    format!("agent://event/{}", lane.wire())
}

/// A question for the window's language-server client. See `agent/code.rs`
/// for why these go out rather than being asked in Rust.
pub const AGENT_LSP_EVENT: &str = "agent://lsp-request";

/// Where the provider settings are kept, **key and all, in plain text**.
///
/// The rest of this app puts credentials in the OS keychain and says so
/// loudly — see `secrets/mod.rs`, which refuses to fall back to a file.
/// This one does not, deliberately and temporarily: the agent is being
/// built against a self-hosted endpoint with a throwaway token, and a
/// keychain prompt on every launch of a debug build is friction with
/// nothing behind it yet.
///
/// What that costs: anything that can read this user's files can read the
/// key. The file is written 0600 where the platform understands it, which
/// narrows it to this account and no further, and the window states the
/// path when it saves — a secret in a place nobody mentioned is worse than
/// one in a place everybody knows about.
///
/// **Before this ships to anyone**, `secrets::store(Credential::Key, …)` is
/// the three-line change that moves it, and `TASKS.md` carries it as an
/// open item.
const SETTINGS_FILE: &str = "figycode-agent.json";

/* ─── State ──────────────────────────────────────────────────────────────── */

/// One model, where to reach it, and what it costs.
///
/// A list rather than a single setting, because the single setting was
/// wrong about how this is actually used: a cheap model for the panel
/// and an expensive one for a refactor, a local endpoint and a hosted
/// one, two providers while deciding between them. Switching meant
/// retyping a base URL and a key, which nobody does twice — they pick
/// one and stop comparing.
///
/// Every field that differs per model is here, prices included.
/// `CODE-AGENT.md` is firm that prices are data rather than a table in
/// the binary; a table that also assumed one model at a time would have
/// been wrong twice.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ProviderModel {
    /// Stable across edits, minted by the window. What `active` points
    /// at, so renaming a model does not deselect it.
    pub id: String,
    /// What to call it here. Empty means the model name does.
    pub label: String,
    /// The part before `/chat/completions`.
    pub base_url: String,
    pub model: String,
    /// Stored, and never handed back to the webview: a window that can
    /// read a key is a window that can leak it into a screenshot, a log
    /// or a bug report.
    pub api_key: Option<String>,
    pub temperature: Option<f32>,
    /// Dollars per million tokens. The one certain thing about a price
    /// in a release is that it is out of date.
    pub input_price: Option<f64>,
    pub cached_price: Option<f64>,
    pub output_price: Option<f64>,
    /// Its context window in tokens. Nothing on the wire reports it, and
    /// it belongs to the model rather than to the session — which is
    /// why it moved here when there was more than one model.
    pub context_window: Option<u32>,
    /// What two identical requests found out about this endpoint's
    /// cache, and when.
    ///
    /// Stored rather than asked each time: it costs two real requests,
    /// it is a property of the endpoint rather than a figure that
    /// moves, and the thing it decides — whether explicit breakpoints
    /// would buy anything here — is a decision nobody should have to
    /// pay to re-take.
    ///
    /// Backend-owned, like the atlas. The form has no field for it, so
    /// `merge` carries it across a save; see the rule there for when it
    /// does *not*.
    pub cache_verdict: Option<CacheVerdict>,
    /// Unix milliseconds. A verdict with no date is one measured before
    /// this was stored, and the window says so rather than dating it.
    pub cache_checked_at: Option<u64>,
    /// Whether it can be sent pictures.
    ///
    /// A setting rather than something to find out, because finding
    /// out means sending one and reading a 400 — and the 400 arrives
    /// as "the turn failed" after somebody has attached a screenshot
    /// and typed a question. Off by default: a model that cannot see
    /// is the safe assumption, and the window can say so at the
    /// moment an image is attached rather than after it is sent.
    pub vision: bool,
    /// Whether to name this conversation in the request, so an
    /// endpoint that spreads requests over many machines can route it
    /// back to the one holding its cache.
    ///
    /// Opt-in and off by default, because it is an extra field in the
    /// body and not every compatible endpoint tolerates one: a strict
    /// gateway answers an unknown key with a 400, which arrives as
    /// "the turn failed" on a conversation that worked a minute ago.
    ///
    /// Nothing about the project may go in the value — see `cache_key`.
    pub prompt_cache_key: bool,
}

impl ProviderModel {
    fn usable(&self) -> bool {
        !self.base_url.trim().is_empty() && !self.model.trim().is_empty()
    }

    /// What the window shows in a list: the name somebody gave it, or
    /// the model's own.
    fn name(&self) -> &str {
        if self.label.trim().is_empty() {
            &self.model
        } else {
            &self.label
        }
    }
}

/// When a conversation gets summarised without being asked.
///
/// A share of the model's window rather than a number of tokens, and
/// the window can be changed from a dropdown: a threshold of 400,000
/// set against a million-token model goes on existing after a switch to
/// a 200,000 one, where it can never be reached. The feature would
/// then be off, having said nothing, which is the failure this shape
/// rules out — 85% is 170k on one and 850k on the other, and the
/// settings row shows the arithmetic for whichever is chosen.
///
/// Carried as its own type for the sake of one behaviour: **a settings
/// file written before this existed must read back as the default, and
/// a `null` in one must read back as off.** A bare `Option<u8>` under
/// `#[serde(default)]` makes those the same thing, and the upgrade
/// would silently stop compacting for everybody.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(transparent)]
pub struct AutoCompact(pub Option<u8>);

impl Default for AutoCompact {
    fn default() -> Self {
        Self(Some(DEFAULT_COMPACT_PERCENT))
    }
}

impl AutoCompact {
    /// The threshold a session runs under: held to the band where
    /// compacting pays, or `None` for off.
    pub fn percent(self) -> Option<u8> {
        self.0.map(|p| p.clamp(COMPACT_FLOOR, COMPACT_CEILING))
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct AgentSettings {
    /// Every model set up here, in the order the window shows them.
    pub models: Vec<ProviderModel>,
    /// Which one is used, by `id`. An id that is not in the list falls
    /// back to the first usable model rather than refusing to send:
    /// deleting the active model should not break the window.
    pub active: Option<String>,
    /// What one conversation may spend before it stops. Per session
    /// rather than per model — it is a limit on the work, not on the
    /// thing doing it.
    pub budget_usd: Option<f64>,
    /// When a conversation is summarised on its own.
    pub compact: AutoCompact,
    /// Exa, for `search_web` and `fetch_url`. Absent means the agent has
    /// no web tools — which is a configuration, not a failure.
    pub exa_key: Option<String>,
    /// Whether typesafe.ai's Jev picks the tool list before the model
    /// sees it. Off unless this is on *and* there is a key.
    pub router: bool,
    pub router_key: Option<String>,
    /// Its model and price, as data for the same reason the chat
    /// model's are: a price in a binary is out of date on release.
    pub router_model: Option<String>,
    pub router_price: Option<f64>,
    /// Figy Atlas: off by default, and holding no key material.
    ///
    /// The two credentials it needs are in the OS keychain, not here — see
    /// `secrets/mod.rs`. That is a deliberate difference from `exa_key` and
    /// the models' keys two fields up, which are still written to this file
    /// in plaintext. The older arrangement is not a precedent to copy.
    pub atlas: AtlasSettings,
}

impl AgentSettings {
    /// The model a turn will use, if there is one.
    fn chosen(&self) -> Option<&ProviderModel> {
        self.active
            .as_deref()
            .and_then(|id| self.models.iter().find(|m| m.id == id && m.usable()))
            .or_else(|| self.models.iter().find(|m| m.usable()))
    }
}

/// The shape this file had when there was one model.
///
/// Read only when the new shape has none, and converted into a single
/// entry. A settings file that silently loses somebody's endpoint and
/// key because the struct changed is the worst kind of upgrade, and the
/// twenty lines to avoid it are worth more than the tidiness of
/// deleting them.
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
struct LegacySettings {
    base_url: String,
    model: String,
    api_key: Option<String>,
    temperature: Option<f32>,
    input_price: Option<f64>,
    cached_price: Option<f64>,
    output_price: Option<f64>,
    context_window: Option<u32>,
    budget_usd: Option<f64>,
    exa_key: Option<String>,
}

impl LegacySettings {
    fn forward(self) -> Option<AgentSettings> {
        if self.base_url.trim().is_empty() && self.model.trim().is_empty() {
            return None;
        }
        let one = ProviderModel {
            id: "migrated".into(),
            label: String::new(),
            base_url: self.base_url,
            model: self.model,
            api_key: self.api_key,
            temperature: self.temperature,
            input_price: self.input_price,
            cached_price: self.cached_price,
            output_price: self.output_price,
            context_window: self.context_window,
            // The old shape predates it, and a model nobody told us
            // about cannot be assumed to see.
            vision: false,
            prompt_cache_key: false,
            // Nothing has asked this endpoint anything yet.
            cache_verdict: None,
            cache_checked_at: None,
        };
        Some(AgentSettings {
            active: Some(one.id.clone()),
            models: vec![one],
            budget_usd: self.budget_usd,
            exa_key: self.exa_key,
            ..AgentSettings::default()
        })
    }
}

#[derive(Default)]
pub struct AgentState {
    settings: Mutex<Option<AgentSettings>>,
    /// Whether the two atlas credentials exist — asked once, then kept.
    ///
    /// **Whether, never what.** No key is held here; these are the two
    /// booleans the window is told so a form can draw "Saved — replace?"
    /// instead of an empty box.
    ///
    /// Cached here as well as in `secrets`, which is not a duplicate: this
    /// one spares the lock and the two string builds that the settings
    /// panel's two-second poll would otherwise do forever. The dialog is
    /// what `secrets` handles, and it handles it for every caller rather
    /// than only for the ones that remembered to come through here.
    ///
    /// Cleared by `atlas_save`, which is the only thing that can change
    /// the answer.
    keys: Mutex<Option<(bool, bool, Option<String>)>>,
    /// Per window *and lane* — see `Lane::key`. Two windows are two
    /// conversations, and so are the window and the panel inside one,
    /// and so are two projects open side by side in the window.
    sessions: Mutex<HashMap<String, Session>>,
    /// The turn in flight, so Escape can reach it. Keyed the same way:
    /// interrupting the panel, or the project you are not looking at,
    /// must not stop this one's turn.
    running: Mutex<HashMap<String, oneshot::Sender<()>>>,
    /// Permission questions waiting on an answer, by `lane key|tool-call id`.
    ///
    /// The lane is in the key and not only the call's id, which looks
    /// redundant — the ids are unique — and is what makes cancelling
    /// safe. Escape in one conversation drains the questions belonging
    /// to *that* conversation; keyed by id alone, the only way to drain
    /// it was to drain the map, and a turn interrupted in one project
    /// answered "no" to a card another project was still showing.
    pending: Mutex<HashMap<String, oneshot::Sender<bool>>>,
    /// The mode of each turn in flight, reachable while it runs.
    ///
    /// Two answers change what the rest of a turn may do — "allow all
    /// edits this session" and an approved plan — and both are given
    /// after the turn has started. Without this they applied to the
    /// next message instead, which is a promise the card does not make.
    modes: Mutex<HashMap<String, ModeCell>>,
    /// Commands the user said not to ask about again, this session.
    ///
    /// **Per project**, keyed by the root the grant was made under. It
    /// was one flat list for the whole application, which meant a yes
    /// in one project was a yes in every project and in the editor's
    /// panel — `bash:npm test` approved in a repository you trust, then
    /// honoured without a word in one you had just opened. A grant is
    /// about a command *and* about where it runs, and nothing in the
    /// card ever said otherwise.
    ///
    /// Still a session: closing the application forgets all of it,
    /// which is the promise the option makes.
    remembered: Mutex<HashMap<PathBuf, Vec<String>>>,
    /// The standing permission rules, opened once and shared.
    ///
    /// Beside the ledger rather than inside `remembered` above, because the
    /// two are opposites: that is a session's worth of yeses, forgotten on
    /// quit by design, and this is written down precisely so it is not.
    rules: Mutex<Option<Arc<permissions::Rules>>>,
    /// Opened once, on disk, and shared: two windows write to one file.
    ledger: Mutex<Option<Arc<Ledger>>>,
    /// The conversations, so a restart is an interruption rather than an
    /// ending. Same file as the ledger, different table.
    store: Mutex<Option<Arc<Store>>>,
    /// One shell per window, so its background commands die with it.
    shells: Mutex<HashMap<String, Arc<SystemShell>>>,
    /// One bridge per window, holding the questions it has outstanding.
    bridges: Mutex<HashMap<String, Arc<Bridge>>>,
    /// One desk per window *and surface*, holding the questions
    /// `ask_user` has put to the person and not had answered yet. Keyed
    /// like the sessions rather than like the shell: the card is drawn
    /// in the conversation that asked it.
    desks: Mutex<HashMap<String, Arc<Desk>>>,
    /// One symbol index per *project*, not per window.
    ///
    /// Keyed by the project path rather than by the window label, which is
    /// the one thing about this map worth reading twice. Two windows on one
    /// repository are two conversations and one index: keying it like the
    /// shells would have each window scanning the same tree into the same
    /// SQLite file, fighting for the write lock and paying twice for an
    /// answer they would both have got from the first.
    ///
    /// Never cleared by `forget_window` for the same reason: the index
    /// outlives the window that happened to open it.
    atlases: Mutex<HashMap<PathBuf, Arc<Indexer>>>,
}

pub fn forget_window(state: &AgentState, label: &str) {
    // Every surface of that window, since the key carries both.
    let mine = format!("{label}/");
    if let Ok(mut sessions) = state.sessions.lock() {
        sessions.retain(|k, _| !k.starts_with(&mine));
    }
    if let Ok(mut running) = state.running.lock() {
        running.retain(|k, _| !k.starts_with(&mine));
    }
    if let Ok(mut modes) = state.modes.lock() {
        modes.retain(|k, _| !k.starts_with(&mine));
    }
    // Dropping the shell kills what it was running. A window's `npm run dev`
    // holding port 1420 against the next one, with nothing on screen to
    // blame, is the alternative.
    if let Ok(mut shells) = state.shells.lock() {
        shells.remove(label);
    }
    // Anything waiting on that window's editor will never be answered now.
    if let Ok(mut bridges) = state.bridges.lock() {
        if let Some(bridge) = bridges.remove(label) {
            bridge.abandon();
        }
    }
    /*
      And anything waiting on the person at it — on *either* surface.

      Keyed by window and surface like the sessions, rather than by
      window like the shell and the bridge, because the card is drawn
      in the conversation that asked: a panel's question answered into
      the window's transcript would be answering a question nobody
      there had been asked. Which makes this a prefix sweep and not a
      `remove`, and getting that wrong leaves a desk alive after its
      window is gone with somebody's `ask_user` waiting on it forever.
    */
    if let Ok(mut desks) = state.desks.lock() {
        for (_, desk) in desks.extract_if(|k, _| k.starts_with(&mine)) {
            desk.abandon();
        }
    }
}

/* ─── Tools, for inspection ──────────────────────────────────────────────── */

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolInfo {
    pub name: String,
    pub description: String,
    pub class: String,
    /// The OpenAI-compatible definition, exactly as it goes on the wire.
    pub schema: Value,
}

#[tauri::command]
pub fn agent_tools() -> Vec<ToolInfo> {
    tools::specs()
        .into_iter()
        .map(|spec| ToolInfo {
            name: spec.name.to_string(),
            description: spec.description.to_string(),
            class: serde_json::to_value(spec.class)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_default(),
            schema: spec.as_openai(),
        })
        .collect()
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolResult {
    /// The result's first line, for whatever draws a row from this.
    /// Same reason as on `TurnEvent::ToolFinished`: the caller should
    /// not have to guess which line is the summary.
    pub headline: String,
    pub text: String,
    pub detail: Option<Value>,
    pub approx_tokens: usize,
}

/// One tool, run directly, with no model and no permission prompt.
///
/// What this is actually for is `!` in the composer: somebody types
/// `!npm test` and the window runs it as itself rather than asking
/// the agent to. The row that appears is the window's own — see
/// `patchLocal` in `useAgentSurface`.
///
/// **It gets the window's shell**, and for a long time it did not.
/// The context was built with `ToolContext::new(root)` and nothing
/// else, which has no shell in it, so every `!` command on either
/// surface came back with `bash: commands cannot be run from here` —
/// a sentence written for a tool set that deliberately has no shell,
/// arriving in the one place somebody had just asked for one.
///
/// The same `Arc<SystemShell>` the turn loop uses, keyed by window,
/// so a `!` command and an agent's `bash` share a working directory
/// and a job list: `!npm run dev &` is then a background job the
/// agent can wait on, which is the point of them being the same
/// shell rather than two.
///
/// It still gets no language server, no asker, no sub-agent and no
/// network. Those exist to serve a turn in progress — there is
/// nobody to ask when nothing is asking, and a sub-agent with no
/// parent has no conversation to report into.
#[tauri::command(async)]
pub fn agent_call_tool(
    window: Window,
    state: State<AgentState>,
    workspace: State<Workspace>,
    lane: Lane,
    name: String,
    args: Value,
) -> Result<ToolResult, String> {
    let session_key = lane.key(window.label());
    let root = workspace
        .root(&session_key)
        .ok_or_else(|| "No folder is open in Figy Harness".to_string())?;
    let extra = workspace.extra(&session_key);

    let system = {
        let mut shells = state.shells.lock().map_err(|e| e.to_string())?;
        Arc::clone(
            shells
                .entry(window.label().to_string())
                .or_insert_with(|| Arc::new(SystemShell::new())),
        )
    };
    let shell: Arc<dyn Shell> = system;

    let ctx = ToolContext::new(root)
        .with_extra(extra)
        .with_surface(&lane.wire())
        .with_shell(shell);
    let out = tools::call(&ctx, &name, &args)?;
    let text = out.text();
    Ok(ToolResult {
        approx_tokens: tools::output::approx_tokens(&text),
        headline: out.headline,
        text,
        detail: out.detail,
    })
}

/* ─── Configuration ──────────────────────────────────────────────────────── */

/// Saves the settings, and answers with what actually stuck.
///
/// The whole shape, every time, rather than a command per field. There
/// is one form behind this and one file in front of it, and a handful of
/// narrower commands would have been three ways for the two to disagree.
///
/// **An empty key means "leave the one you have"**, per model and for
/// Exa. The form cannot show a stored key — it never comes back out — so
/// without this, saving after renaming a model would blank the token
/// nobody retyped.
#[tauri::command]
pub fn agent_configure(
    app: AppHandle,
    state: State<AgentState>,
    settings: AgentSettings,
) -> Result<AgentStatus, String> {
    let old = current(&app, &state)?.unwrap_or_default();
    let next = merge(old, settings);

    write_settings(&app, &next)?;
    *state.settings.lock().map_err(|e| e.to_string())? = Some(next.clone());
    Ok(status_of(&app, &next))
}

/// What the window sent, over what is stored, for the fields the window owns.
///
/// Pure, and separate from the command, because this is the rule that
/// decides whether somebody's configuration survives pressing Save — and
/// a rule that can only be exercised through a `tauri::command` with an
/// `AppHandle` in it is a rule with no tests.
///
/// The principle is one line long: **a form that cannot show a value must
/// not be able to blank it.** Three kinds of value qualify.
///
/// - The models' keys, Exa's and the router's. The form has a box for
///   each and it is always empty, because a stored key never comes back
///   out. An empty box therefore means "keep", not "delete" — otherwise
///   renaming a model would silently unauthenticate it.
/// - The atlas, which this form has never had a field for at all.
/// - Nothing else. Every other field is on screen, and a window that
///   sends an empty one means it.
fn merge(old: AgentSettings, settings: AgentSettings) -> AgentSettings {
    let mut next = settings;

    let keep = |typed: Option<String>, stored: Option<String>| -> Option<String> {
        match typed.map(|k| k.trim().to_string()) {
            Some(k) if !k.is_empty() => Some(k),
            _ => stored,
        }
    };

    for model in &mut next.models {
        let stored = old.models.iter().find(|m| m.id == model.id);
        model.api_key = keep(model.api_key.take(), stored.and_then(|m| m.api_key.clone()));

        /*
          The cache verdict comes across, unless the row stopped being
          about the same endpoint.

          It is backend-owned and the form has no field for it, so
          without the first half a save would erase a measurement that
          cost two requests. The second half is the other way this goes
          wrong: a verdict measured against one host says nothing about
          the next one, and carrying it over would have `/context`
          reporting a local llama.cpp as a caching endpoint on the
          strength of what OpenAI did last month.
        */
        let same_endpoint = stored.is_some_and(|m| m.base_url == model.base_url && m.model == model.model);
        if same_endpoint {
            model.cache_verdict = stored.and_then(|m| m.cache_verdict);
            model.cache_checked_at = stored.and_then(|m| m.cache_checked_at);
        } else {
            model.cache_verdict = None;
            model.cache_checked_at = None;
        }
    }
    next.exa_key = keep(next.exa_key, old.exa_key);
    next.router_key = keep(next.router_key, old.router_key);

    /*
      The atlas belongs to `atlas_save`. Without this line, saving the
      model list erased it.

      `AgentSettings` is `#[serde(default)]`, so a window that sends the
      fields it knows about and no `atlas` gets a *default* atlas filled
      in on its behalf — switch off, no URI, no database, the measured
      dimensions gone — and the caller writes that over a working
      configuration. Silently, which is the worst part: no error, no
      changed field on screen, just an `atlas_search` that stops being
      offered and a paid-for index sitting unread while the model greps.
    */
    next.atlas = old.atlas;

    // A list with nothing chosen, or pointing at a model that has been
    // deleted, picks the first that could work. The alternative is a
    // window that refuses to send with a perfectly good model in it.
    if next.chosen().is_none() {
        next.active = next.models.iter().find(|m| m.usable()).map(|m| m.id.clone());
    } else if let Some(chosen) = next.chosen() {
        next.active = Some(chosen.id.clone());
    }

    next
}

/// What the agent is actually set up with, as the backend knows it.
///
/// One question with one owner. The window used to assemble this from a
/// key check plus its own copy of the settings, which is two sources of
/// truth for "can I send a message" — and the one that refuses.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentStatus {
    /// Whether the chosen model has a key — which, with a base URL and
    /// a model name, is the whole of "can I send a message".
    pub has_key: bool,
    /// Whether the web tools will work. Shown, never the key itself.
    pub has_exa_key: bool,
    /// Whether the tool router is on, and whether it could be.
    pub router: bool,
    pub has_router_key: bool,
    pub router_model: Option<String>,
    pub router_price: Option<f64>,
    /// The model a turn would use, by `id`, or none.
    pub active: Option<String>,
    /// Its name, for the footer. Empty when nothing is set up.
    pub model: String,
    /// Every model, with the keys replaced by whether there is one.
    pub models: Vec<PublicModel>,
    pub budget_usd: Option<f64>,
    /// The auto-compaction threshold as a session will actually run it:
    /// held to its band, or `None` for off. What stuck, rather than
    /// what was typed.
    pub compact_at_percent: Option<u8>,
    /// Where they are written, which the window states when it saves.
    pub path: String,
}

/// A model as the window may see it: everything except the key.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicModel {
    pub id: String,
    pub label: String,
    pub base_url: String,
    pub model: String,
    /// Not the key. A window that can read one can leak it into a
    /// screenshot, a log or a bug report.
    pub has_key: bool,
    pub temperature: Option<f32>,
    pub input_price: Option<f64>,
    pub cached_price: Option<f64>,
    pub output_price: Option<f64>,
    pub context_window: Option<u32>,
    pub vision: bool,
    pub prompt_cache_key: bool,
}

#[tauri::command]
pub fn agent_status(app: AppHandle, state: State<AgentState>) -> Result<AgentStatus, String> {
    let settings = current(&app, &state)?.unwrap_or_default();
    Ok(status_of(&app, &settings))
}

fn status_of(app: &AppHandle, settings: &AgentSettings) -> AgentStatus {
    /*
      The one place every reader of the settings passes through.

      `agent_send` sets this too, and has to — it is the authoritative call
      and the only one that also builds the `Searcher`. But `agent_tools`
      takes no state and the tools panel can be opened before anything has
      been sent, so without this the panel would show the free set on a
      machine where the atlas is on. Idempotent and a single store; it reads
      the settings that were just read anyway.
    */
    tools::offer_atlas_search(settings.atlas.usable());

    let present = |key: &Option<String>| key.as_ref().map(|k| !k.trim().is_empty()).unwrap_or(false);
    let chosen = settings.chosen();
    AgentStatus {
        has_key: chosen.map(|m| present(&m.api_key)).unwrap_or(false),
        has_exa_key: present(&settings.exa_key),
        router: settings.router && present(&settings.router_key),
        has_router_key: present(&settings.router_key),
        router_model: settings.router_model.clone(),
        router_price: settings.router_price,
        active: chosen.map(|m| m.id.clone()),
        model: chosen.map(|m| m.name().to_string()).unwrap_or_default(),
        models: settings
            .models
            .iter()
            .map(|m| PublicModel {
                id: m.id.clone(),
                label: m.label.clone(),
                base_url: m.base_url.clone(),
                model: m.model.clone(),
                has_key: present(&m.api_key),
                temperature: m.temperature,
                input_price: m.input_price,
                cached_price: m.cached_price,
                output_price: m.output_price,
                context_window: m.context_window,
                vision: m.vision,
                prompt_cache_key: m.prompt_cache_key,
            })
            .collect(),
        budget_usd: settings.budget_usd,
        compact_at_percent: settings.compact.percent(),
        path: settings_path(app)
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default(),
    }
}

/// The settings, from memory or from the file they were last written to.
///
/// Read through on a miss rather than at launch: a terminal that never
/// opens this window should not be reading its configuration.
fn current(app: &AppHandle, state: &AgentState) -> Result<Option<AgentSettings>, String> {
    let mut guard = state.settings.lock().map_err(|e| e.to_string())?;
    if guard.is_none() {
        *guard = read_settings(app);
    }
    Ok(guard.clone())
}

fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?;
    Some(dir.join(SETTINGS_FILE))
}

fn read_settings(app: &AppHandle) -> Option<AgentSettings> {
    let raw = std::fs::read_to_string(settings_path(app)?).ok()?;
    let settings: AgentSettings = serde_json::from_str(&raw).ok()?;
    if !settings.models.is_empty() {
        return Some(settings);
    }
    // No models in the new shape: either an empty file, or one written
    // before there could be more than one. The old shape is tried
    // before giving up, so an upgrade does not lose somebody's endpoint.
    serde_json::from_str::<LegacySettings>(&raw)
        .ok()
        .and_then(LegacySettings::forward)
        .or(Some(settings))
}

/// Writes the settings, and points the tool registry at what was written.
///
/// The second half is here rather than in each caller because leaving it
/// to the callers is what broke: `atlas_save` wrote a complete, working
/// configuration to the file and to the cache, and `atlas_search` stayed
/// out of the registry. Only `status_of` and `agent_send` ever set that
/// switch, and the Tools screen calls neither — it calls `agent_tools`,
/// which reads the registry directly. So the feature was on in the file,
/// on in the form, and absent from the one list that decides whether the
/// model is ever shown the tool: 28 tools, no `atlas_search`, nothing
/// wrong on screen anywhere.
///
/// Settling it here makes that unreachable. Every path that changes the
/// configuration goes through this function, so no future command can
/// save an atlas and forget to offer it.
///
/// `usable()` rather than `enabled`, as everywhere else: a half-filled
/// form must behave exactly like a switch that is off. The stricter test
/// — whether a `Searcher` can really be built, which also needs the
/// embedding key — stays in `agent_send`, which is the only place that
/// can answer it and the last word before a request goes out.
fn write_settings(app: &AppHandle, settings: &AgentSettings) -> Result<(), String> {
    tools::offer_atlas_search(settings.atlas.usable());

    let path = settings_path(app).ok_or_else(|| "No application data directory".to_string())?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(settings).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| format!("Could not save the settings: {e}"))?;

    // Narrowed to this account where the platform understands it. It does
    // not make a plaintext key safe; it keeps it from being readable by
    // every other account on a shared machine.
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

/* ─── Figy Atlas ─────────────────────────────────────────────────────────── */

/// The atlas settings as the window may see them.
///
/// The two credentials are **not** in here, and never travel to the window.
/// What it gets is whether one exists, which is all a form needs to draw
/// "Saved — replace?" instead of an empty box. A key that crosses into the
/// webview is a key in a renderer process, in a devtools inspector, and in
/// whatever the window logs on its way to a crash report.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasView {
    #[serde(flatten)]
    pub settings: AtlasSettings,
    pub has_milvus_token: bool,
    pub has_embedding_key: bool,
    /// Why the keychain could not be read, when it could not. The window
    /// shows this rather than drawing "no key saved" over a machine whose
    /// keychain is locked — those are different situations with different
    /// fixes.
    pub keychain_error: Option<String>,
}

#[tauri::command(async)]
pub async fn atlas_settings(
    app: AppHandle,
    state: State<'_, AgentState>,
) -> Result<AtlasView, String> {
    let settings = current(&app, &state)?.unwrap_or_default();
    let (milvus, embedding, error) = stored_keys_cached(&state);

    Ok(AtlasView {
        settings: settings.atlas,
        has_milvus_token: milvus,
        has_embedding_key: embedding,
        keychain_error: error,
    })
}

/// Whether each credential is there, and why we could not tell if we could not.
/// The same answer, from memory after the first time.
///
/// Every caller that only wants to *know* should use this one. The
/// uncached [`stored_keys`] stays for the one place that has just
/// written a credential and so has to go and look.
fn stored_keys_cached(state: &AgentState) -> (bool, bool, Option<String>) {
    let mut cache = match state.keys.lock() {
        Ok(cache) => cache,
        // A poisoned lock is not a reason to refuse an answer about
        // whether a key exists. Ask the keychain and move on.
        Err(_) => return stored_keys(),
    };
    cache.get_or_insert_with(stored_keys).clone()
}

/// Forgets the cached answer, because something has just changed it.
fn forget_stored_keys(state: &AgentState) {
    if let Ok(mut cache) = state.keys.lock() {
        *cache = None;
    }
}

/// Whether, and never what.
///
/// `exists` rather than `read`, which is the difference between a question the
/// keychain answers from an item's attributes and one it answers by decrypting
/// the item — and on macOS the second of those is a password panel in front of
/// somebody who only opened a settings tab. See `secrets/mod.rs`.
fn stored_keys() -> (bool, bool, Option<String>) {
    let milvus = secrets::exists(Credential::MilvusToken, ATLAS_ACCOUNT);
    let embedding = secrets::exists(Credential::EmbeddingKey, ATLAS_ACCOUNT);
    let error = milvus
        .as_ref()
        .err()
        .or(embedding.as_ref().err())
        .cloned();

    (
        milvus.unwrap_or_default(),
        embedding.unwrap_or_default(),
        error,
    )
}

/// Saves the settings, and the credentials separately.
///
/// `milvus_token` and `embedding_key` are three-state, which is the whole
/// reason this is not one object: absent means *leave what is stored alone*,
/// an empty string means *delete it*, and a value means *replace it*. A form
/// that sent the key back on every save would need the window to hold it,
/// which is exactly what this arrangement avoids.
#[tauri::command(async)]
pub async fn atlas_save(
    app: AppHandle,
    state: State<'_, AgentState>,
    settings: AtlasSettings,
    milvus_token: Option<String>,
    embedding_key: Option<String>,
) -> Result<AtlasView, String> {
    for (credential, value) in [
        (Credential::MilvusToken, milvus_token),
        (Credential::EmbeddingKey, embedding_key),
    ] {
        let Some(value) = value else { continue };
        if value.trim().is_empty() {
            secrets::forget(credential, ATLAS_ACCOUNT)?;
        } else {
            secrets::store(credential, ATLAS_ACCOUNT, value.trim())?;
        }
    }

    let mut all = current(&app, &state)?.unwrap_or_default();
    all.atlas = settings;
    write_settings(&app, &all)?;
    *state.settings.lock().map_err(|e| e.to_string())? = Some(all.clone());

    // It may have just stored or forgotten one, so the cached answer is
    // the stale one. Re-asking costs nothing now: `secrets` knows what it
    // just wrote, so the re-read below is answered without touching the OS
    // — which is what keeps Save from raising a password panel.
    forget_stored_keys(&state);
    let (milvus, embedding, error) = stored_keys_cached(&state);
    Ok(AtlasView {
        settings: all.atlas,
        has_milvus_token: milvus,
        has_embedding_key: embedding,
        keychain_error: error,
    })
}

/// Asks Milvus whether it is there and whether the token works.
#[tauri::command(async)]
pub async fn atlas_test_milvus(
    app: AppHandle,
    state: State<'_, AgentState>,
) -> Result<probe::Check, String> {
    let settings = current(&app, &state)?.unwrap_or_default().atlas;
    let token = secrets::read(Credential::MilvusToken, ATLAS_ACCOUNT).unwrap_or_default();
    Ok(probe::milvus(&settings, token.as_deref()).await)
}

/// Lets go of the command this surface is running, leaving it running.
///
/// The person watching a long build decides it is going to be a while
/// and wants the agent back. Both alternatives without this are bad:
/// wait for it, or kill it and lose what it has already done.
///
/// Returns the id it will be found under, which is minted now rather
/// than by the wait loop that performs the handoff — the keypress is
/// owed an answer immediately, and the loop notices on its next tick
/// fifteen milliseconds later.
///
/// The tool call does not fail. It returns the same shape
/// `bash(background: true)` returns, which the model already knows, so
/// the turn carries on with the id in hand.
#[tauri::command]
pub fn agent_background_running(
    window: tauri::Window,
    state: State<AgentState>,
    lane: Lane,
) -> Result<String, String> {
    let shell = {
        let shells = state.shells.lock().map_err(|e| e.to_string())?;
        shells.get(window.label()).map(Arc::clone)
    }
    .ok_or_else(|| "Nothing has run in this window yet".to_string())?;

    shell.detach(&lane.wire())
}

/// Whether the model is being offered `atlas_search`, and if not, why not.
///
/// The question this answers was asked out loud: *the harness is not
/// calling any atlas tool, why?* Nothing could answer it. Four conditions
/// gate that tool and all four are silent — the tool is simply absent, the
/// model greps instead and answers perfectly well, and a feature somebody
/// has just paid to index their repository with looks like it is working
/// and is not being used.
///
/// The router is named here too, because it is the fifth way and the one
/// that is not a misconfiguration: a tool picker that narrows the set per
/// turn can leave the atlas out of a turn that wanted it, and somebody
/// watching the transcript sees the same nothing.
#[tauri::command(async)]
pub async fn atlas_offered(
    app: AppHandle,
    state: State<'_, AgentState>,
) -> Result<String, String> {
    let all = current(&app, &state)?.unwrap_or_default();
    // Whether, not what — and from memory. The Atlas panel asks this every
    // two seconds while it is open, which is the poll that used to raise a
    // keychain dialog every two seconds.
    let (_, has_key, _) = stored_keys_cached(&state);

    if let Some(why) = all.atlas.why_not_offered(has_key) {
        return Ok(format!("`atlas_search` is not offered: {why}"));
    }
    Ok(format!(
        "`atlas_search` is offered.{}",
        if all.router {
            " The tool picker is on, so a turn it does not pick it for will not use \
             it — switch the picker off under Behaviour to rule that out."
        } else {
            ""
        }
    ))
}

/// Creates the Milvus collection now, rather than waiting for a run.
///
/// **Nothing has to call this.** The first embedding run creates the
/// collection itself, which is what the Test button's own sentence says it
/// will do. This exists because "will be created on the first index" asks
/// somebody to spend money to find out whether their configuration works,
/// and the two failures it hides — a token that can read but not write, a
/// server that refuses the schema — both arrive mid-run, after half a
/// repository has been embedded and paid for.
///
/// It needs the vector width, and the width is not a thing to guess: it
/// decides the schema, and a collection built at the wrong width has to be
/// dropped and rebuilt. So this refuses, in a sentence, until *Test and
/// read dimensions* has asked the provider — rather than quietly making an
/// embedding call of its own that nobody pressed a button for.
#[tauri::command(async)]
pub async fn atlas_create_collection(
    app: AppHandle,
    state: State<'_, AgentState>,
) -> Result<String, String> {
    let settings = current(&app, &state)?.unwrap_or_default().atlas;
    let Some(dimensions) = settings.embed_dimensions else {
        return Err(
            "The vector width is not known yet, and it decides the collection's schema. \
             Press “Test and read dimensions” first."
                .to_string(),
        );
    };

    let token = secrets::read(Credential::MilvusToken, ATLAS_ACCOUNT).unwrap_or_default();
    let store = crate::agent::atlas::store::Store::connect(&settings, token.as_deref()).await?;

    // `ensure` says which database it was in and what else is on the
    // server, so this button and an embedding run fail the same way. They
    // meet the same wall and it is not worth two explanations of it.
    let made = store.ensure(dimensions).await?;

    Ok(match made {
        crate::agent::atlas::store::Made::Created => format!(
            "Created `{}` with {dimensions}-wide vectors, and loaded it. Indexing will \
             write into it rather than make it.",
            store.collection()
        ),
        crate::agent::atlas::store::Made::AlreadyThere => format!(
            "`{}` was already there. Loaded, and left exactly as it was — this never \
             drops or rebuilds a collection.",
            store.collection()
        ),
    })
}

/// Embeds one word, and keeps the dimension count it comes back with.
///
/// The saving is the point. `embed_dimensions` decides the width of the
/// Milvus vector field, and a width that is wrong is a collection that has to
/// be dropped and rebuilt. Taking it from the provider's own answer is the
/// only way to be sure of it, and the only way that does not go stale when a
/// model changes.
#[tauri::command(async)]
pub async fn atlas_test_embedder(
    app: AppHandle,
    state: State<'_, AgentState>,
) -> Result<probe::Check, String> {
    let mut all = current(&app, &state)?.unwrap_or_default();
    let key = secrets::read(Credential::EmbeddingKey, ATLAS_ACCOUNT).unwrap_or_default();
    let check = probe::embedder(&all.atlas, key.as_deref()).await;

    if let Some(dimensions) = check.dimensions {
        if all.atlas.embed_dimensions != Some(dimensions) {
            all.atlas.embed_dimensions = Some(dimensions);
            write_settings(&app, &all)?;
            *state.settings.lock().map_err(|e| e.to_string())? = Some(all);
        }
    }

    Ok(check)
}

/// What indexing this project would cost, for the confirmation dialog.
#[tauri::command(async)]
pub async fn atlas_estimate(
    app: AppHandle,
    state: State<'_, AgentState>,
    window: Window,
    workspace: State<'_, Workspace>,
    lane: Lane,
) -> Result<Option<Estimate>, String> {
    let settings = current(&app, &state)?.unwrap_or_default().atlas;
    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Ok(None);
    };
    Ok(atlas(&app, &state, &root).map(|indexer| indexer.estimate(&settings)))
}

/// What this project has actually cost, and how much of it is in Milvus.
///
/// The counterpart to `atlas_estimate`, and the pair is the point: one is a
/// guess made from byte counts before anything happened, the other is what
/// the provider said it billed. Shown side by side, a guess that is badly
/// wrong is visible instead of being believed for ever.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AtlasSpend {
    #[serde(flatten)]
    pub totals: crate::agent::ledger::EmbeddingTotals,
    /// "4,101 of 6,272 chunks embedded", for somebody reading a pane.
    pub progress: String,
    /// Bytes per token this project really bills at, once a run has
    /// measured it. `None` until one has.
    pub bytes_per_token: Option<f64>,
}

#[tauri::command(async)]
pub async fn atlas_spend(
    app: AppHandle,
    state: State<'_, AgentState>,
    window: Window,
    workspace: State<'_, Workspace>,
    lane: Lane,
) -> Result<Option<AtlasSpend>, String> {
    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Ok(None);
    };
    let Some(indexer) = atlas(&app, &state, &root) else {
        return Ok(None);
    };

    let id = indexer.workspace().to_string();
    Ok(Some(AtlasSpend {
        totals: ledger(&app, &state)
            .map(|ledger| ledger.embedding_totals(&id))
            .transpose()?
            .unwrap_or_default(),
        progress: indexer.embedding_line(),
        bytes_per_token: indexer
            .atlas()
            .db()
            .state(&id, atlas_run::BYTES_PER_TOKEN_KEY)?
            .and_then(|stored| stored.parse().ok()),
    }))
}

/// Sends this project's chunks to the embedding provider and into Milvus.
///
/// **The one command in this file that spends money**, so it reads the switch
/// itself rather than trusting whoever called it, and it refuses rather than
/// half-doing anything if the form is incomplete.
///
/// It runs to completion before answering. That is deliberate: the window
/// put a confirmation in front of somebody with a price on it, and a command
/// that returned instantly would leave them with no way to tell a run that
/// finished from one that never started. `atlas_cancel_embedding` is how it
/// is stopped, and the manifest means stopping costs only what was in flight.
#[tauri::command(async)]
pub async fn atlas_embed(
    app: AppHandle,
    state: State<'_, AgentState>,
    window: Window,
    workspace: State<'_, Workspace>,
    lane: Lane,
) -> Result<String, String> {
    let settings = current(&app, &state)?.unwrap_or_default().atlas;
    if !settings.enabled {
        return Err(
            "Atlas is switched off. Nothing is sent anywhere until it is on.".to_string()
        );
    }

    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Err("no folder is open".to_string());
    };
    let Some(indexer) = atlas(&app, &state, &root) else {
        return Err("the index could not be opened".to_string());
    };

    let run = atlas_run::Run {
        settings,
        milvus_token: secrets::read(Credential::MilvusToken, ATLAS_ACCOUNT)
            .unwrap_or_default(),
        embedding_key: secrets::read(Credential::EmbeddingKey, ATLAS_ACCOUNT)
            .unwrap_or_default()
            .unwrap_or_default(),
    };

    let ledger = ledger(&app, &state);
    let done = indexer
        .embed(&run, ledger.as_deref(), &|_| {})
        .await?;

    Ok(sentence(&done))
}

/// What a finished run comes to, in words.
fn sentence(done: &atlas_run::Done) -> String {
    if done.chunks == 0 {
        return "Nothing to embed — everything is already in Milvus.".to_string();
    }
    let rebuilt = if done.rebuilt {
        " The model or the vector width had changed, so everything was rebuilt."
    } else {
        ""
    };
    let money = if done.cost_usd >= 0.01 {
        format!("${:.2}", done.cost_usd)
    } else {
        format!("${:.4}", done.cost_usd)
    };
    format!(
        "Embedded {} chunks across {} files — {} tokens, {money}.{rebuilt}",
        done.chunks, done.files, done.tokens
    )
}

/// Stops a run in flight. What is written stays written.
#[tauri::command(async)]
pub async fn atlas_cancel_embedding(
    app: AppHandle,
    state: State<'_, AgentState>,
    window: Window,
    workspace: State<'_, Workspace>,
    lane: Lane,
) -> Result<(), String> {
    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Ok(());
    };
    if let Some(indexer) = atlas(&app, &state, &root) {
        indexer.stop_embedding();
    }
    Ok(())
}

/// Starts a scan, or picks up where the files have moved since the last one.
///
/// This is both the **Index** and the **Re-index** button, because on a
/// Merkle index they are the same operation: the walk compares hashes and
/// touches only what changed. A full rebuild is Forget followed by this,
/// which is two deliberate clicks rather than one button that quietly costs
/// a hundred times more than the other.
///
/// `start` is guarded, so a second click while one is running does nothing
/// at all — not a second thread, and not an error on screen either.
#[tauri::command(async)]
pub async fn atlas_index(
    app: AppHandle,
    state: State<'_, AgentState>,
    window: Window,
    workspace: State<'_, Workspace>,
    lane: Lane,
) -> Result<String, String> {
    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Ok(String::new());
    };
    match atlas(&app, &state, &root) {
        Some(indexer) => {
            indexer.start();
            Ok(indexer.status())
        }
        None => Err("the index could not be opened".into()),
    }
}

/// Where the scan has got to, for a window that is watching one.
#[tauri::command(async)]
pub async fn atlas_status(
    app: AppHandle,
    state: State<'_, AgentState>,
    window: Window,
    workspace: State<'_, Workspace>,
    lane: Lane,
) -> Result<String, String> {
    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Ok(String::new());
    };
    Ok(atlas(&app, &state, &root)
        .map(|indexer| indexer.status())
        .unwrap_or_default())
}

/// Drops everything the atlas holds about this project, in both places.
///
/// Milvus first, then SQLite, because `manifest` is the only record of which
/// remote rows belong to this project — see `Indexer::forget_everywhere`,
/// which also explains why an unreachable Milvus does not stop the local
/// half. Returns the sentence, because "we left your vectors behind" is
/// something the person has to be told rather than something to log.
#[tauri::command(async)]
pub async fn atlas_forget(
    app: AppHandle,
    state: State<'_, AgentState>,
    window: Window,
    workspace: State<'_, Workspace>,
    lane: Lane,
) -> Result<String, String> {
    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Ok(String::new());
    };
    let Some(indexer) = atlas(&app, &state, &root) else {
        return Ok(String::new());
    };

    let settings = current(&app, &state)?.unwrap_or_default().atlas;
    // Only reach for Milvus when there is a configured Milvus to reach for.
    // An atlas that was never switched on has nothing out there, and trying
    // would mean a connection timeout in front of somebody pressing Forget.
    if !settings.usable() {
        indexer.forget()?;
        return Ok("Forgotten.".to_string());
    }

    let run = atlas_run::Run {
        settings,
        milvus_token: secrets::read(Credential::MilvusToken, ATLAS_ACCOUNT).unwrap_or_default(),
        embedding_key: String::new(),
    };
    indexer.forget_everywhere(&run).await
}

/* ─── A turn ─────────────────────────────────────────────────────────────── */

/// What a question waiting on an answer is filed under.
fn pending_key(session_key: &str, id: &str) -> String {
    format!("{session_key}|{id}")
}

/// Asks the window, and waits for the person.
///
/// The question went out as a `NeedsApproval` event before this is called;
/// all this does is park a channel under the call's id for `agent_approve`
/// to fire. A dropped sender — the window closing, the turn cancelled —
/// reads as a no, which is the right way round.
struct WindowApprover<'a> {
    state: &'a AgentState,
    /// Which conversation is asking, so the answer and the interrupt
    /// both reach this card and no other. See `AgentState::pending`.
    session_key: String,
    /// Which project's grants apply. See `AgentState::remembered`.
    root: PathBuf,
    /// The standing rules, read once when the turn starts.
    ///
    /// Read once rather than per call: a turn can make forty of them and a
    /// query each would be forty round trips to answer a question whose
    /// answer cannot change in between — nothing in a running turn can edit
    /// the list. A rule written while a turn is in flight therefore applies
    /// to the next one, which is the same promise `/permissions` already
    /// makes about the session's grants.
    project_rules: Vec<permissions::Rule>,
    global_rules: Vec<permissions::Rule>,
}

impl WindowApprover<'_> {
    /// The path as somebody would write a rule about it.
    ///
    /// The model passes `/Users/me/app/src/a.ts` and nobody writes rules
    /// that way — they write `src/**`. Both forms are offered to the
    /// matcher, so either spelling works and neither has to be guessed at.
    fn project_relative(&self, subject: &str) -> Option<String> {
        Path::new(subject)
            .strip_prefix(&self.root)
            .ok()
            .map(|rest| rest.to_string_lossy().to_string())
            .filter(|rest| !rest.is_empty())
    }
}

impl Approver for WindowApprover<'_> {
    async fn approve(&self, call: &ToolCall, _arguments: &Value) -> bool {
        let (tx, rx) = oneshot::channel();
        match self.state.pending.lock() {
            Ok(mut pending) => {
                pending.insert(pending_key(&self.session_key, &call.id), tx);
            }
            Err(_) => return false,
        }
        rx.await.unwrap_or(false)
    }

    fn remembered(&self, key: &str) -> bool {
        granted(self.state, &self.root, key)
    }

    fn ruling(&self, tool: &str, subject: &str) -> permissions::Verdict {
        let relative = self.project_relative(subject).unwrap_or_default();
        permissions::consult(
            tool,
            &[subject, &relative],
            &self.project_rules,
            &self.global_rules,
        )
    }
}

/// Whether this project has a grant covering `key`.
///
/// Free of `AgentState`'s internals on purpose: the test for "a grant in
/// one project does not reach another" wants to ask this question and
/// nothing else.
fn granted(state: &AgentState, root: &Path, key: &str) -> bool {
    state
        .remembered
        .lock()
        .map(|all| all.get(root).is_some_and(|list| list.iter().any(|k| k == key)))
        .unwrap_or(false)
}

/// Answers a permission question. `remember` adds the command to the
/// session's allow list — per command, never per class.
///
/// `mode` is how "Yes, allow all edits this session" keeps its promise.
/// It used to set the window's own mode and reach the agent on the
/// *next* message, so the rest of the turn it was granted in carried on
/// asking — which reads as the button not having worked.
#[tauri::command]
pub fn agent_approve(
    window: Window,
    state: State<AgentState>,
    workspace: State<Workspace>,
    id: String,
    allow: bool,
    remember: Option<String>,
    mode: Option<Mode>,
    lane: Option<Lane>,
) -> Result<(), String> {
    if let Some(mode) = mode {
        set_mode(&state, &lane.unwrap_or_default().key(window.label()), mode);
    }
    if allow {
        if let Some(granted) = remember.filter(|k| !k.is_empty()) {
            /*
              Under the project it was granted in.

              Without a folder open there is nothing to key it to, and
              the grant is dropped rather than stored somewhere it
              would apply to everything. That is a path the window
              cannot reach — a turn needs a root to start — but a
              grant with nowhere to belong must not become a grant
              that belongs everywhere.
            */
            if let Some(root) = workspace.root(&lane.unwrap_or_default().key(window.label())) {
                if let Ok(mut all) = state.remembered.lock() {
                    let list = all.entry(root).or_default();
                    if !list.contains(&granted) {
                        list.push(granted);
                    }
                }
            }
        }
    }
    let sender = state
        .pending
        .lock()
        .map_err(|e| e.to_string())?
        .remove(&pending_key(&lane.unwrap_or_default().key(window.label()), &id));
    match sender {
        Some(sender) => {
            let _ = sender.send(allow);
            Ok(())
        }
        // The turn was cancelled while the card was on screen. Not an error
        // worth showing: the answer simply has nowhere to go.
        None => Ok(()),
    }
}

/* ─── Standing rules ─────────────────────────────────────────────────────── */

/// Which list a command is about.
///
/// A scope rather than a boolean because there are two screens and they
/// differ in exactly one way: `/permissions` works on the folder it has
/// open, Settings works on `global`. Everything else about them is the same
/// and so is everything below here.
fn scope_of(
    window: &Window,
    workspace: &Workspace,
    lane: Option<Lane>,
    global: bool,
) -> Result<String, String> {
    if global {
        return Ok(permissions::GLOBAL.to_string());
    }
    workspace
        .root(&lane.unwrap_or_default().key(window.label()))
        .map(|root| root.to_string_lossy().to_string())
        .ok_or_else(|| {
            "No folder is open, and a project rule has to belong to one. Open a \
             folder, or write it under Settings where it applies everywhere."
                .to_string()
        })
}

/// The rules in one scope, oldest first.
#[tauri::command]
pub fn agent_permissions(
    app: AppHandle,
    window: Window,
    state: State<AgentState>,
    workspace: State<Workspace>,
    lane: Option<Lane>,
    global: bool,
) -> Result<Vec<permissions::Rule>, String> {
    // An empty list rather than an error when no folder is open: the dialog
    // draws the empty state, which already says grants belong to a project.
    let Ok(scope) = scope_of(&window, &workspace, lane, global) else {
        return Ok(Vec::new());
    };
    rules(&app, &state)
        .ok_or_else(|| "The permission rules could not be opened.".to_string())?
        .list(&scope)
}

/// Writes a rule, or changes the one already written for that pattern.
#[tauri::command]
pub fn agent_permission_add(
    app: AppHandle,
    window: Window,
    state: State<AgentState>,
    workspace: State<Workspace>,
    lane: Option<Lane>,
    global: bool,
    rule: permissions::Rule,
) -> Result<Vec<permissions::Rule>, String> {
    let scope = scope_of(&window, &workspace, lane, global)?;
    let store = rules(&app, &state)
        .ok_or_else(|| "The permission rules could not be opened.".to_string())?;
    store.add(&scope, &rule)?;
    // The new list, rather than nothing: the dialog redraws from what was
    // stored instead of from what it hoped would be, so a rule the store
    // normalised looks the way it will behave.
    store.list(&scope)
}

#[tauri::command]
pub fn agent_permission_remove(
    app: AppHandle,
    window: Window,
    state: State<AgentState>,
    workspace: State<Workspace>,
    lane: Option<Lane>,
    global: bool,
    id: i64,
) -> Result<Vec<permissions::Rule>, String> {
    let scope = scope_of(&window, &workspace, lane, global)?;
    let store = rules(&app, &state)
        .ok_or_else(|| "The permission rules could not be opened.".to_string())?;
    store.remove(id)?;
    store.list(&scope)
}

/// What this project has been granted, in the order it was granted.
///
/// Order matters a little: the list is read to answer "what did I agree
/// to", and the most recently agreed is the one somebody is usually
/// looking for. It is not sorted, because alphabetical would scatter
/// the two grants made in the same minute.
#[tauri::command]
pub fn agent_grants(
    window: Window,
    state: State<AgentState>,
    workspace: State<Workspace>,
    lane: Option<Lane>,
) -> Vec<String> {
    let lane = lane.unwrap_or_default();
    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Vec::new();
    };
    state
        .remembered
        .lock()
        .map(|all| all.get(&root).cloned().unwrap_or_default())
        .unwrap_or_default()
}

/// Takes a grant back.
///
/// For the rest of the session the call it covered is asked about
/// again, which is the whole of what revoking means here — nothing was
/// written to disk, so there is nothing to undo beyond this.
#[tauri::command]
pub fn agent_revoke(
    window: Window,
    state: State<AgentState>,
    workspace: State<Workspace>,
    grant: String,
    lane: Option<Lane>,
) -> Result<(), String> {
    let lane = lane.unwrap_or_default();
    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Ok(());
    };
    if let Ok(mut all) = state.remembered.lock() {
        if let Some(list) = all.get_mut(&root) {
            list.retain(|k| k != &grant);
        }
    }
    Ok(())
}

/// The window's answer to an `agent://lsp-request`.
///
/// `result` on success, `error` when the editor could not ask — no server
/// for that language, the switch off, the server still starting. Both are
/// ordinary; the tool turns either into a sentence the model can act on.
#[tauri::command]
pub fn agent_lsp_reply(
    window: Window,
    state: State<AgentState>,
    id: String,
    result: Option<Value>,
    error: Option<String>,
) -> Result<(), String> {
    let bridge = state
        .bridges
        .lock()
        .map_err(|e| e.to_string())?
        .get(window.label())
        .cloned();
    if let Some(bridge) = bridge {
        bridge.reply(
            &id,
            match error {
                Some(error) => Err(error),
                None => Ok(result.unwrap_or(Value::Null)),
            },
        );
    }
    Ok(())
}

/// Forgets this window's conversation.
///
/// The session, not the folder: a new conversation in the same project is
/// the commonest thing to want after a task is finished, and carrying the
/// last one's forty turns into it is paying for them again on every turn of
/// the next.
#[tauri::command]
pub fn agent_clear(
    window: Window,
    state: State<AgentState>,
    lane: Lane,
) -> Result<(), String> {
    state
        .sessions
        .lock()
        .map_err(|e| e.to_string())?
        .remove(&lane.key(window.label()));
    Ok(())
}

/// Stops the turn this window is running.
#[tauri::command]
pub fn agent_cancel(
    window: Window,
    state: State<AgentState>,
    lane: Lane,
) -> Result<(), String> {
    if let Some(sender) = state
        .running
        .lock()
        .map_err(|e| e.to_string())?
        .remove(&lane.key(window.label()))
    {
        let _ = sender.send(());
    }
    /*
      Any question still on screen in *this* conversation is answered no,
      so nothing is left waiting on a person who has already pressed
      Escape.

      This conversation's and no other's. It used to drain the map, which
      was harmless while there was one window conversation and one panel
      conversation that were rarely both mid-question — and is not now
      that the window runs a project per lane: interrupting one would
      have answered "no" to a card another project was showing, with
      nothing on screen to say why.
    */
    let mine = format!("{}|", lane.key(window.label()));
    if let Ok(mut pending) = state.pending.lock() {
        for (_, sender) in pending.extract_if(|key, _| key.starts_with(&mine)) {
            let _ = sender.send(false);
        }
    }
    /*
      And `ask_user` is released rather than left parked.

      Its card is gone from the screen the moment the turn is cancelled;
      a tool thread still blocked on it would be a turn that never ends
      and a window that can never be asked anything again.
    */
    let desk = state
        .desks
        .lock()
        .map_err(|e| e.to_string())?
        .get(&lane.key(window.label()))
        .cloned();
    if let Some(desk) = desk {
        desk.abandon();
    }
    Ok(())
}

/// The window's answer to an `ask_user` card.
///
/// One string, which is the option as the person picked it — or whatever
/// the window sends when they decline all of them. The tool puts it in
/// the conversation verbatim, so this is the model's own reading of what
/// was said.
#[tauri::command]
pub fn agent_answer(
    window: Window,
    state: State<AgentState>,
    id: String,
    answer: String,
    // An approved plan lifts plan mode, in the turn that proposed it.
    mode: Option<Mode>,
    lane: Option<Lane>,
) -> Result<(), String> {
    if let Some(mode) = mode {
        set_mode(&state, &lane.unwrap_or_default().key(window.label()), mode);
    }
    let desk = state
        .desks
        .lock()
        .map_err(|e| e.to_string())?
        .get(&lane.unwrap_or_default().key(window.label()))
        .cloned();
    if let Some(desk) = desk {
        desk.answer(&id, answer);
    }
    Ok(())
}

/// Changes the mode of a turn that is already running.
///
/// Silent when there is no turn: the commonest cause is an answer
/// arriving just after Escape, and there is nothing left to change.
fn set_mode(state: &AgentState, session_key: &str, mode: Mode) {
    if let Ok(modes) = state.modes.lock() {
        if let Some(cell) = modes.get(session_key) {
            cell.set(mode);
        }
    }
}

/// What one message carries, apart from the four things Tauri injects.
///
/// Grouped because the four of them are one thing — a turn, as the
/// surface asking for it describes it — and because `app`, `window` and
/// two states already use most of the arguments a function should have.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendRequest {
    pub prompt: String,
    /// Pictures attached to this message, if any.
    #[serde(default)]
    pub images: Vec<Image>,
    pub mode: Mode,
    /// The preamble, which the surface owns: a different one is a
    /// different cache prefix, so the window's and the panel's must not
    /// be shared.
    pub system: String,
    /// Which conversation this is: the surface it is drawn on, and which
    /// of the window's open projects. See `agent/lane.rs`.
    pub lane: Lane,
}

/// One user message, carried to the end of whatever it sets off.
///
/// Returns when the turn is over. Everything worth watching has already
/// gone out as events by then — this returning is the signal that the
/// composer can be re-enabled, not where the answer arrives.
#[tauri::command(async)]
pub async fn agent_send(
    app: AppHandle,
    window: Window,
    state: State<'_, AgentState>,
    workspace: State<'_, Workspace>,
    request: SendRequest,
) -> Result<(), String> {
    let SendRequest {
        prompt,
        images,
        mode,
        system,
        lane,
    } = request;
    let label = window.label().to_string();
    let session_key = lane.key(&label);

    /*
      One turn at a time, per conversation.

      This is a guard against a sequence that silently destroyed work.
      A running turn *owns* its session — it is removed from the map for
      the duration and put back at the end, so that nothing has to hold
      a lock across a four-minute tool call. A second `agent_send` on
      the same key while that is happening finds no session, builds a
      **brand-new one with empty history**, and the two run side by
      side: both narrating into the same transcript, both inserting
      themselves back at the end so the slower one erases the other's
      whole conversation, and the second overwriting the first's cancel
      sender so Escape can no longer reach it.

      None of that reported anything. It was hard to hit while turns
      lasted seconds, and `bash_wait` made turns that legitimately sit
      for five minutes — which is exactly when somebody types the next
      thing.

      Refused here rather than only in the window, because this is the
      side that owns the session and a front end that has to remember a
      rule will eventually forget it. The window queues instead, so this
      is a backstop and not the usual path.
    */
    not_while_running(&state, &session_key)?;

    /*
      Everything that can stop a turn before it starts, reported the same
      way a turn that fails half-way through is.

      These used to return `Err` and nothing else, which the window could
      only surface by inventing its own copy of the question — and did, by
      guessing from two round trips whether a key existed. A window that
      has to guess at the backend's state will eventually guess wrong and
      refuse to send a message the agent would have accepted.
    */
    let setup = (|| -> Result<(PathBuf, AgentSettings, ProviderModel, String), String> {
        let root = workspace
            .root(&session_key)
            .ok_or_else(|| "No folder is open in Figy Harness.".to_string())?;
        let settings = current(&app, &state)?.unwrap_or_default();
        let (chosen, key) = ready_model(&settings)?;
        /*
          Refused here rather than by the provider.

          Sending a picture to a model that cannot see one comes back
          as a 400 with somebody's screenshot and question already
          spent. This is the same answer two seconds earlier and in a
          sentence that says what to do about it.
        */
        if !images.is_empty() && !chosen.vision {
            return Err(format!(
                "{} is not set up to read images. Tick \"reads images\" for it in \
                 /model if it can, or switch to a model that does.",
                chosen.name()
            ));
        }
        Ok((root, settings, chosen, key))
    })();

    let (root, settings, chosen, key) = match setup {
        Ok(ready) => ready,
        Err(error) => {
            let _ = window.emit(
                &agent_event(lane),
                &TurnEvent::Failed {
                    error: error.clone(),
                },
            );
            return Err(error);
        }
    };

    let price = price_of(&chosen);

    // Built twice rather than shared: the sub-agent in `task` talks to
    // the same endpoint with the same key, and a client is a config and
    // a connection pool rather than anything worth passing around.
    let settings_for_provider = endpoint(&chosen, key, &session_key);
    let provider = OpenAiProvider::new(settings_for_provider.clone());

    // The session is taken out of the map for the turn and put back after,
    // so the lock is never held across an await — a turn is minutes long,
    // and holding it would freeze every other command on this state.
    /*
      The project's own instructions, read once, here.

      Once because this is the prefix: `tools → system → messages`, and
      a file the user can touch to invalidate the cache of a session
      thirty turns deep is a worse surprise than the one it fixes. An
      edit to `FIGY.md` applies to the next conversation. The read costs
      nothing when the session already exists, because the closure below
      only runs when one is being made.
    */
    // Read per turn, so a folder granted now is reachable now.
    let extra = workspace.extra(&session_key);
    let extra_names: Vec<String> = extra
        .iter()
        .filter_map(|dir| dir.file_name().map(|n| n.to_string_lossy().to_string()))
        .collect();

    /*
      The index, opened here rather than further down beside the tool
      context, because the card it produces is part of the frozen prefix and
      the prefix is built in the closure below.

      Opening it also starts the first scan, so a session that is about to
      ask its first question has one running behind it.
    */
    let indexer = atlas(&app, &state, &root);

    /*
      Whether `atlas_search` is offered this turn — decided here, once,
      because two separate things need the same answer and they must not
      be able to differ.

      The prefix below has to say the index exists, or the model keeps
      grepping; the `Searcher` further down is what the tool actually
      calls. Deriving them separately is how you get a prompt that
      promises a tool the request does not carry — which is worse than
      either failure alone, because the model then spends turns reaching
      for something that is not there.

      The key is read rather than assumed. `usable()` covers the form;
      it cannot know whether the keychain still has the key in it.

      Read, and not `exists`: the `Searcher` below needs the value, so
      asking the cheap question first would only mean asking twice. It
      costs one keychain access per launch rather than one per turn —
      `secrets` keeps what it is given — which is the difference between
      a password panel the first time the atlas is used and one on every
      message.
    */
    let embedding_key = settings
        .atlas
        .usable()
        .then(|| {
            secrets::read(Credential::EmbeddingKey, ATLAS_ACCOUNT)
                .unwrap_or_default()
                .filter(|key| !key.trim().is_empty())
        })
        .flatten();
    let atlas_search = indexer.is_some() && embedding_key.is_some();


    let mut session = state
        .sessions
        .lock()
        .map_err(|e| e.to_string())?
        .remove(&session_key)
        .unwrap_or_else(|| {
            /*
              The preamble, the project's rules, and the folders.

              All three are frozen together, because all three are the
              prefix. A folder granted mid-conversation reaches the
              *tools* immediately — the workspace is read per turn —
              and reaches the model's own description of where it is
              on the next conversation. The window says so when it
              grants one.
            */
            let system = match rules::folders(&extra_names) {
                Some(said) => format!("{system}\n\n{said}"),
                None => system.clone(),
            };
            // Above the project's rules, because it describes the tools
            // this agent has — which is the surface's half of the
            // prefix — and below the preamble it refines. A project
            // that wants its own search convention still gets the last
            // word, which is what `attach` is for.
            let system = match rules::searching(atlas_search) {
                Some(said) => format!("{system}\n\n{said}"),
                None => system,
            };
            let system = rules::attach(&system, rules::read(&root).as_ref());
            /*
              And the project card, beside the rules and for the same reason:
              it is structural, it is generated from what the repository
              declares, and it does not move.

              What it replaces is two or three turns of `ls`, `ls` again and
              `read package.json` at the start of every conversation — which
              cost more than this does and saw less, because each was a round
              trip and none of them saw the shape whole. Capped at 600 tokens
              in `atlas/map.rs`, by construction rather than by discipline.
            */
            let card = indexer.as_ref().map(|atlas| atlas.card()).unwrap_or_default();
            let system = if card.trim().is_empty() {
                system
            } else {
                format!("{}\n\n---\n\n{card}", system.trim_end())
            };
            Session::new(
                SessionConfig {
                    session_id: format!("{session_key}:{}", now_ms()),
                    surface: lane.surface,
                    model: chosen.model.clone(),
                    price,
                    mode,
                    context_window: chosen.context_window,
                    auto_compact: settings.compact.percent(),
                    budget_usd: settings.budget_usd,
                    max_steps: None,
                },
                system,
            )
            /*
              And the facts that will not stay true, on the other side of the
              breakpoint.

              The branch and the index's freshness both belong here rather
              than in the prefix above: "indexed 4 min ago" is a different
              string every minute, and a branch changes under a conversation
              whenever somebody checks one out. In the first user message
              each costs one message once. In the system prompt either would
              cost the whole prefix on every turn of the session, and nothing
              on screen would ever say so.
            */
            .with_seed(seed(&root, indexer.as_deref()))
        });

    // Per message, not per session. Both of these live in the window:
    // a conversation started in `ask` and switched to `acceptEdits`
    // with shift+tab was still being run under `ask`, and one switched
    // to another model went on being costed at the old model's prices.
    session.set_mode(mode);
    session.use_model(chosen.model.clone(), price, chosen.context_window);
    session.set_auto_compact(settings.compact.percent());

    let (cancel_tx, cancel_rx) = oneshot::channel();
    state
        .running
        .lock()
        .map_err(|e| e.to_string())?
        .insert(session_key.clone(), cancel_tx);
    // Reachable for the length of the turn, so an answer given during it
    // changes what the rest of it may do.
    state
        .modes
        .lock()
        .map_err(|e| e.to_string())?
        .insert(session_key.clone(), session.mode_cell());

    let (events_tx, mut events_rx) = tokio::sync::mpsc::unbounded_channel::<TurnEvent>();
    let emitter = window.clone();
    let channel = agent_event(lane);
    let pump = tokio::spawn(async move {
        while let Some(event) = events_rx.recv().await {
            let _ = emitter.emit(&channel, &event);
        }
    });

    // Cloned as its own type and then widened: `Arc::clone` inside a block
    // annotated `Arc<dyn Shell>` resolves against the trait object and will
    // not take a `&Arc<SystemShell>`.
    let system = {
        let mut shells = state.shells.lock().map_err(|e| e.to_string())?;
        Arc::clone(
            shells
                .entry(label.clone())
                .or_insert_with(|| Arc::new(SystemShell::new())),
        )
    };
    let shell: Arc<dyn Shell> = system;

    /*
      The bridge to this window's language-server client.

      Per window, because the event goes to that window and the answer
      comes back from it; a bridge shared between two would deliver one
      window's definition to the other's turn.
    */
    let bridge = {
        let mut bridges = state.bridges.lock().map_err(|e| e.to_string())?;
        Arc::clone(bridges.entry(label.clone()).or_insert_with(|| {
            let emitter = window.clone();
            Arc::new(Bridge::new(move |ask: &Ask| {
                emitter
                    .emit(AGENT_LSP_EVENT, ask)
                    .map_err(|e| format!("the window could not be reached: {e}"))
            }))
        }))
    };
    let lsp: Arc<dyn Lsp> = bridge;

    /*
      The desk `ask_user` puts its questions on.

      Per *conversation*, not per window like the bridge: the card is
      drawn in the transcript that asked for it, and the editor panel
      is a second transcript in the same window. Keyed by window and
      surface, a panel's question cannot be answered out of the
      FigyCode window's card — which would be answering a question
      nobody there was asked.

      It emits on the turn's own event channel rather than one of its
      own, so each surface has one stream to render rather than two to
      interleave.
    */
    let desk = {
        let mut desks = state.desks.lock().map_err(|e| e.to_string())?;
        Arc::clone(desks.entry(session_key.clone()).or_insert_with(|| {
            let emitter = window.clone();
            let asking = agent_event(lane);
            Arc::new(Desk::new(move |question: &Question| {
                emitter
                    .emit(
                        &asking,
                        &TurnEvent::AskingUser {
                            id: question.id.clone(),
                            question: question.question.clone(),
                            options: question.options.clone(),
                            steps: question.steps.clone(),
                        },
                    )
                    .map_err(|e| format!("the window could not be reached: {e}"))
            }))
        }))
    };
    let asker: Arc<dyn Asker> = desk;

    /*
      The web tools exist only when there is a key for them.

      Not a stub that fails on use: `ToolContext` without a `web` is how
      `search_web` knows to say "no Exa key is set" rather than attempting
      a request with an empty header and reporting a 401.
    */
    let web: Option<Arc<dyn Web>> = settings
        .exa_key
        .clone()
        .filter(|k| !k.trim().is_empty())
        .map(|key| Arc::new(Exa::new(key, tokio::runtime::Handle::current())) as Arc<dyn Web>);
    /*
      The paid half of the atlas, and the switch that offers it.

      Both of these are the same decision made twice, on purpose. The
      `Searcher` is what `atlas_search` calls; the switch is what puts
      `atlas_search` in the tool list at all. A missing `Searcher` alone
      would mean the model sees a tool it is always refused, which is worse
      than not seeing it — it will keep trying, and pay for the schema every
      turn.

      `usable()` and not `enabled`, because a half-filled form with the
      switch on has to behave exactly like a switch that is off. See
      `atlas/settings.rs`: that distinction is made in one place and this is
      one of the places that reads it.
    */
    let searcher: Option<Arc<dyn crate::agent::atlas::search::Searcher>> = atlas_search
        .then_some(indexer.as_ref())
        .flatten()
        .zip(embedding_key)
        .map(|(indexer, key)| {
            Arc::new(crate::agent::atlas::search::Remote::new(
                settings.atlas.clone(),
                secrets::read(Credential::MilvusToken, ATLAS_ACCOUNT).unwrap_or_default(),
                key,
                indexer.workspace().to_string(),
                tokio::runtime::Handle::current(),
            )) as Arc<dyn crate::agent::atlas::search::Searcher>
        });
    /*
      Once a turn, and it settles the tool list for the request about to go
      out. The list is the first thing in the request and caching is a
      prefix match, so this must not move within a conversation — and it
      does not: it follows a setting somebody changes in a dialog, which
      ends the turn they changed it on.
    */
    tools::offer_atlas_search(searcher.is_some());

    /*
      The tool picker, which is the model's own unless one is set up.

      Off is the default and the right default: the whole tool set is
      about 3.8K tokens read from cache at a tenth of a cent, and tools
      are the first bytes of the request, so a router that changes the
      set rewrites everything after it. `agent/picker.rs` has the full
      argument and the three rules that make it safe to switch on
      anyway — the most important being that a router which fails
      offers everything, so a third-party outage costs a few hundred
      milliseconds rather than a turn.
    */
    let router: Option<Jev> = settings
        .router
        .then(|| settings.router_key.clone())
        .flatten()
        .filter(|key| !key.trim().is_empty())
        .map(|key| {
            Jev::new(key, lane.surface)
                .with_model(settings.router_model.clone())
                .with_price(settings.router_price)
        });

    let ledger = ledger(&app, &state);
    // Kept, because `root` itself goes into the tool context below and the
    // snapshot after the turn needs to say where all this happened.
    let where_it_happened = root.to_string_lossy().to_string();


    /*
      The sub-agent `task` hands questions to.

      Same provider, same ledger rows, same budget ceiling — a different
      conversation. What makes it worth having is that its context is
      thrown away: the twenty files it read to answer one question never
      enter this session's prefix, so they are never paid for again.

      It gets the language server and the project, and neither the shell
      nor the person. `agent/delegate.rs` has the argument.
    */
    let delegate: Arc<dyn Delegate> = Arc::new(
        SubAgent::new(
            tokio::runtime::Handle::current(),
            Arc::new(OpenAiProvider::new(settings_for_provider)),
            session.id().to_string(),
            lane.surface,
            chosen.model.clone(),
            price,
            root.clone(),
        )
        .with_limits(chosen.context_window, settings.budget_usd)
        .with_ledger(ledger.clone())
        .with_lsp(Arc::clone(&lsp)),
    );
    let everything = OfferEverything(lane.surface);
    let picker: &dyn Picker = match &router {
        Some(jev) => jev,
        None => &everything,
    };
    /*
      A panic in a turn must not read as nothing happening.

      This is the second half of a bug worth remembering: the tool
      picker called `block_on` inside the turn's own async task, which
      panics on a runtime worker. The task died before emitting a
      single event, the command never returned, and the window sat
      with a disabled composer waiting for an answer that was never
      coming. From the outside, sending "hi" did nothing at all.

      The cause is fixed. The net stays, because the next panic will
      be somewhere else: it becomes a failed turn with the message in
      it, the history is sealed so the *next* message still has a
      conversation it can send, and the composer comes back.
    */
    let result = AssertUnwindSafe(session.send(
            &prompt,
            images,
            Turn {
                provider: &provider,
                picker,
                approver: &{
                    let (project_rules, global_rules) = rules_for(&app, &state, &root);
                    WindowApprover {
                        state: &state,
                        session_key: session_key.clone(),
                        root: root.clone(),
                        project_rules,
                        global_rules,
                    }
                },
                ctx: &{
                    let ctx = ToolContext::new(root.clone())
                        .with_extra(extra)
                        .with_surface(&lane.wire())
                        .with_shell(shell)
                        .with_lsp(lsp)
                        .with_asker(asker)
                        .with_delegate(delegate);
                    let ctx = match web {
                        Some(web) => ctx.with_web(web),
                        None => ctx,
                    };
                    let ctx = match atlas(&app, &state, &root) {
                        Some(atlas) => ctx.with_atlas(atlas),
                        None => ctx,
                    };
                    match searcher.clone() {
                        Some(searcher) => ctx.with_search(searcher),
                        None => ctx,
                    }
                },
                ledger: ledger.as_deref(),
            },
            events_tx,
            cancel_rx,
        ))
    .catch_unwind()
    .await
    .unwrap_or_else(|panic| {
        let what = panic
            .downcast_ref::<&str>()
            .map(|s| (*s).to_string())
            .or_else(|| panic.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "something went wrong inside the turn".to_string());
        let dangling = session.seal();
        let error = format!(
            "The turn stopped unexpectedly: {what}{}",
            if dangling > 0 {
                format!(" ({dangling} tool call(s) left unfinished)")
            } else {
                String::new()
            }
        );
        let _ = window.emit(&agent_event(lane), &TurnEvent::Failed { error: error.clone() });
        Err(error)
    });

    // Dropped so the pump sees the channel close and finishes emitting
    // before the command returns; otherwise the last event can arrive after
    // the window has already re-enabled the composer.
    let _ = pump.await;

    state
        .running
        .lock()
        .map_err(|e| e.to_string())?
        .remove(&session_key);
    state
        .modes
        .lock()
        .map_err(|e| e.to_string())?
        .remove(&session_key);

    /*
      What to call this, asked once, when there is something to call it.

      After the turn rather than before it: a name wants the answer as
      well as the question, because "can you look at the panel?" is not
      a name for anything and "Fix the panel's resume list" is. And
      after the turn rather than during it, so the request cannot delay
      the answer somebody is sitting watching.

      Only on a turn that worked. A turn that failed has an error where
      the answer should be, and the conversation is already called the
      first thing that was asked — which is the right name for a
      conversation that never got anywhere.

      `wants_a_name` is true exactly once per conversation, so this is
      one small request in the life of each, and the failure case is to
      keep the name it already has.
    */
    if result.is_ok() && session.wants_a_name() {
        let _ = session.name_it(&provider, ledger.as_deref()).await;
    }

    /*
      Written down after every turn, not at shutdown.

      The case this exists for is the one where there is no shutdown: a
      crash, a force quit, a machine that slept and did not come back. A
      failed write is not allowed to fail the turn — the answer is on
      screen and the conversation is in memory, and telling somebody
      their finished turn errored because a database was busy would be
      a lie about what happened.
    */
    if let Some(store) = store(&app, &state) {
        let _ = store.save(&session.snapshot(where_it_happened));
    }

    state
        .sessions
        .lock()
        .map_err(|e| e.to_string())?
        .insert(session_key, session);

    result
}

/* ─── Background jobs ────────────────────────────────────────────────────── */

/// One background command, as the window draws it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundJob {
    pub id: String,
    pub command: String,
    /// Which conversation started it, so only that one reports it.
    pub owner: String,
    pub finished: bool,
    pub status: Option<i32>,
    pub ms: u64,
    pub lines: usize,
}

/// What this window has running in the background, and what has just
/// finished.
///
/// **Per window, not per surface.** The shell is one per window — the
/// FigyCode window and the editor panel share it — so a build started
/// from one is visible in the other. That is right: it is one machine
/// and one set of processes, and a job that vanished because you
/// looked at it from the wrong panel would be a worse lie than a
/// shared list.
///
/// The window polls this, which is the opposite of the rule
/// `bash_wait` exists to enforce — and the difference is the whole
/// point. A model polling spends a request that re-sends the entire
/// conversation; a window polling spends a mutex and a `Vec` clone.
/// The expensive loop is the one with a language model in it.
///
/// Finished jobs are included, because "it disappeared from the list"
/// is not an outcome. The window keeps what it last saw, notices what
/// has turned finished, and says so.
#[tauri::command]
pub fn agent_background(window: Window, state: State<AgentState>) -> Vec<BackgroundJob> {
    let shell = {
        let Ok(shells) = state.shells.lock() else {
            return Vec::new();
        };
        shells.get(window.label()).map(Arc::clone)
    };
    let Some(shell) = shell else {
        // No shell yet means nothing has ever been run from this
        // window, which is a shorter answer than an error.
        return Vec::new();
    };
    shell
        .jobs()
        .into_iter()
        .map(|job| BackgroundJob {
            id: job.id,
            command: job.command,
            owner: job.owner,
            finished: job.finished,
            status: job.status,
            ms: job.ms,
            lines: job.lines,
        })
        .collect()
}

/// What a background job has written, from `from` onwards.
///
/// Separate from [`agent_background`] because it is asked for far less
/// often and costs more: the list is polled once a second for every
/// job, and this is polled only while somebody has one *open*. A
/// hundred-line build log in every poll of the bar would be a hundred
/// lines serialised across IPC every second for a row showing a
/// pulsing dot.
///
/// `from` is a cursor, so an open log fetches each line once rather
/// than re-sending the whole buffer every second. A Docker build
/// writes a few thousand.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BackgroundOutput {
    pub lines: Vec<String>,
    /// How many exist in total, so the caller can advance its cursor.
    pub total: usize,
    pub finished: bool,
    pub status: Option<i32>,
}

#[tauri::command]
pub fn agent_background_output(
    window: Window,
    state: State<AgentState>,
    id: String,
    from: usize,
) -> Result<BackgroundOutput, String> {
    let shell = {
        let shells = state.shells.lock().map_err(|e| e.to_string())?;
        shells.get(window.label()).map(Arc::clone)
    };
    let running = shell
        .ok_or_else(|| "Nothing has been run from this window.".to_string())?
        .poll(&id, from)?;

    Ok(BackgroundOutput {
        lines: running.lines,
        total: running.total,
        finished: running.finished,
        status: running.status,
    })
}

/// Stops one, from the window's own chip rather than through the model.
#[tauri::command]
pub fn agent_background_kill(
    window: Window,
    state: State<AgentState>,
    id: String,
) -> Result<(), String> {
    let shell = {
        let shells = state.shells.lock().map_err(|e| e.to_string())?;
        shells.get(window.label()).map(Arc::clone)
    };
    shell
        .ok_or_else(|| "Nothing has been run from this window.".to_string())?
        .kill(&id)
}

/* ─── The project's own instructions ─────────────────────────────────────── */

/// What this project tells the agent, and what it costs to tell it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectRules {
    pub name: String,
    pub path: String,
    /// Roughly, for the one line the window shows. These sit in the
    /// cached prefix of every request for the whole session, so the
    /// number is the point: rules are not free, and a window that hides
    /// the cost is a window that invites a thousand-line one.
    pub tokens: usize,
    pub truncated: bool,
}

/// Whether this folder has written any rules down.
///
/// Read live rather than from the session, so the first screen can say
/// what the *next* conversation will be given. A running session keeps
/// the copy it started with — the prefix is frozen, and `/clear` is how
/// an edit is picked up.
#[tauri::command]
pub fn agent_rules(
    window: Window,
    workspace: State<Workspace>,
    lane: Lane,
) -> Result<Option<ProjectRules>, String> {
    let Some(root) = workspace.root(&lane.key(window.label())) else {
        return Ok(None);
    };
    Ok(rules::read(&root).map(|rules| ProjectRules {
        tokens: tools::output::approx_tokens(&rules.text),
        name: rules.name,
        path: rules.path,
        truncated: rules.truncated,
    }))
}

/* ─── Is the router actually running? ────────────────────────────────────── */

/// What one real call to the tool picker did.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RouterCheck {
    pub ok: bool,
    /// What it chose, or everything, depending on `ok`.
    pub picked: Vec<String>,
    pub total: usize,
    pub cost_usd: f64,
    /// Why it did not work, when it did not.
    pub error: Option<String>,
}

/// Makes one real request to the tool picker and says what happened.
///
/// This exists because of a question nobody could answer from the
/// window: *is it working?* A router that falls back silently — which
/// is the right behaviour during a turn — is indistinguishable from
/// one that is switched off, one with a bad key, and one whose
/// endpoint has changed shape. The only honest way to tell is to make
/// a call on purpose and report the whole of it.
///
/// Deliberately a button rather than something automatic: it costs a
/// request and a fraction of a cent, and both belong to whoever
/// pressed it.
#[tauri::command(async)]
pub async fn agent_test_router(
    app: AppHandle,
    state: State<'_, AgentState>,
    lane: Lane,
) -> Result<RouterCheck, String> {
    let settings = current(&app, &state)?.unwrap_or_default();
    let total = tools::specs_for(lane.surface).len();

    let Some(key) = settings
        .router_key
        .clone()
        .filter(|key| !key.trim().is_empty())
    else {
        return Ok(RouterCheck {
            ok: false,
            picked: Vec::new(),
            total,
            cost_usd: 0.0,
            error: Some("No typesafe.ai key is stored.".into()),
        });
    };

    let jev = Jev::new(key, lane.surface)
        .with_model(settings.router_model.clone())
        .with_price(settings.router_price);

    /*
      A question with an obvious answer, so the result is readable.

      Editing a file and running a test should produce `edit` and
      `bash` and leave out every git tool. Anybody looking at the
      answer can tell at a glance whether the router understood the
      question or merely replied to it.
    */
    let probe = "add a timeout to the retry in the http client, then run the tests";
    match jev.check(probe).await {
        Ok(pick) => Ok(RouterCheck {
            ok: true,
            picked: pick.names,
            total,
            cost_usd: pick.cost_usd,
            error: None,
        }),
        Err(error) => Ok(RouterCheck {
            ok: false,
            picked: Vec::new(),
            total,
            cost_usd: 0.0,
            error: Some(error),
        }),
    }
}

/* ─── Is this endpoint actually caching? ─────────────────────────────────── */

/// Sends one model the same long prefix twice and reports what the
/// second was charged.
///
/// By `model_id` rather than against the active session, because the
/// question is about an endpoint and a person has several. The one
/// they are configuring is rarely the one they are talking to.
///
/// A button, like the router check, and for the same reason: it costs
/// two requests, and both belong to whoever pressed it.
#[tauri::command]
pub async fn agent_test_cache(
    app: AppHandle,
    state: State<'_, AgentState>,
    model_id: String,
) -> Result<cache::CacheCheck, String> {
    let settings = current(&app, &state)?.unwrap_or_default();
    let Some(model) = settings.models.iter().find(|model| model.id == model_id) else {
        return Ok(cache::CacheCheck {
            error: Some("That model is no longer in the list.".into()),
            ..Default::default()
        });
    };

    let Some(key) = model.api_key.clone().filter(|key| !key.trim().is_empty()) else {
        return Ok(cache::CacheCheck {
            error: Some(format!("No API key is stored for {}.", model.name())),
            ..Default::default()
        });
    };

    /*
      The check is one conversation of two requests, and names itself
      as one.

      Both requests carry the same name, which is what routing wants;
      and it is a constant rather than a session's, so measuring an
      endpoint twice does not land on two different machines.
    */
    let provider = OpenAiProvider::new(endpoint(model, key, "cache-check"));
    let check = cache::check(&provider, price_of(model)).await;

    /*
      And the answer is kept, on the row it is about.

      The check costs two requests. Leaving the result in the window
      meant it lived until the dialog closed, so the question — does
      this endpoint cache — was re-bought every time anybody wanted it,
      and nothing outside that dialog could see the answer at all.

      Nothing is written where nothing was settled: `verdict` is `None`
      for a request that failed, and a stored `cold` for a wrong API key
      would be worse than no verdict.
    */
    if let Some(verdict) = check.verdict() {
        let mut settings = settings;
        if let Some(model) = settings.models.iter_mut().find(|model| model.id == model_id) {
            model.cache_verdict = Some(verdict);
            model.cache_checked_at = Some(now_ms() as u64);
        }
        write_settings(&app, &settings)?;
        *state.settings.lock().map_err(|e| e.to_string())? = Some(settings);
    }

    Ok(check)
}

/// The model a request would go to, with its key, or the sentence to
/// show instead of sending.
///
/// Shared by everything that talks to the provider — a turn and a
/// compaction so far — because these three sentences are what somebody
/// reads when nothing happens, and two copies of them drift into two
/// different accounts of the same misconfiguration.
fn ready_model(settings: &AgentSettings) -> Result<(ProviderModel, String), String> {
    if settings.models.is_empty() {
        return Err("No model is set up yet — add one in /model.".into());
    }
    let chosen = settings
        .chosen()
        .cloned()
        .ok_or_else(|| "The chosen model has no address or no name — see /model.".to_string())?;
    let key = chosen
        .api_key
        .clone()
        .filter(|k| !k.trim().is_empty())
        .ok_or_else(|| format!("No API key is stored for {} — add one in /model.", chosen.name()))?;
    Ok((chosen, key))
}

/// Refuses anything that would run beside a turn on the same
/// conversation.
///
/// One turn at a time, per conversation, and the sentence is shared
/// because the rule is: a running turn owns its session — it is out of
/// the map for the duration — so anything that goes looking for one
/// while a turn is in flight finds nothing, builds a fresh empty
/// conversation, and inserts it over the real one when it finishes.
fn not_while_running(state: &AgentState, session_key: &str) -> Result<(), String> {
    if state
        .running
        .lock()
        .map_err(|e| e.to_string())?
        .contains_key(session_key)
    {
        return Err(
            "That conversation is still working. Wait for it, or press Escape to stop it.".into(),
        );
    }
    Ok(())
}

/// A name for a conversation that says nothing about it.
///
/// The session key is a window label and a lane, which is internal
/// naming rather than anything secret — but it goes to someone else's
/// server on every request once this is on, and the endpoint has no use
/// for its spelling. All it needs is a value that is the same for every
/// request of one conversation and different between two, which a
/// digest is.
fn cache_name(session_key: &str) -> String {
    let mut hasher = DefaultHasher::new();
    session_key.hash(&mut hasher);
    format!("figy-{:016x}", hasher.finish())
}

/// Where a request goes, built from a model and its key.
///
/// `session` names the conversation for cache routing, and is used only
/// when the model's row asks for it.
fn endpoint(model: &ProviderModel, key: String, session: &str) -> ProviderConfig {
    ProviderConfig {
        base_url: model.base_url.clone(),
        api_key: key,
        model: model.model.clone(),
        temperature: model.temperature,
        timeout: Duration::from_secs(300),
        /*
          Breakpoints are sent to an endpoint that has been measured and
          found to cache nothing on its own, and to no other.

          Not a guess about who the endpoint is. A cache write costs
          1.25× what the tokens cost, so telling an endpoint that
          already caches to cache would be paying a premium for
          something it was doing anyway — and `cache_verdict` is only
          ever set by two identical requests having actually been sent.
        */
        cache_breakpoints: model.cache_verdict == Some(CacheVerdict::Cold),
        cache_key: model.prompt_cache_key.then(|| cache_name(session)),
    }
}

/// What a model costs, as the ledger and the compaction preview both
/// need it.
fn price_of(model: &ProviderModel) -> Price {
    Price {
        input: model.input_price.unwrap_or(0.0),
        cached_input: model.cached_price.unwrap_or(0.0),
        output: model.output_price.unwrap_or(0.0),
    }
}

/* ─── Where the window is going ──────────────────────────────────────────── */

/// What is in this conversation's context, and what it is made of.
///
/// Answered from the live session, so it is what the *next* request
/// will carry — not what the last one did. A conversation that has
/// just been compacted reads as small here and reads as large in the
/// ledger, and both are true.
#[tauri::command]
pub fn agent_context(
    app: AppHandle,
    window: Window,
    state: State<AgentState>,
    lane: Lane,
) -> Result<Option<Breakdown>, String> {
    let tools = tools::openai_tools_for(lane.surface);
    let tool_tokens = tools::output::approx_tokens(&tools.to_string());
    let breakdown = state
        .sessions
        .lock()
        .map_err(|e| e.to_string())?
        .get(&lane.key(window.label()))
        .map(|session| session.breakdown(tool_tokens));

    /*
      The cache verdict is attached here, from the model this
      conversation is actually being sent to.

      Not from "the last check anybody ran": somebody with four models
      configured has four answers, and showing the most recent one
      against whichever conversation is open is how a screen comes to
      report a caching endpoint for a session running on a cold one.
    */
    let Some(breakdown) = breakdown else {
        return Ok(None);
    };
    let chosen = current(&app, &state)?
        .unwrap_or_default()
        .chosen()
        .cloned();
    Ok(Some(Breakdown {
        cache_verdict: chosen.as_ref().and_then(|model| model.cache_verdict),
        cache_checked_at: chosen.as_ref().and_then(|model| model.cache_checked_at),
        ..breakdown
    }))
}

/* ─── Compaction ─────────────────────────────────────────────────────────── */

/// What compacting this conversation would do, and what the trade is.
///
/// Every token figure comes from [`CompactionPlan`] and is an estimate
/// at four characters a token, which is what the context screen shows
/// and labels the same way. The money is arithmetic over those
/// estimates and the prices somebody typed into `/model`, so it is an
/// estimate twice over — and it is still the only honest way to answer
/// "is this worth pressing".
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CompactPreview {
    pub plan: CompactionPlan,
    pub model: String,
    /// The model's window, when one is configured. Without it there is
    /// no share-of-the-window to show and no automatic compaction
    /// either — see the settings row.
    pub window: Option<u32>,
    /// One request, carrying everything being summarised. Priced as
    /// fresh input: it is a request the provider has not seen the shape
    /// of before, so assuming a cache behind it would understate it.
    pub summary_cost_usd: f64,
    /// The half everybody forgets. Compaction changes every byte after
    /// the system prompt, so the next request writes the whole prefix
    /// again instead of reading most of it from cache. This is the
    /// difference between those two prices, not the whole prefix.
    pub rewrite_cost_usd: f64,
    /// What the reclaimed tokens would have cost on each later turn.
    /// Valued as **cached reads**, which is the conservative floor: if
    /// the cache was cold they were worth more and the payback is
    /// faster. A dialog asking for a yes should understate its case.
    pub saving_per_turn_usd: f64,
    /// Turns before the saving covers the cost. `None` when nothing is
    /// saved — no prices configured, or nothing to reclaim.
    pub break_even_turns: Option<u32>,
    /// Whether this model has prices at all. Without them every figure
    /// above is zero, and a row of zeroes reads as "free" rather than
    /// as "unknown".
    pub priced: bool,
}

/// Tokens as a usage block, for [`Price::cost`].
///
/// The costing rule — fresh and cached are charged at their own rates
/// and never both for the same token — lives in `ledger.rs` and is
/// applied here by reusing it rather than by restating it. `ledger.rs`
/// documents what restating it gets you: about 10× overstatement on
/// the well-cached session the cache was supposed to make cheap.
fn usage(input: usize, cached: usize, output: usize) -> Usage {
    Usage {
        input: input as u32,
        // Known, because this is a projection rather than a reading: the
        // caller is saying what it assumes cached, which is a number it
        // has rather than one an endpoint failed to send.
        cached: Some(cached as u32),
        output: output as u32,
        // A projection of what a session will cost, and nothing in it
        // writes a cache. `Some(0)` would be a reading nobody took.
        write: None,
    }
}

/// The trade, worked out from a plan and a price.
///
/// Pure, and apart from the command, because this is the arithmetic a
/// person is being asked to agree to and a rule that can only be
/// exercised through a `tauri::command` is a rule with no tests.
fn preview(plan: CompactionPlan, model: &ProviderModel) -> CompactPreview {
    let price = price_of(model);
    let priced = model.input_price.is_some() || model.output_price.is_some();

    let summary_cost_usd = price.cost(&usage(plan.before, 0, SUMMARY_TOKENS));
    // What the next request pays for having lost its cache: the same
    // tokens, fresh instead of read.
    let rewrite_cost_usd = price.cost(&usage(plan.after, 0, 0))
        - price.cost(&usage(plan.after, plan.after, 0));
    let saving_per_turn_usd = price.cost(&usage(plan.reclaim, plan.reclaim, 0));

    let spend = summary_cost_usd + rewrite_cost_usd;
    let break_even_turns = (saving_per_turn_usd > 0.0 && spend > 0.0)
        .then(|| (spend / saving_per_turn_usd).ceil() as u32);

    CompactPreview {
        plan,
        model: model.name().to_string(),
        window: model.context_window,
        summary_cost_usd,
        rewrite_cost_usd,
        saving_per_turn_usd,
        break_even_turns,
        priced,
    }
}

/// What `/compact` shows before it asks.
///
/// **No model call**, so the modal opens the moment it is asked for.
/// `None` where there is no conversation in this surface yet: there is
/// a screen for that, and it is not an error.
#[tauri::command]
pub fn agent_compact_preview(
    app: AppHandle,
    window: Window,
    state: State<AgentState>,
    lane: Lane,
) -> Result<Option<CompactPreview>, String> {
    let session_key = lane.key(window.label());
    not_while_running(&state, &session_key)?;

    let settings = current(&app, &state)?.unwrap_or_default();
    let chosen = settings.chosen().cloned().unwrap_or_default();

    Ok(state
        .sessions
        .lock()
        .map_err(|e| e.to_string())?
        .get(&session_key)
        .map(|session| preview(session.plan(), &chosen)))
}

/// Summarises the conversation because somebody asked for it.
///
/// The manual half of compaction, and the differences from the
/// automatic one are both about who is there. This runs when somebody
/// typed `/compact` and pressed the button, so it is allowed to happen
/// at any point between turns rather than only at a task boundary, and
/// it carries `focus` — the one thing they asked to be kept in full.
///
/// Refused while a turn is running, with the same sentence
/// `agent_send` uses. The reason is the same too: the session is out
/// of the map for the length of a turn, so a compaction that found no
/// session would build a new empty one and then insert it over the
/// conversation the turn is still working on.
#[tauri::command]
pub async fn agent_compact(
    app: AppHandle,
    window: Window,
    state: State<'_, AgentState>,
    workspace: State<'_, Workspace>,
    lane: Lane,
    focus: Option<String>,
) -> Result<Compacted, String> {
    let session_key = lane.key(window.label());
    not_while_running(&state, &session_key)?;

    let settings = current(&app, &state)?.unwrap_or_default();
    let (chosen, api_key) = ready_model(&settings)?;
    let provider = OpenAiProvider::new(endpoint(&chosen, api_key, &session_key));
    // A compaction asked for by hand costs the same as one the loop
    // decided on, and is written down the same way.
    let ledger = ledger(&app, &state);

    /*
      Out of the map for the call and back at the end, exactly as a turn
      does it, and for the same reason: the lock must not be held across
      an await. The `running` entry is what stops a message being sent
      into the gap — `agent_send` checks it before it builds anything.
    */
    let (cancel_tx, _cancel_rx) = oneshot::channel();
    state
        .running
        .lock()
        .map_err(|e| e.to_string())?
        .insert(session_key.clone(), cancel_tx);

    let taken = state
        .sessions
        .lock()
        .map_err(|e| e.to_string())?
        .remove(&session_key);

    let outcome = match taken {
        Some(mut session) => {
            let channel = agent_event(lane);
            let _ = window.emit(&channel, &TurnEvent::Compacting);

            let done = session.compact(&provider, focus.as_deref(), ledger.as_deref()).await;

            /*
              Written down before the answer is reported, because the
              conversation on disk and the conversation in memory have
              to be the same one. A compaction that succeeded and was
              not saved would be undone by the next resume, silently.
            */
            if let Some(root) = workspace.root(&session_key) {
                if let Some(store) = store(&app, &state) {
                    let _ = store.save(&session.snapshot(root.to_string_lossy().to_string()));
                }
            }
            state
                .sessions
                .lock()
                .map_err(|e| e.to_string())?
                .insert(session_key.clone(), session);

            match done {
                Ok(Some(done)) => {
                    let _ = window.emit(
                        &channel,
                        &TurnEvent::Compacted {
                            messages: done.messages,
                            reclaimed: done.reclaimed,
                            summary: done.summary.clone(),
                        },
                    );
                    Ok(done)
                }
                /*
                  Nothing happened, and which nothing it was matters.
                  The plan refused, or the model came back with an empty
                  summary — in both cases the conversation is exactly as
                  it was, and the window needs a sentence rather than a
                  silent success.
                */
                Ok(None) => Err("There is nothing here worth summarising yet.".to_string()),
                Err(error) => {
                    let _ = window.emit(&channel, &TurnEvent::Failed { error: error.clone() });
                    Err(error)
                }
            }
        }
        None => Err("There is nothing to compact yet in this conversation.".to_string()),
    };

    state
        .running
        .lock()
        .map_err(|e| e.to_string())?
        .remove(&session_key);

    outcome
}

/* ─── Conversations, between runs ────────────────────────────────────────── */

/// How many past conversations the list offers.
///
/// A number rather than all of them: the list is for picking up what you
/// were doing, and a conversation from six weeks ago is better found by
/// starting a new one.
const RESUME_LIST: usize = 30;

/// What was being worked on in this folder before.
#[tauri::command]
pub fn agent_conversations(
    app: AppHandle,
    window: Window,
    state: State<AgentState>,
    workspace: State<Workspace>,
    lane: Lane,
) -> Result<Vec<Conversation>, String> {
    let (Some(root), Some(store)) =
        (workspace.root(&lane.key(window.label())), store(&app, &state))
    else {
        // No folder open, or no store yet. Nothing to offer is not an
        // error: it is a window that has not been used.
        return Ok(Vec::new());
    };
    store.list(&root.to_string_lossy(), lane.surface, RESUME_LIST)
}

/// One message of a conversation being put back on screen.
///
/// Not `Message`: the window draws tool *rows*, so it needs the calls
/// parsed and the result matched to the call it answers. The raw
/// argument bytes stay in the store, where the cache depends on them —
/// this shape is for drawing, and nothing built from it goes back to
/// the provider.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PastMessage {
    /// `user`, `assistant` or `tool`.
    pub role: String,
    pub content: String,
    pub calls: Vec<PastCall>,
    /// Tool results only: the call this answers.
    pub answers: Option<String>,
    /// Tool results only: where the result's headline ends.
    ///
    /// Absent for anything stored before the field existed, and for
    /// the results that never had one — a refusal, an interruption, a
    /// failure. The window falls back to the first line for those,
    /// which is what it did for everything until now.
    pub headline: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PastCall {
    pub id: String,
    pub name: String,
    /// Parsed, because the window wants the path out of it. Malformed
    /// arguments become an empty object rather than a failed resume.
    pub arguments: Value,
}

/// A conversation handed back to the window.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Resumed {
    pub session_id: String,
    pub title: String,
    pub model: String,
    pub spent_usd: f64,
    pub messages: Vec<PastMessage>,
}

/// Picks a past conversation back up.
///
/// The session goes back into the map under this window's key, so the
/// next message continues it. What comes back is the transcript, for
/// the window to draw.
///
/// **It is not free.** The provider's cache is keyed on a prefix it saw
/// minutes ago, not days, so the first turn after this writes the whole
/// conversation again at full price. That is why resuming is something
/// you choose from a list rather than something that happens on launch.
#[tauri::command]
pub fn agent_resume(
    app: AppHandle,
    window: Window,
    state: State<AgentState>,
    workspace: State<Workspace>,
    lane: Lane,
    session_id: String,
) -> Result<Resumed, String> {
    let store = store(&app, &state).ok_or_else(|| "No conversations are stored.".to_string())?;
    let snapshot = store
        .load(&session_id)?
        .ok_or_else(|| "That conversation is no longer stored.".to_string())?;

    /*
      The folder has to match.

      A conversation is about a codebase: every path in it, every tool
      result, every "I changed src/main.rs" means something only in the
      folder it happened in. Resuming one into a different project would
      hand the model forty turns of confident, wrong context.
    */
    let root = workspace
        .root(&lane.key(window.label()))
        .ok_or_else(|| "No folder is open in Figy Harness.".to_string())?;
    if root.to_string_lossy() != snapshot.root {
        return Err(format!(
            "That conversation belongs to {} — open that folder to carry it on.",
            snapshot.root
        ));
    }

    let settings = current(&app, &state)?.unwrap_or_default();
    let chosen = settings.chosen().cloned().unwrap_or_default();
    let messages = snapshot.history.iter().map(past).collect();
    let resumed = Resumed {
        session_id: snapshot.session_id.clone(),
        title: snapshot.title(),
        model: snapshot.model.clone(),
        spent_usd: snapshot.spent,
        messages,
    };

    let session = Session::resume(
        SessionConfig {
            session_id: snapshot.session_id.clone(),
            surface: lane.surface,
            model: chosen.model.clone(),
            price: price_of(&chosen),
            // The window sends the mode with every message now, so this
            // is only what applies if nothing is ever sent.
            mode: Mode::Ask,
            context_window: chosen.context_window,
            auto_compact: settings.compact.percent(),
            budget_usd: settings.budget_usd,
            max_steps: None,
        },
        snapshot,
    );
    state
        .sessions
        .lock()
        .map_err(|e| e.to_string())?
        .insert(lane.key(window.label()), session);

    Ok(resumed)
}

/// Gives a stored conversation the name somebody typed for it.
///
/// Both halves, where there are two. The row on disk is what the list
/// reads, and a session still open in memory would write its own name
/// over that on its next save — so the live one is told as well, and
/// only when the write worked. A rename that took on screen and not on
/// disk is the kind of thing somebody finds out about a week later.
#[tauri::command]
pub fn agent_rename_conversation(
    app: AppHandle,
    state: State<AgentState>,
    session_id: String,
    title: String,
) -> Result<(), String> {
    let Some(store) = store(&app, &state) else {
        return Err("There is nowhere to keep conversations on this machine.".into());
    };
    store.rename(&session_id, &title)?;

    if let Ok(mut sessions) = state.sessions.lock() {
        for session in sessions.values_mut() {
            if session.id() == session_id {
                session.rename(&title);
            }
        }
    }
    Ok(())
}

/// Removes a stored conversation. The live one, if it is this one, stays
/// — forgetting what was written down is not the same as clearing the
/// screen, and `/clear` is the one that does that.
#[tauri::command]
pub fn agent_forget_conversation(
    app: AppHandle,
    state: State<AgentState>,
    session_id: String,
) -> Result<(), String> {
    match store(&app, &state) {
        Some(store) => store.forget(&session_id),
        None => Ok(()),
    }
}

fn past(message: &crate::agent::message::Message) -> PastMessage {
    use crate::agent::message::Role;
    PastMessage {
        role: match message.role {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        }
        .into(),
        content: message.content.clone(),
        headline: message.headline.clone(),
        calls: message
            .tool_calls
            .iter()
            .map(|call| PastCall {
                id: call.id.clone(),
                name: call.name.clone(),
                arguments: call.parsed().unwrap_or_else(|_| Value::Object(Default::default())),
            })
            .collect(),
        answers: message.tool_call_id.clone(),
    }
}

/// What this window's session has spent.
#[tauri::command]
pub fn agent_usage(
    app: AppHandle,
    window: Window,
    state: State<AgentState>,
    lane: Lane,
) -> Result<Totals, String> {
    let session_id = state
        .sessions
        .lock()
        .map_err(|e| e.to_string())?
        .get(&lane.key(window.label()))
        .map(|session| session.id().to_string());
    let (Some(session_id), Some(ledger)) = (session_id, ledger(&app, &state)) else {
        // Nothing has been asked yet, which is zero rather than an error.
        return Ok(Totals::default());
    };
    ledger.totals(&session_id)
}

/// The ledger, opened once and shared.
///
/// On disk, in its own file beside the API client's — **not** in
/// `figyman.db`, which is synced to a user's own Postgres, and a record of
/// what they asked a model is nobody's business but this machine's.
///
/// An `Arc` because the turn must not hold the state's lock across an
/// await: a turn is minutes long, and every other command on this state
/// would wait behind it.
fn ledger(app: &AppHandle, state: &AgentState) -> Option<Arc<Ledger>> {
    let mut guard = state.ledger.lock().ok()?;
    if guard.is_none() {
        *guard = Ledger::open(&database(app)?).ok().map(Arc::new);
    }
    guard.clone()
}

/// The conversation store, opened once and shared.
///
/// The same file as the ledger, a second connection to it. Two tables
/// with two meanings — the ledger is an append-only record of what
/// things cost and is never edited, this is a snapshot of right now and
/// is rewritten every turn — and one file to delete when somebody wants
/// none of it kept.
fn store(app: &AppHandle, state: &AgentState) -> Option<Arc<Store>> {
    let mut guard = state.store.lock().ok()?;
    if guard.is_none() {
        *guard = Store::open(&database(app)?).ok().map(Arc::new);
    }
    guard.clone()
}

/// The permission rules, opened once and shared.
///
/// A third connection to the same file, for the same reason the store is a
/// second one: a different question, a different lifetime, and one file to
/// delete when somebody wants none of it kept.
fn rules(app: &AppHandle, state: &AgentState) -> Option<Arc<permissions::Rules>> {
    let mut guard = state.rules.lock().ok()?;
    if guard.is_none() {
        *guard = permissions::Rules::open(&database(app)?).ok().map(Arc::new);
    }
    guard.clone()
}

/// Both lists a turn needs, in one read.
///
/// `(project, global)`. A missing store answers with two empty lists rather
/// than failing the turn: a window whose rules cannot be opened should behave
/// like one with no rules written, which is how it behaved before they
/// existed. The built-in floor is in `permissions::consult` and does not come
/// from here, so it survives even that.
fn rules_for(app: &AppHandle, state: &AgentState, root: &Path) -> (Vec<permissions::Rule>, Vec<permissions::Rule>) {
    let Some(store) = rules(app, state) else {
        return (Vec::new(), Vec::new());
    };
    (
        store.list(&root.to_string_lossy()).unwrap_or_default(),
        store.list(permissions::GLOBAL).unwrap_or_default(),
    )
}

fn database(app: &AppHandle) -> Option<PathBuf> {
    let dir = app.path().app_data_dir().ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir.join("figy-agent.db"))
}

/// The symbol index for a project, opened once and scanning from then on.
///
/// Its own file rather than a table in `figy-agent.db`, and emphatically not
/// in `figyman.db`: that one syncs to a user's own Postgres, and an index of
/// their source tree is not something to put on a wire they did not ask
/// about. `atlas/db.rs` has the argument.
///
/// Returns `None` when the atlas cannot be opened, and that is deliberately
/// not an error anybody sees. A failure here costs `atlas_symbol`, which
/// says so in its own result and names `grep`; it must not cost the turn.
fn atlas(app: &AppHandle, state: &AgentState, root: &std::path::Path) -> Option<Arc<Indexer>> {
    let mut guard = state.atlases.lock().ok()?;
    if let Some(existing) = guard.get(root) {
        // Already open. Ask for a scan anyway: it is free when one has run
        // and is a no-op when one is running, and it is what keeps the index
        // current across a session that has been open all day.
        existing.start();
        return Some(Arc::clone(existing));
    }

    let dir = app.path().app_data_dir().ok()?;
    std::fs::create_dir_all(&dir).ok()?;
    let indexer = Arc::new(Indexer::open(&dir.join("figy-atlas.db"), root.to_path_buf()).ok()?);

    // On its own thread, from the first turn. Nothing waits on it: the first
    // question of a session is answered while the scan is still running, and
    // `atlas_symbol` says "still indexing" until it is not.
    indexer.start();
    guard.insert(root.to_path_buf(), Arc::clone(&indexer));
    Some(indexer)
}

/// The facts that are true now and will not be true for long.
///
/// This is the other half of the map — see `atlas/map.rs` for why the two
/// are separate. Everything here changes under a conversation: a branch when
/// somebody checks one out, an index's freshness every minute. Attached to
/// the first user message, past the cache breakpoint, where a change costs
/// one message instead of every byte of every request for the session.
///
/// Both lines are best-effort. A project that is not a git repository has no
/// branch and says nothing about it, rather than saying "no branch" — a fact
/// about the absence of a fact is not worth the tokens.
fn seed(root: &std::path::Path, indexer: Option<&Indexer>) -> String {
    let mut lines: Vec<String> = Vec::new();

    if let Ok(repo) = crate::git::operations::status(root) {
        match (&repo.branch, repo.detached) {
            (Some(branch), false) => lines.push(format!("git: on {branch}")),
            (Some(at), true) => lines.push(format!("git: detached at {at}")),
            (None, _) => {}
        }
    }
    if let Some(indexer) = indexer {
        lines.push(indexer.status());
    }

    lines.join("\n")
}

fn now_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::ledger::Surface;
    use crate::agent::session::Blocked;

    fn model(id: &str, host: &str, name: &str) -> ProviderModel {
        ProviderModel {
            id: id.into(),
            base_url: host.into(),
            model: name.into(),
            ..ProviderModel::default()
        }
    }

    /* ─── Grants, which belong to a project ─────────────────────────────── */

    /// Puts a grant in the list the way `agent_approve` does.
    fn grant(state: &AgentState, root: &str, key: &str) {
        let mut all = state.remembered.lock().unwrap();
        let list = all.entry(PathBuf::from(root)).or_default();
        if !list.contains(&key.to_string()) {
            list.push(key.to_string());
        }
    }

    /// The bug this phase exists for.
    ///
    /// One flat list meant a yes in one project was a yes in every
    /// project and in the editor's panel: `bash:npm test` approved in a
    /// repository you trust, then honoured without a word in one you
    /// had just cloned.
    #[test]
    fn a_grant_made_in_one_project_does_not_reach_another() {
        let state = AgentState::default();
        grant(&state, "/work/trusted", "bash:npm test");

        assert!(granted(&state, Path::new("/work/trusted"), "bash:npm test"));
        assert!(!granted(&state, Path::new("/work/just-cloned"), "bash:npm test"));
    }

    #[test]
    fn two_projects_keep_their_own_grants_side_by_side() {
        let state = AgentState::default();
        grant(&state, "/work/a", "bash:npm test");
        grant(&state, "/work/b", "bash:cargo build");

        assert!(granted(&state, Path::new("/work/a"), "bash:npm test"));
        assert!(!granted(&state, Path::new("/work/a"), "bash:cargo build"));
        assert!(granted(&state, Path::new("/work/b"), "bash:cargo build"));
        assert!(!granted(&state, Path::new("/work/b"), "bash:npm test"));
    }

    #[test]
    fn revoking_removes_a_grant_for_the_rest_of_the_session() {
        let state = AgentState::default();
        grant(&state, "/work/a", "bash:npm test");
        grant(&state, "/work/a", "bash:cargo build");

        // What `agent_revoke` does, without a window to hang it on.
        state
            .remembered
            .lock()
            .unwrap()
            .get_mut(Path::new("/work/a"))
            .unwrap()
            .retain(|k| k != "bash:npm test");

        assert!(!granted(&state, Path::new("/work/a"), "bash:npm test"));
        assert!(
            granted(&state, Path::new("/work/a"), "bash:cargo build"),
            "revoking one grant leaves the others alone"
        );
    }

    #[test]
    fn a_project_with_no_grants_allows_nothing_by_memory() {
        let state = AgentState::default();
        assert!(!granted(&state, Path::new("/work/empty"), "bash:npm test"));
    }

    /// The badge's rule, which is narrower than "there is a grant".
    ///
    /// A `read` is allowed in every mode, so a grant matching one
    /// changed nothing — claiming credit for it would make the badge
    /// noise, and the badge is only worth drawing while it is rare
    /// enough to notice.
    #[test]
    fn a_grant_is_only_credited_when_it_is_what_allowed_the_call() {
        use crate::agent::policy::{decide, Decision, Mode};
        use crate::agent::tools::Class;

        // Exec would have asked, so the grant is what let it through.
        assert_eq!(decide(Mode::Ask, Class::Exec, false), Decision::Ask);
        assert_eq!(decide(Mode::Ask, Class::Exec, true), Decision::Allow);

        // Read would not have asked, so there is nothing to credit.
        assert_eq!(decide(Mode::Ask, Class::Read, false), Decision::Allow);
    }

    #[test]
    fn the_chosen_model_is_the_one_active_points_at() {
        let settings = AgentSettings {
            models: vec![model("a", "http://one", "fast"), model("b", "http://two", "big")],
            active: Some("b".into()),
            ..AgentSettings::default()
        };
        assert_eq!(settings.chosen().unwrap().model, "big");
    }

    /// Deleting the model you were using should not break the window.
    #[test]
    fn an_active_id_that_is_gone_falls_back_rather_than_refusing() {
        let settings = AgentSettings {
            models: vec![model("a", "http://one", "fast")],
            active: Some("deleted".into()),
            ..AgentSettings::default()
        };
        assert_eq!(settings.chosen().unwrap().id, "a");
    }

    /// A half-filled row is a row somebody is still typing, not a model.
    #[test]
    fn a_model_with_no_address_or_no_name_is_not_chosen() {
        let settings = AgentSettings {
            models: vec![
                model("a", "http://one", ""),
                model("b", "", "big"),
                model("c", "http://three", "real"),
            ],
            active: Some("a".into()),
            ..AgentSettings::default()
        };
        assert_eq!(settings.chosen().unwrap().id, "c");

        let none = AgentSettings {
            models: vec![model("a", "http://one", "")],
            active: None,
            ..AgentSettings::default()
        };
        assert!(none.chosen().is_none());
    }

    #[test]
    fn a_model_is_named_by_its_label_and_falls_back_to_the_model_itself() {
        let mut one = model("a", "http://one", "glm-4.6");
        assert_eq!(one.name(), "glm-4.6");
        one.label = "GLM, self-hosted".into();
        assert_eq!(one.name(), "GLM, self-hosted");
    }

    /// The upgrade that must not lose anybody's endpoint and key.
    #[test]
    fn a_settings_file_from_before_the_list_becomes_one_model() {
        let old = r#"{
            "baseUrl": "https://example.modal.run/v1",
            "model": "glm-4.6",
            "apiKey": "sk-secret",
            "contextWindow": 200000,
            "inputPrice": 0.6,
            "budgetUsd": 5,
            "exaKey": "exa-secret"
        }"#;
        let forwarded = serde_json::from_str::<LegacySettings>(old)
            .unwrap()
            .forward()
            .expect("an endpoint is worth keeping");

        assert_eq!(forwarded.models.len(), 1);
        let one = &forwarded.models[0];
        assert_eq!(one.base_url, "https://example.modal.run/v1");
        assert_eq!(one.api_key.as_deref(), Some("sk-secret"));
        assert_eq!(one.context_window, Some(200_000));
        assert_eq!(one.input_price, Some(0.6));
        assert_eq!(forwarded.active.as_deref(), Some(one.id.as_str()));
        // The two that are not the model's keep their place.
        assert_eq!(forwarded.budget_usd, Some(5.0));
        assert_eq!(forwarded.exa_key.as_deref(), Some("exa-secret"));
    }

    /*
      It goes to someone else's server on every request, so what it is
      made of matters more than what it is for.
    */
    #[test]
    fn the_name_sent_for_routing_is_steady_distinct_and_says_nothing() {
        let one = cache_name("main/window-1");
        assert_eq!(one, cache_name("main/window-1"), "one conversation, one name");
        assert_ne!(one, cache_name("main/window-2"), "two conversations, two names");
        assert!(
            !one.contains("main") && !one.contains("window"),
            "the session's own spelling must not travel: {one}"
        );
    }

    #[test]
    fn an_endpoint_is_told_which_conversation_this_is_only_when_its_row_asks() {
        let quiet = ProviderModel {
            base_url: "http://one".into(),
            model: "m".into(),
            ..Default::default()
        };
        let named = ProviderModel { prompt_cache_key: true, ..quiet.clone() };

        assert!(endpoint(&quiet, "k".into(), "main/1").cache_key.is_none());
        assert!(endpoint(&named, "k".into(), "main/1").cache_key.is_some());
    }

    #[test]
    fn an_empty_old_file_is_not_forwarded_as_a_blank_model() {
        let empty = serde_json::from_str::<LegacySettings>("{}").unwrap();
        assert!(empty.forward().is_none());
    }

    /// The new shape parses with fields the old one never had, and the
    /// old one's extra keys do not stop it.
    #[test]
    fn the_new_shape_reads_back_what_it_wrote() {
        let settings = AgentSettings {
            models: vec![ProviderModel {
                id: "m1".into(),
                label: "Fast".into(),
                base_url: "http://one".into(),
                model: "mini".into(),
                api_key: Some("sk".into()),
                temperature: Some(0.2),
                input_price: Some(0.25),
                cached_price: Some(0.03),
                output_price: Some(2.0),
                context_window: Some(128_000),
                vision: true,
                prompt_cache_key: true,
                cache_verdict: Some(CacheVerdict::Caching),
                cache_checked_at: Some(1_700_000_000_000),
            }],
            active: Some("m1".into()),
            budget_usd: Some(2.5),
            exa_key: Some("exa".into()),
            ..AgentSettings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let back: AgentSettings = serde_json::from_str(&json).unwrap();
        assert_eq!(back.models[0].cached_price, Some(0.03));
        assert_eq!(back.chosen().unwrap().id, "m1");
        assert_eq!(back.models[0].cache_verdict, Some(CacheVerdict::Caching));
    }

    /*
      A verdict cost two real requests. Saving the model list must not
      spend them again.

      The same shape as the atlas bug above, and found by looking for
      it: the settings window has no field for this, `#[serde(default)]`
      fills in `None` on its behalf, and without `merge` carrying the
      stored one across, pressing Save on an unrelated row would blank
      it.
    */
    #[test]
    fn saving_the_model_list_does_not_erase_a_cache_verdict_the_form_cannot_see() {
        let from_the_window: AgentSettings = serde_json::from_str(
            r#"{"models":[{"id":"m1","baseUrl":"https://api.openai.com/v1",
                 "model":"gpt-4o","label":"Renamed","apiKey":null}],"active":"m1"}"#,
        )
        .unwrap();
        assert_eq!(from_the_window.models[0].cache_verdict, None, "the payload carries none");

        let old = AgentSettings {
            models: vec![ProviderModel {
                id: "m1".into(),
                base_url: "https://api.openai.com/v1".into(),
                model: "gpt-4o".into(),
                cache_verdict: Some(CacheVerdict::Cold),
                cache_checked_at: Some(1_700_000_000_000),
                ..Default::default()
            }],
            ..Default::default()
        };

        let next = merge(old, from_the_window);
        assert_eq!(next.models[0].cache_verdict, Some(CacheVerdict::Cold));
        assert_eq!(next.models[0].cache_checked_at, Some(1_700_000_000_000));
        assert_eq!(next.models[0].label, "Renamed", "and the form's own field was taken");
    }

    /*
      And the other way, which is the one that would be wrong on
      screen rather than merely lost.

      A verdict is about an endpoint. Point the row at a local server
      and what OpenAI did last month says nothing about it — carrying
      the word across would have `/context` reporting a caching
      endpoint for one nobody has measured.
    */
    #[test]
    fn pointing_a_model_row_somewhere_else_drops_the_verdict_measured_against_the_old_one() {
        let old = AgentSettings {
            models: vec![ProviderModel {
                id: "m1".into(),
                base_url: "https://api.openai.com/v1".into(),
                model: "gpt-4o".into(),
                cache_verdict: Some(CacheVerdict::Caching),
                cache_checked_at: Some(1_700_000_000_000),
                ..Default::default()
            }],
            ..Default::default()
        };

        let moved = AgentSettings {
            models: vec![ProviderModel {
                id: "m1".into(),
                base_url: "http://localhost:11434/v1".into(),
                model: "gpt-4o".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(merge(old.clone(), moved).models[0].cache_verdict, None);

        // The model name is half the endpoint too: the same host
        // serving something else is a different answer.
        let renamed = AgentSettings {
            models: vec![ProviderModel {
                id: "m1".into(),
                base_url: "https://api.openai.com/v1".into(),
                model: "gpt-4o-mini".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(merge(old, renamed).models[0].cache_verdict, None);
    }

    /*
      The verdict on screen belongs to the model this conversation is
      being sent to.

      `agent_context` reads it off `chosen()` for that reason. Somebody
      with four endpoints configured has four answers, and showing the
      most recently measured one against whichever conversation is open
      is how a screen comes to report a caching endpoint for a session
      running on a cold one.
    */
    #[test]
    fn the_cache_verdict_shown_is_the_chosen_model_s_and_not_the_last_one_measured() {
        let with_verdict = |id: &str, verdict: CacheVerdict| ProviderModel {
            id: id.into(),
            base_url: "https://api.openai.com/v1".into(),
            model: format!("model-{id}"),
            cache_verdict: Some(verdict),
            ..Default::default()
        };
        let mut settings = AgentSettings {
            models: vec![
                with_verdict("cold", CacheVerdict::Cold),
                with_verdict("warm", CacheVerdict::Caching),
            ],
            active: Some("cold".into()),
            ..Default::default()
        };
        assert_eq!(
            settings.chosen().and_then(|m| m.cache_verdict),
            Some(CacheVerdict::Cold)
        );

        settings.active = Some("warm".into());
        assert_eq!(
            settings.chosen().and_then(|m| m.cache_verdict),
            Some(CacheVerdict::Caching)
        );
    }

    /*
      Three answers, and the third is why this is an enum rather than a
      boolean.

      An endpoint that reports no cache count may be caching perfectly.
      Stored as `cold` it would send somebody to fix a configuration
      that is fine; stored as `caching` it would promise a discount
      nobody can see. It is its own word.
    */
    #[test]
    fn a_check_that_settled_nothing_is_not_written_down_as_a_verdict() {
        use crate::agent::cache::CacheCheck;

        let caching = CacheCheck { caching: true, hit_rate: Some(91), ..Default::default() };
        assert_eq!(caching.verdict(), Some(CacheVerdict::Caching));

        let cold = CacheCheck { caching: false, hit_rate: Some(0), ..Default::default() };
        assert_eq!(cold.verdict(), Some(CacheVerdict::Cold));

        let quiet = CacheCheck { caching: false, unreported: true, ..Default::default() };
        assert_eq!(quiet.verdict(), Some(CacheVerdict::Unreported));

        // A key that was refused is not an endpoint that does not cache.
        let failed = CacheCheck {
            error: Some("401 unauthorized".into()),
            ..Default::default()
        };
        assert_eq!(failed.verdict(), None);
    }

    /* ─── Closing a window ────────────────────────────────────────────── */

    #[test]
    fn a_turn_is_narrated_on_its_own_lane_and_not_the_others() {
        // One Tauri window holds every tree, so a single channel is one
        // all of them hear: the panel drawing the window's tool rows,
        // and one project drawing another project's.
        assert_ne!(agent_event(Lane::window()), agent_event(Lane::panel()));
        assert!(agent_event(Lane::panel()).ends_with("/panel"));
        assert_ne!(
            agent_event(Lane::slot(Surface::Window, 1)),
            agent_event(Lane::slot(Surface::Window, 2)),
            "two projects open at once must not share a stream"
        );
    }

    #[test]
    fn a_conversation_with_a_turn_in_flight_is_busy_and_the_other_surface_is_not() {
        /*
          A running turn owns its session: it is removed from the map
          for the duration, so nothing holds a lock across a
          four-minute tool call. That makes a second send on the same
          key dangerous — it would find no session, build an empty one,
          and the two would run side by side until the slower one put
          itself back over the other's whole history.

          The guard is a lookup in `running`, so what it has to get
          right is the *key*: busy in one lane must not mean busy in
          another, or opening the editor's agent — or a second project —
          during a long turn would refuse to work.
        */
        let state = AgentState::default();
        let (tx, _rx) = oneshot::channel();
        state
            .running
            .lock()
            .unwrap()
            .insert(Lane::window().key("main"), tx);

        let running = state.running.lock().unwrap();
        assert!(running.contains_key(&Lane::window().key("main")), "the window is busy");
        assert!(
            !running.contains_key(&Lane::panel().key("main")),
            "the panel in the same window is a different conversation"
        );
        assert!(
            !running.contains_key(&Lane::slot(Surface::Window, 2).key("main")),
            "a second project in the same window is a different conversation"
        );
        assert!(
            !running.contains_key(&Lane::window().key("other")),
            "another window is another conversation"
        );
    }

    #[test]
    fn interrupting_one_project_leaves_another_project_s_card_alone() {
        /*
          Escape answers "no" to whatever this conversation is asking.
          Keyed by the call's id alone it could only do that by draining
          the map — and with a project per lane, that is one project's
          Escape deciding another project's permission question with
          nothing on screen to say it happened.
        */
        let state = AgentState::default();
        let one = Lane::slot(Surface::Window, 1).key("main");
        let two = Lane::slot(Surface::Window, 2).key("main");
        let (mine, _mine_rx) = oneshot::channel();
        let (theirs, theirs_rx) = oneshot::channel();
        {
            let mut pending = state.pending.lock().unwrap();
            pending.insert(pending_key(&one, "call-a"), mine);
            pending.insert(pending_key(&two, "call-b"), theirs);
        }

        let sweep = format!("{one}|");
        let drained: Vec<String> = state
            .pending
            .lock()
            .unwrap()
            .extract_if(|key, _| key.starts_with(&sweep))
            .map(|(key, _)| key)
            .collect();

        assert_eq!(drained, vec![pending_key(&one, "call-a")]);
        assert!(!theirs_rx.is_terminated(), "the other project is still being asked");
        assert_eq!(state.pending.lock().unwrap().len(), 1);
    }

    #[test]
    fn closing_a_window_frees_the_person_waiting_at_every_lane_of_it() {
        /*
          The desks are keyed by window *and* lane, and the teardown
          used to `remove` by window alone — which found nothing, left
          every desk alive after their window was gone, and left
          anybody's `ask_user` waiting on a card that no longer exists
          until it timed out half an hour later.
        */
        let state = AgentState::default();
        {
            let mut desks = state.desks.lock().unwrap();
            for lane in [Lane::window(), Lane::panel(), Lane::slot(Surface::Window, 4)] {
                desks.insert(lane.key("main"), Arc::new(Desk::new(|_| Ok(()))));
            }
            desks.insert(Lane::window().key("other"), Arc::new(Desk::new(|_| Ok(()))));
        }

        forget_window(&state, "main");

        let left: Vec<String> = state.desks.lock().unwrap().keys().cloned().collect();
        assert_eq!(left, vec![Lane::window().key("other")]);
    }

    /* ─── Figy Atlas ──────────────────────────────────────────────────── */

    #[test]
    fn the_atlas_settings_written_to_disk_hold_no_credential() {
        /*
          The promise in the task list — no key material in a config file —
          checked against the thing that is actually written.

          `AgentSettings` is serialised whole by `write_settings`, so it is
          not enough that `AtlasSettings` has no key field: what matters is
          that the atlas's part of the file that lands on disk has none. The
          two credentials live in the OS keychain, and the only way to be
          sure they stayed there is to look at the bytes.
        */
        let settings = AgentSettings {
            atlas: AtlasSettings {
                enabled: true,
                milvus_uri: "https://in01-abc.aws.zillizcloud.com:19530".into(),
                ..AtlasSettings::default()
            },
            ..AgentSettings::default()
        };

        let json = serde_json::to_value(&settings).unwrap();
        let atlas = json.get("atlas").expect("the atlas section").to_string();

        for forbidden in ["token", "apiKey", "api_key", "secret", "password"] {
            assert!(
                !atlas.to_lowercase().contains(&forbidden.to_lowercase()),
                "{forbidden:?} is written to the settings file: {atlas}"
            );
        }
    }

    #[test]
    fn the_window_is_told_whether_a_key_exists_and_never_what_it_is() {
        // A key that crosses into the webview is a key in a renderer
        // process, in a devtools inspector, and in whatever the window sends
        // with a crash report. The form only needs to know one bit.
        let view = AtlasView {
            settings: AtlasSettings::default(),
            has_milvus_token: true,
            has_embedding_key: true,
            keychain_error: None,
        };

        let json = serde_json::to_string(&view).unwrap();
        assert!(json.contains("\"hasMilvusToken\":true"), "{json}");
        // Booleans, not values — there is nowhere in this shape to put one.
        assert!(!json.contains("sk-"), "{json}");
    }

    #[test]
    fn the_atlas_is_off_in_a_settings_file_that_has_never_heard_of_it() {
        // Every existing installation. Reading an older file must not turn
        // a paid feature on, and must not fail to parse either.
        let older = r#"{"models": [], "budgetUsd": 5.0}"#;
        let settings: AgentSettings = serde_json::from_str(older).unwrap();

        assert!(!settings.atlas.enabled);
        assert!(!settings.atlas.usable());
    }
    #[test]
    fn saving_the_model_list_does_not_erase_an_atlas_the_form_cannot_see() {
        /*
          The bug this test exists for, reproduced the way it happened:
          not by constructing a cleared atlas, but by deserializing the
          payload the settings window actually sends. Its `AgentSettings`
          has no `atlas` field, `#[serde(default)]` invents one, and
          before `merge` kept the stored copy that default was written
          to disk — switch off, URI gone, dimensions gone.
        */
        let from_the_window: AgentSettings = serde_json::from_str(
            r#"{"models":[{"id":"m1","baseUrl":"https://api.openai.com/v1",
                 "model":"gpt-4o","label":"","apiKey":null}],"active":"m1","budgetUsd":5.0}"#,
        )
        .unwrap();
        assert!(!from_the_window.atlas.usable(), "the payload carries no atlas");

        let old = AgentSettings {
            atlas: configured_atlas(),
            ..Default::default()
        };
        let next = merge(old, from_the_window);

        assert!(next.atlas.usable(), "the atlas survived a save it was not part of");
        assert!(next.atlas.enabled);
        assert_eq!(next.atlas.milvus_database, "db_abc");
        assert_eq!(next.atlas.embed_dimensions, Some(1536));
        assert_eq!(next.models.len(), 1, "and the form's own field was taken");
    }

    #[test]
    fn an_empty_key_box_keeps_the_stored_key_and_a_typed_one_replaces_it() {
        let model = |id: &str, key: Option<&str>| ProviderModel {
            id: id.into(),
            base_url: "https://api.openai.com/v1".into(),
            model: "gpt-4o".into(),
            api_key: key.map(Into::into),
            ..Default::default()
        };
        let old = AgentSettings {
            models: vec![model("m1", Some("stored-1")), model("m2", Some("stored-2"))],
            exa_key: Some("stored-exa".into()),
            router_key: Some("stored-router".into()),
            ..Default::default()
        };
        let next = merge(
            old,
            AgentSettings {
                // Untouched, blank, and retyped: the three states a key box
                // can be in when Save is pressed.
                models: vec![model("m1", None), model("m2", Some("  "))],
                exa_key: Some("typed-exa".into()),
                router_key: None,
                ..Default::default()
            },
        );

        assert_eq!(next.models[0].api_key.as_deref(), Some("stored-1"));
        assert_eq!(next.models[1].api_key.as_deref(), Some("stored-2"));
        assert_eq!(next.exa_key.as_deref(), Some("typed-exa"));
        assert_eq!(next.router_key.as_deref(), Some("stored-router"));
    }

    #[test]
    fn a_settings_file_from_before_the_threshold_existed_still_compacts() {
        /*
          The upgrade this guards. Every stored settings file has no
          `compact` key, and `AgentSettings` is `#[serde(default)]` — so
          a bare `Option<u8>` would have read back as `None`, which is
          off, and auto-compaction would have stopped for everybody who
          upgraded. Silently: no error, no changed field on screen, just
          conversations that grow until the provider refuses them.
        */
        let stored: AgentSettings =
            serde_json::from_str(r#"{"models":[],"budgetUsd":5.0}"#).unwrap();
        assert_eq!(stored.compact.percent(), Some(DEFAULT_COMPACT_PERCENT));

        // And off, which somebody chose, survives being read back.
        let off: AgentSettings = serde_json::from_str(r#"{"compact":null}"#).unwrap();
        assert_eq!(off.compact.percent(), None);

        let moved: AgentSettings = serde_json::from_str(r#"{"compact":70}"#).unwrap();
        assert_eq!(moved.compact.percent(), Some(70));
    }

    #[test]
    fn a_threshold_survives_the_trip_to_disk_and_back() {
        for chosen in [AutoCompact(None), AutoCompact(Some(60)), AutoCompact::default()] {
            let settings = AgentSettings { compact: chosen, ..Default::default() };
            let written = serde_json::to_string(&settings).unwrap();
            let read: AgentSettings = serde_json::from_str(&written).unwrap();
            assert_eq!(read.compact, chosen, "{written}");
        }
    }

    #[test]
    fn a_threshold_edited_by_hand_is_held_to_the_band_where_compacting_pays() {
        // The file can be edited by hand, and neither end of the range
        // is a setting anybody wants: 5% is a summary every few turns,
        // each one rewriting the prefix; 100% leaves no room to
        // summarise in.
        let low: AgentSettings = serde_json::from_str(r#"{"compact":5}"#).unwrap();
        assert_eq!(low.compact.percent(), Some(COMPACT_FLOOR));

        let high: AgentSettings = serde_json::from_str(r#"{"compact":100}"#).unwrap();
        assert_eq!(high.compact.percent(), Some(COMPACT_CEILING));
    }

    /* ─── What the modal is asking somebody to agree to ─────────────────── */

    /// A model priced the way a frontier one is, per million tokens.
    fn priced_model() -> ProviderModel {
        ProviderModel {
            input_price: Some(3.0),
            cached_price: Some(0.3),
            output_price: Some(15.0),
            context_window: Some(200_000),
            ..model("m1", "https://api.openai.com/v1", "a-model")
        }
    }

    fn a_plan(before: usize, reclaim: usize) -> CompactionPlan {
        CompactionPlan {
            split: 10,
            summarised: 9,
            kept: 5,
            before,
            after: before - reclaim,
            reclaim,
            worth_it_above: before / 5,
            fixed: 0,
            blocked: None,
        }
    }

    #[test]
    fn nothing_runs_beside_a_turn_on_the_same_conversation() {
        /*
          The guard `agent_send`, `agent_compact` and the preview all
          go through. A running turn owns its session — it is out of
          the map for the duration — so a compaction that started
          beside one would find nothing, build a fresh empty
          conversation and insert it over the real one.

          Per conversation, not per window: the editor's panel is a
          second conversation in the same window, and a turn running
          there is no reason to refuse one here.
        */
        let state = AgentState::default();
        let (cancel, _rx) = oneshot::channel();
        state.running.lock().unwrap().insert("w1:window".into(), cancel);

        assert!(not_while_running(&state, "w1:window").is_err());
        assert!(not_while_running(&state, "w1:panel").is_ok());
        assert!(not_while_running(&state, "w2:window").is_ok());
    }

    #[test]
    fn a_cached_token_is_not_also_charged_as_a_fresh_one() {
        /*
          `ledger.rs` documents what restating the costing rule gets
          you: cached tokens billed at their own rate *and* at the full
          one overstates a well-cached session by about 10× at
          Anthropic's 0.1× read rate — which is precisely the session
          the cache was supposed to make cheap. So the preview reuses
          `Price::cost` rather than multiplying by hand, and this is
          the test that says so.
        */
        let view = preview(a_plan(100_000, 60_000), &priced_model());
        let near = |got: f64, want: f64| assert!((got - want).abs() < 1e-9, "{got} ≠ {want}");

        // Written as the arithmetic rather than as the answer: a bare
        // `0.018` in here is a number that cannot be checked by
        // reading it, which is the opposite of what a test of a
        // costing rule is for.
        let million = 1_000_000.0;

        // 60,000 tokens that would have been cached reads, at $0.30/M.
        near(view.saving_per_turn_usd, 60_000.0 * 0.3 / million);

        // The rewrite is what the lost cache costs: 40,000 tokens
        // fresh at $3.00/M instead of read at $0.30/M.
        near(view.rewrite_cost_usd, 40_000.0 * (3.0 - 0.3) / million);

        // And the summary call: 100,000 in at $3.00/M, plus the
        // assumed summary out at $15.00/M.
        near(
            view.summary_cost_usd,
            (100_000.0 * 3.0 + SUMMARY_TOKENS as f64 * 15.0) / million,
        );
    }

    #[test]
    fn the_preview_says_how_many_turns_it_takes_to_pay_for_itself() {
        let view = preview(a_plan(100_000, 60_000), &priced_model());
        let spend = view.summary_cost_usd + view.rewrite_cost_usd;
        assert_eq!(
            view.break_even_turns,
            Some((spend / view.saving_per_turn_usd).ceil() as u32)
        );
    }

    #[test]
    fn a_compaction_that_is_a_bad_trade_says_so_rather_than_hiding_it() {
        /*
          The number that makes the decision, in the case where the
          honest answer is don't. A conversation whose middle is thin
          costs most of a window to summarise and gets a sliver back:
          the preview reports the long payback instead of rounding it
          into a recommendation.
        */
        let thin = preview(a_plan(180_000, 8_000), &priced_model());
        let fat = preview(a_plan(180_000, 140_000), &priced_model());

        assert!(thin.break_even_turns.unwrap() > fat.break_even_turns.unwrap() * 10);

        /*
          And the ordinary case is not free either: reclaiming 140,000
          of a 180,000-token conversation pays for itself in sixteen
          turns, not in two. The summary request carries the whole
          conversation once at the fresh rate, and the saving is
          counted at the cached rate — the floor, because tokens that
          would have been re-sent are usually cache reads. A cold cache
          makes the real payback several times faster.

          Sixteen is worth having on screen rather than rounded away:
          it is why compaction is late and once, and it is why the
          window leads with what it gives back rather than with what it
          saves. A conversation is compacted to keep working, not to
          economise.
        */
        assert_eq!(fat.break_even_turns, Some(16));
    }

    #[test]
    fn a_model_with_no_prices_reads_as_unknown_rather_than_free() {
        // A row of zeroes under a dollar sign says "this is free",
        // which is a different claim from "nobody has said what this
        // model costs".
        let view = preview(a_plan(100_000, 60_000), &model("m1", "host", "a-model"));

        assert!(!view.priced);
        assert_eq!(view.break_even_turns, None);
        assert_eq!(view.summary_cost_usd, 0.0);
    }

    #[test]
    fn a_blocked_plan_is_still_previewed_so_the_window_can_explain_it() {
        // The modal has to draw something for a conversation that is
        // not worth compacting, and "nothing happened" is not it.
        let blocked = CompactionPlan {
            blocked: Some(Blocked::NotWorthIt),
            ..a_plan(180_000, 2_000)
        };
        let view = preview(blocked, &priced_model());

        assert_eq!(view.plan.blocked, Some(Blocked::NotWorthIt));
        assert!(view.summary_cost_usd > 0.0, "and what it would have cost");
    }

    #[test]
    fn a_field_the_form_does_show_is_taken_as_sent_even_when_it_is_empty() {
        // The other half of the rule. Clearing the budget must clear it,
        // or "keep what is stored" becomes "nothing can be unset".
        let old = AgentSettings {
            budget_usd: Some(5.0),
            router: true,
            ..Default::default()
        };
        let next = merge(old, AgentSettings::default());

        assert_eq!(next.budget_usd, None);
        assert!(!next.router);
    }

    /// A configured atlas, as it is after somebody has filled the form in
    /// and the embedding test has written back the width it measured.
    fn configured_atlas() -> AtlasSettings {
        AtlasSettings {
            enabled: true,
            milvus_uri: "https://in03-abc.serverless.aws-eu-central-1.cloud.zilliz.com".into(),
            milvus_collection: "figy_atlas".into(),
            milvus_database: "db_abc".into(),
            milvus_username: "db_abc".into(),
            embed_dimensions: Some(1536),
            ..Default::default()
        }
    }

    #[test]
    fn the_keychain_is_asked_once_and_the_answer_kept_until_it_changes() {
        /*
          The Atlas panel polls `atlas_offered` every two seconds while
          it is open. Each uncached read is a keychain access, and a
          keychain access from a binary macOS does not recognise raises
          the system's "allow access" dialog — so under `tauri dev`,
          where every rebuild makes a new binary, the panel produced a
          dialog every two seconds that "Always Allow" could not stop.

          The sentinel below is an answer the keychain cannot produce.
          Getting it back proves the cache was consulted rather than
          the keychain.
        */
        let state = AgentState::default();
        *state.keys.lock().unwrap() = Some((true, true, Some("sentinel".into())));

        let (milvus, embedding, error) = stored_keys_cached(&state);
        assert!(milvus && embedding);
        assert_eq!(error.as_deref(), Some("sentinel"), "it went past the cache");

        // And a save, which is the one thing that can change the answer,
        // puts it back to asking.
        forget_stored_keys(&state);
        assert!(state.keys.lock().unwrap().is_none());
    }

    #[test]
    fn what_is_cached_about_a_credential_is_only_whether_it_exists() {
        // The type is the guarantee: two booleans and an error string.
        // A key cached here would be a key in memory for the life of the
        // process, which is the thing `secrets` exists to avoid.
        let state = AgentState::default();
        *state.keys.lock().unwrap() = Some((true, false, None));

        let held: Option<(bool, bool, Option<String>)> = state.keys.lock().unwrap().clone();
        let (milvus, embedding, error) = held.expect("some");
        assert!(milvus);
        assert!(!embedding);
        assert_eq!(error, None);
    }

    #[test]
    fn every_write_of_the_settings_points_the_tool_registry_at_them() {
        /*
          A source check, which is unusual, and is the shape this bug has.

          The defect was an omission rather than a wrong value. `atlas_save`
          wrote a complete, working configuration to the file and to the
          cache and never told the registry, so the Tools screen listed 28
          tools with no `atlas_search` among them while the file, the form
          and the keychain all agreed the feature was on. Nothing about the
          written settings is wrong in that state, so no assertion about
          values can see it.

          Nor can a test that exercises it: the switch is a process global
          that `tools::tests` reads twice to assert the default, so a test
          that stored into it would race them and break those.

          What is left is the property that actually holds the bug shut —
          every path that changes the configuration goes through
          `write_settings`, so the call belongs in `write_settings` and
          has to stay there. Move it back out to the callers and this
          fails, which is the whole point.
        */
        let source = include_str!("agent.rs");
        let body = source
            .split_once("fn write_settings(")
            .expect("write_settings is still the one place the settings are written")
            .1;
        // To the end of the function: the next item at the left margin.
        let body = &body[..body.find("\n}").map(|end| end + 2).unwrap_or(body.len())];

        assert!(
            body.contains("offer_atlas_search"),
            "write_settings no longer tells the tool registry what it wrote. \
             A saved atlas configuration would be absent from the model's \
             tool list, with nothing wrong on screen to say so."
        );
    }

    #[test]
    fn asking_whether_a_key_exists_never_asks_what_it_is() {
        /*
          Also a source check, and for the same reason as the one above:
          the bug is invisible in the values.

          `stored_keys` wants two booleans, and `secrets::read` answers
          them — correctly, every time. What the correct answer costs on
          macOS is the system's "wants to use your confidential
          information" panel, because returning the data of a keychain
          item is what makes the OS walk the item's access list, and a
          binary that was rebuilt is not on it. The settings panel polls
          this every two seconds.

          So the property is about which question is asked, not about the
          answer, and nothing in the returned tuple can tell them apart.
        */
        let source = include_str!("agent.rs");
        let body = source
            .split_once("fn stored_keys()")
            .expect("stored_keys is still what the window's form asks")
            .1;
        let body = &body[..body.find("\n}").map(|end| end + 2).unwrap_or(body.len())];

        assert!(
            body.contains("secrets::exists"),
            "stored_keys has stopped using the quiet question"
        );
        assert!(
            !body.contains("secrets::read"),
            "stored_keys reads the keys to find out whether they are there. \
             On macOS that is a password panel every time the Atlas settings \
             tab polls, which is every two seconds."
        );
    }
}
