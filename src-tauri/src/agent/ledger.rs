//! What every turn cost, written down at the time.
//!
//! `CODE-AGENT.md` puts this in phase 2, before the features, and the reason
//! is in one sentence: **cache discipline is invisible when it breaks.** An
//! agent whose prefix is being quietly invalidated looks exactly like one
//! whose prefix is not. It answers the same, it feels the same, and it costs
//! five times as much — and nobody finds out until the bill arrives, by
//! which point there is no way to tell which change did it.
//!
//! So: one row per turn, from the first turn, with the cached-read count in
//! it. A hit rate below ~70% across a long session with an unchanged prefix
//! is a bug to go and find, not a number to tune.
//!
//! The other reason it is early: it is the only honest way to compare two
//! designs. `$ per completed task` either side of a change to a tool's
//! output cap is the measurement that says whether the cap was worth it, and
//! it cannot be taken retrospectively.
//!
//! SQLite, in its own file beside the API client's. Not in `figyman.db`,
//! because that one is synced to a user's own Postgres and a token ledger is
//! nobody's business but this machine's.

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};

use crate::agent::message::Usage;

/// Where a turn happened, because the two surfaces will have very different
/// shapes and the comparison is how we find out whether the panel is paying
/// for itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Surface {
    Window,
    Panel,
}

impl Surface {
    pub fn as_str(self) -> &'static str {
        match self {
            Surface::Window => "window",
            Surface::Panel => "panel",
        }
    }

    /// The other direction, for a row read back off disk.
    ///
    /// Anything unrecognised is the window, because a conversation that
    /// cannot be placed is better offered in the big surface than
    /// dropped — the column has no room to explain itself.
    pub fn parse(text: &str) -> Self {
        match text {
            "panel" => Surface::Panel,
            _ => Surface::Window,
        }
    }
}

/// What the request was for.
///
/// Not every request the harness makes is a turn. Two are not, and both
/// used to leave no trace at all: the summary written when the window
/// fills, and the name a conversation is given. The first is the **most
/// expensive single request this app makes** — it fires at 85% of the
/// window by design, so it carries nearly the whole conversation — and
/// it was invisible, which is a poor property for the one mechanism
/// whose whole purpose is controlling cost.
///
/// A separate axis from [`Surface`]. A compaction happens in the window
/// *or* the panel, so folding the two into one column would lose which
/// surface paid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A step of somebody's message. What `turns` counts, and what every
    /// per-turn figure is divided by.
    Turn,
    /// Summarising the conversation so it fits again.
    Summarise,
    /// Asking the model what to call the conversation.
    Name,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Turn => "turn",
            Kind::Summarise => "summarise",
            Kind::Name => "name",
        }
    }

    /// What the window calls it, where it has to say so in a sentence.
    pub fn label(self) -> &'static str {
        match self {
            Kind::Turn => "Turns",
            Kind::Summarise => "Summarising",
            Kind::Name => "Naming",
        }
    }
}

/// One turn, as it is written down.
#[derive(Debug, Clone)]
pub struct TurnRecord {
    pub session_id: String,
    pub surface: Surface,
    /// Which of the person's messages this belongs to.
    ///
    /// **One per message**, not one per request. It used to be
    /// incremented inside the step loop, which made it a step counter
    /// wearing a message counter's name — and made
    /// `COUNT(*) GROUP BY turn` the question *how many requests did
    /// this one request make*, whose answer is always one.
    pub turn: u32,
    /// Which round trip within that message, from 1.
    ///
    /// `None` for anything that is not a step of a message: a summary
    /// and a name are not. Rows written before this column existed are
    /// null too, and `kind` is what tells those apart — a `turn` with
    /// no step is an old row, a summary with no step is simply not a
    /// step of anything.
    pub step: Option<u32>,
    pub model: String,
    /// What the request was for. Everything that is not a `Turn` was
    /// invisible before this column existed.
    pub kind: Kind,
    pub usage: Usage,
    /// Whether `usage` was measured or worked out here.
    ///
    /// Set where the endpoint reported nothing, and where a turn ended
    /// before it could. The row is still written — the tokens were still
    /// charged — but nothing downstream may present it as a reading.
    pub estimated: bool,
    pub tool_calls: u32,
    /// What the tools themselves cost: Exa reports a price per call, and
    /// without this it is the one bill nobody can see.
    pub tool_cost_usd: f64,
    /// The biggest single tool result, in tokens. The early warning: a spike
    /// here is a tool misbehaving, and it shows up one turn after it starts
    /// rather than twenty.
    pub largest_tool_result: u32,
    pub wall_ms: u32,
    /// Whether this request carried a tool schema the one before it did not.
    ///
    /// The prefix was rewritten here, which is a cache write for the whole
    /// conversation behind it. Once per session is the design; a run of
    /// them is a router thrashing.
    pub tools_changed: bool,
}

/// What a model costs, per million tokens.
///
/// Carried as data rather than looked up, because the one thing certain
/// about a price table in a binary is that it is out of date. The window
/// shows what it was told; a wrong number here is a wrong number on screen,
/// not a wrong charge.
#[derive(Debug, Clone, Copy)]
pub struct Price {
    pub input: f64,
    pub cached_input: f64,
    pub output: f64,
}

/// What writing a token into the cache costs, as a multiple of the input
/// rate.
///
/// Every endpoint that charges for a write charges this for the
/// five-minute term, and twice the input rate for the hour. A multiple
/// rather than a fourth price in settings because it is a property of the
/// term, not of the model — and when breakpoints arrive carrying a term,
/// this becomes a function of it rather than a constant.
///
/// It applies only to a write an endpoint **reported**. Nothing here asks
/// for one yet, so today it multiplies nothing.
const WRITE_PREMIUM: f64 = 1.25;

