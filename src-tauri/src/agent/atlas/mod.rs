//! Figy Atlas — the repository, indexed once and kept.
//!
//! The argument is in `docs/code-intillegence-idea/FIGY-ATLAS.md`; the order
//! and the state are in `atlas-task.md` beside it. The one sentence both
//! follow from:
//!
//! > **Every question the harness is asked begins by rediscovering the same
//! > repository, and the discovery is billed on every turn that follows.**
//!
//! ## Why this lives inside the harness
//!
//! `src-tauri/src/agent/atlas/`, beside `tools/`, `ledger.rs` and `rules.rs`,
//! because everything it does is in service of a turn: it shares the workspace
//! root, the permission classes, the cancellation channel and the ledger. A
//! sibling module would have needed its own copy of all four.
//!
//! ## What is here, and what is not
//!
//! **The free half, and the paid half, and a switch between them.**
//!
//! Everything in the first list is local: no network call, no key, no spend.
//! It works whether or not anybody ever turns the rest on, and it is what the
//! plan insisted had to be useful on its own before a byte is sent anywhere.
//!
//! - [`walk`] — what the atlas is allowed to see, and the secret denylist that
//!   runs before anything is opened.
//! - [`merkle`] — the tree, and the one comparison that says a repository is
//!   unchanged.
//! - [`db`] — `figy-atlas.db`: files, symbols, chunks, and the manifest that
//!   doubles as the embedding queue.
//! - [`parse`] and [`chunk`] — tree-sitter symbols, and the pieces that get
//!   embedded.
//! - [`ctags`] — symbols for the languages no grammar covers, from a
//!   Universal Ctags if the machine has one and nothing at all if it does
//!   not. Symbols only: it is never allowed near a chunk boundary.
//! - [`terms`] — identifiers into words, so `refreshToken` answers to
//!   "refresh token".
//! - [`map`] — the project card that opens every session.
//! - [`service`] — the thing that keeps all of it current in the background.
//!
//! The second list is reached only when somebody has switched the feature on
//! and filled the form in. Nothing in it runs otherwise, and
//! [`settings::AtlasSettings::usable`] is the single place that is decided.
//!
//! - [`settings`] — what has to be true before anything leaves the machine.
//! - [`probe`] — the two Test buttons, answering in sentences.
//! - [`embed`] — text into vectors: batching, splitting, retries, the lot.
//! - [`store`] — Milvus: the schema, and why the server builds the sparse
//!   vector rather than us.
//! - [`run`] — one embedding run, and where resumability actually lives.
//! - [`search`] — the hybrid query, the local re-rank, and the check that
//!   stops a moved file being quoted as if it had not moved.
//!
//!
//! And the one that judges the rest:
//!
//! - [`eval`] — twenty real questions with their answers known in advance,
//!   the fusion gate, and the ledger comparison that can say the whole
//!   paid half was not worth it.
//!
//! Not here yet: `edges`/`atlas_impact` (phase 9).
//!
//! ## The shape of a scan
//!
//! ```text
//! walk ──> stat every file ──┬── size and mtime match the stored row?
//!                            │        └── reuse its hash, do not open it
//!                            └── otherwise read it, hash it
//!                                        │
//!                                 build the tree
//!                                        │
//!                      root == stored root?  ──> nothing changed, stop
//!                                        │
//!                                  diff, then write
//! ```
//!
//! **A clean repository is one `stat` per file and one string comparison.**
//! That is the property the whole design rests on: it is what makes keeping
//! the atlas current cheap enough to do on every open, and it is the first
//! thing the tests check.

pub mod chunk;
pub mod ctags;
pub mod db;
pub mod embed;
pub mod eval;
pub mod map;
pub mod merkle;
pub mod parse;
pub mod probe;
pub mod run;
pub mod search;
pub mod service;
pub mod settings;
pub mod store;
pub mod terms;
pub mod walk;

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use sha2::{Digest, Sha256};

use db::{Db, FileRow, ParsedFile};
use merkle::{leaf_hash, Changes, Tree};
use walk::Candidate;

/// How many files are hashed at once.
///
/// Hashing is read-then-digest, so it is bound by the disk as much as by the
/// CPU and a thread per core is not the right answer. Four is deliberately
/// modest: this runs while somebody is working, and an indexer that makes the
/// editor stutter is one people switch off.
const HASHING_THREADS: usize = 4;

/// A NUL in the first 8 KiB and it was never text, whatever the extension
/// claimed. The same rule, and the same number, the editor's reader uses.
const SNIFF_BYTES: usize = 8192;

fn looks_binary(bytes: &[u8]) -> bool {
    bytes[..bytes.len().min(SNIFF_BYTES)].contains(&0)
}

