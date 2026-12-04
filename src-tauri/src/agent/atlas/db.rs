//! The atlas on disk.
//!
//! `figy-atlas.db`, in `app_data_dir()` beside `figy-agent.db`. Three things
//! about where it lives, each of which is a decision rather than a default:
//!
//! - **Not `figyman.db`.** That one syncs to a user's own Postgres, and
//!   `ledger.rs` already makes this argument for token rows. It goes double
//!   here: this file holds symbol names and, once the chunker exists, extracts
//!   of the user's source.
//! - **Not inside `figy-agent.db`.** Deleting the atlas should cost a
//!   re-index and nothing else; deleting it along with somebody's
//!   conversations would make "clear the index" a frightening button.
//! - **One file for every workspace**, with a `workspace` column, because a
//!   person has several projects and one application. The same identifier
//!   becomes Milvus's partition key in phase 6, so the isolation is the same
//!   shape on both sides.
//!
//! ## The schema is the whole plan, written early on purpose
//!
//! `symbols`, `edges` and `manifest` are empty until phases 2, 9 and 6. They
//! are created now because a migration that adds a table to a live database is
//! a thing to get right once, and the shape is already settled in
//! `docs/code-intillegence-idea/FIGY-ATLAS.md`.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

use rusqlite::{params, Connection};

use super::chunk::Chunk;
use super::merkle::Changes;
use super::parse::{Import, Symbol};
use super::walk::Candidate;

/// Everything one parse produced, ready to be written with its file.
#[derive(Debug, Clone, Default)]
pub struct ParsedFile {
    pub path: String,
    pub symbols: Vec<Symbol>,
    pub imports: Vec<Import>,
    pub chunks: Vec<(String, Chunk)>,
}

/// One chunk, as the manifest knows it — which is everything about it except
/// its text.
///
/// The text is deliberately not stored: it is in the file, and a second copy
/// of every chunk would roughly double the database for a value that is one
/// read away. What is stored is what the embedder needs to decide *whether*
/// to read — the id, the content hash, the size, and whether Milvus has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChunkRow {
    pub chunk_id: String,
    pub hash: String,
    pub bytes: usize,
    pub embedded: bool,
}

/// A file as the atlas last saw it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileRow {
    pub path: String,
    pub lang: Option<String>,
    pub size: u64,
    pub mtime: i64,
    pub hash: String,
}

impl FileRow {
    /// Whether `candidate` can reuse this row's hash without being opened.
    ///
    /// Size **and** mtime, never one of them: a same-length edit is the
    /// ordinary case for a one-character fix, and a file restored from a
    /// backup can have an old mtime with new bytes. Together they are what
    /// every build system in use trusts, and the root-hash comparison catches
    /// the pathological remainder on the next full pass.
    pub fn matches(&self, candidate: &Candidate) -> bool {
        self.size == candidate.size && self.mtime == candidate.mtime
    }
}

pub struct Db {
    connection: Mutex<Connection>,
}

impl Db {
    pub fn open(path: &Path) -> Result<Self, String> {
        let connection = Connection::open(path).map_err(|e| e.to_string())?;
        Self::from_connection(connection)
    }

    /// For tests, and for anything that wants an atlas that does not outlive
    /// the process.
    pub fn in_memory() -> Result<Self, String> {
        Self::from_connection(Connection::open_in_memory().map_err(|e| e.to_string())?)
    }