impl Price {
    /// Dollars for one turn.
    ///
    /// Cached tokens are billed at their own rate and are **not** also
    /// billed at the full one — counting them twice overstates a
    /// well-cached session by about 10× at a 0.1× read rate, which is
    /// precisely the session the cache was supposed to make cheap.
    ///
    /// Written tokens are the same arrangement pointing the other way:
    /// part of the input, charged once, at a premium instead of at the
    /// plain rate. Billed at the plain rate they would be invisible, and a
    /// breakpoint that writes every turn and reads once would look free
    /// — which is the one way explicit caching loses money, and the
    /// reason this is separated before any breakpoint exists.
    ///
    /// An **unknown** cache count is billed as though nothing cached. That
    /// overstates rather than understates, which is the right direction for
    /// a figure a budget ceiling reads — but it is a guess either way, so
    /// the row it lands on is marked estimated and says why.
    pub fn cost(&self, usage: &Usage) -> f64 {
        let cached = usage.cached.unwrap_or(0);
        /*
          Both are subsets of `input`, so neither is added to it.

          `saturating_sub` is what holds if an endpoint ever reports a
          write as a separate total instead: the fresh count floors at
          zero rather than wrapping, and the turn is undercharged by a
          little rather than by a wrapped `u32`.
        */
        let write = usage.write.unwrap_or(0);
        let fresh = usage.input.saturating_sub(cached).saturating_sub(write) as f64;
        let output = usage.output as f64;
        (fresh * self.input
            + cached as f64 * self.cached_input
            + write as f64 * self.input * WRITE_PREMIUM
            + output * self.output)
            / 1_000_000.0
    }
}

/// A session's running total, which is what the status bar shows.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    /// **Turns only**, never the summaries and names beside them.
    ///
    /// Every per-turn figure is divided by this, so letting a compaction
    /// count as a turn would quietly change what `$ per turn` means —
    /// and change it most on exactly the long sessions the figure is
    /// read for.
    pub turns: u32,
    pub input: u64,
    pub cached: u64,
    pub output: u64,
    /// Everything the model was paid for in this session, turns and
    /// asides together. The compaction a conversation triggered is part
    /// of what that conversation cost.
    pub cost_usd: f64,
    /// Spent by the tools rather than by the model — Exa, so far.
    pub tool_cost_usd: f64,
    /// 0–100. The honest health check on the whole caching strategy.
    ///
    /// `None` where no turn in the session reported a cache count this
    /// understands — which reads as `cache —` rather than `cache 0%`,
    /// because the second is the signature of caching being *broken* and
    /// sends somebody to look for a fault that is not there.
    pub hit_rate: Option<u8>,
    /// Turns whose numbers were worked out rather than measured.
    ///
    /// Any at all means every figure above is a floor, and the window says
    /// so instead of printing a total that looks exact.
    pub estimated_turns: u32,
    /// What was spent on requests that are not turns, one line each.
    ///
    /// Beside the turns rather than folded into them, because the
    /// question these answer is *what is the agent spending money on
    /// that I did not ask for* — and a number that is already inside
    /// another number cannot answer it.
    pub asides: Vec<Aside>,
    pub largest_tool_result: u32,
    /// Input tokens this session paid to **write** into a cache.
    ///
    /// Zero until something asks for a cache to be written, and the
    /// number to watch once something does: writes that are never read
    /// back are the one way caching costs more than not caching, and
    /// against `cached` they say which happened.
    pub cache_write: u64,
    /// Requests that carried a tool schema the one before them did not.
    ///
    /// One or two over a session is the design — `offer()` grows when the
    /// model needs something it was not given. A count near the turn
    /// count means the prefix is being rewritten over and over.
    pub prefix_rewrites: u32,
}

/// What one kind of non-turn request cost this session.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Aside {
    pub kind: Kind,
    /// `Summarising`, `Naming` — what the window prints.
    pub label: String,
    pub requests: u32,
    pub cost_usd: f64,
}

/// What one project's index has cost, as against what it was quoted.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbeddingTotals {
    pub requests: u32,
    pub chunks: u64,
    /// Billed, not estimated.
    pub tokens: u64,
    pub cost_usd: f64,
}

pub struct Ledger {
    connection: Mutex<Connection>,
}

impl Ledger {
    pub fn open(path: &Path) -> Result<Self, String> {
        let connection = Connection::open(path).map_err(|e| e.to_string())?;
        Self::from_connection(connection)
    }

    /// For tests, and for anything that wants a ledger that does not outlive
    /// the process.
    pub fn in_memory() -> Result<Self, String> {
        Self::from_connection(Connection::open_in_memory().map_err(|e| e.to_string())?)
    }

