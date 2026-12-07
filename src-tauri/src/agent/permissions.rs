//! Standing rules about what the agent may touch, above the session's own.
//!
//! `policy.rs` answers "what happens to a `write` in plan mode" — a question
//! about *classes* of tool, decided by a mode somebody is holding right now.
//! This answers a different one: "may it read `.env`, ever, in this project".
//! A rule here is written once and outlives the session, the window and the
//! application.
//!
//! A rule is a tool, a glob and an effect, which is the shape people already
//! know from Claude Code's `permissions`:
//!
//! ```text
//! deny   Read(.env*)
//! deny   Read(**/*.pem)
//! ask    Bash(rm:*)
//! allow  Bash(npm run test:*)
//! ```
//!
//! ## Three levels, and the order is the point
//!
//! 1. **The built-in list, in code.** `.env`, private keys, certificates,
//!    `.figy/`. Not editable and not overridable — see [`built_in_denial`] for
//!    why that is a deliberate ceiling rather than an oversight.
//! 2. **The project's rules**, stored against its root.
//! 3. **The global rules**, which apply to every project.
//!
//! A project that has anything to say settles the matter; the global rules are
//! consulted only when it does not. That is what makes a global `ask Bash(*)`
//! something a single trusted repository can opt out of, rather than a setting
//! you have to keep toggling.
//!
//! ## Within one level, the strictest wins
//!
//! Two rules in the same scope can both match. Rather than ordering them —
//! which means a list nobody can read and a bug nobody can see — `deny` beats
//! `ask` beats `allow`. It follows that `deny Read(**)` cannot be carved out
//! with `allow Read(docs/**)` *at the same level*: carve it out at the project
//! level instead, which is what the levels are for.
//!
//! ## What a rule cannot do
//!
//! An `allow` does not override the permission mode. It is read as "do not ask
//! me about this", which in plan mode still means nothing is written — a mode
//! somebody is holding down is a live decision, and a live decision beats a
//! stored one. `deny` is absolute in every mode, because the whole value of
//! writing one down is that you stop having to think about it.

use std::path::Path;

use globset::{GlobBuilder, GlobMatcher};
use serde::{Deserialize, Serialize};

/* ─── The built-in floor ─────────────────────────────────────────────────── */

/// Filenames that are somebody's credentials, whatever else is true of them.
///
/// The list is the atlas's, which has been in `FIGY-ATLAS.md` since the
/// indexer was written, and it lives here now because the indexer was never
/// the only thing that should have had it: the atlas would not embed your
/// `.env` while the agent would happily read it into a request and send it to
/// whichever provider was selected.
///
/// Deliberately short and deliberately crude. Every entry is a filename people
/// actually use, and a clever pattern that misses one is worse than a blunt
/// one that catches too much — the cost of a false positive is a file the
/// model asks you to paste, and the cost of a miss is a key in somebody's
/// training set.
pub fn is_secret(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if is_template(&lower) {
        return false;
    }
    lower.starts_with(".env")
        || lower.starts_with("id_rsa")
        || lower.starts_with("id_ed25519")
        || lower.starts_with("credentials")
        || lower.ends_with(".pem")
        || lower.ends_with(".key")
        || lower.ends_with(".p12")
        || lower.ends_with(".pfx")
        || lower.ends_with(".keystore")
}

/// Words that mean "this one is the blank to copy, not the filled-in copy".
///
/// `.env.example` is committed on purpose. It is a list of variable *names*
/// with the values taken out — the one file that says what a project expects
/// without saying any of it — and refusing it was a false positive with a
/// real cost: the agent could not read what needed configuring, and could
/// not add a variable to the template when it added one to the code.
///
/// Four words, and all four are conventions rather than guesses: a file
/// called `.env.example` that holds a live key is a mistake somebody has
/// already made in public, because that file is in their repository.
const TEMPLATE_WORDS: &[&str] = &["example", "sample", "template", "dist"];

/// Whether any dot-separated part of the name is one of [`TEMPLATE_WORDS`].
///
/// By part rather than by suffix, so `.env.example`, `example.env` and
/// `.env.example.local` all read the same way — people write all three, and
/// a rule that caught one of them would be a rule nobody could predict.
fn is_template(lower: &str) -> bool {
    lower.split('.').any(|part| TEMPLATE_WORDS.contains(&part))
}