/// Whoever is watching a scan: the one who can stop it, and the one who wants
/// to know how far it has got.
///
/// The two travel together because they are the same relationship seen from
/// both ends — somebody is waiting on this, and a scan that can report its
/// progress but not be stopped is a progress bar with no cancel button.
///
/// Both halves are optional, and [`Watch::none`] is a scan nobody is watching:
/// that is what the tests use, and what a scan started by something with no
/// interface to report to should use. Reporting costs an `Option` check per
/// file when there is no listener, which is the right price for not making
/// every caller invent a do-nothing closure.
#[derive(Clone, Copy, Default)]
pub struct Watch<'a> {
    cancelled: Option<&'a (dyn Fn() -> bool + Sync)>,
    /// Called with (files read so far, files to read). **Not** a percentage:
    /// the caller decides how to say it, and a caller that wants to print
    /// "412 of 1,109" should not have to reverse a rounding.
    progress: Option<&'a (dyn Fn(usize, usize) + Sync)>,
}

impl<'a> Watch<'a> {
    /// A scan nobody is watching: it cannot be cancelled and reports to no one.
    pub fn none() -> Self {
        Self::default()
    }

    pub fn new(cancelled: &'a (dyn Fn() -> bool + Sync)) -> Self {
        Self {
            cancelled: Some(cancelled),
            progress: None,
        }
    }

    pub fn with_progress(mut self, progress: &'a (dyn Fn(usize, usize) + Sync)) -> Self {
        self.progress = Some(progress);
        self
    }

    pub fn cancelled(&self) -> bool {
        self.cancelled.is_some_and(|ask| ask())
    }

    pub fn progress(&self, done: usize, total: usize) {
        if let Some(report) = self.progress {
            report(done, total);
        }
    }
}

/// What a scan did, in the terms the map line and the tests both want.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScanReport {
    pub workspace: String,
    /// The tree's root hash after this scan.
    pub root: String,
    /// True when the root matched what was already stored — the cheap path.
    pub unchanged: bool,
    /// Files the atlas now holds.
    pub files: usize,
    /// How many files had to be opened and read. The number that says whether
    /// the fast path is working: on a second scan of an untouched tree it is
    /// zero, and if it is not, something is wrong with mtime handling.
    pub read: usize,
    /// How many were skipped after being opened, because the bytes were not
    /// text after all.
    pub binary: usize,
    /// Declarations extracted from the files that were parsed this scan.
    pub symbols: usize,
    /// Chunks produced from them — phase 6's work list.
    pub chunks: usize,
    /// The bytes of chunk text those chunks hold: headers, overlap and all.
    ///
    /// This, not the size of the files, is what phase 5's cost estimate has to
    /// be built on. A provider bills for the text actually sent, and that text
    /// is larger than the source it came from — every chunk carries a header
    /// line, and windowed files repeat [`chunk::WINDOW_OVERLAP`] lines at each
    /// seam. Estimating from file sizes would quote the user low.
    pub chunk_bytes: usize,
    /// True when a grammar or chunker version bump forced every file to be
    /// reparsed, changed or not.
    pub reparsed: bool,
    pub changes: Changes,
}

impl ScanReport {
    /// One line, in the headline grammar the tool results use.
    pub fn headline(&self) -> String {
        if self.unchanged {
            return format!("atlas — unchanged, {} files", self.files);
        }
        format!(
            "atlas — {} added, {} changed, {} removed, {} files",
            self.changes.added.len(),
            self.changes.modified.len(),
            self.changes.removed.len(),
            self.files
        )
    }
}

pub struct Atlas {
    db: Db,
}

impl Atlas {
    pub fn open(path: &Path) -> Result<Self, String> {
        Ok(Self {
            db: Db::open(path)?,
        })
    }

    pub fn in_memory() -> Result<Self, String> {
        Ok(Self {
            db: Db::in_memory()?,
        })
    }

    pub fn db(&self) -> &Db {
        &self.db
    }

    /// The identity of a workspace, and in phase 6 the Milvus partition key.
    ///
    /// The canonical absolute path, hashed. Canonical first so that
    /// `/tmp` and `/private/tmp` on macOS, or a path reached through a
    /// symlink, are one workspace rather than two indexes of the same files.
    /// Truncated to sixteen hex characters: it is an identifier, not a
    /// commitment, and a shorter one keeps the partition names readable.
    pub fn workspace_id(root: &Path) -> String {
        let canonical = root.canonicalize().unwrap_or_else(|_| root.to_path_buf());
        let mut hasher = Sha256::new();
        hasher.update(canonical.to_string_lossy().as_bytes());
        let digest = hasher.finalize();
        digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
    }

