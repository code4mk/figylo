//! One embedding run, start to finish.
//!
//! `embed.rs` knows how to turn text into vectors and `store.rs` knows where
//! vectors go. This is the thing that decides *which* text, in what order,
//! and what to write down afterwards — and it is where every property the
//! task list asks for is actually kept.
//!
//! ## The queue is the manifest, and that is what makes this resumable
//!
//! Nothing here holds a work list in memory. The queue is
//! `manifest.embedded_at IS NULL` in SQLite, the unit of work is a file, and
//! the mark goes down **after** Milvus has taken the rows. A run that is
//! cancelled, crashes, or ends because somebody shut the lid leaves the
//! manifest describing exactly what is and is not in Milvus, and the next run
//! picks up from there without being told anything.
//!
//! The one thing that can go wrong in that order is embedding a chunk twice:
//! the upsert lands, the process dies before the mark, and the next run pays
//! for that batch again. It costs a fraction of a cent and converges on the
//! same rows, because the ids are deterministic. The opposite order — mark
//! first — loses chunks silently and for ever, which is not a trade.
//!
//! ## Delete, then write
//!
//! A changed file's old rows are deleted before its new ones go in. Upsert
//! alone is not enough: a file that *lost* a function has rows that nothing
//! will ever write over, so the index keeps answering with code that is no
//! longer there. That is the failure an index has and a grep does not, and
//! it is the one people lose trust over.
//!
//! ## Changing the model is a rebuild, announced
//!
//! Vectors from two models do not share a space; comparing them produces
//! numbers, and the numbers mean nothing. There is no way to tell which rows
//! came from which model by looking at them, so a change to the model or the
//! width throws **all** of them away and says so. Silently keeping them would
//! degrade retrieval in a way nobody could diagnose.

use std::path::Path;
use std::sync::Arc;

use super::db::ChunkRow;
use super::embed::{self, Embedder};
use super::settings::AtlasSettings;
use super::store::{Row, Store};
use super::Atlas;
use crate::agent::ledger::Ledger;

/// How many files one pass takes off the queue.
///
/// A bound rather than the whole repository, so that a run reports progress,
/// notices a cancellation, and commits its work in portions instead of
/// holding thousands of chunks of text in memory before the first write.
const FILES_PER_PASS: usize = 64;

/// Where the model and the width this project was indexed with are kept.
pub const MODEL_KEY: &str = "embed.model";
pub const DIMENSIONS_KEY: &str = "embed.dimensions";

/// The measured bytes-per-token for this project. See [`Done::measured`].
pub const BYTES_PER_TOKEN_KEY: &str = "embed.bytes_per_token";

/// What a run came to.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Done {
    pub files: usize,
    pub chunks: usize,
    /// Billed by the provider, not estimated from byte counts.
    pub tokens: u64,
    pub cost_usd: f64,
    /// True when the stored model or width no longer matched the settings,
    /// so everything was thrown away and rebuilt. Surfaced rather than
    /// returned quietly: it is the difference between a run that costs a
    /// cent and one that costs the whole repository again.
    pub rebuilt: bool,
    /// Bytes of text per token actually billed, when enough was sent to
    /// learn it. This is what corrects the settings dialog's guess into this
    /// repository's real number.
    pub measured: Option<f64>,
}

impl Done {
    fn absorb(&mut self, other: &Done) {
        self.files += other.files;
        self.chunks += other.chunks;
        self.tokens += other.tokens;
        self.cost_usd += other.cost_usd;
        self.rebuilt |= other.rebuilt;
    }
}

/// Whether what is stored was produced by the settings in force now.
///
/// Compares the model name and the width, because those are the two things
/// that make an old vector meaningless rather than merely stale. A width of
/// `None` in the settings means "whatever the provider gives", which cannot
/// conflict with anything — it is the state before the first successful call.
pub fn rebuild_needed(
    stored_model: Option<&str>,
    stored_dimensions: Option<usize>,
    settings: &AtlasSettings,
) -> bool {
    let model_moved = stored_model.is_some_and(|stored| stored != settings.embed_model);
    let width_moved = match (stored_dimensions, settings.embed_dimensions) {
        (Some(stored), Some(wanted)) => stored != wanted,
        _ => false,
    };
    model_moved || width_moved
}

