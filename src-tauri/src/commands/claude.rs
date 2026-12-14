//! The few things the Claude window needs from the host, and nothing else.
//!
//! Deliberately thin. The window runs the `claude` CLI in a pty like any other
//! program, so there is no protocol here, no process management and no state —
//! `commands/terminal.rs` already owns all of that. What is left is the
//! questions TypeScript cannot answer for itself:
//!
//! 1. **Is Claude Code installed, and where?** Answered through `spawn.rs`,
//!    which already knows how to find a tool the user installed from a GUI
//!    process whose `PATH` is not theirs. That module exists because language
//!    servers had the same problem; a second copy of it would have been the
//!    wrong thing to add.
//! 2. **What was this conversation about?** Answered by reading the first user
//!    message out of the transcript the CLI writes. Decoration, and treated as
//!    such: every failure path returns `None`.
//! 3. **Which conversation was that in?** The same transcripts, read for a
//!    word rather than for their opening line. It is here rather than in the
//!    window because the files are on disk and can be large: a search is one
//!    bounded pass over them in Rust, and what crosses to TypeScript is the
//!    handful of rows that matched.

use std::collections::HashMap;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime};

use serde::Serialize;

use crate::spawn;

/// How long `claude --version` gets before we stop waiting for it.
///
/// It is a fast call — but it is also the *first* time the binary is executed,
/// which on a cold page cache and a network-mounted home directory is not
/// instant. Generous enough not to fail spuriously, short enough that a hung
/// binary doesn't leave the window with a spinner forever.
const VERSION_TIMEOUT: Duration = Duration::from_secs(5);

/// How much of a transcript is read looking for the first user message.
///
/// The opening entries are a summary and the session's metadata, so the message
/// is usually within the first few lines; a bounded read means a transcript of
/// any size costs the same.
const TRANSCRIPT_SCAN_LINES: usize = 40;

/// A tab title is a title, not a paragraph.
const TITLE_CHARS: usize = 80;

/// How much of one transcript a search will read.
///
/// A conversation that ran for a day with a large codebase in it is tens of
/// megabytes, nearly all of it tool output nobody is searching for. The cap is
/// what keeps a folder of them from turning one keystroke into a disk scan;
/// what is past it is the end of a long conversation, and the window says the
/// list is the best twenty rather than claiming to be exhaustive.
const SEARCH_BYTES: usize = 4 * 1024 * 1024;

/// How many transcripts one search will open, newest first.
const SEARCH_FILES: usize = 200;

/// A snippet is one line of what was said, not a paragraph of it.
const SNIPPET_CHARS: usize = 150;

/// The shortest query worth reading a folder for.
///
/// One character matches everything and answers nothing, and it would do it
/// while somebody is still typing the second one.
const MIN_QUERY_CHARS: usize = 2;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeProbe {
    pub found: bool,
    /// The absolute path that would be spawned. Shown in the not-found state
    /// too, where it is `None` and the message has to say what was searched.
    pub path: Option<String>,
    /// As `claude --version` reports it. `None` means it resolved but would not
    /// run, which is a different problem and worth telling apart.
    pub version: Option<String>,
    /// Why not, when `found` is false or `version` is `None`.
    pub error: Option<String>,
}

/// Where `claude` is, and whether it runs.
///
/// Not cached here: `spawn::find_program` already caches the expensive half (the
/// login shell's `PATH`), and a user who has just installed the CLI should be
/// able to press "Check again" and be believed.
#[tauri::command(async)]
pub fn claude_probe() -> ClaudeProbe {
    let Some(path) = spawn::find_program("claude") else {
        return ClaudeProbe {
            found: false,
            path: None,
            version: None,
            error: Some(format!(
                "`claude` was not found on PATH. Searched: {}",
                spawn::search_path()
            )),
        };
    };

    let display = path.to_string_lossy().into_owned();

    match run_version(&display) {
        Ok(version) => ClaudeProbe {
            found: true,
            path: Some(display),
            version: Some(version),
            error: None,
        },
        Err(error) => ClaudeProbe {
            found: true,
            path: Some(display),
            version: None,
            error: Some(error),
        },
    }
}

/// `claude --version`, with a deadline.
///
/// The wait happens on a scratch thread so a binary that never returns costs one
/// parked thread rather than the command's worker — the same shape
/// `spawn::login_path` uses, and for the same reason.
fn run_version(program: &str) -> Result<String, String> {
    let program = program.to_string();
    let (sender, receiver) = std::sync::mpsc::channel();

    std::thread::spawn(move || {
        let output = spawn::command(&program)
            .arg("--version")
            .stdin(Stdio::null())
            .output();
        let _ = sender.send(output);
    });

    let output = receiver
        .recv_timeout(VERSION_TIMEOUT)
        .map_err(|_| "`claude --version` did not respond".to_string())?
        .map_err(|e| format!("`claude --version` could not be run: {e}"))?;

    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
        return Err(if stderr.is_empty() {
            "`claude --version` failed".to_string()
        } else {
            stderr
        });
    }

    // "2.1.269 (Claude Code)" — the whole line is what the CLI considers its
    // version string, and it is shown verbatim rather than parsed. Nothing here
    // compares versions, so nothing here needs to understand them.
    let version = String::from_utf8_lossy(&output.stdout).trim().to_string();
    if version.is_empty() {
        Err("`claude --version` printed nothing".to_string())
    } else {
        Ok(version)
    }
}