    /// Walks `root`, hashes what moved, and writes the result.
    ///
    /// `cancelled` is checked between batches, so Escape during a scan stops
    /// it within a few files rather than at the end of the repository. A
    /// cancelled scan writes nothing — the atlas keeps the last complete
    /// state, which is always better than half of two of them.
    pub fn scan(&self, root: &Path, watch: &Watch) -> Result<ScanReport, String> {
        let workspace = Self::workspace_id(root);
        let previous = self.db.files(&workspace)?;
        let stored_root = self.db.root_hash(&workspace)?;

        // A grammar, chunker or index bump makes every stored symbol and chunk
        // the output of rules that no longer exist. There is no partial version
        // of this: the only honest response is to reparse the workspace.
        let stale_rules = self.db.state(&workspace, db::GRAMMAR_VERSION_KEY)?.as_deref()
            != Some(parse::GRAMMAR_VERSION)
            || self.db.state(&workspace, db::CHUNKER_VERSION_KEY)?.as_deref()
                != Some(chunk::CHUNKER_VERSION)
            || self.db.state(&workspace, db::INDEX_VERSION_KEY)?.as_deref()
                != Some(db::INDEX_VERSION);

        // A first index has nothing to reparse, so saying it reparsed would be
        // a true statement that means the wrong thing to whoever reads it.
        let reparsed = stale_rules && !previous.is_empty();

        let candidates = walk::walk(root);
        if watch.cancelled() {
            return Err("atlas: scan cancelled".into());
        }

        // The fast path, and the reason an unchanged repository is free: a
        // file whose size and mtime are what they were does not get opened.
        let mut rows: Vec<FileRow> = Vec::with_capacity(candidates.len());
        let mut to_read: Vec<Candidate> = Vec::new();
        for candidate in candidates {
            match previous.get(&candidate.path) {
                Some(row) if row.matches(&candidate) && !stale_rules => rows.push(row.clone()),
                _ => to_read.push(candidate),
            }
        }

        let read_count = to_read.len();
        let (hashed, parsed) = read_all(root, to_read, watch)?;
        let binary = read_count - hashed.len();
        rows.extend(hashed);
        rows.sort_by(|left, right| left.path.cmp(&right.path));

        let symbol_count = parsed.iter().map(|file| file.symbols.len()).sum();
        let chunk_count = parsed.iter().map(|file| file.chunks.len()).sum();
        let chunk_bytes = parsed
            .iter()
            .flat_map(|file| file.chunks.iter())
            .map(|(_, chunk)| chunk.text.len())
            .sum();

        let tree = Tree::from_leaves(rows.iter().map(|row| (row.path.clone(), row.hash.clone())));

        // One comparison, and on a clean repository that is the whole scan.
        if stored_root.as_deref() == Some(tree.root()) && !stale_rules {
            return Ok(ScanReport {
                workspace,
                root: tree.root().to_string(),
                unchanged: true,
                files: rows.len(),
                read: read_count,
                binary,
                symbols: 0,
                chunks: 0,
                chunk_bytes: 0,
                reparsed: false,
                changes: Changes::default(),
            });
        }

        let before = Tree::from_leaves(
            previous
                .values()
                .map(|row| (row.path.clone(), row.hash.clone())),
        );
        let changes = tree.diff(&before);

        self.db
            .apply(&workspace, &rows, &parsed, &tree, &changes, now())?;
        self.db.set_state(
            &workspace,
            db::GRAMMAR_VERSION_KEY,
            parse::GRAMMAR_VERSION,
        )?;
        self.db.set_state(
            &workspace,
            db::CHUNKER_VERSION_KEY,
            chunk::CHUNKER_VERSION,
        )?;
        self.db
            .set_state(&workspace, db::INDEX_VERSION_KEY, db::INDEX_VERSION)?;

        Ok(ScanReport {
            workspace,
            root: tree.root().to_string(),
            unchanged: false,
            files: rows.len(),
            read: read_count,
            binary,
            symbols: symbol_count,
            chunks: chunk_count,
            chunk_bytes,
            reparsed,
            changes,
        })
    }
}