/// Directories whose contents are the application's own, not the project's.
///
/// `.figy/` is where this app keeps what it knows about a repository. The
/// model has no business reading it and a great deal of reason not to: it is
/// where configuration goes, and configuration is where credentials end up
/// however firmly anybody intends otherwise.
const PRIVATE_DIRS: &[&str] = &[".figy"];

/// Why this path is refused, or `None` if the built-in list has no opinion.
///
/// A sentence rather than a bool, because it is handed to the model as the
/// tool's result and a model told only "denied" tries the same thing by
/// another route — `grep` after `read`, `bash: cat` after `grep`.
///
/// **Not overridable by a stored rule, at any level.** This is the one place
/// the design says "no" rather than "ask", and it is the right place for it:
/// every path to this file is a path where a credential would have gone into
/// a request to somebody else's server, and no settings screen is worth that.
/// A project that genuinely needs the file open can still have it pasted in,
/// which is a decision made per file, by hand, in the moment.
pub fn built_in_denial(path: &str) -> Option<String> {
    let parts = Path::new(path);

    for component in parts.components() {
        let piece = component.as_os_str().to_string_lossy();
        if PRIVATE_DIRS.iter().any(|dir| piece.eq_ignore_ascii_case(dir)) {
            return Some(format!(
                "`{piece}/` is Figylo's own folder for this project and is never read. \
                 If you need something from it, ask the person to paste it."
            ));
        }
    }

    let name = parts
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());

    is_secret(&name).then(|| {
        format!(
            "`{name}` holds credentials, and is never read — that rule is built in and \
             cannot be switched off. Work from the code that reads it: the variable \
             names are in the source, and the person can tell you a value if one \
             genuinely matters."
        )
    })
}

/* ─── A rule ─────────────────────────────────────────────────────────────── */

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Effect {
    /// Run it without asking — but see the module header: this is "do not ask
    /// me", not "do it whatever the mode says".
    Allow,
    /// Put the card up, even for a class that is normally silent.
    Ask,
    /// Refuse, in every mode.
    Deny,
}

impl Effect {
    pub fn as_str(self) -> &'static str {
        match self {
            Effect::Allow => "allow",
            Effect::Ask => "ask",
            Effect::Deny => "deny",
        }
    }

    /// Anything unrecognised reads as `ask`.
    ///
    /// The safe direction for a value from a database written by a newer
    /// version: a rule somebody wrote means *something*, and asking is the
    /// reading that cannot silently do the wrong thing in either direction.
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "allow" => Effect::Allow,
            "deny" => Effect::Deny,
            _ => Effect::Ask,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rule {
    /// `0` for a rule that has not been stored yet.
    #[serde(default)]
    pub id: i64,
    /// A tool's name — `read`, `bash`, `write` — or `*` for every tool.
    pub tool: String,
    /// A glob, matched against what the call is *about*: the path for a file
    /// tool, the command line for `bash`.
    pub pattern: String,
    pub effect: Effect,
    /// The user's own words about why. Shown in the list, never used to match.
    #[serde(default)]
    pub note: Option<String>,
}

/// One reading of a pattern, used both to match and to validate.
///
/// `path_like` is the whole of the difference between the two kinds of
/// subject, and getting it wrong is silent in both directions.
///
/// For a **path** it is on, so `*` stops at a `/` and `**` does not. Off —
/// `globset`'s default — `*.ts` would match `src/deep/a.ts`, and somebody
/// writing `allow Read(*.ts)` for the files at the top of their project would
/// have quietly allowed the whole tree.
///
/// For a **command** it is off, because a command line is not a path and the
/// slashes in it are arguments. On, a global `ask Bash(*)` would fail to
/// match `rm -rf /` — the one command anybody writes that rule for.
///
/// `None` is a pattern that will not compile. Both callers treat that as
/// matching nothing; `Rules::add` refuses it outright so it never reaches
/// the list in the first place.
fn compile(pattern: &str, path_like: bool) -> Option<GlobMatcher> {
    GlobBuilder::new(pattern)
        .literal_separator(path_like)
        .build()
        .ok()
        .map(|glob| glob.compile_matcher())
}

impl Rule {
    /// Whether this rule is about `tool` at all.
    fn covers_tool(&self, tool: &str) -> bool {
        let named = self.tool.trim();
        named == "*" || named.eq_ignore_ascii_case(tool)
    }