    fn from_connection(connection: Connection) -> Result<Self, String> {
        connection
            .execute_batch(
                "PRAGMA journal_mode=WAL;
                 PRAGMA foreign_keys=ON;

                 CREATE TABLE IF NOT EXISTS files (
                   workspace  TEXT    NOT NULL,
                   path       TEXT    NOT NULL,
                   lang       TEXT,
                   size       INTEGER NOT NULL,
                   mtime      INTEGER NOT NULL,
                   hash       TEXT    NOT NULL,
                   indexed_at INTEGER NOT NULL,
                   PRIMARY KEY (workspace, path)
                 );

                 CREATE TABLE IF NOT EXISTS merkle (
                   workspace TEXT NOT NULL,
                   path      TEXT NOT NULL,
                   hash      TEXT NOT NULL,
                   kind      TEXT NOT NULL,
                   PRIMARY KEY (workspace, path)
                 );

                 CREATE TABLE IF NOT EXISTS symbols (
                   workspace TEXT    NOT NULL,
                   path      TEXT    NOT NULL,
                   name      TEXT    NOT NULL,
                   kind      TEXT    NOT NULL,
                   line      INTEGER NOT NULL,
                   col       INTEGER NOT NULL,
                   parent    TEXT,
                   signature TEXT,
                   -- Whether this is a test rather than the thing tested.
                   -- Stored rather than worked out at query time, because
                   -- the rule reads a path and a parent and SQL would have
                   -- to do it per candidate row on every search.
                   is_test   INTEGER NOT NULL DEFAULT 0
                 );
                 CREATE INDEX IF NOT EXISTS symbols_by_name
                   ON symbols(workspace, name);
                 CREATE INDEX IF NOT EXISTS symbols_by_path
                   ON symbols(workspace, path);

                 -- What `atlas_symbol` actually searches. One row per symbol,
                 -- sharing its rowid, holding the words that symbol should be
                 -- findable by — see `terms.rs`, which builds them.
                 --
                 -- Not an `external content` table, though the shape invites
                 -- one. External content re-reads columns from `symbols` by
                 -- name, and the indexed text here is *derived*: `refreshToken`
                 -- is stored as itself and as `refresh` and `Token`, and no
                 -- column of `symbols` holds that. The cost of owning the text
                 -- is a second copy of a few words per symbol, which on this
                 -- repository is well under a megabyte.
                 CREATE VIRTUAL TABLE IF NOT EXISTS symbols_fts USING fts5(terms);

                 -- Deletion is a trigger; insertion is not, and the asymmetry
                 -- is deliberate. SQL cannot split `refreshToken`, so the rows
                 -- have to be written from Rust — but *forgetting* to delete is
                 -- the failure that matters, because it leaves the index
                 -- confidently returning functions that no longer exist. A
                 -- trigger means that cannot happen however a symbol is
                 -- removed, including by a path nobody has written yet.
                 CREATE TRIGGER IF NOT EXISTS symbols_fts_follows_deletes
                   AFTER DELETE ON symbols BEGIN
                     DELETE FROM symbols_fts WHERE rowid = old.rowid;
                   END;

                 CREATE TABLE IF NOT EXISTS edges (
                   workspace TEXT NOT NULL,
                   from_path TEXT NOT NULL,
                   to_path   TEXT NOT NULL,
                   kind      TEXT NOT NULL
                 );
                 CREATE INDEX IF NOT EXISTS edges_by_from
                   ON edges(workspace, from_path);
                 CREATE INDEX IF NOT EXISTS edges_by_to
                   ON edges(workspace, to_path);

                 CREATE TABLE IF NOT EXISTS manifest (
                   workspace   TEXT NOT NULL,
                   chunk_id    TEXT NOT NULL,
                   path        TEXT NOT NULL,
                   hash        TEXT NOT NULL,
                   -- The bytes of text this chunk will be billed for.
                   --
                   -- Stored rather than recomputed, because the two things
                   -- that want it both want it when the text is not in hand:
                   -- the cost estimate, which runs when somebody opens a
                   -- settings dialog, and phase 6's batching, which has to
                   -- fill a request to the provider's token ceiling without
                   -- going over it.
                   bytes       INTEGER NOT NULL DEFAULT 0,
                   embedded_at INTEGER,
                   PRIMARY KEY (workspace, chunk_id)
                 );
                 CREATE INDEX IF NOT EXISTS manifest_by_path
                   ON manifest(workspace, path);

                 CREATE TABLE IF NOT EXISTS state (
                   workspace TEXT NOT NULL,
                   key       TEXT NOT NULL,
                   value     TEXT NOT NULL,
                   PRIMARY KEY (workspace, key)
                 );",
            )
            .map_err(|e| format!("The atlas database would not open: {e}"))?;

        Ok(Self {
            connection: Mutex::new(connection),
        })
    }

    /// Every file the atlas has a hash for, by relative path.
    pub fn files(&self, workspace: &str) -> Result<HashMap<String, FileRow>, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        let mut statement = connection
            .prepare("SELECT path, lang, size, mtime, hash FROM files WHERE workspace = ?1")
            .map_err(|e| e.to_string())?;

        let rows = statement
            .query_map(params![workspace], |row| {
                Ok(FileRow {
                    path: row.get(0)?,
                    lang: row.get(1)?,
                    size: row.get::<_, i64>(2)? as u64,
                    mtime: row.get(3)?,
                    hash: row.get(4)?,
                })
            })
            .map_err(|e| e.to_string())?;