/// Everything a run needs that is not in the database.
pub struct Run {
    pub settings: AtlasSettings,
    /// The Milvus token, from the keychain. `None` on a server with auth off.
    pub milvus_token: Option<String>,
    /// The embedding key, from the keychain.
    pub embedding_key: String,
}

impl Run {
    /// Embeds whatever this project still owes, and stops when it is level.
    ///
    /// Returns an error rather than doing nothing when the settings are not
    /// complete, because a caller that asked for this wants to know why it
    /// did not happen. The *silent* no-op belongs one level up, where the
    /// feature switch is read — see `service.rs`.
    pub async fn go(
        &self,
        atlas: &Atlas,
        root: &Path,
        workspace: &str,
        ledger: Option<&Ledger>,
        cancelled: &(dyn Fn() -> bool + Sync),
        progress: &(dyn Fn(&Done) + Sync),
    ) -> Result<Done, String> {
        if !self.settings.usable() {
            return Err(format!(
                "the atlas is not configured: still needs {}",
                self.settings.missing().join(", ")
            ));
        }
        if self.embedding_key.trim().is_empty() {
            return Err("no embedding key is stored".to_string());
        }

        let embedder = Embedder::new(&self.settings, self.embedding_key.clone())?;
        let store = Store::connect(&self.settings, self.milvus_token.as_deref()).await?;

        let mut total = Done::default();

        // The width has to be known before the collection can be created,
        // and the only way to know it is to ask. One word, once, and only
        // when nobody has asked before.
        let dimensions = match self.settings.embed_dimensions {
            Some(known) => known,
            None => {
                let probe = embedder.embed(&["atlas".to_string()]).await?;
                let width = probe
                    .vectors
                    .first()
                    .map(Vec::len)
                    .filter(|width| *width > 0)
                    .ok_or("the embedding provider returned no vector to measure")?;
                total.tokens += probe.tokens;
                width
            }
        };

        // Created here if it is not there: the first run is what makes the
        // collection, because the schema needs the vector width and the
        // width comes from the provider's own answer a few lines above.
        // The settings panel can do the same thing early; nothing depends
        // on which of the two got there first.
        let _made = store.ensure(dimensions).await?;

        // Everything stored under a different model is not stale, it is
        // meaningless. Thrown away before a single new row goes in, so a
        // cancelled rebuild never leaves two models' vectors side by side.
        let stored_model = atlas.db().state(workspace, MODEL_KEY)?;
        let stored_width = atlas
            .db()
            .state(workspace, DIMENSIONS_KEY)?
            .and_then(|stored| stored.parse().ok());
        if rebuild_needed(stored_model.as_deref(), stored_width, &self.settings) {
            store.forget_workspace(workspace).await?;
            atlas.db().forget_embeddings(workspace)?;
            total.rebuilt = true;
        }
        atlas
            .db()
            .set_state(workspace, MODEL_KEY, &self.settings.embed_model)?;
        atlas
            .db()
            .set_state(workspace, DIMENSIONS_KEY, &dimensions.to_string())?;

        let mut sent_bytes = 0usize;
        loop {
            if cancelled() {
                // Not an error. Everything already written is written, and
                // the manifest says so; the next run continues from here.
                break;
            }

            let waiting = atlas.db().files_to_embed(workspace, FILES_PER_PASS)?;
            if waiting.is_empty() {
                break;
            }

            let mut moved = false;
            /*
              `width` files at a time, and the bound is the point.

              This runs while somebody is working. Unbounded, a repository of
              four thousand files opens four thousand sockets and gets the
              person rate-limited at their provider — during their own
              session, on work they did not ask for. One at a time wastes the
              latency that dominates this: a batch is milliseconds of compute
              and a second of waiting.

              Files are independent — each deletes and writes only its own
              rows, under its own filter — so there is nothing to order
              between them.
            */
            let width = concurrency(self.settings.embed_concurrency);
            for window in waiting.chunks(width) {
                if cancelled() {
                    break;
                }
                let outcomes = futures_util::future::join_all(
                    window
                        .iter()
                        .map(|path| self.one_file(atlas, root, workspace, &store, &embedder, path)),
                )
                .await;

                for outcome in outcomes {
                    let step = outcome?;
                    sent_bytes += step.bytes;
                    moved |= step.moved;
                    total.absorb(&step.done);
                }
                progress(&total);
            }

            if !moved {
                /*
                  A whole pass took nothing off the queue, and the queue is
                  not empty. There is no sequence of further passes that
                  would change that, so stopping is the only thing left
                  that is not an infinite loop.

                  **`moved` is about the queue, not about chunks.** A pass
                  whose files have all been deleted embeds nothing and still
                  makes progress — those rows are cleared as they are met —
                  and a run that stopped on "no chunks embedded" would give
                  up on a repository whose first sixty-four queued files
                  happened to be gone. That is not hypothetical: it is what a
                  branch switch looks like.
                */
                break;
            }
        }

        if let Some(ledger) = ledger {
            let cost = ledger.record_embedding(
                workspace,
                &self.settings.embed_model,
                total.chunks as u64,
                total.tokens,
                self.settings.embed_price_per_million,
            )?;
            total.cost_usd = cost;
        }

        // What the guess should have been. Written down so the next estimate
        // this project shows is measured rather than assumed.
        total.measured = (total.tokens > 0 && sent_bytes > 0)
            .then(|| sent_bytes as f64 / total.tokens as f64);
        if let Some(ratio) = total.measured {
            atlas
                .db()
                .set_state(workspace, BYTES_PER_TOKEN_KEY, &format!("{ratio:.3}"))?;
        }

        Ok(total)
    }