/// The first user message of a conversation, for a tab title.
///
/// `None` for every kind of failure, including "the transcript isn't where we
/// guessed" — see [`transcript_paths`]. A missing title costs a tab that says
/// "Conversation 3" instead, which is why none of this is allowed to be an
/// error the UI has to handle.
#[tauri::command(async)]
pub fn claude_transcript_head(root: String, session_id: String) -> Option<String> {
    for path in transcript_paths(&root, &session_id) {
        if let Some(title) = scan_head(&path).title {
            return Some(title);
        }
    }
    None
}

/// Whether this conversation already exists on disk.
///
/// The difference between `--session-id <id>` and `--resume <id>`, and getting
/// it wrong is not a soft failure: the CLI answers a reused id with
/// `Error: Session ID <id> is already in use.` and exits. So the caller doesn't
/// remember which one to pass — it asks, immediately before starting, and the
/// answer is a fact about the filesystem rather than a flag set earlier that
/// may since have stopped being true.
#[tauri::command(async)]
pub fn claude_session_exists(root: String, session_id: String) -> bool {
    transcript_paths(&root, &session_id)
        .iter()
        .any(|path| path.is_file())
}

/// One conversation found on disk that Figylo did not start.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PastConversation {
    pub session_id: String,
    pub title: Option<String>,
    /// The git branch it was working on, when the CLI recorded one.
    pub branch: Option<String>,
    /// The address of the Claude account it was had under, where the CLI still
    /// knows which account that uuid is. Never the uuid itself: a uuid on a row
    /// tells nobody anything.
    pub account: Option<String>,
    /// The transcript's mtime, epoch millis — when it was last spoken to.
    pub updated_at: u64,
}

/// What one pass over a transcript's head is worth reading out of it.
#[derive(Debug, Default)]
struct TranscriptHead {
    /// The first thing the user said.
    title: Option<String>,
    /// Which Claude account the conversation was had under.
    ///
    /// The uuid as the transcript records it, resolved to an address by
    /// [`account_emails`] — one folder's history can span two accounts, because
    /// signing in as somebody else is a thing people do between conversations
    /// and nothing on the row said so.
    account: Option<String>,
    /// The branch the conversation started on.
    ///
    /// The CLI stamps `gitBranch` onto its entries, so this is recorded rather
    /// than worked out — no `git` process, no guess about which repository the
    /// folder belongs to. A conversation can of course move between branches
    /// while it runs; what is shown is where it began, which is what "what was
    /// I doing here" usually means. Absent for a folder that is not a
    /// repository.
    branch: Option<String>,
}

/// Conversations the CLI has recorded for a folder.
///
/// Every project has a history that predates Figylo knowing about it: work
/// done in a plain shell, in another editor, or before this project existed
/// here. They are all resumable by id, so the window can offer them rather
/// than pretending a folder's history began when it was added.
///
/// `exclude` is the set Figylo already tracks, which would otherwise appear
/// twice. An unreadable directory is an empty list, not an error.
#[tauri::command(async)]
pub fn claude_past_conversations(
    root: String,
    exclude: Vec<String>,
    limit: usize,
) -> Vec<PastConversation> {
    let accounts = accounts();

    transcript_entries(&root, exclude)
        .into_iter()
        .take(limit)
        .map(|entry| {
            let head = scan_head(&entry.path);
            PastConversation {
                session_id: entry.session_id,
                title: head.title,
                branch: head.branch,
                account: resolve_account(&accounts.emails, head.account),
                updated_at: entry.updated_at,
            }
        })
        .collect()
}

/// The address behind the uuid a transcript recorded, if it is still known.
fn resolve_account(accounts: &AccountEmails, uuid: Option<String>) -> Option<String> {
    accounts.get(uuid?.as_str()).cloned()
}

/// Whether the conversation that recorded this uuid is the wanted account's.
///
/// An account the CLI can no longer name is nobody's rather than everybody's:
/// a search narrowed to one person passes it over.
fn is_account(accounts: &AccountEmails, uuid: Option<String>, wanted: &str) -> bool {
    resolve_account(accounts, uuid).is_some_and(|email| email.eq_ignore_ascii_case(wanted))
}

/// One conversation this folder has, and where the query turned up in it.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationHit {
    pub session_id: String,
    pub title: Option<String>,
    pub branch: Option<String>,
    /// As on a listed conversation: the account it was had under.
    pub account: Option<String>,
    pub updated_at: u64,
    /// How many times the query was said in this conversation. Zero for a row
    /// that is here because its title or its branch matched, which is why the
    /// count is drawn only when there is one.
    pub matches: usize,
    /// The first line that matched, elided around the match.
    pub snippet: Option<String>,
    /// Who said it: `you` or `claude`.
    pub speaker: Option<String>,
}