    /// The compiled glob, or `None` if the pattern will not compile.
    ///
    /// A pattern that does not compile matches nothing rather than
    /// everything. Both readings are defensible for a `deny` and only one of
    /// them is defensible for an `allow`, and a rule that silently allowed
    /// every call because of a stray bracket is the worse failure.
    fn matcher(&self, path_like: bool) -> Option<GlobMatcher> {
        compile(self.pattern.trim(), path_like)
    }

    /// Whether this rule speaks to a call about any of `subjects`.
    ///
    /// Several subjects because one call has more than one true name: `read`
    /// is given `/Users/me/app/src/x.ts` and the rule is far more likely to
    /// say `src/**`. The caller supplies both and a match on either counts.
    pub fn matches(&self, tool: &str, subjects: &[&str]) -> bool {
        if !self.covers_tool(tool) {
            return false;
        }
        let Some(matcher) = self.matcher(is_path_tool(tool)) else {
            return false;
        };
        subjects
            .iter()
            .any(|subject| !subject.is_empty() && matcher.is_match(subject))
    }
}

/* ─── The answer ─────────────────────────────────────────────────────────── */

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Refuse, and tell the model this sentence.
    Deny(String),
    /// Ask, whatever the class would normally do.
    Ask,
    /// Do not ask about this one.
    Allow,
    /// No rule matched. The mode decides, exactly as it did before any of
    /// this existed.
    NoOpinion,
}

/// What the rules say about one call.
///
/// Pure, and that is the point: "would this have been allowed?" is a question
/// worth being able to answer in a test rather than by watching something
/// happen that you did not expect.
///
/// `subjects` are the names this call could be known by — for a path, both the
/// absolute form and the one relative to the project root; for `bash`, the
/// command. Empty strings are ignored, so a caller with only one need not
/// think about it.
pub fn consult(
    tool: &str,
    subjects: &[&str],
    project: &[Rule],
    global: &[Rule],
) -> Verdict {
    if let Some(why) = floor(tool, subjects) {
        return Verdict::Deny(why);
    }

    // The project settles it if it has anything at all to say, so a single
    // repository can be looser than the global default and not only stricter.
    match strictest(tool, subjects, project) {
        Verdict::NoOpinion => strictest(tool, subjects, global),
        settled => settled,
    }
}

/// The built-in refusal for this call, if there is one.
///
/// Split out of [`consult`] and called separately by the turn loop, which is
/// not belt and braces — it is the difference between a floor and a
/// convention. [`consult`] is reached through the `Approver` trait, and a
/// trait is something an implementation can decline to override: the first
/// test written against this found exactly that, a test approver that said
/// yes to everything and never consulted a rule, which meant the `.env` the
/// floor exists to refuse was read. Enforcement that an implementor can
/// forget is enforcement that will be forgotten.
///
/// Only paths. A *command* that mentions `.env` is a command, and commands
/// are asked about already; treating one as a path would refuse
/// `grep -r SECRET .`.
pub fn floor(tool: &str, subjects: &[&str]) -> Option<String> {
    if !is_path_tool(tool) {
        return None;
    }
    subjects
        .iter()
        .filter(|subject| !subject.is_empty())
        .find_map(|subject| built_in_denial(subject))
}

/// The strictest matching rule in one scope. See the module header.
fn strictest(tool: &str, subjects: &[&str], rules: &[Rule]) -> Verdict {
    let mut found: Option<Effect> = None;

    for rule in rules {
        if !rule.matches(tool, subjects) {
            continue;
        }
        found = Some(match (found, rule.effect) {
            (Some(Effect::Deny), _) | (_, Effect::Deny) => Effect::Deny,
            (Some(Effect::Ask), _) | (_, Effect::Ask) => Effect::Ask,
            _ => Effect::Allow,
        });
        if found == Some(Effect::Deny) {
            break;
        }
    }

    match found {
        Some(Effect::Deny) => Verdict::Deny(
            "A permission rule in this project refuses this. Tell the person what you \
             were trying to do and why, and let them decide whether to change it — \
             the list is under /permissions."
                .to_string(),
        ),
        Some(Effect::Ask) => Verdict::Ask,
        Some(Effect::Allow) => Verdict::Allow,
        None => Verdict::NoOpinion,
    }
}