/// The identity of a chunk, and the thing that makes re-indexing safe.
///
/// `FIGY-ATLAS.md` gives the formula as `sha256(path ‖ symbol ‖
/// content_hash)`; the start line is in here too, because a window chunk has
/// no symbol and a repetitive file can produce two windows with byte-identical
/// text. Without the line they would collide into one row, and the second
/// window would silently never be indexed.
///
/// Deterministic on purpose: the same chunk produces the same id on every
/// machine and every run, so phase 6's insert is idempotent and an interrupted
/// index leaves no orphans.
pub fn chunk_id(path: &str, chunk: &chunk::Chunk) -> String {
    let mut hasher = Sha256::new();
    hasher.update(path.as_bytes());
    hasher.update([0u8]);
    hasher.update(chunk.symbol.as_deref().unwrap_or_default().as_bytes());
    hasher.update([0u8]);
    hasher.update(chunk.start_line.to_string().as_bytes());
    hasher.update([0u8]);
    hasher.update(chunk.text.as_bytes());
    hasher
        .finalize()
        .iter()
        .take(16)
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// Reads and hashes every candidate, on a bounded pool.
///
/// Files that turn out not to be text are dropped rather than failing the
/// scan, and so are files that vanished between the walk and the read — a
/// build running alongside an index is normal, and a scan that fell over
/// because a temporary file disappeared would be useless in exactly the
/// repositories people care about.
#[allow(clippy::type_complexity)]
fn read_all(
    root: &Path,
    candidates: Vec<Candidate>,
    watch: &Watch,
) -> Result<(Vec<FileRow>, Vec<ParsedFile>), String> {
    if candidates.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }

    let threads = HASHING_THREADS.min(candidates.len()).max(1);
    let batch = candidates.len().div_ceil(threads);

    // Shared across the pool, because progress is about the scan and not
    // about one thread's share of it. Relaxed ordering: this counter is read
    // by a person watching a number go up, and nothing waits on it.
    let total = candidates.len();
    let done = std::sync::atomic::AtomicUsize::new(0);

    let results: Vec<(Vec<FileRow>, Vec<ParsedFile>)> = std::thread::scope(|scope| {
        let handles: Vec<_> = candidates
            .chunks(batch)
            .map(|slice| scope.spawn(|| read_slice(root, slice, watch, &done, total)))
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or_default())
            .collect()
    });

    if watch.cancelled() {
        return Err("atlas: scan cancelled".into());
    }

    let mut rows = Vec::with_capacity(candidates.len());
    let mut parsed = Vec::with_capacity(candidates.len());
    for (batch_rows, batch_parsed) in results {
        rows.extend(batch_rows);
        parsed.extend(batch_parsed);
    }
    Ok((rows, parsed))
}

/// Reads, hashes and parses — one open per file.
///
/// Parsing here rather than in a second pass is the whole reason it is cheap:
/// the bytes are already in hand, and a file is read exactly once per scan
/// whether it needs a hash, a parse, or both.
fn read_slice(
    root: &Path,
    candidates: &[Candidate],
    watch: &Watch,
    done: &std::sync::atomic::AtomicUsize,
    total: usize,
) -> (Vec<FileRow>, Vec<ParsedFile>) {
    use std::sync::atomic::Ordering;

    let mut rows = Vec::with_capacity(candidates.len());
    let mut parsed = Vec::with_capacity(candidates.len());

    for (index, candidate) in candidates.iter().enumerate() {
        // Between files rather than between batches: a cancel during a scan
        // of a large repository should not wait for a quarter of it.
        if index % 32 == 0 && watch.cancelled() {
            break;
        }

        // Counted before the file is read rather than after, so that a file
        // that turns out to be binary or unreadable still advances the
        // number. Counting only successes makes a scan of a tree full of
        // images stall at 40% and finish anyway, which reads as a bug.
        let seen = done.fetch_add(1, Ordering::Relaxed) + 1;
        // Every 16th, not every file: on a large repository this is a lock
        // and a UI event per file otherwise, which costs more than the
        // hashing does.
        if seen.is_multiple_of(16) || seen == total {
            watch.progress(seen, total);
        }

        let Ok(bytes) = std::fs::read(root.join(&candidate.path)) else {
            continue;
        };
        if looks_binary(&bytes) {
            continue;
        }

        let language = walk::language_of(&candidate.path);
        rows.push(FileRow {
            path: candidate.path.clone(),
            lang: language.map(String::from),
            size: candidate.size,
            mtime: candidate.mtime,
            hash: leaf_hash(&candidate.path, &bytes),
        });

        // Not every file is valid UTF-8 even after the NUL sniff. One that is
        // not is still indexed as a file — it has a hash and it participates
        // in the tree — it just has no symbols.
        let Ok(source) = std::str::from_utf8(&bytes) else {
            continue;
        };

        let result = parse_one(&candidate.path, language, source);

        if result.symbols.is_empty() && result.imports.is_empty() && result.chunks.is_empty() {
            continue;
        }
        parsed.push(ParsedFile {
            path: candidate.path.clone(),
            symbols: result.symbols,
            imports: result.imports,
            chunks: result
                .chunks
                .into_iter()
                .map(|chunk| (chunk_id(&candidate.path, &chunk), chunk))
                .collect(),
        });
    }

    name_what_had_no_grammar(root, &mut parsed);
    (rows, parsed)
}