/// Conversations in this folder that said something.
///
/// The list beside it answers *what was I doing here*; this answers *where did
/// I discuss this*, which is the question a title cannot take — a title is the
/// first thing somebody typed, and the subject of an hour's work is rarely in
/// its opening sentence.
///
/// Newest first, and it stops as soon as it has `limit` of them: the scan is
/// in mtime order, so stopping early drops the oldest rather than an arbitrary
/// set. A query under [`MIN_QUERY_CHARS`] is refused rather than answered with
/// the whole folder.
///
/// `account` narrows it to one signed-in account's conversations. It is a
/// parameter rather than something the window filters out of the answer
/// because the limit above would otherwise be spent on rows that are about to
/// be thrown away — a folder whose last twenty conversations are somebody
/// else's would answer "nothing" for a word that is there.
#[tauri::command(async)]
pub fn claude_search_conversations(
    root: String,
    query: String,
    exclude: Vec<String>,
    account: Option<String>,
    limit: usize,
) -> Vec<ConversationHit> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.chars().count() < MIN_QUERY_CHARS {
        return Vec::new();
    }

    let accounts = accounts();
    let wanted = account.filter(|a| !a.trim().is_empty());
    let mut hits: Vec<ConversationHit> = Vec::new();

    for entry in transcript_entries(&root, exclude)
        .into_iter()
        .take(SEARCH_FILES)
    {
        if hits.len() >= limit {
            break;
        }

        // Whose it is comes out of the first handful of lines, so asking that
        // first costs a few kilobytes and saves reading megabytes of a
        // conversation that was never going to be shown.
        if let Some(wanted) = wanted.as_deref() {
            if !is_account(&accounts.emails, scan_head(&entry.path).account, wanted) {
                continue;
            }
        }

        let scan = scan_transcript(&entry.path, Some(&needle));

        // A title or a branch that matches is a hit with nothing said in it:
        // the row belongs in the list, and `matches` says honestly that the
        // query was not in the conversation itself.
        let in_head = [scan.head.title.as_deref(), scan.head.branch.as_deref()]
            .into_iter()
            .flatten()
            .any(|text| count_matches(text, &needle) > 0);

        if scan.matches == 0 && !in_head {
            continue;
        }

        hits.push(ConversationHit {
            session_id: entry.session_id,
            title: scan.head.title,
            branch: scan.head.branch,
            account: resolve_account(&accounts.emails, scan.head.account),
            updated_at: entry.updated_at,
            matches: scan.matches,
            snippet: scan.snippet,
            speaker: scan.speaker.map(|who| who.as_str().to_string()),
        });
    }

    hits
}

/// Which account each uuid belongs to, as the CLI last recorded it.
type AccountEmails = HashMap<String, String>;

/// What the CLI's config says about who is who.
#[derive(Debug, Default)]
struct Accounts {
    /// Every account it has a name for, by uuid.
    emails: AccountEmails,
    /// The one signed in right now, which the window marks as yours.
    current: Option<String>,
}

/// The accounts the CLI knows, by uuid.
///
/// A transcript records *which* account it was had under and never says who
/// that is; `~/.claude.json` is the other half, holding `knownAccounts` keyed
/// by the same uuid and the one currently signed in under `oauthAccount`.
///
/// Read through a cache keyed on the file's mtime. It is read once per list
/// and once per keystroke of a search otherwise, and it is not a small file —
/// the CLI keeps its per-project history in it. Keying on mtime rather than
/// reading once for the life of the process is what lets somebody sign in as
/// somebody else without the window going on naming the account they left.
///
/// Every failure is an empty map. Not knowing who had a conversation costs a
/// line on a row; it is never a reason for the row not to appear.
fn accounts() -> Arc<Accounts> {
    static CACHE: Mutex<Option<(SystemTime, Arc<Accounts>)>> = Mutex::new(None);

    let Some(path) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(|home| PathBuf::from(home).join(".claude.json"))
    else {
        return Arc::new(Accounts::default());
    };

    let stamp = std::fs::metadata(&path)
        .and_then(|meta| meta.modified())
        .unwrap_or(SystemTime::UNIX_EPOCH);

    let mut cache = CACHE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if let Some((at, accounts)) = cache.as_ref() {
        if *at == stamp {
            return Arc::clone(accounts);
        }
    }

    let found = Arc::new(
        std::fs::read_to_string(&path)
            .ok()
            .map(|text| accounts_in(&text))
            .unwrap_or_default(),
    );
    *cache = Some((stamp, Arc::clone(&found)));
    found
}

/// The address of the account the CLI is signed in as.
///
/// What the window underlines: in a folder worked in under two accounts, the
/// one that matters first is the one a new conversation would be had under.
#[tauri::command(async)]
pub fn claude_current_account() -> Option<String> {
    accounts().current.clone()
}

/// What the CLI's config says about who is who, as text.
///
/// Separated from the file so it can be tested without a home directory, and
/// written to look for what it wants rather than to parse what is there — the
/// same rule the transcript reader follows, for the same reason.
fn accounts_in(text: &str) -> Accounts {
    let Ok(config) = serde_json::from_str::<serde_json::Value>(text) else {
        return Accounts::default();
    };

    let mut found = Accounts::default();

    if let Some(known) = config.get("knownAccounts").and_then(|k| k.as_object()) {
        for (uuid, account) in known {
            if let Some(email) = account.get("emailAddress").and_then(|e| e.as_str()) {
                if !email.trim().is_empty() {
                    found.emails.insert(uuid.clone(), email.trim().to_string());
                }
            }
        }
    }

    // The account signed in right now, which is not always among the known
    // ones — a fresh install has one login and no history of logins.
    if let Some(current) = config.get("oauthAccount") {
        let uuid = current.get("accountUuid").and_then(|u| u.as_str());
        let email = current
            .get("emailAddress")
            .and_then(|e| e.as_str())
            .map(str::trim)
            .filter(|email| !email.is_empty());

        if let Some(email) = email {
            found.current = Some(email.to_string());
            if let Some(uuid) = uuid.map(str::trim).filter(|u| !u.is_empty()) {
                found.emails.insert(uuid.to_string(), email.to_string());
            }
        }
    }

    found
}