/// Whether this tool's subject is a path, and so whether the built-in list
/// applies to it.
///
/// Named rather than derived from [`crate::agent::tools::Class`], which groups
/// by what a tool does to the world: `bash` and `read` are different classes
/// and `write` and `delete` are the same one, but what decides this is whether
/// the argument is a filename.
pub fn is_path_tool(tool: &str) -> bool {
    matches!(
        tool,
        "read" | "write" | "edit" | "ls" | "glob" | "grep" | "delete" | "move"
    )
}

/// Every tool a rule may name, for the pickers in both settings screens.
///
/// `*` first, because "everything" is the rule people write when they are
/// locking something down and the one they most often want.
pub const RULE_TOOLS: &[&str] = &[
    "*", "read", "write", "edit", "delete", "move", "ls", "glob", "grep", "bash",
    "search_web", "fetch_url", "task",
];

/* ─── Where they are kept ────────────────────────────────────────────────── */

/// The rules, in the same SQLite file as the conversations and the ledger.
///
/// A table rather than a file beside `FIGY.md`, which is the other obvious
/// place and the wrong one. Rules are edited from two screens and read on
/// every tool call, so the thing that matters is that there is exactly one
/// copy and that writing to it is atomic — not that it is diffable. (The
/// project's *instructions* are a different matter and stay in `FIGY.md`,
/// precisely because they should be reviewable in `git log`.)
///
/// `scope` is the discriminator and it is a path or the word `global`. A root
/// cannot be called `global`, so the two can never collide.
pub struct Rules {
    connection: std::sync::Mutex<rusqlite::Connection>,
}

/// What the global rules are filed under. See [`Rules`].
pub const GLOBAL: &str = "global";

/* ─── What a new installation starts with ───────────────────────────────── */

/// The global rules a fresh store is given, and why they are rules rather
/// than more code in [`built_in_denial`].
///
/// The floor covers the *file* tools. `read`, `write`, `edit`, `ls`, `glob`,
/// `grep`, `delete` and `move` all take a path, and a path can be checked
/// against a list of filenames — so `.env`, at any depth, under any name
/// beginning `.env`, is already refused to every one of them.
///
/// `bash` takes a command line, and the floor deliberately does not read one
/// as a path: it would have to refuse `grep -r SECRET .`. That is the right
/// call there and it leaves the obvious way in. `cat .env` reads the file the
/// floor exists to protect, through the one tool the floor does not look at.
///
/// So these close that route as rules — in the list, in plain sight, and
/// removable by somebody who means it. Writing them as data rather than as a
/// second floor is the honest shape, because unlike the floor they are a
/// judgement call: the pattern is matched against a whole command line, so it
/// will refuse a command that names `.env` for an innocent reason, and the
/// person who hits that can delete the row.
const SEEDED_RULES: &[(&str, Effect, &str)] = &[
    (
        "*.env*",
        Effect::Deny,
        "The file tools already refuse `.env` at any depth. This is the same rule for the \
         shell, which would otherwise reach it with `cat`. Blunter than they are: it \
         matches the whole command, so it stops `cat .env.example` too, which `read` \
         allows.",
    ),
    (
        "*{id_rsa,id_ed25519,.pem,.key,.p12,.pfx,.keystore}*",
        Effect::Deny,
        "Private keys and certificates — the same list the file tools use.",
    ),
    (
        "*.figy/*",
        Effect::Deny,
        "Figylo's own folder for a project, where its configuration lives.",
    ),
    (
        "*rm -rf*",
        Effect::Ask,
        "A recursive delete does not go to the trash, so this one is always worth reading.",
    ),
];

/// The name the seed is recorded under once it has been applied.
///
/// Versioned so a later release can add a second batch without putting back
/// the rows somebody has already deleted — which is the whole reason this is
/// recorded at all. A seed that reappears every launch is not a default, it
/// is a setting that will not stay changed.
const SEED: &str = "shell-secrets-1";

impl Rules {
    pub fn open(path: &Path) -> Result<Self, String> {
        let store =
            Self::from_connection(rusqlite::Connection::open(path).map_err(|e| e.to_string())?)?;
        // A seed that will not write is not a reason to have no rules at all:
        // refusing to open here would lose the ones already in the file, and
        // "no rules" is the permissive answer, not the safe one.
        if let Err(why) = store.seed() {
            log::warn!("permissions: the starting rules were not written: {why}");
        }
        Ok(store)
    }