/// Ask ctags about the files tree-sitter had nothing to say about.
///
/// Only files that came out with **no symbols at all**, which is exactly
/// the set with no grammar: a Ruby, PHP, Java or shell file, indexed as
/// text and invisible to `atlas_symbol` until now. A file a grammar
/// handled is never offered, so ctags can neither contradict a grammar nor
/// add a second symbol for something already found.
///
/// Chunks are not touched, and must not be — see [`super::ctags`] for what
/// that would do to a Milvus collection shared by two machines with
/// different tools installed.
///
/// Batched per slice rather than run per file: the slices already run in
/// parallel, so this is a handful of processes for a whole scan instead of
/// one per file. No ctags on this machine is the ordinary case and costs a
/// single `None`.
fn name_what_had_no_grammar(root: &Path, parsed: &mut [ParsedFile]) {
    let Some(ctags) = ctags::available() else {
        return;
    };
    let wanted: Vec<String> = parsed
        .iter()
        .filter(|file| {
            // A grammar that ran and found nothing has answered. Offering
            // its file to ctags would let a second opinion contradict the
            // parser on a language we parse properly, which is a worse
            // index than a file with no symbols in it.
            let grammar = walk::language_of(&file.path).is_some_and(parse::supports);
            file.symbols.is_empty() && !grammar && ctags.handles(&file.path)
        })
        .map(|file| file.path.clone())
        .collect();
    if wanted.is_empty() {
        return;
    }

    let mut found = ctags.symbols(root, &wanted);
    for file in parsed.iter_mut() {
        if let Some(symbols) = found.remove(&file.path) {
            file.symbols = symbols;
        }
    }
}

/// What one file yields: symbols, imports, chunks.
///
/// Pulled out of the scan so that **phase 6 re-chunks a file exactly as the
/// scan did**, by calling the same function rather than by a second copy of
/// the same four lines. The two have to agree: the embedder matches what it
/// produces against the ids the scan recorded, and a chunker that disagreed
/// by one line would produce ids that match nothing and embed nothing.
pub fn parse_one(path: &str, language: Option<&str>, source: &str) -> parse::Parsed {
    language
        .and_then(|language| parse::parse(path, language, source))
        .unwrap_or_else(|| parse::Parsed {
            // No grammar, or a parse that produced nothing: windows, so
            // the file is searchable even if it is not understood.
            chunks: chunk::windows(path, source),
            ..Default::default()
        })
}