        let mut files = HashMap::new();
        for row in rows {
            let row = row.map_err(|e| e.to_string())?;
            files.insert(row.path.clone(), row);
        }
        Ok(files)
    }

    pub fn root_hash(&self, workspace: &str) -> Result<Option<String>, String> {
        self.state(workspace, ROOT_HASH)
    }

    pub fn state(&self, workspace: &str, key: &str) -> Result<Option<String>, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .query_row(
                "SELECT value FROM state WHERE workspace = ?1 AND key = ?2",
                params![workspace, key],
                |row| row.get(0),
            )
            .map(Some)
            .or_else(|e| match e {
                rusqlite::Error::QueryReturnedNoRows => Ok(None),
                other => Err(other.to_string()),
            })
    }

    pub fn set_state(&self, workspace: &str, key: &str, value: &str) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .execute(
                "INSERT INTO state (workspace, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT(workspace, key) DO UPDATE SET value = excluded.value",
                params![workspace, key, value],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    /// Writes a completed scan: the files, the tree, and the new root.
    ///
    /// **One transaction.** A scan that is interrupted leaves the previous
    /// state exactly as it was, so the next run re-`stat`s a tree it already
    /// has hashes for and re-reads only what genuinely moved. The alternative
    /// — rows from two different walks in the same table — is an atlas that is
    /// confidently wrong about a file, which is the one failure here that
    /// produces a bad edit rather than a wasted turn.
    pub fn apply(
        &self,
        workspace: &str,
        rows: &[FileRow],
        parsed: &[ParsedFile],
        tree: &super::merkle::Tree,
        changes: &Changes,
        now: i64,
    ) -> Result<(), String> {
        let mut connection = self.connection.lock().map_err(|e| e.to_string())?;
        let transaction = connection.transaction().map_err(|e| e.to_string())?;

        // A reparsed file's old symbols, edges and chunks go before its new
        // ones. Updating in place would leave behind every symbol that was
        // deleted in this edit, which is how an index starts confidently
        // pointing at functions that no longer exist.
        for file in parsed {
            for (table, column) in [
                ("symbols", "path"),
                ("edges", "from_path"),
                ("manifest", "path"),
            ] {
                transaction
                    .execute(
                        &format!("DELETE FROM {table} WHERE workspace = ?1 AND {column} = ?2"),
                        params![workspace, file.path],
                    )
                    .map_err(|e| e.to_string())?;
            }

            for symbol in &file.symbols {
                transaction
                    .execute(
                        "INSERT INTO symbols
                           (workspace, path, name, kind, line, col, parent, signature, is_test)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                        params![
                            workspace,
                            file.path,
                            symbol.name,
                            symbol.kind,
                            symbol.line,
                            symbol.col,
                            symbol.parent,
                            symbol.signature,
                            super::walk::is_test_symbol(
                                &file.path,
                                symbol.parent.as_deref(),
                                &symbol.name
                            )
                        ],
                    )
                    .map_err(|e| e.to_string())?;

                // Same rowid as the row just written, which is what ties the
                // two tables together — there is no foreign key here, only
                // this line and the delete trigger above.
                transaction
                    .execute(
                        "INSERT INTO symbols_fts (rowid, terms) VALUES (?1, ?2)",
                        params![
                            transaction.last_insert_rowid(),
                            super::terms::terms_for(
                                &symbol.name,
                                symbol.parent.as_deref(),
                                &file.path
                            )
                        ],
                    )
                    .map_err(|e| e.to_string())?;
            }

            for import in &file.imports {
                transaction
                    .execute(
                        "INSERT INTO edges (workspace, from_path, to_path, kind)
                         VALUES (?1, ?2, ?3, 'import')",
                        params![workspace, file.path, import.specifier],
                    )
                    .map_err(|e| e.to_string())?;
            }

            for (id, chunk) in &file.chunks {
                transaction
                    .execute(
                        "INSERT INTO manifest (workspace, chunk_id, path, hash, bytes, embedded_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, NULL)
                         ON CONFLICT(workspace, chunk_id) DO UPDATE SET
                           path = excluded.path,
                           hash = excluded.hash,
                           bytes = excluded.bytes",
                        params![
                            workspace,
                            id,
                            file.path,
                            chunk_hash(chunk),
                            chunk.text.len() as i64
                        ],
                    )
                    .map_err(|e| e.to_string())?;
            }
        }

        for path in &changes.removed {
            transaction
                .execute(
                    "DELETE FROM files WHERE workspace = ?1 AND path = ?2",
                    params![workspace, path],
                )
                .map_err(|e| e.to_string())?;
            // Everything downstream of a file that no longer exists goes with
            // it. `manifest` is how phase 6 knows which Milvus rows to delete,
            // so these deletions have to happen even while those tables are
            // empty — the alternative is an orphan nobody ever looks for.
            for table in ["symbols", "edges", "manifest"] {
                let column = if table == "edges" { "from_path" } else { "path" };
                transaction
                    .execute(
                        &format!("DELETE FROM {table} WHERE workspace = ?1 AND {column} = ?2"),
                        params![workspace, path],
                    )
                    .map_err(|e| e.to_string())?;
            }
        }

        for row in rows {
            transaction
                .execute(
                    "INSERT INTO files (workspace, path, lang, size, mtime, hash, indexed_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                     ON CONFLICT(workspace, path) DO UPDATE SET
                       lang = excluded.lang,
                       size = excluded.size,
                       mtime = excluded.mtime,
                       hash = excluded.hash,
                       indexed_at = excluded.indexed_at",
                    params![
                        workspace,
                        row.path,
                        row.lang,
                        row.size as i64,
                        row.mtime,
                        row.hash,
                        now
                    ],
                )
                .map_err(|e| e.to_string())?;
        }

        transaction
            .execute(
                "DELETE FROM merkle WHERE workspace = ?1",
                params![workspace],
            )
            .map_err(|e| e.to_string())?;
        for (path, hash) in tree.files() {
            transaction
                .execute(
                    "INSERT INTO merkle (workspace, path, hash, kind) VALUES (?1, ?2, ?3, 'file')",
                    params![workspace, path, hash],
                )
                .map_err(|e| e.to_string())?;
        }

        transaction
            .execute(
                "INSERT INTO state (workspace, key, value) VALUES (?1, ?2, ?3)
                 ON CONFLICT(workspace, key) DO UPDATE SET value = excluded.value",
                params![workspace, ROOT_HASH, tree.root()],
            )
            .map_err(|e| e.to_string())?;

        transaction.commit().map_err(|e| e.to_string())
    }

    /// Drops a workspace entirely — the **Forget this project** button.
    ///
    /// Phase 5 pairs this with deleting the Milvus partition. Here it is the
    /// local half, and it is deliberately total: a feature that sends code
    /// somewhere needs a way to take it back that leaves nothing behind.
    pub fn forget(&self, workspace: &str) -> Result<(), String> {
        let mut connection = self.connection.lock().map_err(|e| e.to_string())?;
        let transaction = connection.transaction().map_err(|e| e.to_string())?;
        for table in ["files", "merkle", "symbols", "edges", "manifest", "state"] {
            transaction
                .execute(
                    &format!("DELETE FROM {table} WHERE workspace = ?1"),
                    params![workspace],
                )
                .map_err(|e| e.to_string())?;
        }
        transaction.commit().map_err(|e| e.to_string())
    }

    /// How many files the atlas holds for a workspace. For the map line.
    pub fn count(&self, workspace: &str) -> Result<usize, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .query_row(
                "SELECT COUNT(*) FROM files WHERE workspace = ?1",
                params![workspace],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| count as usize)
            .map_err(|e| e.to_string())
    }
}

/// The key the workspace's root hash is stored under.
pub const ROOT_HASH: &str = "merkle.root";

/// The grammar and chunker versions this workspace was last parsed with.
///
/// A bump in either invalidates every symbol and chunk, because both were
/// produced by rules that have since changed. Phase 6 reads the same keys to
/// decide whether a re-embed is owed.
pub const GRAMMAR_VERSION_KEY: &str = "parse.grammar";
pub const CHUNKER_VERSION_KEY: &str = "parse.chunker";