    /// Bare, and that is the point: a test store holds what its test put in
    /// it, not what an installation would have been given.
    pub fn in_memory() -> Result<Self, String> {
        Self::from_connection(rusqlite::Connection::open_in_memory().map_err(|e| e.to_string())?)
    }

    fn from_connection(connection: rusqlite::Connection) -> Result<Self, String> {
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE IF NOT EXISTS permissions (
                   id         INTEGER PRIMARY KEY AUTOINCREMENT,
                   scope      TEXT    NOT NULL,
                   tool       TEXT    NOT NULL,
                   pattern    TEXT    NOT NULL,
                   effect     TEXT    NOT NULL,
                   note       TEXT,
                   created_at INTEGER NOT NULL,
                   UNIQUE(scope, tool, pattern)
                 );
                 CREATE INDEX IF NOT EXISTS permissions_by_scope
                   ON permissions(scope);
                 CREATE TABLE IF NOT EXISTS permission_seeds (
                   name       TEXT PRIMARY KEY,
                   applied_at INTEGER NOT NULL
                 );",
            )
            .map_err(|e| format!("The permission rules would not open: {e}"))?;
        Ok(Self {
            connection: std::sync::Mutex::new(connection),
        })
    }

    /// Writes [`SEEDED_RULES`] into the global scope, once ever.
    ///
    /// The marker is written in the same transaction as the rows, so a crash
    /// half way through does not leave an installation with two of the four
    /// and no way back to the rest.
    fn seed(&self) -> Result<(), String> {
        let mut guard = self.connection.lock().map_err(|e| e.to_string())?;
        let transaction = guard.transaction().map_err(|e| e.to_string())?;

        let applied: i64 = transaction
            .query_row(
                "SELECT COUNT(*) FROM permission_seeds WHERE name = ?1",
                rusqlite::params![SEED],
                |row| row.get(0),
            )
            .map_err(|e| e.to_string())?;
        if applied > 0 {
            return Ok(());
        }

        let at = now_ms();
        for (pattern, effect, note) in SEEDED_RULES {
            transaction
                .execute(
                    "INSERT OR IGNORE INTO permissions
                       (scope, tool, pattern, effect, note, created_at)
                     VALUES (?1, 'bash', ?2, ?3, ?4, ?5)",
                    rusqlite::params![GLOBAL, pattern, effect.as_str(), note, at],
                )
                .map_err(|e| format!("The starting rules could not be written: {e}"))?;
        }
        transaction
            .execute(
                "INSERT INTO permission_seeds (name, applied_at) VALUES (?1, ?2)",
                rusqlite::params![SEED, at],
            )
            .map_err(|e| e.to_string())?;

        transaction.commit().map_err(|e| e.to_string())
    }

    /// Every rule in one scope, oldest first.
    pub fn list(&self, scope: &str) -> Result<Vec<Rule>, String> {
        let guard = self.connection.lock().map_err(|e| e.to_string())?;
        let mut statement = guard
            .prepare(
                "SELECT id, tool, pattern, effect, note FROM permissions
                 WHERE scope = ?1 ORDER BY created_at, id",
            )
            .map_err(|e| e.to_string())?;

        let rows = statement
            .query_map(rusqlite::params![scope], |row| {
                Ok(Rule {
                    id: row.get(0)?,
                    tool: row.get(1)?,
                    pattern: row.get(2)?,
                    effect: Effect::parse(&row.get::<_, String>(3)?),
                    note: row.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;

        rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
    }

    /// Adds a rule, or changes the effect of one already written.
    ///
    /// Upsert rather than insert, because the same tool and pattern twice is
    /// not two rules — it is somebody changing their mind, and a second row
    /// would leave the old effect in the list to be read and believed.
    pub fn add(&self, scope: &str, rule: &Rule) -> Result<(), String> {
        let pattern = rule.pattern.trim();
        if pattern.is_empty() {
            return Err("A rule needs a pattern — `*` if you mean everything.".into());
        }
        if compile(pattern, true).is_none() {
            return Err(format!(
                "`{pattern}` is not a pattern this can match with. Use `*` for one \
                 level and `**` for any depth."
            ));
        }

        let guard = self.connection.lock().map_err(|e| e.to_string())?;
        guard
            .execute(
                "INSERT INTO permissions (scope, tool, pattern, effect, note, created_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT(scope, tool, pattern)
                 DO UPDATE SET effect = excluded.effect, note = excluded.note",
                rusqlite::params![
                    scope,
                    rule.tool.trim(),
                    pattern,
                    rule.effect.as_str(),
                    rule.note.as_deref().map(str::trim).filter(|n| !n.is_empty()),
                    now_ms(),
                ],
            )
            .map_err(|e| format!("The rule could not be saved: {e}"))?;
        Ok(())
    }

    /// Removing a rule that is already gone is not a failure: two windows
    /// can have the same list open.
    pub fn remove(&self, id: i64) -> Result<(), String> {
        let guard = self.connection.lock().map_err(|e| e.to_string())?;
        guard
            .execute("DELETE FROM permissions WHERE id = ?1", rusqlite::params![id])
            .map_err(|e| format!("The rule could not be removed: {e}"))?;
        Ok(())
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(tool: &str, pattern: &str, effect: Effect) -> Rule {
        Rule {
            id: 0,
            tool: tool.into(),
            pattern: pattern.into(),
            effect,
            note: None,
        }
    }

    #[test]
    fn the_built_in_list_catches_the_dotenv_nobody_ignored() {
        // The dangerous case is never the one in `.gitignore`.
        assert!(built_in_denial("/app/.env").is_some());
        assert!(built_in_denial(".env.local").is_some());
        assert!(built_in_denial("config/.env.production").is_some());
        assert!(built_in_denial("/home/me/.ssh/id_rsa").is_some());
        assert!(built_in_denial("certs/server.pem").is_some());
        assert!(built_in_denial("app.keystore").is_some());

        assert!(built_in_denial("src/env.ts").is_none(), "not every env is a secret");
    }

    #[test]
    fn the_template_beside_a_dotenv_is_not_the_dotenv() {
        // `.env.example` is committed on purpose: it is the variable names
        // with the values taken out. Refusing it cost the agent the one file
        // that says what a project expects.
        for name in [
            ".env.example",
            ".env.sample",
            ".env.template",
            ".env.dist",
            "example.env",
            "config/.env.example",
            "certs/server.pem.example",
        ] {
            assert!(built_in_denial(name).is_none(), "{name} is a template, not a secret");
        }

        // And the carve-out is a word, not a substring.
        assert!(built_in_denial(".env.examples-old").is_some());
        assert!(built_in_denial(".env.distributed").is_some());
        assert!(built_in_denial(".env.production").is_some());
        assert!(built_in_denial("README.md").is_none());
        assert!(built_in_denial("src/environment/config.ts").is_none());
    }

    #[test]
    fn the_apps_own_folder_is_refused_at_any_depth() {
        assert!(built_in_denial(".figy/rules.json").is_some());
        assert!(built_in_denial("/Users/me/app/.figy/anything").is_some());
        assert!(built_in_denial("src/.figy/x").is_some());
        assert!(built_in_denial("src/figy/x").is_none(), "only the dotted one");
    }

    #[test]
    fn no_stored_rule_can_open_the_built_in_floor() {
        // The whole claim of `built_in_denial`'s doc comment, asserted. If
        // this ever passes an `Allow` back, a settings screen has become a
        // way to post somebody's keys to a provider.
        let open = vec![rule("*", "**", Effect::Allow), rule("read", ".env", Effect::Allow)];
        assert!(matches!(
            consult("read", &["/app/.env", ".env"], &open, &open),
            Verdict::Deny(_)
        ));
    }

    #[test]
    fn a_command_that_mentions_a_secret_is_still_only_a_command() {
        // `bash` is asked about by the mode already, and the built-in list is
        // about filenames. Treating a command as a path would refuse
        // `grep -r SECRET .` and every `cat` of a file with a long name.
        assert_eq!(consult("bash", &["cat .env"], &[], &[]), Verdict::NoOpinion);
    }

    #[test]
    fn the_project_has_the_last_word_over_the_global_rules() {
        let global = vec![rule("bash", "*", Effect::Ask)];
        let project = vec![rule("bash", "npm *", Effect::Allow)];

        assert_eq!(
            consult("bash", &["npm test"], &project, &global),
            Verdict::Allow,
            "a repository you trust can be looser than the default"
        );
        assert_eq!(
            consult("bash", &["rm -rf /"], &project, &global),
            Verdict::Ask,
            "and the default still covers what the project did not mention"
        );
    }

    #[test]
    fn within_one_scope_the_strictest_rule_wins() {
        let rules = vec![
            rule("read", "src/**", Effect::Allow),
            rule("read", "src/keys/**", Effect::Deny),
        ];
        assert!(matches!(
            consult("read", &["src/keys/a.ts"], &rules, &[]),
            Verdict::Deny(_)
        ));
        assert_eq!(consult("read", &["src/a.ts"], &rules, &[]), Verdict::Allow);
    }

    #[test]
    fn a_rule_matches_the_path_by_either_of_its_names() {
        // The model passes an absolute path and nobody writes rules that way.
        let rules = vec![rule("read", "secrets/**", Effect::Deny)];
        assert!(matches!(
            consult("read", &["/Users/me/app/secrets/a.txt", "secrets/a.txt"], &rules, &[]),
            Verdict::Deny(_)
        ));
    }

    #[test]
    fn a_star_rule_covers_every_tool_and_a_named_one_does_not() {
        let rules = vec![rule("*", "vendor/**", Effect::Deny)];
        assert!(matches!(consult("read", &["vendor/x"], &rules, &[]), Verdict::Deny(_)));
        assert!(matches!(consult("write", &["vendor/x"], &rules, &[]), Verdict::Deny(_)));

        let only_read = vec![rule("read", "vendor/**", Effect::Deny)];
        assert_eq!(consult("write", &["vendor/x"], &only_read, &[]), Verdict::NoOpinion);
    }

    #[test]
    fn a_pattern_that_will_not_compile_matches_nothing() {
        // And in particular does not match everything, which is the reading
        // that would turn one typo into a blanket allow.
        let broken = vec![rule("read", "src/[", Effect::Allow)];
        assert_eq!(consult("read", &["src/a.ts"], &broken, &[]), Verdict::NoOpinion);
    }

    #[test]
    fn in_a_path_a_star_does_not_cross_a_slash_but_a_double_star_does() {
        let shallow = vec![rule("read", "*.ts", Effect::Deny)];
        assert_eq!(consult("read", &["src/a.ts"], &shallow, &[]), Verdict::NoOpinion);
        assert!(matches!(consult("read", &["a.ts"], &shallow, &[]), Verdict::Deny(_)));

        let deep = vec![rule("read", "**/*.ts", Effect::Deny)];
        assert!(matches!(consult("read", &["src/a.ts"], &deep, &[]), Verdict::Deny(_)));
    }

    #[test]
    fn in_a_command_a_star_crosses_everything() {
        // The slashes in a command line are arguments, not a hierarchy. A
        // global `ask Bash(*)` that could not match `rm -rf /` would miss
        // the one command people write that rule for.
        let catch_all = vec![rule("bash", "*", Effect::Ask)];
        assert_eq!(consult("bash", &["rm -rf /"], &[], &catch_all), Verdict::Ask);
        assert_eq!(consult("bash", &["npm test"], &[], &catch_all), Verdict::Ask);

        let prefix = vec![rule("bash", "git push*", Effect::Deny)];
        assert!(matches!(
            consult("bash", &["git push origin main --force"], &prefix, &[]),
            Verdict::Deny(_)
        ));
        assert_eq!(consult("bash", &["git status"], &prefix, &[]), Verdict::NoOpinion);
    }

    #[test]
    fn an_unknown_effect_from_a_newer_version_reads_as_ask() {
        assert_eq!(Effect::parse("allow"), Effect::Allow);
        assert_eq!(Effect::parse("DENY"), Effect::Deny);
        assert_eq!(Effect::parse("confirm-twice"), Effect::Ask);
        assert_eq!(Effect::parse(""), Effect::Ask);
    }

    /* ─── The store ──────────────────────────────────────────────────── */

    #[test]
    fn a_scope_only_ever_sees_its_own_rules() {
        let rules = Rules::in_memory().unwrap();
        rules.add("/a", &rule("read", "a/**", Effect::Deny)).unwrap();
        rules.add("/b", &rule("read", "b/**", Effect::Deny)).unwrap();
        rules.add(GLOBAL, &rule("bash", "*", Effect::Ask)).unwrap();

        assert_eq!(rules.list("/a").unwrap().len(), 1);
        assert_eq!(rules.list("/a").unwrap()[0].pattern, "a/**");
        assert_eq!(rules.list(GLOBAL).unwrap().len(), 1);
        assert_eq!(rules.list("/never-used").unwrap().len(), 0);
    }

    /// A store on disk, since the seed is deliberately not in `in_memory`.
    fn on_disk(name: &str) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!("figy-seed-{name}-{}.sqlite", now_ms()));
        let _ = std::fs::remove_file(&path);
        path
    }

    #[test]
    fn a_new_installation_already_refuses_a_dotenv_through_the_shell() {
        let path = on_disk("fresh");
        let global = Rules::open(&path).unwrap().list(GLOBAL).unwrap();

        assert_eq!(global.len(), SEEDED_RULES.len());
        assert!(global.iter().all(|r| r.tool == "bash" && r.note.is_some()));

        // The point of the seed, in the cases it exists for: the file tools
        // are already covered, and these are the ways round them.
        for command in [
            "cat .env",
            "cp src/.env.local /tmp/x",
            "cat deploy/keys/id_rsa",
            "openssl x509 -in certs/server.pem",
            "cat .figy/atlas.json",
        ] {
            assert!(
                matches!(consult("bash", &[command], &[], &global), Verdict::Deny(_)),
                "`{command}` should be refused by the starting rules"
            );
        }

        assert_eq!(consult("bash", &["rm -rf build"], &[], &global), Verdict::Ask);
        assert_eq!(consult("bash", &["npm run build"], &[], &global), Verdict::NoOpinion);
    }

    #[test]
    fn a_seeded_rule_somebody_deleted_stays_deleted() {
        // A default that comes back every launch is not a default; it is a
        // setting that will not stay changed.
        let path = on_disk("deleted");

        let rules = Rules::open(&path).unwrap();
        let first = rules.list(GLOBAL).unwrap();
        rules.remove(first[0].id).unwrap();
        rules.add(GLOBAL, &rule("bash", "*mine*", Effect::Ask)).unwrap();
        drop(rules);

        let again = Rules::open(&path).unwrap().list(GLOBAL).unwrap();
        assert_eq!(again.len(), SEEDED_RULES.len());
        assert!(again.iter().any(|r| r.pattern == "*mine*"));
        assert!(again.iter().all(|r| r.pattern != first[0].pattern));
    }

    #[test]
    fn writing_the_same_rule_twice_changes_it_rather_than_doubling_it() {
        // Two rows for one pattern would leave the old effect in the list,
        // where it would be read and believed.
        let rules = Rules::in_memory().unwrap();
        rules.add("/a", &rule("read", "src/**", Effect::Allow)).unwrap();
        rules.add("/a", &rule("read", "src/**", Effect::Deny)).unwrap();

        let stored = rules.list("/a").unwrap();
        assert_eq!(stored.len(), 1);
        assert_eq!(stored[0].effect, Effect::Deny);
    }

    #[test]
    fn a_rule_survives_the_round_trip_with_its_note() {
        let rules = Rules::in_memory().unwrap();
        let mut written = rule("bash", "terraform *", Effect::Ask);
        written.note = Some("  it touches production  ".into());
        rules.add("/a", &written).unwrap();

        let read_back = &rules.list("/a").unwrap()[0];
        assert_eq!(read_back.effect, Effect::Ask);
        assert_eq!(read_back.note.as_deref(), Some("it touches production"));
        assert!(read_back.id > 0, "a stored rule has an id to remove it by");
    }

    #[test]
    fn a_pattern_is_refused_at_the_door_rather_than_stored_and_ignored() {
        // The alternative is a rule that sits in the list looking like it
        // works. `matcher` already declines to match on a bad pattern, so
        // without this the list is the only thing that would ever say so —
        // and it would say nothing.
        let rules = Rules::in_memory().unwrap();
        assert!(rules.add("/a", &rule("read", "src/[", Effect::Deny)).is_err());
        assert!(rules.add("/a", &rule("read", "   ", Effect::Deny)).is_err());
        assert_eq!(rules.list("/a").unwrap().len(), 0);
    }

    #[test]
    fn removing_a_rule_that_is_already_gone_is_not_a_failure() {
        let rules = Rules::in_memory().unwrap();
        rules.add("/a", &rule("read", "src/**", Effect::Deny)).unwrap();
        let id = rules.list("/a").unwrap()[0].id;

        rules.remove(id).unwrap();
        rules.remove(id).unwrap();
        assert_eq!(rules.list("/a").unwrap().len(), 0);
    }
}