/// A file on disk, as the chunks the atlas would store for it.
///
/// The read and the chunking in one call, because every caller wants both and
/// the failure cases — gone, binary, not UTF-8 — are the same three for all
/// of them. `None` means there is nothing to index here, which is not an
/// error: a file deleted between a scan and an embedding run is ordinary.
pub fn chunks_on_disk(root: &Path, path: &str) -> Option<Vec<(String, chunk::Chunk)>> {
    let bytes = std::fs::read(root.join(path)).ok()?;
    let source = std::str::from_utf8(&bytes).ok()?;
    let language = walk::language_of(path);
    Some(
        parse_one(path, language, source)
            .chunks
            .into_iter()
            .map(|chunk| (chunk_id(path, &chunk), chunk))
            .collect(),
    )
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.as_secs() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn scratch(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("figy-atlas-{name}"));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn write(root: &Path, relative: &str, body: &str) {
        let path = root.join(relative);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, body).unwrap();
    }

    /// A scan nobody is watching, which is what almost every test wants.
    fn never() -> Watch<'static> {
        Watch::none()
    }

    fn sample(root: &Path) {
        write(root, "src/a.rs", "fn a() -> u8 { 1 }");
        write(root, "src/b.rs", "fn b() -> u8 { 2 }");
        write(root, "docs/readme.md", "# hello");
    }

    #[test]
    fn a_first_scan_indexes_everything_and_reads_everything() {
        let root = scratch("first");
        sample(&root);

        let atlas = Atlas::in_memory().unwrap();
        let report = atlas.scan(&root, &never()).unwrap();

        assert_eq!(report.files, 3);
        assert_eq!(report.read, 3, "a first scan has to open every file");
        assert!(!report.unchanged);
        assert_eq!(report.changes.added.len(), 3);
        assert!(report.changes.modified.is_empty());
        assert!(report.changes.removed.is_empty());
    }

    #[test]
    fn an_unchanged_repository_opens_no_files_at_all() {
        // The property the whole design rests on. If this test ever fails,
        // keeping the atlas current has stopped being free and everything
        // downstream of it needs re-costing.
        let root = scratch("unchanged");
        sample(&root);

        let atlas = Atlas::in_memory().unwrap();
        let first = atlas.scan(&root, &never()).unwrap();
        let second = atlas.scan(&root, &never()).unwrap();

        assert!(second.unchanged);
        assert_eq!(second.read, 0, "a clean repository was read anyway");
        assert_eq!(second.root, first.root);
        assert!(second.changes.is_empty());
    }

    #[test]
    fn one_character_changed_reads_exactly_one_file() {
        let root = scratch("onechar");
        sample(&root);

        let atlas = Atlas::in_memory().unwrap();
        atlas.scan(&root, &never()).unwrap();

        // A same-length edit, which is why mtime is in the comparison: the
        // size alone would not have noticed.
        std::thread::sleep(std::time::Duration::from_millis(10));
        write(&root, "src/a.rs", "fn a() -> u8 { 9 }");

        let report = atlas.scan(&root, &never()).unwrap();
        assert!(!report.unchanged);
        assert_eq!(report.read, 1, "more than the changed file was opened");
        assert_eq!(report.changes.modified, vec!["src/a.rs".to_string()]);
        assert!(report.changes.added.is_empty());
        assert!(report.changes.removed.is_empty());
    }

    #[test]
    fn a_rename_is_reported_as_one_add_and_one_remove() {
        let root = scratch("rename");
        sample(&root);

        let atlas = Atlas::in_memory().unwrap();
        atlas.scan(&root, &never()).unwrap();

        std::fs::rename(root.join("src/a.rs"), root.join("src/renamed.rs")).unwrap();

        let report = atlas.scan(&root, &never()).unwrap();
        assert_eq!(report.changes.added, vec!["src/renamed.rs".to_string()]);
        assert_eq!(report.changes.removed, vec!["src/a.rs".to_string()]);
        assert_eq!(report.files, 3);
    }

    #[test]
    fn a_deleted_file_leaves_the_atlas() {
        let root = scratch("delete");
        sample(&root);

        let atlas = Atlas::in_memory().unwrap();
        let first = atlas.scan(&root, &never()).unwrap();
        std::fs::remove_file(root.join("src/b.rs")).unwrap();

        let report = atlas.scan(&root, &never()).unwrap();
        assert_eq!(report.changes.removed, vec!["src/b.rs".to_string()]);
        assert_eq!(report.files, 2);
        assert_ne!(report.root, first.root);
        assert_eq!(atlas.db().count(&report.workspace).unwrap(), 2);
    }

    #[test]
    fn a_large_change_reconciles_as_a_diff_rather_than_a_rebuild() {
        // The `git checkout` case, in miniature: a large change arrives
        // between two scans, and the second one is a diff rather than a
        // first index.
        let root = scratch("checkout");
        for index in 0..40 {
            write(&root, &format!("src/mod{index}.rs"), "fn x() {}");
        }

        let atlas = Atlas::in_memory().unwrap();
        atlas.scan(&root, &never()).unwrap();

        std::thread::sleep(std::time::Duration::from_millis(10));
        for index in 0..10 {
            write(&root, &format!("src/mod{index}.rs"), "fn x() { todo!() }");
        }

        let report = atlas.scan(&root, &never()).unwrap();
        assert_eq!(report.read, 10, "the untouched thirty were opened too");
        assert_eq!(report.changes.modified.len(), 10);
        assert_eq!(report.files, 40);
    }

    #[test]
    fn a_dotenv_never_reaches_the_atlas() {
        let root = scratch("secret");
        sample(&root);
        write(&root, ".env", "OPENAI_API_KEY=sk-live-do-not-index");

        let atlas = Atlas::in_memory().unwrap();
        let report = atlas.scan(&root, &never()).unwrap();

        assert_eq!(report.files, 3);
        let stored = atlas.db().files(&report.workspace).unwrap();
        assert!(
            !stored.keys().any(|path| path.contains(".env")),
            "a secret reached the atlas: {:?}",
            stored.keys().collect::<Vec<_>>()
        );
    }

    #[test]
    fn a_binary_that_lied_about_its_extension_is_dropped_after_the_sniff() {
        let root = scratch("sniff");
        write(&root, "src/a.rs", "fn a() {}");
        std::fs::write(root.join("blob.txt"), [b'h', b'i', 0, b'!']).unwrap();

        let atlas = Atlas::in_memory().unwrap();
        let report = atlas.scan(&root, &never()).unwrap();

        assert_eq!(report.files, 1);
        assert_eq!(report.binary, 1);
    }

    #[test]
    fn an_interrupted_scan_writes_nothing() {
        // Resumability, in the form that matters: the previous complete state
        // survives, so the next run re-stats a tree it still has hashes for
        // and re-reads only what genuinely moved.
        let root = scratch("cancel");
        sample(&root);

        let atlas = Atlas::in_memory().unwrap();
        let first = atlas.scan(&root, &never()).unwrap();

        std::thread::sleep(std::time::Duration::from_millis(10));
        write(&root, "src/a.rs", "fn a() -> u8 { 7 }");

        let stopped = atlas.scan(&root, &Watch::new(&|| true));
        assert!(stopped.is_err());

        assert_eq!(
            atlas.db().root_hash(&first.workspace).unwrap().as_deref(),
            Some(first.root.as_str()),
            "a cancelled scan moved the stored root"
        );

        // And the next run picks it up normally.
        let after = atlas.scan(&root, &never()).unwrap();
        assert_eq!(after.changes.modified, vec!["src/a.rs".to_string()]);
    }

    #[test]
    fn two_workspaces_keep_separate_atlases() {
        let mine = scratch("ws-mine");
        let theirs = scratch("ws-theirs");
        write(&mine, "src/a.rs", "fn mine() {}");
        write(&theirs, "src/a.rs", "fn theirs() {}");

        let atlas = Atlas::in_memory().unwrap();
        let one = atlas.scan(&mine, &never()).unwrap();
        let two = atlas.scan(&theirs, &never()).unwrap();

        assert_ne!(one.workspace, two.workspace);
        assert_ne!(one.root, two.root);
        assert_eq!(atlas.db().count(&one.workspace).unwrap(), 1);
        assert_eq!(atlas.db().count(&two.workspace).unwrap(), 1);
    }

    #[test]
    fn the_same_folder_reached_two_ways_is_one_workspace() {
        // Two indexes of one repository would be two embedding bills and two
        // sets of answers that disagree.
        let root = scratch("canonical");
        write(&root, "sub/a.rs", "fn a() {}");

        let direct = Atlas::workspace_id(&root);
        let roundabout = Atlas::workspace_id(&root.join("sub").join(".."));
        assert_eq!(direct, roundabout);
    }

    #[test]
    fn an_empty_workspace_scans_without_complaint() {
        let root = scratch("empty");
        let atlas = Atlas::in_memory().unwrap();
        let report = atlas.scan(&root, &never()).unwrap();

        assert_eq!(report.files, 0);
        assert!(!report.root.is_empty());
        assert!(atlas.scan(&root, &never()).unwrap().unchanged);
    }

    #[test]
    fn a_scan_stores_symbols_findable_by_name() {
        let root = scratch("symbols");
        write(
            &root,
            "src/token.rs",
            "pub struct Token;\n\nimpl Token {\n    pub fn refresh(&mut self) -> u8 {\n        1\n    }\n}\n",
        );

        let atlas = Atlas::in_memory().unwrap();
        let report = atlas.scan(&root, &never()).unwrap();
        assert!(report.symbols >= 2, "only {} symbols", report.symbols);

        let found = atlas
            .db()
            .symbols_named(&report.workspace, "refresh", 10)
            .unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].0, "src/token.rs");
        assert_eq!(found[0].1.parent.as_deref(), Some("Token"));
        assert!(found[0].1.signature.contains("pub fn refresh"));
    }

    #[test]
    fn a_scan_stores_what_a_file_imports() {
        let root = scratch("imports");
        write(
            &root,
            "src/client.ts",
            "import { a } from \"./transport\";\nimport { b } from \"../protocol\";\nexport const go = () => a(b);\n",
        );

        let atlas = Atlas::in_memory().unwrap();
        let report = atlas.scan(&root, &never()).unwrap();

        let imports = atlas
            .db()
            .imports_of(&report.workspace, "src/client.ts")
            .unwrap();
        assert_eq!(imports, vec!["../protocol".to_string(), "./transport".to_string()]);
    }

    #[test]
    fn a_scan_records_a_chunk_for_every_definition() {
        let root = scratch("chunks");
        write(
            &root,
            "src/a.rs",
            "pub fn one() -> u8 { 1 }\n\npub fn two() -> u8 { 2 }\n",
        );

        let atlas = Atlas::in_memory().unwrap();
        let report = atlas.scan(&root, &never()).unwrap();

        assert_eq!(report.chunks, 2);
        assert_eq!(atlas.db().chunk_count(&report.workspace).unwrap(), 2);
    }

    #[test]
    fn a_deleted_symbol_does_not_outlive_the_edit() {
        // The failure this guards against is an index that confidently points
        // at a function somebody removed an hour ago.
        let root = scratch("stale-symbol");
        write(&root, "src/a.rs", "pub fn kept() {}\npub fn removed() {}\n");

        let atlas = Atlas::in_memory().unwrap();
        let first = atlas.scan(&root, &never()).unwrap();
        assert_eq!(
            atlas
                .db()
                .symbols_named(&first.workspace, "removed", 10)
                .unwrap()
                .len(),
            1
        );

        std::thread::sleep(std::time::Duration::from_millis(10));
        write(&root, "src/a.rs", "pub fn kept() {}\n");
        let second = atlas.scan(&root, &never()).unwrap();

        assert!(atlas
            .db()
            .symbols_named(&second.workspace, "removed", 10)
            .unwrap()
            .is_empty());
        assert_eq!(
            atlas
                .db()
                .symbols_named(&second.workspace, "kept", 10)
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn a_file_with_no_grammar_is_still_chunked() {
        let root = scratch("nogrammar");
        write(&root, "main.hs", "main :: IO ()\nmain = putStrLn \"hi\"\n");

        let atlas = Atlas::in_memory().unwrap();
        let report = atlas.scan(&root, &never()).unwrap();

        assert_eq!(report.files, 1);
        assert_eq!(report.symbols, 0, "no grammar, so no symbols");
        assert_eq!(report.chunks, 1, "but it is still searchable");
    }

    #[test]
    fn a_version_bump_reparses_files_that_did_not_change() {
        // A grammar or chunker change makes every stored symbol the output of
        // rules that no longer exist. There is no partial version of this.
        let root = scratch("versionbump");
        sample(&root);

        let atlas = Atlas::in_memory().unwrap();
        let first = atlas.scan(&root, &never()).unwrap();
        assert!(!first.reparsed, "the first scan is not a reparse");
        assert!(atlas.scan(&root, &never()).unwrap().unchanged);

        atlas
            .db()
            .set_state(&first.workspace, db::GRAMMAR_VERSION_KEY, "0")
            .unwrap();

        let after = atlas.scan(&root, &never()).unwrap();
        assert!(after.reparsed);
        assert!(!after.unchanged, "a bump cannot take the unchanged path");
        assert_eq!(after.read, 3, "every file should have been reparsed");
        assert!(after.symbols > 0);

        // And it settles again.
        assert!(atlas.scan(&root, &never()).unwrap().unchanged);
    }

    /// Indexes this repository, and prints what it found.
    ///
    /// Ignored by default because it depends on the tree it is run in, which
    /// is exactly what makes it worth keeping: fixtures prove the rules, and
    /// this proves them against real code. It is also where phase 5's cost
    /// estimate comes from — chunks × tokens × the price per million.
    ///
    /// `cargo test --lib agent::atlas -- --ignored --nocapture`
    #[test]
    #[ignore = "indexes the whole repository; run it by name"]
    fn indexing_this_repository() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .expect("a repository above src-tauri")
            .to_path_buf();

        let atlas = Atlas::in_memory().unwrap();
        let started = std::time::Instant::now();
        let first = atlas.scan(&root, &never()).unwrap();
        let cold = started.elapsed();

        let started = std::time::Instant::now();
        let second = atlas.scan(&root, &never()).unwrap();
        let warm = started.elapsed();

        // Four bytes to the token is the conservative end of the range for
        // source code, which is denser in punctuation than prose. A quote that
        // comes in under what the provider bills is worse than one that comes
        // in over, so round the estimate against ourselves.
        let tokens = first.chunk_bytes / 4;
        let dollars = tokens as f64 / 1_000_000.0 * 0.02;

        println!(
            "\n  cold   {:>7} files, {:>6} symbols, {:>6} chunks, {cold:?}",
            first.files, first.symbols, first.chunks
        );
        println!(
            "  embed  {:>7} KiB of chunk text, ~{tokens} tokens, ~${dollars:.3} at 3-small",
            first.chunk_bytes / 1024
        );
        println!(
            "  warm   {:>7} read, unchanged = {}, {warm:?}",
            second.read, second.unchanged
        );

        assert!(first.files > 100, "only {} files", first.files);
        assert!(first.symbols > 100, "only {} symbols", first.symbols);
        assert!(second.unchanged, "a second scan of a clean tree was not clean");
        assert_eq!(second.read, 0, "a clean tree was read again");

        /*
          And the question the index exists to answer, asked of real code.

          Each of these is a question in words that `grep` cannot answer,
          because the words are not what the file says. "merkle tree" finds
          nothing useful by text search in this repository — the type is
          called `Tree` and lives in `merkle.rs` — and "split identifier"
          names a function spelled `split_identifier`, which a text search
          for the phrase misses.
        */
        let workspace = Atlas::workspace_id(&root);
        for (question, expected) in [
            ("merkle tree", "Tree"),
            ("split identifier", "split_identifier"),
            ("binary extension", "is_binary_extension"),
            ("workspace id", "workspace_id"),
        ] {
            let found = atlas
                .db()
                .search_symbols(&workspace, question, None, 5)
                .unwrap();
            let names: Vec<&str> = found.iter().map(|(_, s)| s.name.as_str()).collect();
            assert!(
                names.contains(&expected),
                "asking {question:?} did not surface {expected:?}; got {names:?}"
            );
            println!("  ask    {question:<20} → {}", names.join(", "));
        }

        // And the card this repository produces, which is what every session
        // on it will carry in its prefix.
        let indexer = service::Indexer::in_memory(root.clone()).unwrap();
        indexer.finish(indexer.scan_now());
        let card = indexer.card();
        let tokens = crate::agent::tools::output::approx_tokens(&card);

        println!("\n  card   {tokens} tokens of a {} budget\n", map::MAX_TOKENS);
        for line in card.lines() {
            println!("  │ {line}");
        }
        println!("  │\n  │ {}", indexer.status());

        assert!(tokens <= map::MAX_TOKENS, "the card is {tokens} tokens");
        assert!(card.contains("rust"), "{card}");
    }

    #[test]
    fn the_headline_is_one_line_in_the_house_grammar() {
        let root = scratch("headline");
        sample(&root);
        let atlas = Atlas::in_memory().unwrap();

        let first = atlas.scan(&root, &never()).unwrap();
        assert!(first.headline().starts_with("atlas — "));
        assert!(!first.headline().contains('\n'));

        let second = atlas.scan(&root, &never()).unwrap();
        assert_eq!(second.headline(), "atlas — unchanged, 3 files");
    }
}