/// The version of what gets *stored*, as opposed to how it was parsed.
///
/// The third lever, and the one that covers this file rather than
/// `parse.rs` or `chunk.rs`. A symbol extracted by an unchanged grammar can
/// still be stored wrongly — indexed under terms built by an older rule, or
/// not indexed at all because the table it belongs in did not exist when it
/// was written. Neither of the other two keys notices that, so a change to
/// the schema or to `terms.rs` bumps this one instead of borrowing a key
/// whose name would then be a lie.
pub const INDEX_VERSION_KEY: &str = "index.schema";

/// Bumped by: `symbols_fts` and its terms, then `is_test` (phase 3), then
/// `manifest.bytes` (phase 5).
pub const INDEX_VERSION: &str = "3";

fn chunk_hash(chunk: &Chunk) -> String {
    super::merkle::leaf_hash("chunk", chunk.text.as_bytes())
}

impl Db {
    /// What `atlas_symbol` asks: declarations matching a question in words.
    ///
    /// ## The ordering, which is three rules and not a relevance score
    ///
    /// BM25 alone gets this wrong in a way that is obvious the first time you
    /// see it. Asking for `scan` returns `rescan_everything` above `scan`,
    /// because BM25 scores a short document higher and a symbol's indexed
    /// text is a handful of words either way. So an exact name match is
    /// pinned first and a prefix match second, and BM25 breaks ties inside
    /// each band:
    ///
    /// 1. **The name is exactly what was asked for.** If `scan` exists, it is
    ///    the first result for `scan`. Nothing outranks that.
    /// 2. **The name starts with it.** `scanner` before `rescan`.
    /// 3. **Code before tests of it**, which is the rule that was added last
    ///    and after watching the index answer a real question badly. Asking
    ///    this repository for "chunk file" returned five tests and no code:
    ///    the house style names tests in a whole sentence, so to BM25 a test
    ///    is simply a better match for any question asked in words. See
    ///    [`super::walk::is_test_symbol`].
    /// 4. **BM25**, then path and line, so the order is stable between runs
    ///    and a test can assert on it.
    ///
    /// Both of the first two compare with `lower()` rather than SQLite's
    /// `LIKE`, whose case-insensitivity is ASCII-only — `LIKE` would make
    /// `TOKEN` equal `token` and leave two Bengali spellings unequal, which
    /// is a rule with no principle behind it.
    pub fn search_symbols(
        &self,
        workspace: &str,
        query: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<(String, Symbol)>, String> {
        let Some(matching) = super::terms::match_query(query) else {
            return Ok(Vec::new());
        };
        let narrow = self.matching_symbols(workspace, &matching, query, kind, limit)?;
        if !narrow.is_empty() {
            return Ok(narrow);
        }
        // Nothing matched every word. See [`super::terms::match_any`]: a
        // question typed as a sentence matches every word of nothing, and an
        // empty list is never the better answer. Widening only here means a
        // query that worked is answered exactly as it was before.
        match super::terms::match_any(query) {
            Some(any) => self.matching_symbols(workspace, &any, query, kind, limit),
            None => Ok(Vec::new()),
        }
    }

    /// One pass of [`Self::search_symbols`], given the `MATCH` expression.
    fn matching_symbols(
        &self,
        workspace: &str,
        matching: &str,
        query: &str,
        kind: Option<&str>,
        limit: usize,
    ) -> Result<Vec<(String, Symbol)>, String> {
        let folded = query.trim().to_lowercase();
        let starting = format!("{folded}%");

        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        let mut statement = connection
            .prepare(
                // `symbols_fts` is spelled out rather than aliased, because
                // `bm25()` takes the FTS table's *name* and rejects an alias
                // with "no such column".
                "SELECT s.path, s.name, s.kind, s.line, s.col, s.parent, s.signature
                 FROM symbols_fts
                 JOIN symbols s ON s.rowid = symbols_fts.rowid
                 WHERE symbols_fts.terms MATCH ?1
                   AND s.workspace = ?2
                   AND (?3 IS NULL OR s.kind = ?3)
                 ORDER BY
                   CASE
                     WHEN lower(s.name) = ?4 THEN 0
                     WHEN lower(s.name) LIKE ?5 THEN 1
                     ELSE 2
                   END,
                   s.is_test,
                   bm25(symbols_fts),
                   s.path,
                   s.line
                 LIMIT ?6",
            )
            .map_err(|e| e.to_string())?;

        let rows = statement
            .query_map(
                params![matching, workspace, kind, folded, starting, limit as i64],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        Symbol {
                            name: row.get(1)?,
                            kind: row.get(2)?,
                            line: row.get(3)?,
                            col: row.get(4)?,
                            end_line: 0,
                            parent: row.get(5)?,
                            signature: row.get(6)?,
                        },
                    ))
                },
            )
            // An FTS5 syntax error would surface here. `match_query` is what
            // makes that unreachable, and its tests are what keep it so.
            .map_err(|e| format!("the symbol index could not be searched: {e}"))?;

        rows.map(|row| row.map_err(|e| e.to_string())).collect()
    }

    /// Symbols with exactly this name. The precise question, where
    /// [`Self::search_symbols`] is the one asked in words.
    pub fn symbols_named(
        &self,
        workspace: &str,
        name: &str,
        limit: usize,
    ) -> Result<Vec<(String, Symbol)>, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        let mut statement = connection
            .prepare(
                "SELECT path, name, kind, line, col, parent, signature
                 FROM symbols
                 WHERE workspace = ?1 AND name = ?2
                 ORDER BY path, line
                 LIMIT ?3",
            )
            .map_err(|e| e.to_string())?;

        let rows = statement
            .query_map(params![workspace, name, limit as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    Symbol {
                        name: row.get(1)?,
                        kind: row.get(2)?,
                        line: row.get(3)?,
                        col: row.get(4)?,
                        end_line: 0,
                        parent: row.get(5)?,
                        signature: row.get(6)?,
                    },
                ))
            })
            .map_err(|e| e.to_string())?;

        rows.map(|row| row.map_err(|e| e.to_string())).collect()
    }

    /// What a file imports, as written. Phase 9 resolves these to paths.
    pub fn imports_of(&self, workspace: &str, path: &str) -> Result<Vec<String>, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        let mut statement = connection
            .prepare(
                "SELECT to_path FROM edges
                 WHERE workspace = ?1 AND from_path = ?2 AND kind = 'import'
                 ORDER BY to_path",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params![workspace, path], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.map(|row| row.map_err(|e| e.to_string())).collect()
    }

    pub fn symbol_count(&self, workspace: &str) -> Result<usize, String> {
        self.count_in("symbols", workspace)
    }

    /// How many chunks are waiting to be embedded. Phase 5's cost estimate.
    pub fn chunk_count(&self, workspace: &str) -> Result<usize, String> {
        self.count_in("manifest", workspace)
    }

    /// The text those chunks hold, in bytes — what a provider bills for.
    ///
    /// Not the size of the files. Every chunk carries a header line, and a
    /// windowed file repeats ten lines at each seam, so the text sent is
    /// larger than the source it came from. Estimating from file sizes
    /// quotes low, which is the direction that matters.
    pub fn chunk_bytes(&self, workspace: &str) -> Result<usize, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .query_row(
                "SELECT COALESCE(SUM(bytes), 0) FROM manifest WHERE workspace = ?1",
                params![workspace],
                |row| row.get::<_, i64>(0),
            )
            .map(|bytes| bytes as usize)
            .map_err(|e| e.to_string())
    }

    /// How many chunks have a vector in Milvus already.
    pub fn embedded_count(&self, workspace: &str) -> Result<usize, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .query_row(
                "SELECT COUNT(*) FROM manifest
                 WHERE workspace = ?1 AND embedded_at IS NOT NULL",
                params![workspace],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| count as usize)
            .map_err(|e| e.to_string())
    }

    /// The files that still owe Milvus something, fewest first.
    ///
    /// **By file rather than by chunk, and that is what makes the run
    /// resumable.** Re-indexing a file is delete-then-write: its old rows go
    /// first, because a file that lost a function has rows no write will ever
    /// touch. That delete has to cover the whole file, so the unit of work
    /// has to be the whole file too — a queue of loose chunks would delete
    /// the same file once per chunk, or not at all.
    ///
    /// Ordered by path so two runs on one project do the same work in the
    /// same order, which is the property the resume test rests on.
    pub fn files_to_embed(&self, workspace: &str, limit: usize) -> Result<Vec<String>, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        let mut statement = connection
            .prepare(
                "SELECT DISTINCT path FROM manifest
                 WHERE workspace = ?1 AND embedded_at IS NULL
                 ORDER BY path
                 LIMIT ?2",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params![workspace, limit as i64], |row| row.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        rows.map(|row| row.map_err(|e| e.to_string())).collect()
    }

    /// The chunk ids this file is expected to produce, and their hashes.
    ///
    /// Read back rather than re-derived, so the embedder can tell a chunk the
    /// scan actually recorded from one it has just produced by re-chunking a
    /// file that changed underneath it. A chunk with no row here is one the
    /// manifest does not know about: it is skipped rather than embedded,
    /// because paying for a vector nothing will ever look for is the one
    /// mistake here that costs money.
    pub fn chunks_of(&self, workspace: &str, path: &str) -> Result<Vec<ChunkRow>, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        let mut statement = connection
            .prepare(
                "SELECT chunk_id, hash, bytes, embedded_at FROM manifest
                 WHERE workspace = ?1 AND path = ?2
                 ORDER BY chunk_id",
            )
            .map_err(|e| e.to_string())?;
        let rows = statement
            .query_map(params![workspace, path], |row| {
                Ok(ChunkRow {
                    chunk_id: row.get(0)?,
                    hash: row.get(1)?,
                    bytes: row.get::<_, i64>(2)? as usize,
                    embedded: row.get::<_, Option<i64>>(3)?.is_some(),
                })
            })
            .map_err(|e| e.to_string())?;
        rows.map(|row| row.map_err(|e| e.to_string())).collect()
    }

    /// Marks chunks as stored in Milvus, in one transaction.
    ///
    /// **Written only after the upsert has returned**, which is the order the
    /// whole resume story depends on. Marked first, a run killed between the
    /// mark and the write leaves chunks the manifest believes are in Milvus
    /// and that nothing will ever look at again. Marked after, the worst case
    /// is a chunk embedded twice — which costs a fraction of a cent and
    /// converges to the same row, because the id is deterministic.
    pub fn mark_embedded(&self, workspace: &str, chunk_ids: &[String]) -> Result<(), String> {
        if chunk_ids.is_empty() {
            return Ok(());
        }
        let mut connection = self.connection.lock().map_err(|e| e.to_string())?;
        let transaction = connection.transaction().map_err(|e| e.to_string())?;
        let at = super::now();
        {
            let mut statement = transaction
                .prepare(
                    "UPDATE manifest SET embedded_at = ?3
                     WHERE workspace = ?1 AND chunk_id = ?2",
                )
                .map_err(|e| e.to_string())?;
            for chunk_id in chunk_ids {
                statement
                    .execute(params![workspace, chunk_id, at])
                    .map_err(|e| e.to_string())?;
            }
        }
        transaction.commit().map_err(|e| e.to_string())
    }

    /// Forgets every vector this project is believed to have in Milvus.
    ///
    /// The local half of a re-embed. Called when the model or the width
    /// changes, because every stored vector was produced by rules that no
    /// longer apply and no comparison can tell which.
    pub fn forget_embeddings(&self, workspace: &str) -> Result<(), String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .execute(
                "UPDATE manifest SET embedded_at = NULL WHERE workspace = ?1",
                params![workspace],
            )
            .map(|_| ())
            .map_err(|e| e.to_string())
    }

    fn count_in(&self, table: &str, workspace: &str) -> Result<usize, String> {
        let connection = self.connection.lock().map_err(|e| e.to_string())?;
        connection
            .query_row(
                &format!("SELECT COUNT(*) FROM {table} WHERE workspace = ?1"),
                params![workspace],
                |row| row.get::<_, i64>(0),
            )
            .map(|count| count as usize)
            .map_err(|e| e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::atlas::merkle::{leaf_hash, Tree};

    fn row(path: &str, body: &str, mtime: i64) -> FileRow {
        FileRow {
            path: path.to_string(),
            lang: crate::agent::atlas::walk::language_of(path).map(String::from),
            size: body.len() as u64,
            mtime,
            hash: leaf_hash(path, body.as_bytes()),
        }
    }

    fn tree_of(rows: &[FileRow]) -> Tree {
        Tree::from_leaves(
            rows.iter()
                .map(|row| (row.path.clone(), row.hash.clone())),
        )
    }

    #[test]
    fn a_scan_round_trips_through_the_database() {
        let db = Db::in_memory().unwrap();
        let rows = vec![row("src/a.rs", "fn a() {}", 10), row("src/b.rs", "fn b() {}", 20)];
        let tree = tree_of(&rows);

        db.apply("ws", &rows, &[], &tree, &Changes::default(), 1).unwrap();

        let read_back = db.files("ws").unwrap();
        assert_eq!(read_back.len(), 2);
        assert_eq!(read_back["src/a.rs"].hash, rows[0].hash);
        assert_eq!(read_back["src/a.rs"].lang.as_deref(), Some("rust"));
        assert_eq!(db.root_hash("ws").unwrap().as_deref(), Some(tree.root()));
    }

    #[test]
    fn two_workspaces_do_not_see_each_other() {
        // The isolation that stops one client's repository answering a query
        // about another's.
        let db = Db::in_memory().unwrap();
        let mine = vec![row("src/a.rs", "mine", 1)];
        let theirs = vec![row("src/a.rs", "theirs", 1)];

        db.apply("mine", &mine, &[], &tree_of(&mine), &Changes::default(), 1)
            .unwrap();
        db.apply("theirs", &theirs, &[], &tree_of(&theirs), &Changes::default(), 1)
            .unwrap();

        assert_eq!(db.files("mine").unwrap()["src/a.rs"].hash, mine[0].hash);
        assert_eq!(db.files("theirs").unwrap()["src/a.rs"].hash, theirs[0].hash);
        assert_ne!(mine[0].hash, theirs[0].hash);
    }

    #[test]
    fn a_removed_file_leaves_nothing_behind() {
        let db = Db::in_memory().unwrap();
        let before = vec![row("a.rs", "one", 1), row("b.rs", "two", 1)];
        db.apply("ws", &before, &[], &tree_of(&before), &Changes::default(), 1)
            .unwrap();

        let after = vec![row("a.rs", "one", 1)];
        let changes = Changes {
            removed: vec!["b.rs".to_string()],
            ..Changes::default()
        };
        db.apply("ws", &after, &[], &tree_of(&after), &changes, 2).unwrap();

        let read_back = db.files("ws").unwrap();
        assert_eq!(read_back.len(), 1);
        assert!(!read_back.contains_key("b.rs"));
    }

    #[test]
    fn forgetting_a_project_leaves_the_others_alone() {
        let db = Db::in_memory().unwrap();
        let rows = vec![row("a.rs", "one", 1)];
        db.apply("mine", &rows, &[], &tree_of(&rows), &Changes::default(), 1)
            .unwrap();
        db.apply("theirs", &rows, &[], &tree_of(&rows), &Changes::default(), 1)
            .unwrap();

        db.forget("mine").unwrap();

        assert_eq!(db.count("mine").unwrap(), 0);
        assert_eq!(db.root_hash("mine").unwrap(), None);
        assert_eq!(db.count("theirs").unwrap(), 1);
    }

    #[test]
    fn a_row_is_reused_only_when_size_and_mtime_both_agree() {
        let stored = row("a.rs", "fn a() {}", 100);

        let same = Candidate {
            path: "a.rs".into(),
            size: stored.size,
            mtime: 100,
        };
        assert!(stored.matches(&same));

        // A same-length edit — the ordinary one-character fix.
        let touched = Candidate {
            path: "a.rs".into(),
            size: stored.size,
            mtime: 101,
        };
        assert!(!stored.matches(&touched));

        // A restore from backup: new bytes, old timestamp.
        let resized = Candidate {
            path: "a.rs".into(),
            size: stored.size + 1,
            mtime: 100,
        };
        assert!(!stored.matches(&resized));
    }

    #[test]
    fn state_is_per_workspace_and_overwrites_in_place() {
        let db = Db::in_memory().unwrap();
        db.set_state("ws", "embedding.model", "text-embedding-3-small")
            .unwrap();
        db.set_state("ws", "embedding.model", "text-embedding-3-large")
            .unwrap();

        assert_eq!(
            db.state("ws", "embedding.model").unwrap().as_deref(),
            Some("text-embedding-3-large")
        );
        assert_eq!(db.state("other", "embedding.model").unwrap(), None);
        assert_eq!(db.state("ws", "nothing.here").unwrap(), None);
    }

    // ---- the symbol index -------------------------------------------------

    fn symbol(name: &str, kind: &str, line: u32, parent: Option<&str>) -> Symbol {
        Symbol {
            name: name.to_string(),
            kind: kind.to_string(),
            line,
            col: 1,
            end_line: line,
            parent: parent.map(String::from),
            signature: format!("fn {name}()"),
        }
    }

    /// A workspace holding the named symbols, each in the given file.
    fn indexed(entries: &[(&str, Symbol)]) -> Db {
        let db = Db::in_memory().unwrap();
        let mut rows: Vec<FileRow> = Vec::new();
        let mut parsed: Vec<ParsedFile> = Vec::new();

        for (path, symbol) in entries {
            if !rows.iter().any(|row| row.path == *path) {
                rows.push(row(path, "source", 1));
                parsed.push(ParsedFile {
                    path: (*path).to_string(),
                    symbols: Vec::new(),
                    imports: Vec::new(),
                    chunks: Vec::new(),
                });
            }
            let file = parsed.iter_mut().find(|file| file.path == *path).unwrap();
            file.symbols.push(symbol.clone());
        }

        let tree = tree_of(&rows);
        db.apply("ws", &rows, &parsed, &tree, &Changes::default(), 1)
            .unwrap();
        db
    }

    #[test]
    fn a_question_in_words_finds_a_camel_case_symbol() {
        // The whole point of the index: `grep "refresh token"` finds nothing
        // here, because that string does not occur in the file.
        let db = indexed(&[("src/auth.rs", symbol("refreshToken", "function", 10, None))]);

        let found = db.search_symbols("ws", "refresh token", None, 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1.name, "refreshToken");
    }

    /// What the evaluation set found: a question typed as a sentence
    /// matched every word of nothing, so the tool that invites a question
    /// *in words* answered twenty real ones with an empty list.
    #[test]
    fn a_question_typed_as_a_sentence_finds_something_rather_than_nothing() {
        let db = indexed(&[
            ("src/auth.rs", symbol("refreshToken", "function", 10, None)),
            ("src/paint.rs", symbol("drawBorder", "function", 4, None)),
        ]);

        let found = db
            .search_symbols(
                "ws",
                "why does the token refresh keep failing when i reload the window",
                None,
                10,
            )
            .unwrap();

        assert_eq!(
            found.first().map(|(_, symbol)| symbol.name.as_str()),
            Some("refreshToken"),
            "no symbol contains every word of a sentence, and an empty list \
             was never the better answer"
        );
    }

    /// The widening must be invisible to every query that was already
    /// working, which is the only reason it is safe to add at all.
    #[test]
    fn a_question_that_matched_narrowly_is_still_answered_narrowly() {
        let db = indexed(&[
            ("src/auth.rs", symbol("refreshToken", "function", 10, None)),
            ("src/stale.rs", symbol("tokenCache", "function", 2, None)),
        ]);

        // Four words, every one of them in `refreshToken`'s indexed terms —
        // which include the path's pieces — and none of them in
        // `tokenCache`'s. The narrow pass answers, so the wide one never
        // runs and `tokenCache` never appears.
        let found = db
            .search_symbols("ws", "refresh token src auth", None, 10)
            .unwrap();

        assert_eq!(
            found.len(),
            1,
            "a query that matched every word is answered by those matches alone"
        );
        assert_eq!(found[0].1.name, "refreshToken");
    }

    /// Widening a *name* would make the index answer confidently about a
    /// symbol that is not there, which is the failure the whole of phase 7
    /// is built to avoid.
    #[test]
    fn a_renamed_symbol_is_gone_and_not_quietly_replaced_by_its_neighbour() {
        let db = indexed(&[("src/a.rs", symbol("newName", "function", 1, None))]);

        assert!(
            db.search_symbols("ws", "oldName", None, 10).unwrap().is_empty(),
            "`oldName` splits into `old` and `Name`, and `Name` matches — \
             a widened name search would answer with `newName`"
        );
    }

    #[test]
    fn an_exact_name_outranks_a_longer_one_that_contains_it() {
        // BM25 on its own puts `rescanEverything` first, because the indexed
        // text is shorter by a word. This is the assertion that keeps the
        // three-rule ordering in `search_symbols` from being "simplified"
        // back to a bare relevance score.
        let db = indexed(&[
            ("src/a.rs", symbol("rescanEverything", "function", 1, None)),
            ("src/b.rs", symbol("scanTwice", "function", 1, None)),
            ("src/c.rs", symbol("scan", "function", 1, None)),
        ]);

        let found = db.search_symbols("ws", "scan", None, 10).unwrap();
        assert_eq!(found[0].1.name, "scan", "got {found:#?}");
        assert_eq!(found[1].1.name, "scanTwice", "a prefix beats a mere match");
    }

    #[test]
    fn the_code_comes_before_the_tests_of_it() {
        /*
          Found by running the index against this repository rather than
          against a fixture: asking "chunk file" returned five tests and no
          code. The house style names a test in a whole sentence, so to BM25
          a test is a better match for any question asked in words than the
          function it covers — it contains more of the words.

          Both are indexed, because "where is this tested" is a real
          question. The code simply goes first.
        */
        let db = indexed(&[
            (
                "src/chunk.rs",
                symbol("chunkTheFile", "function", 1, None),
            ),
            (
                "src/chunk.rs",
                // A `#[cfg(test)] mod tests` in the file it tests: the same
                // path as the code, so only the parent gives it away.
                Symbol {
                    parent: Some("tests".into()),
                    ..symbol("an_empty_file_produces_no_chunks", "function", 90, None)
                },
            ),
            (
                "tests/chunking.rs",
                symbol("a_file_is_chunked_once", "function", 1, None),
            ),
        ]);

        let found = db.search_symbols("ws", "chunk file", None, 10).unwrap();
        let names: Vec<&str> = found.iter().map(|(_, s)| s.name.as_str()).collect();

        assert_eq!(names.first(), Some(&"chunkTheFile"), "got {names:?}");
        assert_eq!(names.len(), 3, "the tests are ranked down, not hidden");
    }

    #[test]
    fn asking_for_a_test_by_name_still_finds_it_first() {
        // The other half: ranking tests below code must not make them
        // unreachable, or "where is this tested" stops working.
        let db = indexed(&[
            ("src/chunk.rs", symbol("chunkTheFile", "function", 1, None)),
            (
                "tests/chunking.rs",
                symbol("a_file_is_chunked_once", "function", 1, None),
            ),
        ]);

        let found = db
            .search_symbols("ws", "a_file_is_chunked_once", None, 10)
            .unwrap();
        assert_eq!(found[0].1.name, "a_file_is_chunked_once");
    }

    #[test]
    fn the_kind_filter_narrows_to_one_sort_of_declaration() {
        let db = indexed(&[
            ("src/a.rs", symbol("Token", "struct", 1, None)),
            ("src/b.rs", symbol("Token", "function", 1, None)),
        ]);

        let found = db.search_symbols("ws", "token", Some("struct"), 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1.kind, "struct");
    }

    #[test]
    fn a_symbol_is_findable_by_the_type_it_hangs_off() {
        let db = indexed(&[(
            "src/store.rs",
            symbol("insert", "method", 20, Some("TokenStore")),
        )]);

        let found = db.search_symbols("ws", "TokenStore insert", None, 10).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].1.parent.as_deref(), Some("TokenStore"));
    }

    #[test]
    fn a_symbol_is_findable_by_where_it_lives() {
        // "the atlas walker" names no symbol. The path is the only vocabulary
        // that connects the question to the answer.
        let db = indexed(&[("src/agent/atlas/walk.rs", symbol("candidates", "function", 1, None))]);

        let found = db.search_symbols("ws", "atlas walk", None, 10).unwrap();
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_deleted_file_takes_its_symbols_out_of_the_index() {
        // The failure this prevents is the worst kind an index has: a
        // confident answer pointing at a function that is not there. The
        // trigger on `symbols` is what makes it impossible.
        let db = Db::in_memory().unwrap();
        let rows = vec![row("src/gone.rs", "fn vanishing() {}", 1)];
        let parsed = vec![ParsedFile {
            path: "src/gone.rs".into(),
            symbols: vec![symbol("vanishing", "function", 1, None)],
            imports: Vec::new(),
            chunks: Vec::new(),
        }];
        db.apply("ws", &rows, &parsed, &tree_of(&rows), &Changes::default(), 1)
            .unwrap();
        assert_eq!(db.search_symbols("ws", "vanishing", None, 10).unwrap().len(), 1);

        let removed = Changes {
            added: Vec::new(),
            modified: Vec::new(),
            removed: vec!["src/gone.rs".into()],
        };
        db.apply("ws", &[], &[], &tree_of(&[]), &removed, 2).unwrap();

        assert!(
            db.search_symbols("ws", "vanishing", None, 10).unwrap().is_empty(),
            "the index still answers for a file that was deleted"
        );
    }

    #[test]
    fn re_parsing_a_file_does_not_leave_the_old_symbols_behind() {
        let db = Db::in_memory().unwrap();
        let rows = vec![row("src/a.rs", "source", 1)];
        let before = vec![ParsedFile {
            path: "src/a.rs".into(),
            symbols: vec![symbol("oldName", "function", 1, None)],
            imports: Vec::new(),
            chunks: Vec::new(),
        }];
        db.apply("ws", &rows, &before, &tree_of(&rows), &Changes::default(), 1)
            .unwrap();

        let after = vec![ParsedFile {
            path: "src/a.rs".into(),
            symbols: vec![symbol("newName", "function", 1, None)],
            imports: Vec::new(),
            chunks: Vec::new(),
        }];
        db.apply("ws", &rows, &after, &tree_of(&rows), &Changes::default(), 2)
            .unwrap();

        assert!(db.search_symbols("ws", "oldName", None, 10).unwrap().is_empty());
        assert_eq!(db.search_symbols("ws", "newName", None, 10).unwrap().len(), 1);
    }

    #[test]
    fn one_workspace_does_not_answer_for_another() {
        let db = Db::in_memory().unwrap();
        let rows = vec![row("src/a.rs", "source", 1)];
        let parsed = vec![ParsedFile {
            path: "src/a.rs".into(),
            symbols: vec![symbol("secretThing", "function", 1, None)],
            imports: Vec::new(),
            chunks: Vec::new(),
        }];
        db.apply("mine", &rows, &parsed, &tree_of(&rows), &Changes::default(), 1)
            .unwrap();

        assert_eq!(db.search_symbols("mine", "secretThing", None, 10).unwrap().len(), 1);
        assert!(db.search_symbols("theirs", "secretThing", None, 10).unwrap().is_empty());
    }

    #[test]
    fn a_hostile_query_returns_nothing_rather_than_failing() {
        // Every one of these is an FTS5 syntax error unquoted. A tool that
        // returned "fts5: syntax error near ..." would be teaching the model
        // to avoid a whole class of real question.
        let db = indexed(&[("src/a.rs", symbol("parse", "function", 1, None))]);

        for hostile in ["Result<T, E>", "NOT parse", "a AND b", "*", "\"", "()", "   "] {
            let found = db.search_symbols("ws", hostile, None, 10);
            assert!(found.is_ok(), "{hostile:?} failed: {:?}", found.err());
        }
    }

    #[test]
    fn the_limit_is_obeyed() {
        let entries: Vec<(&str, Symbol)> = (0..20)
            .map(|n| ("src/a.rs", symbol(&format!("parseThing{n}"), "function", n + 1, None)))
            .collect();
        let db = indexed(&entries);

        assert_eq!(db.search_symbols("ws", "parse", None, 5).unwrap().len(), 5);
    }
}