/// A transcript on disk: where it is, whose it is, and when it was last
/// spoken to.
struct TranscriptEntry {
    path: PathBuf,
    session_id: String,
    updated_at: u64,
}

/// Every transcript this folder has, newest first.
///
/// `exclude` is the set Figylo already tracks, which would otherwise appear
/// twice. An unreadable directory is an empty list, not an error.
fn transcript_entries(root: &str, exclude: Vec<String>) -> Vec<TranscriptEntry> {
    let known: std::collections::HashSet<String> = exclude.into_iter().collect();
    let mut found: Vec<TranscriptEntry> = Vec::new();

    for dir in transcript_dirs(root) {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };

        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("jsonl") {
                continue;
            }
            let Some(session_id) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if known.contains(session_id) {
                continue;
            }

            let updated_at = entry
                .metadata()
                .ok()
                .and_then(|meta| meta.modified().ok())
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|since| since.as_millis() as u64)
                .unwrap_or(0);

            found.push(TranscriptEntry {
                session_id: session_id.to_string(),
                path,
                updated_at,
            });
        }

        // The first directory that exists is the answer; the second candidate
        // is only there because the mangling scheme is a guess.
        if !found.is_empty() {
            break;
        }
    }

    found.sort_by(|a, b| b.updated_at.cmp(&a.updated_at));
    found
}

/// The directories a root's transcripts might be in — see [`transcript_paths`].
fn transcript_dirs(root: &str) -> Vec<PathBuf> {
    let Some(home) = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
    else {
        return Vec::new();
    };

    let projects = home.join(".claude").join("projects");

    let broad: String = root
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let narrow: String = root
        .chars()
        .map(|c| if c == '/' || c == '\\' { '-' } else { c })
        .collect();

    let mut dirs = vec![projects.join(&broad)];
    if narrow != broad {
        dirs.push(projects.join(&narrow));
    }
    dirs
}

/// Where the CLI might have put this conversation's transcript.
///
/// Claude Code writes to `~/.claude/projects/<mangled root>/<session id>.jsonl`,
/// and the mangling is not a documented interface — the observed form turns path
/// separators into `-`, but whether it also touches dots, spaces and underscores
/// is not something the directory listing on one machine can settle.
///
/// So both readings are tried, broadest first, and the caller takes whichever
/// exists. Guessing twice costs a `stat`; guessing once and being wrong costs
/// the feature.
fn transcript_paths(root: &str, session_id: &str) -> Vec<PathBuf> {
    // A session id reaches this from stored state, and it is about to become a
    // path segment. Anything that isn't a uuid character has no business here.
    if session_id.is_empty()
        || !session_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Vec::new();
    }

    let file = format!("{session_id}.jsonl");
    transcript_dirs(root)
        .into_iter()
        .map(|dir| dir.join(&file))
        .collect()
}

/// Scans a transcript for the things worth showing about it, and — when there
/// is a query — for the query.
///
/// The transcript is JSON Lines, one entry per line, and the shape has changed
/// before — so this is written to *look* for what it wants rather than to parse
/// what is there, and gives up quietly on anything it doesn't recognise.
///
/// One pass for all of it: the title, the branch and the matches live on
/// different entries, and reading the file once per question would be three
/// walks over a file that can be megabytes.
///
/// Without a query it stops at the head — the title and the branch are in the
/// opening entries, so a transcript of any size costs the same. With one it
/// reads on, to `SEARCH_BYTES`.
fn scan_transcript(path: &PathBuf, needle: Option<&str>) -> TranscriptScan {
    let mut scan = TranscriptScan::default();

    let Ok(file) = std::fs::File::open(path) else {
        return scan;
    };

    let mut read = 0usize;
    for (index, line) in BufReader::new(file).lines().enumerate() {
        let Ok(line) = line else { continue };

        match needle {
            None if index >= TRANSCRIPT_SCAN_LINES => break,
            Some(_) => {
                read += line.len();
                if read > SEARCH_BYTES {
                    break;
                }
            }
            None => {}
        }

        let Ok(value) = serde_json::from_str::<serde_json::Value>(&line) else {
            continue;
        };

        if scan.head.account.is_none() {
            // Its own entry, written once near the top: `{"type":"session-owner",
            // "accountUuid":…,"organizationUuid":…,"via":"login"}`.
            if value.get("type").and_then(|t| t.as_str()) == Some("session-owner") {
                if let Some(uuid) = value.get("accountUuid").and_then(|a| a.as_str()) {
                    if !uuid.trim().is_empty() {
                        scan.head.account = Some(uuid.trim().to_string());
                    }
                }
            }
        }

        if scan.head.branch.is_none() {
            if let Some(branch) = value.get("gitBranch").and_then(|b| b.as_str()) {
                // Present but empty is what a folder outside a repository
                // records, and an empty chip is worse than no chip.
                if !branch.trim().is_empty() {
                    scan.head.branch = Some(branch.trim().to_string());
                }
            }
        }

        let said = message_text(&value);

        if scan.head.title.is_none() {
            if let Some((Speaker::You, text)) = said.as_ref() {
                let title = summarize(text);
                if !title.is_empty() {
                    scan.head.title = Some(title);
                }
            }
        }

        let Some(needle) = needle else {
            if scan.head.title.is_some()
                && scan.head.branch.is_some()
                && scan.head.account.is_some()
            {
                break;
            }
            continue;
        };

        if let Some((speaker, text)) = said {
            let hits = count_matches(&text, needle);
            if hits == 0 {
                continue;
            }
            scan.matches += hits;
            // The *first* thing said that matched, not the last: a search is
            // read top down, and where a subject comes up is more use than
            // where it was last mentioned.
            if scan.snippet.is_none() {
                scan.snippet = snippet_for(&text, needle);
                scan.speaker = Some(speaker);
            }
        }
    }

    scan
}