    /// One file: read it, embed what the manifest is waiting for, store it.
    async fn one_file(
        &self,
        atlas: &Atlas,
        root: &Path,
        workspace: &str,
        store: &Store,
        embedder: &Embedder,
        path: &str,
    ) -> Result<Step, String> {
        let expected: Vec<ChunkRow> = atlas.db().chunks_of(workspace, path)?;
        let waiting: Vec<&ChunkRow> = expected.iter().filter(|row| !row.embedded).collect();
        if waiting.is_empty() {
            return Ok(Step::default());
        }

        let Some(on_disk) = super::chunks_on_disk(root, path) else {
            /*
              The file is gone, or has stopped being text.

              Its manifest rows are marked done rather than left in the
              queue, because otherwise this file is picked first on every
              pass for ever. They carry no vector, and the next scan removes
              them properly — this only stops the queue from jamming on a
              file that no longer exists.
            */
            let ids: Vec<String> = waiting.iter().map(|row| row.chunk_id.clone()).collect();
            atlas.db().mark_embedded(workspace, &ids)?;
            return Ok(Step { moved: true, ..Step::default() });
        };

        // Only the chunks the scan actually recorded. A file edited between
        // the scan and now produces chunks with ids nothing is waiting for,
        // and paying to embed a vector nothing will ever look for is the one
        // mistake here that costs real money.
        let wanted: std::collections::HashSet<&str> =
            waiting.iter().map(|row| row.chunk_id.as_str()).collect();
        let todo: Vec<(String, super::chunk::Chunk)> = on_disk
            .into_iter()
            .filter(|(id, _)| wanted.contains(id.as_str()))
            .collect();

        if todo.is_empty() {
            let ids: Vec<String> = waiting.iter().map(|row| row.chunk_id.clone()).collect();
            atlas.db().mark_embedded(workspace, &ids)?;
            return Ok(Step { moved: true, ..Step::default() });
        }

        let language = super::walk::language_of(path);

        // Each chunk becomes one or more inputs; `owner` says which chunk
        // each input belongs to, so the pieces of an oversized chunk can be
        // put back together into one vector afterwards.
        let mut inputs: Vec<String> = Vec::with_capacity(todo.len());
        let mut owner: Vec<usize> = Vec::with_capacity(todo.len());
        for (index, (_, chunk)) in todo.iter().enumerate() {
            for piece in embed::split(&chunk.text) {
                owner.push(index);
                inputs.push(piece);
            }
        }

        let sent_bytes: usize = inputs.iter().map(String::len).sum();
        let mut pieces: Vec<Vec<Vec<f32>>> = vec![Vec::new(); todo.len()];
        let mut tokens = 0u64;

        for batch in embed::batches(&inputs) {
            let answered = embedder.embed(&inputs[batch.clone()]).await?;
            tokens += answered.tokens;
            for (offset, vector) in answered.vectors.into_iter().enumerate() {
                pieces[owner[batch.start + offset]].push(vector);
            }
        }

        let rows: Vec<Row> = todo
            .iter()
            .zip(&pieces)
            .filter_map(|((id, chunk), vectors)| {
                let dense = if vectors.len() == 1 {
                    vectors[0].clone()
                } else {
                    embed::average(vectors)
                };
                // A chunk with no vector is not stored. Milvus would take a
                // row with an empty dense field and then never match it.
                (!dense.is_empty())
                    .then(|| Row::of(id.clone(), path, language, chunk, dense))
            })
            .collect();

        // Delete first. A file that lost a function has rows that no write
        // will ever cover; without this the index keeps answering with code
        // that is not there any more.
        store.forget_file(workspace, path).await?;
        store.put(workspace, &rows).await?;

        // And only now. See the module docs for why this order and not the
        // other one.
        let stored: Vec<String> = rows.iter().map(|row| row.id.clone()).collect();
        atlas.db().mark_embedded(workspace, &stored)?;

        Ok(Step {
            done: Done {
                files: 1,
                chunks: rows.len(),
                tokens,
                ..Done::default()
            },
            bytes: sent_bytes,
            // Every path out of here marks something, so this is always
            // true by the time it is reached. Stated rather than assumed,
            // because the loop above breaks on it.
            moved: true,
        })
    }
}

