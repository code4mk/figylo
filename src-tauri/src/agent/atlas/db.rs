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
                   signature TEXT
                 );
                 CREATE INDEX IF NOT EXISTS symbols_by_name
                   ON symbols(workspace, name);
                 CREATE INDEX IF NOT EXISTS symbols_by_path
                   ON symbols(workspace, path);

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
                           (workspace, path, name, kind, line, col, parent, signature)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                        params![
                            workspace,
                            file.path,
                            symbol.name,
                            symbol.kind,
                            symbol.line,
                            symbol.col,
                            symbol.parent,
                            symbol.signature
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
                        "INSERT INTO manifest (workspace, chunk_id, path, hash, embedded_at)
                         VALUES (?1, ?2, ?3, ?4, NULL)
                         ON CONFLICT(workspace, chunk_id) DO UPDATE SET
                           path = excluded.path,
                           hash = excluded.hash",
                        params![workspace, id, file.path, chunk_hash(chunk)],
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

fn chunk_hash(chunk: &Chunk) -> String {
    super::merkle::leaf_hash("chunk", chunk.text.as_bytes())
}

impl Db {
    /// Every symbol in a workspace whose name matches, for `atlas_symbol`.
    ///
    /// Phase 3 replaces the `LIKE` with FTS5 and a ranking; this is the honest
    /// version that works today and lets the storage be tested now rather than
    /// taken on trust until phase 3.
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
}