/// The head alone, for a tab's title and a row's branch.
fn scan_head(path: &PathBuf) -> TranscriptHead {
    scan_transcript(path, None).head
}

/// Who said a thing. The transcript's own two roles, under the names the
/// window uses for them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Speaker {
    You,
    Claude,
}

impl Speaker {
    fn as_str(self) -> &'static str {
        match self {
            Speaker::You => "you",
            Speaker::Claude => "claude",
        }
    }
}

/// What one pass over a transcript found.
#[derive(Debug, Default)]
struct TranscriptScan {
    head: TranscriptHead,
    matches: usize,
    snippet: Option<String>,
    speaker: Option<Speaker>,
}

/// What was said in an entry, and who said it.
///
/// Only what a person would recognise as a message: the text blocks of a user
/// or assistant entry. A tool result arrives as a `user` entry whose blocks are
/// `tool_result`, and a file the agent read is not something anybody said — so
/// neither is searched, which is also what keeps a search over a long
/// conversation from matching its own `grep` output.
fn message_text(value: &serde_json::Value) -> Option<(Speaker, String)> {
    let speaker = match value.get("type").and_then(|t| t.as_str()) {
        Some("user") => Speaker::You,
        Some("assistant") => Speaker::Claude,
        _ => return None,
    };

    let content = value.get("message").and_then(|m| m.get("content"))?;

    let text = match content {
        serde_json::Value::String(text) => text.clone(),
        serde_json::Value::Array(blocks) => {
            let said: Vec<&str> = blocks
                .iter()
                .filter(|block| block.get("type").and_then(|t| t.as_str()) == Some("text"))
                .filter_map(|block| block.get("text").and_then(|text| text.as_str()))
                .collect();
            if said.is_empty() {
                return None;
            }
            said.join("\n")
        }
        _ => return None,
    };

    (!text.trim().is_empty()).then_some((speaker, text))
}

/// How many times a query appears in a piece of text.
///
/// **ASCII case folding, deliberately.** `to_lowercase` can change a string's
/// length — `İ` becomes two characters — which would put every byte offset
/// after it out by one and make the snippet below slice through a character.
/// `to_ascii_lowercase` is byte-for-byte, so the offsets stay true, and a
/// script with no case of its own is matched exactly either way.
fn count_matches(text: &str, needle_lower: &str) -> usize {
    if needle_lower.is_empty() {
        return 0;
    }
    text.to_ascii_lowercase()
        .match_indices(needle_lower)
        .count()
}

/// The first line that matched, elided around the match.
///
/// A whole paragraph under a row is a row nobody can scan past, and the first
/// 150 characters of a long message is usually the part *before* the word that
/// was searched for — so the window is centred on the hit rather than taken
/// from the start.
fn snippet_for(text: &str, needle_lower: &str) -> Option<String> {
    if needle_lower.is_empty() {
        return None;
    }
    let hay = text.to_ascii_lowercase();
    let at = hay.find(needle_lower)?;

    let start = hay[..at].rfind('\n').map(|i| i + 1).unwrap_or(0);
    let end = hay[at..]
        .find('\n')
        .map(|offset| at + offset)
        .unwrap_or(text.len());

    let line = text[start..end].trim();
    if line.chars().count() <= SNIPPET_CHARS {
        return (!line.is_empty()).then(|| line.to_string());
    }

    // Where the match sits in the trimmed line, counted in characters.
    let trimmed_from = start + (text[start..end].len() - text[start..end].trim_start().len());
    let hit = text[trimmed_from..at.max(trimmed_from)].chars().count();

    let room = SNIPPET_CHARS.saturating_sub(needle_lower.chars().count());
    let before = hit.saturating_sub(room / 2);
    let shown: String = line.chars().skip(before).take(SNIPPET_CHARS).collect();

    let head = if before > 0 { "…" } else { "" };
    let tail = if before + SNIPPET_CHARS < line.chars().count() {
        "…"
    } else {
        ""
    };
    Some(format!("{head}{}{tail}", shown.trim()))
}