/// What one file's turn came to.
///
/// `moved` is deliberately not derivable from `done`: a file that was deleted
/// embeds no chunks and still takes rows off the queue, and the loop has to
/// tell that apart from a file that did nothing at all.
#[derive(Debug, Clone, Default)]
struct Step {
    done: Done,
    bytes: usize,
    moved: bool,
}

/// How many requests may be in flight, clamped to something sane.
///
/// Zero is a configuration that indexes nothing for ever, and a hundred is a
/// configuration that gets somebody rate-limited while they are trying to
/// work. Clamped rather than validated at the form, because a settings file
/// is editable by hand and this is the only place the number is believed.
pub fn concurrency(asked: usize) -> usize {
    asked.clamp(1, 16)
}

/// The two destinations, named, for a sentence that is about to spend money.
pub fn destinations(settings: &AtlasSettings) -> String {
    format!(
        "{} ({}) and Milvus at {}",
        super::settings::host_of(&settings.embed_base_url),
        settings.embed_model,
        super::settings::host_of(&settings.milvus_uri),
    )
}

/// Everything the atlas believes is in Milvus, forgotten locally.
///
/// Exposed because `Indexer::forget` has to do the remote half first and the
/// local half second, and this is the local half. `store::Store` is not
/// reachable from there without a connection, which is exactly the case this
/// has to survive: forgetting a project whose Milvus is switched off must
/// still forget it locally.
pub fn forget_local(atlas: &Arc<Atlas>, workspace: &str) -> Result<(), String> {
    atlas.db().forget_embeddings(workspace)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured() -> AtlasSettings {
        AtlasSettings {
            enabled: true,
            milvus_uri: "http://localhost:19530".into(),
            embed_dimensions: Some(1_536),
            ..AtlasSettings::default()
        }
    }

    #[test]
    fn a_project_indexed_with_the_same_model_is_not_rebuilt() {
        let settings = configured();
        assert!(!rebuild_needed(
            Some(&settings.embed_model),
            Some(1_536),
            &settings
        ));
    }

    #[test]
    fn a_different_model_throws_everything_away() {
        // Vectors from two models do not share a space, and nothing about a
        // stored row says which model made it.
        let settings = configured();
        assert!(rebuild_needed(Some("text-embedding-3-large"), Some(1_536), &settings));
    }

    #[test]
    fn a_different_width_throws_everything_away_too() {
        let settings = configured();
        assert!(rebuild_needed(Some(&settings.embed_model), Some(768), &settings));
    }

    #[test]
    fn a_project_nothing_is_known_about_is_not_a_rebuild() {
        // The first run of a new project. Nothing stored, nothing to throw
        // away, and reporting "rebuilt" would be a lie on the one run where
        // it would alarm somebody most.
        let settings = configured();
        assert!(!rebuild_needed(None, None, &settings));
        assert!(!rebuild_needed(None, Some(1_536), &settings));
    }

    #[test]
    fn a_width_nobody_has_set_yet_cannot_conflict() {
        // `None` in the settings means "whatever the provider gives". It is
        // the state before the first successful call, not a disagreement.
        let settings = AtlasSettings {
            embed_dimensions: None,
            ..configured()
        };
        assert!(!rebuild_needed(Some(&settings.embed_model), Some(3_072), &settings));
    }

    #[tokio::test]
    async fn an_unconfigured_atlas_refuses_before_it_opens_a_socket() {
        /*
          The promise that matters most in this file, as a test: a half-filled
          form must fail at the top, with a sentence, rather than halfway
          through somebody's repository with a connection already open.

          Localhost:19530 is almost certainly not listening in CI — and that
          is the point. If this ever took the Milvus path it would hang for
          the connect timeout rather than returning instantly, and the error
          would be about a socket instead of about a form.
        */
        let run = Run {
            settings: AtlasSettings {
                enabled: true,
                milvus_uri: String::new(),
                ..AtlasSettings::default()
            },
            milvus_token: None,
            embedding_key: "sk-test".into(),
        };
        let atlas = Atlas::in_memory().unwrap();
        let failed = run
            .go(
                &atlas,
                Path::new("/nowhere"),
                "ws",
                None,
                &|| false,
                &|_| {},
            )
            .await
            .unwrap_err();

        assert!(failed.contains("not configured"), "{failed}");
        assert!(failed.contains("Milvus URI"), "{failed}");
    }

    #[tokio::test]
    async fn the_switch_being_off_stops_it_before_a_socket_opens() {
        /*
          The promise the whole feature rests on, as the test that guards it.

          Everything is filled in — URI, model, key, width — and the only
          thing wrong is that nobody has turned it on. That must fail here,
          at the top, with a sentence about the switch, rather than anywhere
          that has already opened a connection.

          `usable()` is what makes it true, and this test is what keeps it
          true: somebody refactoring that guard into `!milvus_uri.is_empty()`
          would break the promise and pass every other test in this file.
        */
        let run = Run {
            settings: AtlasSettings {
                enabled: false,
                ..configured()
            },
            milvus_token: Some("root:Milvus".into()),
            embedding_key: "sk-test".into(),
        };
        let atlas = Atlas::in_memory().unwrap();

        let started = std::time::Instant::now();
        let failed = run
            .go(&atlas, Path::new("/nowhere"), "ws", None, &|| false, &|_| {})
            .await
            .unwrap_err();

        assert!(failed.contains("not configured"), "{failed}");
        // Instant, because nothing was dialled. A connection attempt to a
        // port nobody is listening on takes orders of magnitude longer.
        assert!(
            started.elapsed() < std::time::Duration::from_millis(100),
            "something was reached before the switch was read: {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn a_configured_atlas_with_no_key_refuses_too() {
        let run = Run {
            settings: configured(),
            milvus_token: None,
            embedding_key: "   ".into(),
        };
        let atlas = Atlas::in_memory().unwrap();
        let failed = run
            .go(&atlas, Path::new("/nowhere"), "ws", None, &|| false, &|_| {})
            .await
            .unwrap_err();

        assert_eq!(failed, "no embedding key is stored");
    }

    #[test]
    fn concurrency_is_clamped_rather_than_trusted() {
        // A settings file is editable by hand. Zero indexes nothing for
        // ever; a hundred gets somebody rate limited while they work.
        assert_eq!(concurrency(0), 1);
        assert_eq!(concurrency(4), 4);
        assert_eq!(concurrency(1_000), 16);
    }

    #[test]
    fn the_destinations_are_named_rather_than_described() {
        let said = destinations(&configured());
        assert!(said.contains("api.openai.com"), "{said}");
        assert!(said.contains("text-embedding-3-small"), "{said}");
        assert!(said.contains("localhost:19530"), "{said}");
    }

    /* ─── The queue, which is where resumability actually lives ─────────── */

    fn project(name: &str) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("figy-atlas-run-{name}"));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("src")).unwrap();
        for file in ["auth", "http", "parse", "store"] {
            std::fs::write(
                root.join(format!("src/{file}.rs")),
                format!("fn {file}_one() -> u8 {{ 1 }}\nfn {file}_two() -> u8 {{ 2 }}\n"),
            )
            .unwrap();
        }
        root
    }

    /// Every chunk the manifest holds for a project, by id.
    fn all_chunks(atlas: &Atlas, root: &Path, workspace: &str) -> Vec<String> {
        let mut ids: Vec<String> = Vec::new();
        for path in atlas.db().files_to_embed(workspace, 1_000).unwrap() {
            let _ = root;
            for row in atlas.db().chunks_of(workspace, &path).unwrap() {
                ids.push(row.chunk_id);
            }
        }
        ids.sort();
        ids
    }

    #[test]
    fn the_same_chunk_scanned_twice_is_one_row_and_not_two() {
        /*
          The task list asks for "the same chunk indexed twice produces one
          row". In Milvus that is `upsert` on a deterministic primary key;
          here is the half that can be tested without a server, and it is
          the half that does the work — **if the id moved between two scans,
          upsert would write a second row and no amount of care in the store
          would help.**

          Scanned twice with nothing changed: the same ids, and the manifest
          the same size.
        */
        let root = project("twice");
        let atlas = Atlas::in_memory().unwrap();
        let workspace = Atlas::workspace_id(&root);

        atlas.scan(&root, &super::super::Watch::none()).unwrap();
        let first = all_chunks(&atlas, &root, &workspace);
        let count = atlas.db().chunk_count(&workspace).unwrap();

        // A second scan, with the files untouched.
        atlas.scan(&root, &super::super::Watch::none()).unwrap();
        let second = all_chunks(&atlas, &root, &workspace);

        assert!(!first.is_empty(), "the project produced no chunks");
        assert_eq!(first, second, "a chunk id moved between two scans");
        assert_eq!(atlas.db().chunk_count(&workspace).unwrap(), count);
    }

    #[test]
    fn a_run_killed_halfway_resumes_and_converges_on_the_same_rows() {
        /*
          The other one the task list names. The queue is
          `embedded_at IS NULL` in SQLite and nothing else, so "killed
          halfway" is simulated exactly: mark what a first run would have
          finished, then ask what is left.

          Two things are asserted, and the second is the one that matters:
          the remainder is **only** what was not done, and the union is the
          whole set — no chunk embedded twice, none skipped.
        */
        let root = project("resume");
        let atlas = Atlas::in_memory().unwrap();
        let workspace = Atlas::workspace_id(&root);
        atlas.scan(&root, &super::super::Watch::none()).unwrap();

        let everything = all_chunks(&atlas, &root, &workspace);
        assert!(everything.len() >= 4, "{everything:?}");

        // A run that got through the first two files and then died.
        let first_two = atlas.db().files_to_embed(&workspace, 2).unwrap();
        assert_eq!(first_two.len(), 2);
        let mut done: Vec<String> = Vec::new();
        for path in &first_two {
            for row in atlas.db().chunks_of(&workspace, path).unwrap() {
                done.push(row.chunk_id);
            }
        }
        atlas.db().mark_embedded(&workspace, &done).unwrap();

        // What the next run would pick up.
        let left = atlas.db().files_to_embed(&workspace, 1_000).unwrap();
        assert!(
            !left.iter().any(|path| first_two.contains(path)),
            "a finished file came back round: {left:?}"
        );

        let mut remaining: Vec<String> = Vec::new();
        for path in &left {
            for row in atlas.db().chunks_of(&workspace, path).unwrap() {
                assert!(!row.embedded, "{} was already done", row.chunk_id);
                remaining.push(row.chunk_id);
            }
        }

        let mut union = done.clone();
        union.extend(remaining.iter().cloned());
        union.sort();
        union.dedup();
        assert_eq!(union, everything, "the two halves are not the whole");

        // And once the rest is marked, there is nothing left to do.
        atlas.db().mark_embedded(&workspace, &remaining).unwrap();
        assert!(atlas.db().files_to_embed(&workspace, 1_000).unwrap().is_empty());
        assert_eq!(
            atlas.db().embedded_count(&workspace).unwrap(),
            everything.len()
        );
    }

    #[test]
    fn marking_the_same_chunk_twice_changes_nothing() {
        // The cost of the mark-after-write order: a run that dies between
        // the upsert and the mark pays for one batch again. It must not also
        // corrupt the count.
        let root = project("remark");
        let atlas = Atlas::in_memory().unwrap();
        let workspace = Atlas::workspace_id(&root);
        atlas.scan(&root, &super::super::Watch::none()).unwrap();

        let ids = all_chunks(&atlas, &root, &workspace);
        atlas.db().mark_embedded(&workspace, &ids).unwrap();
        atlas.db().mark_embedded(&workspace, &ids).unwrap();

        assert_eq!(atlas.db().embedded_count(&workspace).unwrap(), ids.len());
    }

    #[test]
    fn changing_the_model_puts_every_chunk_back_in_the_queue() {
        // The local half of an announced rebuild. Vectors from two models do
        // not share a space, so nothing stored under the old one survives.
        let root = project("rebuild");
        let atlas = Atlas::in_memory().unwrap();
        let workspace = Atlas::workspace_id(&root);
        atlas.scan(&root, &super::super::Watch::none()).unwrap();

        let ids = all_chunks(&atlas, &root, &workspace);
        atlas.db().mark_embedded(&workspace, &ids).unwrap();
        assert!(atlas.db().files_to_embed(&workspace, 10).unwrap().is_empty());

        atlas.db().forget_embeddings(&workspace).unwrap();

        assert_eq!(atlas.db().embedded_count(&workspace).unwrap(), 0);
        assert_eq!(all_chunks(&atlas, &root, &workspace), ids);
    }

    #[test]
    fn what_a_run_came_to_adds_up_across_passes() {
        let mut total = Done::default();
        total.absorb(&Done { files: 2, chunks: 20, tokens: 500, rebuilt: true, ..Done::default() });
        total.absorb(&Done { files: 1, chunks: 7, tokens: 100, ..Done::default() });

        assert_eq!(total.files, 3);
        assert_eq!(total.chunks, 27);
        assert_eq!(total.tokens, 600);
        // Once rebuilt, always rebuilt: a later pass that did not rebuild
        // must not erase the fact that an earlier one did.
        assert!(total.rebuilt);
    }
}