    fn from_connection(connection: Connection) -> Result<Self, String> {
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 CREATE TABLE IF NOT EXISTS turns (
                   id                  INTEGER PRIMARY KEY AUTOINCREMENT,
                   session_id          TEXT    NOT NULL,
                   surface             TEXT    NOT NULL,
                   -- One per message. See `TurnRecord::turn`: this
                   -- counted steps for a while, under a name that said
                   -- otherwise.
                   turn                INTEGER NOT NULL,
                   -- Which round trip of that message, from 1. Null
                   -- where the row is not a step of a message, and on
                   -- every row written before this existed.
                   step                INTEGER,
                   model               TEXT    NOT NULL,
                   input_tokens        INTEGER NOT NULL,
                   -- Nullable, and the null means something: the turn
                   -- was measured, and it did not say how much of it
                   -- came from cache in words this reads. Zero would be
                   -- a different claim — measured, and cached nothing —
                   -- and that is the claim that sends somebody looking
                   -- for a broken prefix that is not broken.
                   cached_tokens       INTEGER,
                   output_tokens       INTEGER NOT NULL,
                   cost_usd            REAL    NOT NULL,
                   tool_calls          INTEGER NOT NULL,
                   tool_cost_usd       REAL    NOT NULL DEFAULT 0,
                   largest_tool_result INTEGER NOT NULL,
                   wall_ms             INTEGER NOT NULL,
                   at                  INTEGER NOT NULL,
                   -- What the request was for: a step of somebody's
                   -- message, a summary, or a name. Rows written before
                   -- this column existed were all turns, which is what
                   -- the default says.
                   kind                TEXT    NOT NULL DEFAULT 'turn',
                   -- Whether these numbers were measured or worked out.
                   -- A turn the endpoint reported nothing for is not a
                   -- turn that cost nothing, and the difference has to
                   -- survive into the row or it is lost for good.
                   estimated           INTEGER NOT NULL DEFAULT 0,
                   -- Input tokens written into the endpoint's cache.
                   -- Nullable for the reason `cached_tokens` is: null
                   -- means it did not say, which is every endpoint that
                   -- was never asked to write one.
                   cache_write         INTEGER,
                   -- Whether this request carried a tool schema the one
                   -- before it did not, which rewrites the prefix.
                   tools_changed       INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE INDEX IF NOT EXISTS turns_by_session ON turns(session_id);

                 -- What the atlas spent, beside what the model spent.
                 --
                 -- A second table rather than a column on `turns`, because an
                 -- embedding run is not a turn: it belongs to a project, not
                 -- to a session, and it happens while nobody is asking
                 -- anything. Folded into `turns` it would have to invent a
                 -- session to belong to, and every per-turn average in the
                 -- window would quietly include a row that is not a turn.
                 CREATE TABLE IF NOT EXISTS embeddings (
                   id         INTEGER PRIMARY KEY AUTOINCREMENT,
                   workspace  TEXT    NOT NULL,
                   model      TEXT    NOT NULL,
                   chunks     INTEGER NOT NULL,
                   tokens     INTEGER NOT NULL,
                   cost_usd   REAL    NOT NULL,
                   at         INTEGER NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS embeddings_by_workspace
                   ON embeddings(workspace);",
            )
            .map_err(|e| format!("The agent ledger would not open: {e}"))?;

        /*
          Columns added after the table existed.

          Migrations rather than a schema bump because the file is a local
          record, not something two machines have to agree about. The error
          when one is already there is the expected case and is dropped.

          `estimated` defaults to 0, which is the right reading of every row
          written before it existed: those turns were measured, by a parser
          that had no way to say otherwise.
        */
        for column in [
            "tool_cost_usd REAL NOT NULL DEFAULT 0",
            "estimated INTEGER NOT NULL DEFAULT 0",
            "kind TEXT NOT NULL DEFAULT 'turn'",
            /*
              Nullable on purpose, and the null is the honest answer.

              A row written before this carries a `turn` that counted
              steps, so there is neither a step number to recover nor a
              message number to attach it to. A default of 1 would turn
              every old session into a conversation of single-step
              messages — the exact false reading this column exists to
              prevent.
            */
            "step INTEGER",
            /*
              Nullable, for the reason `cached_tokens` is.

              Null is *the endpoint did not say*, which is every row
              written so far and every row written by an endpoint that is
              not asked to write a cache. Zero is a different claim — it
              wrote nothing, and we watched — and only a turn that carried
              a breakpoint can make it.
            */
            "cache_write INTEGER",
            /*
              Whether the tool schema changed on this request.

              `offer()` only ever grows the offered set, so this is true
              at most once per tool per session by design. True on a
              string of consecutive rows means a router is thrashing the
              prefix, which costs a full cache write each time and is
              otherwise visible only as a bill.
            */
            "tools_changed INTEGER NOT NULL DEFAULT 0",
        ] {
            let _ = connection.execute(&format!("ALTER TABLE turns ADD COLUMN {column}"), []);
        }
        widen_cached_tokens(&connection)?;

        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    pub fn record(&self, record: &TurnRecord, price: Price) -> Result<f64, String> {
        let cost = price.cost(&record.usage);
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .execute(
                "INSERT INTO turns (session_id, surface, turn, step, model, input_tokens,
                                    cached_tokens, output_tokens, cost_usd, tool_calls,
                                    largest_tool_result, wall_ms, at, tool_cost_usd,
                                    estimated, kind, cache_write, tools_changed)
                 VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18)",
                params![
                    record.session_id,
                    record.surface.as_str(),
                    record.turn,
                    record.step,
                    record.model,
                    record.usage.input,
                    // An unknown cache count is stored as unknown. Writing
                    // zero would make it indistinguishable from a turn that
                    // measured no caching, which is the distinction the
                    // whole column exists to keep.
                    record.usage.cached,
                    record.usage.output,
                    cost,
                    record.tool_calls,
                    record.largest_tool_result,
                    record.wall_ms,
                    now_ms(),
                    record.tool_cost_usd,
                    record.estimated,
                    record.kind.as_str(),
                    // Unknown stays unknown here too: see the column.
                    record.usage.write,
                    record.tools_changed,
                ],
            )
            .map_err(|e| format!("The agent ledger would not write: {e}"))?;
        Ok(cost)
    }

    /// Writes down one embedding request, and what it cost.
    ///
    /// **Per request, not per run.** A run that is cancelled, or that dies
    /// with the laptop lid, has still been billed for everything it sent, and
    /// a ledger that only writes at the end would show nothing for it. The
    /// cost of a row per request is a few hundred rows for a whole
    /// repository.
    ///
    /// `tokens` is what the provider says it billed, never what we estimated.
    /// That is the entire point of recording it: the estimate in the settings
    /// dialog is a guess from byte counts, and this is the thing that can
    /// show the guess to be wrong.
    pub fn record_embedding(
        &self,
        workspace: &str,
        model: &str,
        chunks: u64,
        tokens: u64,
        price_per_million: Option<f64>,
    ) -> Result<f64, String> {
        let cost = price_per_million
            .map(|price| tokens as f64 / 1_000_000.0 * price)
            .unwrap_or(0.0);
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .execute(
                "INSERT INTO embeddings (workspace, model, chunks, tokens, cost_usd, at)
                 VALUES (?1,?2,?3,?4,?5,?6)",
                params![workspace, model, chunks, tokens, cost, now_ms()],
            )
            .map_err(|e| format!("The agent ledger would not write: {e}"))?;
        Ok(cost)
    }