/// One line, short enough for a tab.
fn summarize(text: &str) -> String {
    // Command invocations and pasted context arrive with markup around them;
    // the first non-empty line is the part a person would recognise.
    let first = text
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with('<'))
        .unwrap_or("")
        .trim();

    if first.chars().count() <= TITLE_CHARS {
        return first.to_string();
    }

    let clipped: String = first.chars().take(TITLE_CHARS).collect();
    // Break on a word if there is one nearby, rather than mid-word.
    match clipped.rsplit_once(' ') {
        Some((head, _)) if head.chars().count() > TITLE_CHARS / 2 => format!("{head}…"),
        _ => format!("{clipped}…"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_id_cannot_escape_the_projects_directory() {
        assert!(transcript_paths("/tmp/project", "../../etc/passwd").is_empty());
        assert!(transcript_paths("/tmp/project", "").is_empty());
    }

    /// The observed scheme: separators become dashes, case is kept.
    #[test]
    fn a_root_becomes_a_directory_name() {
        let paths = transcript_paths("/Users/me/GitHub/Nexus-RE", "abc-123");
        assert!(!paths.is_empty());
        let first = paths[0].to_string_lossy().into_owned();
        assert!(
            first.contains("-Users-me-GitHub-Nexus-RE"),
            "unexpected mangling: {first}"
        );
        assert!(first.ends_with("abc-123.jsonl"));
    }

    /// Both readings are offered when they differ, so a dot in a path doesn't
    /// decide the feature.
    #[test]
    fn a_dotted_root_is_guessed_twice() {
        let paths = transcript_paths("/Users/me/my.project", "abc-123");
        assert_eq!(paths.len(), 2);
        assert!(paths[0].to_string_lossy().contains("my-project"));
        assert!(paths[1].to_string_lossy().contains("my.project"));
    }

    /// The real shape, copied from a transcript the CLI wrote.
    ///
    /// The opening entries are metadata and queue bookkeeping — not messages —
    /// and the first `user` entry carries its content as a bare string. Both
    /// halves matter: a parser that took the first line, or that expected the
    /// content-block array, would find nothing here.
    #[test]
    fn the_first_user_message_is_found_past_the_metadata() {
        let dir = std::env::temp_dir().join("figyterm-transcript-head");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.jsonl");

        std::fs::write(
            &path,
            concat!(
                r#"{"type":"custom-title","customTitle":"argv-check"}"#,
                "\n",
                r#"{"type":"agent-name","agentName":"argv-check"}"#,
                "\n",
                r#"{"type":"queue-operation","operation":"enqueue","content":"hi"}"#,
                "\n",
                r#"{"type":"mode","gitBranch":"feature/code-editor","cwd":"/tmp"}"#,
                "\n",
                r#"{"type":"user","message":{"role":"user","content":"fix the parser\nand tests"}}"#,
                "\n",
                r#"{"type":"assistant","message":{"content":[{"type":"text","text":"ok"}]}}"#,
                "\n",
            ),
        )
        .unwrap();

        let head = scan_head(&path);
        assert_eq!(head.title, Some("fix the parser".to_string()));
        assert_eq!(head.branch, Some("feature/code-editor".to_string()));
    }

    /// The other shape: content as blocks, which is what a message with
    /// attachments or tool results looks like.
    #[test]
    fn a_content_block_message_is_read_too() {
        let dir = std::env::temp_dir().join("figyterm-transcript-blocks");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.jsonl");

        std::fs::write(
            &path,
            concat!(
                r#"{"type":"user","message":{"content":[{"type":"image"},{"type":"text","text":"look at this"}]}}"#,
                "\n",
            ),
        )
        .unwrap();

        assert_eq!(scan_head(&path).title, Some("look at this".to_string()));
    }

    /// A transcript that has nothing to say yields nothing, rather than an
    /// error the tab strip would have to render.
    #[test]
    fn a_transcript_with_no_user_message_is_none() {
        let dir = std::env::temp_dir().join("figyterm-transcript-empty");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.jsonl");
        std::fs::write(&path, "{\"type\":\"custom-title\"}\nnot json at all\n").unwrap();

        assert_eq!(scan_head(&path).title, None);
        assert_eq!(scan_head(&dir.join("missing.jsonl")).title, None);
    }

    /// A folder that is not a repository records `gitBranch` as an empty
    /// string, and an empty chip is worse than no chip.
    #[test]
    fn an_empty_branch_is_no_branch() {
        let dir = std::env::temp_dir().join("figyterm-transcript-nobranch");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.jsonl");

        std::fs::write(
            &path,
            concat!(
                r#"{"type":"mode","gitBranch":"","cwd":"/tmp"}"#,
                "\n",
                r#"{"type":"user","message":{"content":"hello"}}"#,
                "\n",
            ),
        )
        .unwrap();

        let head = scan_head(&path);
        assert_eq!(head.branch, None);
        assert_eq!(head.title, Some("hello".to_string()));
    }

    #[test]
    fn a_title_is_one_short_line() {
        assert_eq!(summarize("fix the parser\nand the tests"), "fix the parser");
        assert_eq!(summarize("  \n\nhello "), "hello");
        assert_eq!(summarize("<command-name>/init</command-name>\nrun it"), "run it");
    }

    /// Everything searchable in one transcript: a question, an answer, a tool
    /// result dressed as a user entry, and a file the agent read.
    fn a_transcript(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(name);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("session.jsonl");

        std::fs::write(
            &path,
            concat!(
                r#"{"type":"session-owner","accountUuid":"acc-1","via":"login"}"#,
                "\n",
                r#"{"type":"mode","gitBranch":"main","cwd":"/tmp"}"#,
                "\n",
                r#"{"type":"user","message":{"content":"make the updater key rotate"}}"#,
                "\n",
                r#"{"type":"assistant","message":{"content":[{"type":"thinking","thinking":"updater updater"},{"type":"text","text":"The updater key is in tauri.conf.json."}]}}"#,
                "\n",
                r#"{"type":"user","message":{"content":[{"type":"tool_result","content":"updater updater updater"}]}}"#,
                "\n",
                r#"{"type":"assistant","message":{"content":[{"type":"tool_use","name":"read","input":{"path":"updater.rs"}}]}}"#,
                "\n",
            ),
        )
        .unwrap();
        path
    }

    #[test]
    fn a_search_reads_what_was_said_and_not_what_a_tool_printed() {
        let path = a_transcript("figyterm-transcript-search");
        let scan = scan_transcript(&path, Some("updater"));

        // Twice: once in the question, once in the answer. The thinking block,
        // the tool result and the tool call are not things anybody said.
        assert_eq!(scan.matches, 2);
        assert_eq!(scan.head.title, Some("make the updater key rotate".to_string()));
        assert_eq!(scan.head.branch, Some("main".to_string()));
        assert_eq!(scan.speaker, Some(Speaker::You));
        assert_eq!(scan.snippet.as_deref(), Some("make the updater key rotate"));
    }

    /// The head alone still stops at the head: a search is the only thing that
    /// reads a whole transcript.
    #[test]
    fn a_query_that_is_not_there_matches_nothing() {
        let path = a_transcript("figyterm-transcript-search-miss");
        let scan = scan_transcript(&path, Some("keychain"));
        assert_eq!(scan.matches, 0);
        assert_eq!(scan.snippet, None);
        assert_eq!(scan.speaker, None);
    }

    /// The answer is found when the question did not contain the word, and the
    /// snippet says so by being the assistant's line.
    #[test]
    fn the_first_match_decides_the_snippet_and_the_speaker() {
        let path = a_transcript("figyterm-transcript-search-assistant");
        let scan = scan_transcript(&path, Some("tauri.conf"));
        assert_eq!(scan.matches, 1);
        assert_eq!(scan.speaker, Some(Speaker::Claude));
        assert_eq!(
            scan.snippet.as_deref(),
            Some("The updater key is in tauri.conf.json.")
        );
    }

    /// The uuid a transcript records, read off the entry the CLI writes for it.
    #[test]
    fn a_transcript_says_which_account_it_was_had_under() {
        let path = a_transcript("figyterm-transcript-owner");
        let head = scan_head(&path);
        assert_eq!(head.account, Some("acc-1".to_string()));
    }

    /// A conversation from before the CLI wrote that entry — or from a build
    /// that spells it differently — is a row without a name on it, not an
    /// error and not a row that goes missing.
    #[test]
    fn a_transcript_with_no_owner_names_nobody() {
        let path = a_transcript("figyterm-transcript-owner-missing");
        let line = r#"{"type":"user","message":{"content":"hi"}}"#;
        std::fs::write(&path, format!("{line}\n")).unwrap();
        assert_eq!(scan_head(&path).account, None);
    }

    /// Both halves of the config: the accounts signed in before, and the one
    /// signed in now — which a fresh install has without any history of logins.
    #[test]
    fn the_accounts_the_cli_knows_are_read_by_uuid() {
        let config = r#"{
            "numStartups": 12,
            "knownAccounts": {
                "acc-1": {"emailAddress":"one@acme.test","organizations":[]},
                "acc-2": {"emailAddress":"two@acme.test","organizations":[]},
                "acc-3": {"organizations":[]},
                "acc-4": {"emailAddress":"  "}
            },
            "oauthAccount": {"accountUuid":"acc-9","emailAddress":"now@acme.test"}
        }"#;

        let found = accounts_in(config);
        let email = |uuid: &str| found.emails.get(uuid).map(String::as_str);

        assert_eq!(email("acc-1"), Some("one@acme.test"));
        assert_eq!(email("acc-2"), Some("two@acme.test"));
        assert_eq!(email("acc-9"), Some("now@acme.test"));
        // An account with no address, or a blank one, is not an account with a
        // blank name on the row.
        assert_eq!(email("acc-3"), None);
        assert_eq!(email("acc-4"), None);
        assert_eq!(found.emails.len(), 3);

        // Who is signed in, which is the one the window underlines.
        assert_eq!(found.current.as_deref(), Some("now@acme.test"));
    }

    /// Signed out, or signed in under a build that spells it differently: the
    /// window underlines nothing rather than guessing at one of the accounts
    /// it happens to know.
    #[test]
    fn a_config_with_nobody_signed_in_underlines_nobody() {
        let known = r#"{"knownAccounts":{"acc-1":{"emailAddress":"one@acme.test"}}}"#;
        let no_address = r#"{"oauthAccount":{"accountUuid":"acc-9"}}"#;
        let blank = r#"{"oauthAccount":{"emailAddress":"  "}}"#;

        assert_eq!(accounts_in(known).current, None);
        assert_eq!(accounts_in(no_address).current, None);
        assert_eq!(accounts_in(blank).current, None);

        // An address with no uuid beside it still says who is signed in, even
        // though no transcript can be matched to it.
        let orphan = accounts_in(r#"{"oauthAccount":{"emailAddress":"now@acme.test"}}"#);
        assert_eq!(orphan.current.as_deref(), Some("now@acme.test"));
        assert!(orphan.emails.is_empty());
    }

    /// Which conversations a narrowed search keeps, and which it passes over
    /// before reading any of them.
    #[test]
    fn a_search_narrowed_to_an_account_keeps_only_that_account() {
        let emails = accounts_in(
            r#"{"knownAccounts":{
                "acc-1":{"emailAddress":"one@acme.test"},
                "acc-2":{"emailAddress":"two@acme.test"}
            }}"#,
        )
        .emails;
        let owned_by = |uuid: &str| Some(uuid.to_string());

        assert!(is_account(&emails, owned_by("acc-1"), "one@acme.test"));
        // Addresses are not case sensitive, and the one being matched was typed
        // by nobody — it is the option the window offered, as the config spells
        // it.
        assert!(is_account(&emails, owned_by("acc-1"), "One@Acme.Test"));
        assert!(!is_account(&emails, owned_by("acc-2"), "one@acme.test"));

        // A conversation the CLI can no longer name belongs to nobody in
        // particular, so a search for somebody in particular passes it over
        // rather than offering it to whoever asked.
        assert!(!is_account(&emails, owned_by("acc-gone"), "one@acme.test"));
        assert!(!is_account(&emails, None, "one@acme.test"));
    }

    /// Nothing about this is allowed to be an error the window has to draw.
    #[test]
    fn an_unreadable_config_names_nobody() {
        for config in ["not json at all", "{}", r#"{"knownAccounts":"a string"}"#] {
            let found = accounts_in(config);
            assert!(found.emails.is_empty());
            assert!(found.current.is_none());
        }
    }

    /// The uuid is never what lands on the row: an address or nothing.
    #[test]
    fn an_account_the_cli_has_forgotten_is_left_unnamed() {
        let known = r#"{"knownAccounts":{"acc-1":{"emailAddress":"one@acme.test"}}}"#;
        let emails = accounts_in(known).emails;
        assert_eq!(
            resolve_account(&emails, Some("acc-1".to_string())).as_deref(),
            Some("one@acme.test")
        );
        assert_eq!(resolve_account(&emails, Some("acc-gone".to_string())), None);
        assert_eq!(resolve_account(&emails, None), None);
    }

    #[test]
    fn case_is_ignored_on_both_sides() {
        assert_eq!(count_matches("Updater UPDATER updater", "updater"), 3);
        assert_eq!(count_matches("nothing here", "updater"), 0);
        assert_eq!(count_matches("anything", ""), 0);
    }

    /// Bengali, Japanese and anything else without a case of its own is matched
    /// exactly — which is what ASCII folding buys, and the reason the offsets
    /// into the snippet below can be trusted.
    #[test]
    fn a_script_with_no_case_matches_as_itself() {
        assert_eq!(count_matches("আপডেটার কী ঘোরাও", "আপডেটার"), 1);
        assert_eq!(
            snippet_for("আপডেটার কী ঘোরাও", "আপডেটার").as_deref(),
            Some("আপডেটার কী ঘোরাও")
        );
    }

    /// A snippet is the line the match is on, not the message it is in.
    #[test]
    fn a_snippet_is_the_matching_line() {
        let text = "first line\nthe updater key\nthird line";
        assert_eq!(snippet_for(text, "updater").as_deref(), Some("the updater key"));
        assert_eq!(snippet_for(text, "missing"), None);
    }

    /// Centred on the hit, because the first 150 characters of a long message
    /// are usually the part before the word somebody searched for.
    #[test]
    fn a_long_line_is_elided_around_the_match() {
        let text = format!("{} updater {}", "a ".repeat(200), "b ".repeat(200));
        let snippet = snippet_for(&text, "updater").unwrap();

        assert!(snippet.contains("updater"), "lost the match: {snippet}");
        assert!(snippet.starts_with('…'), "no elision at the head: {snippet}");
        assert!(snippet.ends_with('…'), "no elision at the tail: {snippet}");
        assert!(snippet.chars().count() <= SNIPPET_CHARS + 2);
    }

    /// A match at the very start keeps its own beginning rather than being
    /// given a leading ellipsis for nothing.
    #[test]
    fn a_match_at_the_start_is_not_elided_in_front() {
        let text = format!("updater {}", "b ".repeat(200));
        let snippet = snippet_for(&text, "updater").unwrap();
        assert!(snippet.starts_with("updater"), "{snippet}");
        assert!(snippet.ends_with('…'));
    }

    #[test]
    fn a_long_title_is_clipped_on_a_word() {
        let long = "please refactor the entire authentication subsystem and then \
                    write the integration tests for it as well";
        let title = summarize(long);
        assert!(title.ends_with('…'));
        assert!(title.chars().count() <= TITLE_CHARS + 1);
        assert!(!title.contains("  "));
    }
}