    /// What the atlas has spent on one project, all told.
    pub fn embedding_totals(&self, workspace: &str) -> Result<EmbeddingTotals, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .query_row(
                "SELECT COUNT(*), COALESCE(SUM(chunks),0), COALESCE(SUM(tokens),0),
                        COALESCE(SUM(cost_usd),0)
                 FROM embeddings WHERE workspace = ?1",
                params![workspace],
                |row| {
                    Ok(EmbeddingTotals {
                        requests: row.get(0)?,
                        chunks: row.get(1)?,
                        tokens: row.get(2)?,
                        cost_usd: row.get(3)?,
                    })
                },
            )
            .map_err(|e| format!("The agent ledger would not read: {e}"))
    }

    /// Every row's message and step number, in the order written.
    ///
    /// For tests. The pair is the whole point of the two columns, and
    /// checking it any other way means trusting the thing under test
    /// to describe itself.
    #[cfg(test)]
    pub fn steps_of(&self, session_id: &str) -> Result<Vec<(u32, Option<u32>)>, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        let mut query = connection
            .prepare("SELECT turn, step FROM turns WHERE session_id = ?1 ORDER BY id")
            .map_err(|e| e.to_string())?;
        let rows = query
            .query_map([session_id], |row| Ok((row.get(0)?, row.get(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<Result<Vec<_>, _>>()
            .map_err(|e| e.to_string())?;
        Ok(rows)
    }

    pub fn totals(&self, session_id: &str) -> Result<Totals, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        let totals = connection
            .query_row(
                /*
                  The last column is the subtle one.

                  `SUM(cached_tokens)` skips the rows where it is NULL, so
                  dividing it by the input of *every* row would charge the
                  turns we could not read against the hit rate of the ones
                  we could — a session reading 90% would report 45% for
                  having half its turns on an endpoint that spells the
                  cache differently. So the denominator is the input of the
                  turns that reported one.
                */
                "SELECT COALESCE(SUM(kind = 'turn'),0),
                        COALESCE(SUM(input_tokens),0), COALESCE(SUM(cached_tokens),0),
                        COALESCE(SUM(output_tokens),0), COALESCE(SUM(cost_usd),0),
                        COALESCE(MAX(largest_tool_result),0), COALESCE(SUM(tool_cost_usd),0),
                        COALESCE(SUM(estimated),0),
                        COALESCE(SUM(CASE WHEN cached_tokens IS NULL
                                          THEN 0 ELSE input_tokens END),0),
                        COALESCE(SUM(cache_write),0), COALESCE(SUM(tools_changed),0)
                 FROM turns WHERE session_id = ?1",
                params![session_id],
                |row| {
                    let measured_input: u64 = row.get(8)?;
                    let cached: u64 = row.get(2)?;
                    Ok(Totals {
                        turns: row.get(0)?,
                        input: row.get(1)?,
                        cached,
                        output: row.get(3)?,
                        cost_usd: row.get(4)?,
                        tool_cost_usd: row.get(6)?,
                        hit_rate: (measured_input > 0).then(|| {
                            (((cached as f64 / measured_input as f64) * 100.0).round() as u64)
                                .min(100) as u8
                        }),
                        estimated_turns: row.get(7)?,
                        asides: Vec::new(),
                        largest_tool_result: row.get(5)?,
                        cache_write: row.get(9)?,
                        prefix_rewrites: row.get(10)?,
                    })
                },
            )
            .map_err(|e| format!("The agent ledger would not read: {e}"))?;

        Ok(Totals {
            asides: asides(&connection, session_id)?,
            ..totals
        })
    }
}

/// What this session spent on requests that were not turns.
///
/// One row per kind that actually happened, so a conversation short
/// enough never to have been summarised says nothing about summarising
/// rather than printing a reassuring `$0.00`.
fn asides(connection: &Connection, session_id: &str) -> Result<Vec<Aside>, String> {
    let mut query = connection
        .prepare(
            "SELECT kind, COUNT(*), COALESCE(SUM(cost_usd),0)
             FROM turns WHERE session_id = ?1 AND kind <> 'turn'
             GROUP BY kind ORDER BY SUM(cost_usd) DESC",
        )
        .map_err(|e| format!("The agent ledger would not read: {e}"))?;

    let rows = query
        .query_map(params![session_id], |row| {
            let kind = match row.get::<_, String>(0)?.as_str() {
                "summarise" => Kind::Summarise,
                _ => Kind::Name,
            };
            Ok(Aside {
                kind,
                label: kind.label().to_string(),
                requests: row.get(1)?,
                cost_usd: row.get(2)?,
            })
        })
        .map_err(|e| format!("The agent ledger would not read: {e}"))?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| format!("The agent ledger would not read: {e}"))
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Lets `cached_tokens` hold "nobody could read it" on a ledger written
/// before it could.
///
/// SQLite has no `ALTER COLUMN`, so dropping a `NOT NULL` means building
/// the table again and moving the rows across. Once per installation, in
/// a transaction, and skipped entirely once the column is already
/// nullable — which it is on every database created after this shipped.
///
/// **One schema everywhere** is the point. Leaving old installations on
/// the old column and only new ones on the new would mean a write that
/// succeeds on one machine and fails on another, which is the kind of
/// bug that is only ever reproduced by the person who cannot report it.
///
/// Every existing row keeps the count it was written with. They were
/// recorded by a parser that always produced a number, so some of those
/// zeroes are really *unknown* — there is no way to tell which now, and
/// inventing one would be worse than carrying them forward.
fn widen_cached_tokens(connection: &Connection) -> Result<(), String> {
    let nullable = connection
        .prepare("SELECT \"notnull\" FROM pragma_table_info('turns') WHERE name = 'cached_tokens'")
        .and_then(|mut q| q.query_row([], |row| row.get::<_, i64>(0)))
        .map(|notnull| notnull == 0)
        .map_err(|e| format!("The agent ledger would not describe itself: {e}"))?;
    if nullable {
        return Ok(());
    }

    /*
      The columns are named rather than `SELECT *`.

      `tool_cost_usd` arrived by `ALTER TABLE` on older databases and sits
      in the middle of the declaration on newer ones, so the column
      *order* differs between two installations that hold the same
      fields. A positional copy would quietly transpose them.

      This runs *after* the `ALTER` loop above, so it has to name every
      column that loop can add as well. One left out here is not left
      behind — it is dropped, and only on the installations old enough
      to need rebuilding, which are the ones nobody is testing on.
    */
    connection
        .execute_batch(
            "BEGIN;
             CREATE TABLE turns_widened (
               id                  INTEGER PRIMARY KEY AUTOINCREMENT,
               session_id          TEXT    NOT NULL,
               surface             TEXT    NOT NULL,
               turn                INTEGER NOT NULL,
               step                INTEGER,
               model               TEXT    NOT NULL,
               input_tokens        INTEGER NOT NULL,
               cached_tokens       INTEGER,
               output_tokens       INTEGER NOT NULL,
               cost_usd            REAL    NOT NULL,
               tool_calls          INTEGER NOT NULL,
               tool_cost_usd       REAL    NOT NULL DEFAULT 0,
               largest_tool_result INTEGER NOT NULL,
               wall_ms             INTEGER NOT NULL,
               at                  INTEGER NOT NULL,
               estimated           INTEGER NOT NULL DEFAULT 0,
               kind                TEXT    NOT NULL DEFAULT 'turn',
               cache_write         INTEGER,
               tools_changed       INTEGER NOT NULL DEFAULT 0
             );
             INSERT INTO turns_widened
               (id, session_id, surface, turn, step, model, input_tokens, cached_tokens,
                output_tokens, cost_usd, tool_calls, tool_cost_usd,
                largest_tool_result, wall_ms, at, estimated, kind, cache_write,
                tools_changed)
             SELECT
                id, session_id, surface, turn, step, model, input_tokens, cached_tokens,
                output_tokens, cost_usd, tool_calls, tool_cost_usd,
                largest_tool_result, wall_ms, at, estimated, kind, cache_write,
                tools_changed
             FROM turns;
             DROP TABLE turns;
             ALTER TABLE turns_widened RENAME TO turns;
             CREATE INDEX IF NOT EXISTS turns_by_session ON turns(session_id);
             COMMIT;",
        )
        .map_err(|e| format!("The agent ledger would not migrate: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    const SONNET: Price = Price {
        input: 3.0,
        cached_input: 0.30,
        output: 15.0,
    };

    fn record(turn: u32, usage: Usage) -> TurnRecord {
        TurnRecord {
            session_id: "s1".into(),
            surface: Surface::Window,
            turn,
            step: Some(1),
            model: "figy-pro".into(),
            kind: Kind::Turn,
            usage,
            estimated: false,
            tool_calls: 2,
            tool_cost_usd: 0.0,
            largest_tool_result: 1200,
            wall_ms: 900,
            tools_changed: false,
        }
    }

    #[test]
    fn a_cached_token_is_billed_once_at_the_cached_rate() {
        // Billing it at both rates overstates a well-cached session roughly
        // tenfold — the exact session caching exists to make cheap.
        let usage = Usage { input: 1_000_000, output: 0, cached: Some(900_000), write: None };
        // 100k fresh at $3 + 900k cached at $0.30 = 0.30 + 0.27
        assert!((SONNET.cost(&usage) - 0.57).abs() < 1e-9);
    }

    #[test]
    fn output_is_the_expensive_side_and_is_priced_as_such() {
        let usage = Usage { input: 0, output: 1_000_000, cached: Some(0), write: None };
        assert!((SONNET.cost(&usage) - 15.0).abs() < 1e-9);
    }

    #[test]
    fn a_turn_with_no_usage_costs_nothing_rather_than_failing() {
        assert_eq!(SONNET.cost(&Usage::default()), 0.0);
    }

    /*
      An unknown cache count is billed as though nothing cached.

      It is the overstating direction, deliberately: this figure is what a
      budget ceiling reads, and a ceiling that guesses low is not a
      ceiling. The row carries `estimated` so nothing presents it as a
      measurement.
    */
    #[test]
    fn an_unknown_cache_count_is_billed_at_the_full_rate_rather_than_assumed_free() {
        let unknown = Usage { input: 1_000_000, output: 0, cached: None, write: None };
        assert!((SONNET.cost(&unknown) - 3.0).abs() < 1e-9);

        let measured = Usage { input: 1_000_000, output: 0, cached: Some(900_000), write: None };
        assert!(
            SONNET.cost(&unknown) > SONNET.cost(&measured),
            "not knowing must never be cheaper than knowing"
        );
    }

    /*
      `cached` is a subset of `input`, so this is unreachable — which is
      the assertion.

      It used to be a guard rail: the cost was clamped at zero so a
      provider sending disjoint counts produced a wrong number instead of
      a credit. Under one convention those counts cannot be disjoint, so
      the condition no longer means "a provider is misbehaving", it means
      **a key reached `CACHED_KEYS` that denotes a separate total** — the
      one mistake that list must never make. `hit_rate` carries the
      `debug_assert` that says so; this keeps the money non-negative in
      release, where assertions are gone.
    */
    #[test]
    fn a_cache_count_larger_than_the_input_is_a_bug_and_still_never_a_credit() {
        let impossible = Usage { input: 100, output: 0, cached: Some(900), write: None };
        assert!(SONNET.cost(&impossible) >= 0.0);
    }

    #[test]
    fn turns_add_up_into_the_number_the_status_bar_shows() {
        let ledger = Ledger::in_memory().unwrap();
        ledger
            .record(&record(1, Usage { input: 1000, output: 100, cached: Some(0), write: None }), SONNET)
            .unwrap();
        ledger
            .record(&record(2, Usage { input: 3000, output: 100, cached: Some(2400), write: None }), SONNET)
            .unwrap();

        let totals = ledger.totals("s1").unwrap();
        assert_eq!(totals.turns, 2);
        assert_eq!(totals.input, 4000);
        assert_eq!(totals.cached, 2400);
        assert_eq!(totals.hit_rate, Some(60));
        assert_eq!(totals.estimated_turns, 0);
        assert!(totals.cost_usd > 0.0);
        assert_eq!(totals.largest_tool_result, 1200);
    }

    /*
      A session half of whose turns could not be read reports the hit rate
      of the half that could — not that rate halved.

      `SUM(cached_tokens)` skips the NULLs, so dividing by every row's
      input would have reported 45% for a session that cached 90% of
      everything it could measure, and 45% is a number somebody acts on.
    */
    #[test]
    fn turns_with_an_unreadable_cache_count_do_not_drag_the_hit_rate_down() {
        let ledger = Ledger::in_memory().unwrap();
        ledger
            .record(&record(1, Usage { input: 1000, output: 10, cached: Some(900), write: None }), SONNET)
            .unwrap();
        ledger
            .record(&record(2, Usage { input: 1000, output: 10, cached: None, write: None }), SONNET)
            .unwrap();

        let totals = ledger.totals("s1").unwrap();
        assert_eq!(totals.input, 2000, "both turns' tokens were still charged");
        assert_eq!(totals.hit_rate, Some(90), "of what could be measured");
    }

    #[test]
    fn a_session_nothing_could_be_read_for_has_no_hit_rate_rather_than_zero() {
        // `cache 0%` is the signature of caching being broken. Showing it
        // for turns nobody could read sends somebody to find a fault that
        // is really a missing line in `CACHED_KEYS`.
        let ledger = Ledger::in_memory().unwrap();
        ledger
            .record(&record(1, Usage { input: 1000, output: 10, cached: None, write: None }), SONNET)
            .unwrap();

        assert_eq!(ledger.totals("s1").unwrap().hit_rate, None);
    }

    #[test]
    fn a_turn_whose_numbers_were_worked_out_says_so_in_its_row() {
        let ledger = Ledger::in_memory().unwrap();
        let mut guessed = record(1, Usage { input: 800, output: 40, cached: None, write: None });
        guessed.estimated = true;
        ledger.record(&guessed, SONNET).unwrap();
        ledger
            .record(&record(2, Usage { input: 1000, output: 10, cached: Some(0), write: None }), SONNET)
            .unwrap();

        let totals = ledger.totals("s1").unwrap();
        assert_eq!(totals.turns, 2);
        assert_eq!(totals.estimated_turns, 1, "and only the one");
    }

    /*
      The migration, against the shape of database this change lands on.

      Every installation already has a `turns` table without `estimated`.
      `CREATE TABLE IF NOT EXISTS` will not touch it, so the column
      arrives by `ALTER TABLE` and the error for a column already there is
      the expected case.
    */
    #[test]
    fn a_ledger_written_before_the_estimated_column_still_records_a_turn() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE turns (
                   id                  INTEGER PRIMARY KEY AUTOINCREMENT,
                   session_id          TEXT    NOT NULL,
                   surface             TEXT    NOT NULL,
                   turn                INTEGER NOT NULL,
                   model               TEXT    NOT NULL,
                   input_tokens        INTEGER NOT NULL,
                   cached_tokens       INTEGER NOT NULL,
                   output_tokens       INTEGER NOT NULL,
                   cost_usd            REAL    NOT NULL,
                   tool_calls          INTEGER NOT NULL,
                   largest_tool_result INTEGER NOT NULL,
                   wall_ms             INTEGER NOT NULL,
                   at                  INTEGER NOT NULL
                 );",
            )
            .unwrap();

        connection
            .execute(
                "INSERT INTO turns (session_id, surface, turn, model, input_tokens,
                                    cached_tokens, output_tokens, cost_usd, tool_calls,
                                    largest_tool_result, wall_ms, at)
                 VALUES ('s1','window',1,'figy-pro',5000,4000,120,0.05,2,1200,900,1)",
                [],
            )
            .unwrap();

        let ledger = Ledger::from_connection(connection).unwrap();

        // The history survived the table being rebuilt under it.
        let before = ledger.totals("s1").unwrap();
        assert_eq!(before.turns, 1);
        assert_eq!(before.input, 5000);
        assert_eq!(before.cached, 4000, "the old row kept the count it was written with");
        assert!((before.cost_usd - 0.05).abs() < 1e-9);
        assert_eq!(before.estimated_turns, 0, "an old row was measured, not guessed");

        // And the column it could not hold now holds it.
        ledger
            .record(&record(2, Usage { input: 1000, output: 10, cached: None, write: None }), SONNET)
            .unwrap();
        let after = ledger.totals("s1").unwrap();
        assert_eq!(after.turns, 2);
        assert_eq!(after.hit_rate, Some(80), "measured only against the turn that said");

        /*
          The old row has no step, and that is the answer rather than
          a gap to fill.

          Its `turn` counted round trips, so there is no message to
          attach a step to. Defaulting it to 1 would read every
          archived session as a conversation of single-step messages —
          which is the false reading the column was added to prevent,
          written into the data this time.
        */
        let steps: Vec<Option<u32>> = ledger
            .connection
            .lock()
            .unwrap()
            .prepare("SELECT step FROM turns ORDER BY id")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(steps, vec![None, Some(1)]);
    }

    /*
      The rebuild runs after the `ALTER` loop, so a column added there
      has to be named in it as well — one that is not does not survive,
      and only on the installations old enough to be rebuilt.
    */
    #[test]
    fn a_column_added_since_survives_the_table_being_rebuilt_under_it() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE turns (
                   id                  INTEGER PRIMARY KEY AUTOINCREMENT,
                   session_id          TEXT    NOT NULL,
                   surface             TEXT    NOT NULL,
                   turn                INTEGER NOT NULL,
                   model               TEXT    NOT NULL,
                   input_tokens        INTEGER NOT NULL,
                   cached_tokens       INTEGER NOT NULL,
                   output_tokens       INTEGER NOT NULL,
                   cost_usd            REAL    NOT NULL,
                   tool_calls          INTEGER NOT NULL,
                   largest_tool_result INTEGER NOT NULL,
                   wall_ms             INTEGER NOT NULL,
                   at                  INTEGER NOT NULL
                 );",
            )
            .unwrap();
        let ledger = Ledger::from_connection(connection).unwrap();

        let columns: Vec<String> = ledger
            .connection
            .lock()
            .unwrap()
            .prepare("SELECT name FROM pragma_table_info('turns')")
            .unwrap()
            .query_map([], |row| row.get(0))
            .unwrap()
            .map(Result::unwrap)
            .collect();

        for column in [
            "step",
            "kind",
            "estimated",
            "tool_cost_usd",
            "cache_write",
            "tools_changed",
        ] {
            assert!(columns.contains(&column.to_string()), "the rebuild dropped {column}");
        }
    }

    /*
      A ledger written before these columns existed still reads and still
      writes.

      The file is a local record that nobody migrates by hand, so the
      only acceptable answer to an old one is to open it. The rows in it
      keep a null write count, which is the truth about them: nothing
      measured what they wrote.
    */
    #[test]
    fn a_ledger_written_before_the_cache_columns_still_takes_a_turn() {
        let connection = Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                "CREATE TABLE turns (
                   id                  INTEGER PRIMARY KEY AUTOINCREMENT,
                   session_id          TEXT    NOT NULL,
                   surface             TEXT    NOT NULL,
                   turn                INTEGER NOT NULL,
                   model               TEXT    NOT NULL,
                   input_tokens        INTEGER NOT NULL,
                   cached_tokens       INTEGER,
                   output_tokens       INTEGER NOT NULL,
                   cost_usd            REAL    NOT NULL,
                   tool_calls          INTEGER NOT NULL,
                   largest_tool_result INTEGER NOT NULL,
                   wall_ms             INTEGER NOT NULL,
                   at                  INTEGER NOT NULL
                 );
                 INSERT INTO turns (session_id, surface, turn, model, input_tokens,
                                    cached_tokens, output_tokens, cost_usd, tool_calls,
                                    largest_tool_result, wall_ms, at)
                 VALUES ('s1','window',1,'figy-pro',1000,900,10,0.01,0,0,100,0);",
            )
            .unwrap();
        let ledger = Ledger::from_connection(connection).unwrap();

        ledger
            .record(
                &record(2, Usage { input: 1000, output: 10, cached: Some(900), write: Some(400) }),
                SONNET,
            )
            .unwrap();

        let totals = ledger.totals("s1").unwrap();
        assert_eq!(totals.turns, 2, "the row written before the columns is still a turn");
        assert_eq!(totals.cache_write, 400, "and the old row contributes no writes it never had");
    }

    /*
      A write is not a read, and billing it as one is how a breakpoint
      that writes every turn and reads once comes to look free.
    */
    #[test]
    fn a_written_token_is_billed_at_a_premium_rather_than_at_the_cached_rate() {
        let wrote = Usage { input: 1_000_000, output: 0, cached: Some(0), write: Some(1_000_000) };
        // A million written at 1.25 × $3.
        assert!((SONNET.cost(&wrote) - 3.75).abs() < 1e-9);

        let read = Usage { input: 1_000_000, output: 0, cached: Some(1_000_000), write: None };
        assert!(
            SONNET.cost(&wrote) > SONNET.cost(&read),
            "writing a cache must cost more than reading one, or the ledger cannot tell them apart"
        );
    }

    #[test]
    fn a_written_token_is_billed_once_and_not_also_as_fresh_input() {
        // The same arrangement as `cached`, pointing the other way: the
        // write is part of the input, not a second total beside it.
        let usage = Usage { input: 1_000_000, output: 0, cached: Some(600_000), write: Some(400_000) };
        // 600k read at $0.30 + 400k written at $3.75, and nothing fresh.
        assert!((SONNET.cost(&usage) - (0.18 + 1.5)).abs() < 1e-9);
    }

    #[test]
    fn an_endpoint_that_said_nothing_about_writing_stores_unknown_rather_than_zero() {
        let ledger = Ledger::in_memory().unwrap();
        ledger
            .record(&record(1, Usage { input: 1000, output: 10, cached: Some(900), write: None }), SONNET)
            .unwrap();

        let stored: Option<u32> = ledger
            .connection
            .lock()
            .unwrap()
            .query_row("SELECT cache_write FROM turns WHERE session_id = 's1'", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert_eq!(stored, None, "zero would be a measurement nobody took");
    }

    /*
      The prefix being rewritten is a fact about one request.

      `offer` grows the tool set once per tool, so one or two of these in
      a session is the design. A count near the turn count is a router
      thrashing the cache, and this column is the only place it shows.
    */
    #[test]
    fn the_request_that_carried_a_new_tool_schema_is_the_one_marked() {
        let ledger = Ledger::in_memory().unwrap();
        let mut grew = record(1, Usage { input: 1000, output: 10, cached: Some(0), write: None });
        grew.tools_changed = true;
        ledger.record(&grew, SONNET).unwrap();
        ledger
            .record(&record(2, Usage { input: 1000, output: 10, cached: Some(900), write: None }), SONNET)
            .unwrap();

        assert_eq!(ledger.totals("s1").unwrap().prefix_rewrites, 1);
    }

    #[test]
    fn widening_the_cache_column_twice_changes_nothing() {
        // It runs on every open. The second one must find a nullable
        // column and return, rather than rebuild the table again.
        let ledger = Ledger::in_memory().unwrap();
        ledger
            .record(&record(1, Usage { input: 1000, output: 10, cached: Some(900), write: None }), SONNET)
            .unwrap();

        let connection = ledger.connection.lock().unwrap();
        widen_cached_tokens(&connection).unwrap();
        widen_cached_tokens(&connection).unwrap();
        drop(connection);

        assert_eq!(ledger.totals("s1").unwrap().turns, 1);
    }

    #[test]
    fn one_session_does_not_see_another() {
        let ledger = Ledger::in_memory().unwrap();
        ledger
            .record(&record(1, Usage { input: 1000, output: 10, cached: Some(0), write: None }), SONNET)
            .unwrap();
        let mut other = record(1, Usage { input: 9999, output: 10, cached: Some(0), write: None });
        other.session_id = "s2".into();
        ledger.record(&other, SONNET).unwrap();

        assert_eq!(ledger.totals("s1").unwrap().input, 1000);
        assert_eq!(ledger.totals("s2").unwrap().input, 9999);
    }

    #[test]
    fn what_the_tools_spent_is_counted_apart_from_the_model() {
        // Exa bills per call. Folding it into the model's cost would make
        // a search-heavy session look like an expensive model.
        let ledger = Ledger::in_memory().unwrap();
        let mut turn = record(1, Usage { input: 100, output: 10, cached: Some(0), write: None });
        turn.tool_cost_usd = 0.012;
        ledger.record(&turn, SONNET).unwrap();

        let totals = ledger.totals("s1").unwrap();
        assert!((totals.tool_cost_usd - 0.012).abs() < 1e-9);
        assert!(totals.cost_usd < 0.01, "the model's own cost is unchanged");
    }

    #[test]
    fn a_session_with_no_turns_reads_as_zero_rather_than_an_error() {
        let ledger = Ledger::in_memory().unwrap();
        let totals = ledger.totals("never-happened").unwrap();
        assert_eq!(totals.turns, 0);
        assert_eq!(totals.hit_rate, None, "no turns is no rate, not a rate of zero");
    }

    #[test]
    fn a_zero_hit_rate_across_a_long_session_is_visible() {
        // The whole reason the column exists: this is what a silently
        // invalidated prefix looks like, and it has to be readable at a
        // glance rather than inferred from the bill.
        let ledger = Ledger::in_memory().unwrap();
        for turn in 1..=20 {
            ledger
                .record(
                    &record(turn, Usage { input: 20_000, output: 300, cached: Some(0), write: None }),
                    SONNET,
                )
                .unwrap();
        }
        let totals = ledger.totals("s1").unwrap();
        assert_eq!(totals.hit_rate, Some(0), "measured, and nothing cached");
        assert_eq!(totals.turns, 20);
    }

    #[test]
    fn what_the_atlas_spent_is_recorded_per_request_and_adds_up() {
        // Per request rather than per run: a run killed by a closing lid has
        // still been billed for everything it sent.
        let ledger = Ledger::in_memory().unwrap();
        for _ in 0..3 {
            ledger
                .record_embedding("ws", "text-embedding-3-small", 2_000, 500_000, Some(0.02))
                .unwrap();
        }

        let totals = ledger.embedding_totals("ws").unwrap();
        assert_eq!(totals.requests, 3);
        assert_eq!(totals.chunks, 6_000);
        assert_eq!(totals.tokens, 1_500_000);
        assert!((totals.cost_usd - 0.03).abs() < 1e-9, "{totals:?}");
    }

    #[test]
    fn one_project_s_spend_is_not_another_s() {
        let ledger = Ledger::in_memory().unwrap();
        ledger.record_embedding("a", "m", 1, 1_000, Some(1.0)).unwrap();
        ledger.record_embedding("b", "m", 1, 9_000, Some(1.0)).unwrap();

        assert_eq!(ledger.embedding_totals("a").unwrap().tokens, 1_000);
        assert_eq!(ledger.embedding_totals("b").unwrap().tokens, 9_000);
        // A project nobody has indexed reads as zero, not as an error.
        assert_eq!(ledger.embedding_totals("c").unwrap(), EmbeddingTotals::default());
    }

    #[test]
    fn with_no_price_set_the_tokens_are_still_recorded() {
        /*
          The thing that makes an unpriced run recoverable. The provider
          reports tokens whether or not anybody has typed a price; recording
          them means somebody who sets the price afterwards can work out what
          it cost, where a ledger that skipped the row could not.
        */
        let ledger = Ledger::in_memory().unwrap();
        let cost = ledger.record_embedding("ws", "m", 10, 40_000, None).unwrap();

        assert_eq!(cost, 0.0);
        let totals = ledger.embedding_totals("ws").unwrap();
        assert_eq!(totals.tokens, 40_000);
        assert_eq!(totals.cost_usd, 0.0);
    }
}
