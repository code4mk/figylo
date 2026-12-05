//! Milvus: where the vectors live, and the schema that decides what can be
//! asked of them.
//!
//! The other half of phase 6. `embed.rs` turns code into vectors; this puts
//! them somewhere they can be searched, and phase 7 does the searching.
//!
//! ## Milvus builds the sparse vector, not us
//!
//! The collection carries a `text` field with an analyzer on it and a
//! `text_sparse` field, joined by a BM25 [`Function`]. That means the keyword
//! half of hybrid search is computed **server-side, from the text we already
//! have to store** — we never ship a tokeniser, never version one, and never
//! have to make ours agree with the one the query goes through.
//!
//! The alternative is building sparse vectors in Rust, which means owning a
//! tokeniser whose output has to match at index time and at query time for
//! ever, across upgrades, in every language in the repository. That is a
//! permanent maintenance liability bought for nothing.
//!
//! ## One collection, partitioned by workspace
//!
//! Not a collection per project. `workspace` is the partition key, so Milvus
//! keeps each project's rows physically apart and a search that filters on it
//! never reads another project's segments — the same isolation a collection
//! would give, without a collection per project to create, load into memory
//! and eventually leak.
//!
//! ## Upsert, not insert
//!
//! `atlas-task.md` says *"deterministic ids so insert is idempotent"*. The
//! first half is right and the second is not, and it matters: **Milvus
//! `insert` does not replace a row with a duplicate primary key** — it keeps
//! both, and a query returns whichever segment answers first. A re-index would
//! have doubled the collection rather than refreshed it.
//!
//! `upsert` is the operation that behaves as the plan intended, so that is
//! what this uses. The deterministic id is what makes it work; it was never
//! `insert` that made it idempotent.

use std::collections::HashMap;

/*
  Named imports rather than `use milvus::v2::prelude::*`.

  The prelude exports the SDK's own `Result<T>` — a one-argument alias over
  its own error — which shadows `std::result::Result` for the whole module.
  Every `Result<T, String>` in here then fails to compile, and every `?` tries
  to convert into a Milvus error. Spelling the imports out costs ten lines and
  keeps the module's errors ours: this layer's job is turning the SDK's
  failures into sentences, which it cannot do while speaking in them.
*/
use milvus::v2 as sdk;
use milvus::v2::request::collection::HasCollectionRequest;
use milvus::v2::request::dml::{DeleteRequest, InsertRequest, UpsertRequest};
use milvus::v2::request::dql::{HybridSearchRequest, SubSearchRequest};
use milvus::v2::types::{
    ConnectConfig, Function, FunctionType, IndexParam, IndexType, MetricType, RRFRerank,
    SearchVectors,
};
use milvus::v2::ClientV2;

use super::chunk::Chunk;
use super::search::Hit;
use super::settings::AtlasSettings;

pub const ID: &str = "id";
pub const WORKSPACE: &str = "workspace";
pub const PATH: &str = "path";
pub const SYMBOL: &str = "symbol";
pub const KIND: &str = "kind";
pub const LANG: &str = "lang";
pub const START_LINE: &str = "start_line";
pub const END_LINE: &str = "end_line";
pub const TEXT: &str = "text";
pub const TEXT_SPARSE: &str = "text_sparse";
pub const DENSE: &str = "dense";

/// `chunk_id` is 16 bytes as hex. Sized to it, not guessed at.
const ID_BYTES: u32 = 32;

/// Long enough for any path anybody can create, short enough to be a bound.
const PATH_BYTES: u32 = 1_024;
const NAME_BYTES: u32 = 256;

/// Milvus's own ceiling for a `VarChar`.
const TEXT_BYTES: u32 = 65_535;

/// The first Milvus that can do any of this.
///
/// BM25 as a server-side `Function` — the thing that lets us not ship a
/// tokeniser — arrived in **2.5**. On anything older the collection cannot be
/// created at all, so this is checked at connect and reported in settings
/// rather than discovered on turn nine of somebody's session.
pub const MINIMUM_SERVER: &str = "2.5.0";

/// Which BM25 algorithm the sparse index uses.
///
/// `DAAT_MAXSCORE` skips blocks of postings that cannot reach the top-k,
/// which is the difference between a keyword search that scales with the
/// repository and one that scales with the vocabulary.
const SPARSE_ALGORITHM: &str = "DAAT_MAXSCORE";

/// One chunk, as a row.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: String,
    pub path: String,
    pub lang: String,
    pub symbol: String,
    pub kind: String,
    pub start_line: u32,
    pub end_line: u32,
    pub text: String,
    pub dense: Vec<f32>,
}

impl Row {
    pub fn of(id: String, path: &str, lang: Option<&str>, chunk: &Chunk, dense: Vec<f32>) -> Self {
        Self {
            id,
            path: path.to_string(),
            lang: lang.unwrap_or_default().to_string(),
            symbol: chunk.symbol.clone().unwrap_or_default(),
            kind: chunk.kind.clone(),
            start_line: chunk.start_line,
            end_line: chunk.end_line,
            // Truncated here and nowhere else. A chunk over Milvus's own
            // VarChar ceiling cannot be stored at all, and storing the first
            // 64KiB of it is strictly better than storing nothing — the
            // embedding was computed from the whole text either way.
            text: clamp(&chunk.text, TEXT_BYTES as usize),
            dense,
        }
    }

    /// The row as Milvus takes it: JSON, with the sparse field left out.
    ///
    /// `text_sparse` is **absent on purpose**. It is a function output, and
    /// Milvus refuses a row that supplies one — the server computes it from
    /// `text` on the way in. Sending it is the single most likely mistake
    /// here, so it has a test of its own.
    pub fn json(&self, workspace: &str) -> serde_json::Value {
        serde_json::json!({
            ID: self.id,
            WORKSPACE: workspace,
            PATH: self.path,
            SYMBOL: self.symbol,
            KIND: self.kind,
            LANG: self.lang,
            START_LINE: self.start_line,
            END_LINE: self.end_line,
            TEXT: self.text,
            DENSE: self.dense,
        })
    }
}

/// `text` cut to `bytes` without landing inside a character.
fn clamp(text: &str, bytes: usize) -> String {
    if text.len() <= bytes {
        return text.to_string();
    }
    let mut at = bytes;
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    text[..at].to_string()
}

/// A string as a Milvus filter literal, quotes and backslashes escaped.
///
/// Paths come from the filesystem, which permits `"` on every platform this
/// runs on. Unescaped, a path containing one ends the literal early and the
/// rest of it is parsed as expression syntax — at best a failed delete, at
/// worst a filter that matches more than it was meant to and deletes
/// somebody's other rows.
pub fn literal(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for character in value.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(character),
        }
    }
    out.push('"');
    out
}

/// Every chunk of one file, in one project.
pub fn filter_for_file(workspace: &str, path: &str) -> String {
    format!(
        "{WORKSPACE} == {} && {PATH} == {}",
        literal(workspace),
        literal(path)
    )
}

/// Every chunk of one project.
pub fn filter_for_workspace(workspace: &str) -> String {
    format!("{WORKSPACE} == {}", literal(workspace))
}

/// Whether a server this old can do what is asked of it.
///
/// Reported as a sentence naming **both** versions, because "unsupported
/// version" alone sends somebody to the changelog to work out which half is
/// wrong. A version string Milvus reports in a shape semver cannot read is
/// allowed through with a note rather than refused: a nightly build or a
/// vendor's fork is not a reason to stop, and the real failure — the
/// collection refusing to be created — is one request away and says so
/// clearly.
pub fn version_supported(found: &str) -> Result<(), String> {
    let cleaned = found.trim().trim_start_matches('v');
    // Milvus reports things like "2.5.4" and sometimes "2.6.0-dev".
    let numbers: String = cleaned
        .split('-')
        .next()
        .unwrap_or(cleaned)
        .trim()
        .to_string();

    let (Ok(server), Ok(minimum)) = (
        semver::Version::parse(&numbers),
        semver::Version::parse(MINIMUM_SERVER),
    ) else {
        return Ok(());
    };

    if server < minimum {
        return Err(format!(
            "this Milvus is {found} and the atlas needs {MINIMUM_SERVER} or newer — \
             full-text search is built from a server-side BM25 function, which \
             arrived in 2.5"
        ));
    }
    Ok(())
}

/// The collection, as it has to be for phase 7 to work.
///
/// Built in one place so the schema and the thing that writes rows into it
/// cannot drift apart. Takes the dimension count because it is the user's to
/// set — see `settings.rs` — and a collection built for 1,536 cannot hold a
/// 768-wide vector.
pub fn schema(dimensions: usize) -> sdk::CollectionSchema {
    sdk::CollectionSchema::new()
        .add_field(
            sdk::FieldSchema::new()
                .name(ID)
                .description("sha256(path ‖ symbol ‖ line ‖ text), truncated")
                .data_type(sdk::DataType::VarChar)
                .max_length(ID_BYTES)
                .primary_key(true),
        )
        .add_field(
            // The partition key. One collection holds every project and
            // Milvus keeps them physically apart.
            sdk::FieldSchema::new()
                .name(WORKSPACE)
                .description("which project this chunk belongs to")
                .data_type(sdk::DataType::VarChar)
                .max_length(NAME_BYTES)
                .partition_key(true),
        )
        .add_field(
            sdk::FieldSchema::new()
                .name(PATH)
                .data_type(sdk::DataType::VarChar)
                .max_length(PATH_BYTES),
        )
        .add_field(
            sdk::FieldSchema::new()
                .name(SYMBOL)
                .data_type(sdk::DataType::VarChar)
                .max_length(NAME_BYTES),
        )
        .add_field(
            sdk::FieldSchema::new()
                .name(KIND)
                .data_type(sdk::DataType::VarChar)
                .max_length(NAME_BYTES),
        )
        .add_field(
            sdk::FieldSchema::new()
                .name(LANG)
                .data_type(sdk::DataType::VarChar)
                .max_length(NAME_BYTES),
        )
        .add_field(
            sdk::FieldSchema::new()
                .name(START_LINE)
                .data_type(sdk::DataType::Int32),
        )
        .add_field(
            sdk::FieldSchema::new()
                .name(END_LINE)
                .data_type(sdk::DataType::Int32),
        )
        .add_field(
            // `enable_analyzer` is what makes the BM25 function below legal.
            sdk::FieldSchema::new()
                .name(TEXT)
                .data_type(sdk::DataType::VarChar)
                .max_length(TEXT_BYTES)
                .enable_analyzer(true),
        )
        .add_field(
            sdk::FieldSchema::new()
                .name(TEXT_SPARSE)
                .description("built by Milvus from `text`; never written by us")
                .data_type(sdk::DataType::SparseFloatVector),
        )
        .add_field(
            sdk::FieldSchema::new()
                .name(DENSE)
                .data_type(sdk::DataType::FloatVector)
                .dimension(dimensions as u32),
        )
        .add_function(
            Function::new()
                .name("atlas_bm25")
                .function_type(FunctionType::Bm25)
                .input_fields([TEXT])
                .output_fields([TEXT_SPARSE]),
        )
}

/// The two indexes, as phase 7 needs them to be.
pub fn indexes() -> Vec<IndexParam> {
    let mut sparse_params = HashMap::new();
    sparse_params.insert("inverted_index_algo".to_string(), SPARSE_ALGORITHM.to_string());

    vec![
        IndexParam::new()
            .field_name(DENSE)
            .index_type(IndexType::Hnsw)
            .metric_type(MetricType::Cosine),
        IndexParam::new()
            .field_name(TEXT_SPARSE)
            .index_type(IndexType::SparseInvertedIndex)
            .metric_type(MetricType::Bm25)
            .extra_params(sparse_params),
    ]
}

/// A connected Milvus, with its collection known to exist.
/// How this server is being asked to believe us.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Credential<'a> {
    /// A Milvus user. The password is the same secret the token box holds.
    UserAndPassword(&'a str, &'a str),
    /// An API key, or anything else a server takes whole.
    Token(&'a str),
    /// A local server with authentication switched off, which is a real
    /// configuration and not a half-filled form.
    None,
}

/// Which of the three a username and a stored secret add up to.
///
/// Its own function because the wrong branch here is invisible: every one
/// of them connects, and the two wrong ones fail later with the server's
/// word for *not you*. A username changes what the secret **is** — a token
/// goes as a token, a password goes as half of a pair, and the wire
/// encodes the two differently. That is why pasting `user:password` into
/// the token box does not work, and why this is a field rather than a hint
/// suggesting somebody try it.
///
/// A username with no password is **not** a user login: there is nothing
/// to send as the password, so it falls through to having no credential
/// rather than sending an empty one and getting back a refusal that blames
/// the password.
pub fn credential<'a>(username: &'a str, secret: Option<&'a str>) -> Credential<'a> {
    let secret = secret.map(str::trim).filter(|secret| !secret.is_empty());
    match (username.trim(), secret) {
        ("", Some(token)) => Credential::Token(token),
        ("", None) => Credential::None,
        (user, Some(password)) => Credential::UserAndPassword(user, password),
        (_, None) => Credential::None,
    }
}

/// Whether [`Store::ensure`] had to make the collection or found it.
///
/// Carried out rather than logged, because the two are different sentences
/// to show somebody: one says their configuration just took effect, the
/// other says it already had.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Made {
    Created,
    AlreadyThere,
}

pub struct Store {
    client: ClientV2,
    collection: String,
    /// Which database this client is in. Empty is the server's default.
    ///
    /// Kept because a refusal from Milvus names the database it refused in
    /// and never the one that would have worked, and the difference
    /// between *you may not do this* and *you are in the wrong place* is
    /// the whole of what somebody needs to know.
    database: String,
    /// What the server said it was, for anything that wants to report it.
    pub version: String,
}

impl Store {
    /// Connects, checks the version, and leaves the collection alone.
    ///
    /// Separate from [`Self::ensure`] because the settings dialog wants the
    /// first half and nothing else: testing a connection must not create a
    /// collection as a side effect of somebody pressing a button to find out
    /// whether their URI is right.
    pub async fn connect(settings: &AtlasSettings, token: Option<&str>) -> Result<Self, String> {
        let uri = settings.milvus_uri.trim();
        if uri.is_empty() {
            return Err("no Milvus URI is set".to_string());
        }

        let mut config = ConnectConfig::new().uri(uri);

        config = match credential(settings.milvus_username.trim(), token) {
            Credential::UserAndPassword(user, password) => {
                config.username_password(user, password)
            }
            Credential::Token(token) => config.token(token),
            Credential::None => config,
        };

        // Empty means "whatever the server calls its default", which is
        // what a local Milvus wants and what Zilliz Cloud mis-answers.
        let database = settings.milvus_database.trim();
        if !database.is_empty() {
            config = config.database(database);
        }

        let client = ClientV2::new(&config)
            .await
            .map_err(|error| reached(uri, &error))?;

        let found = client
            .server_version(
                sdk::request::utility::GetServerVersionRequest::builder()
                    .build()
                    .map_err(|e| e.to_string())?,
            )
            .await
            .map_err(|error| reached(uri, &error))?;

        let version = found.version().to_string();
        version_supported(&version)?;

        Ok(Self {
            client,
            collection: settings.milvus_collection.trim().to_string(),
            database: database.to_string(),
            version,
        })
    }

    pub fn database(&self) -> &str {
        &self.database
    }

    pub fn collection(&self) -> &str {
        &self.collection
    }

    /// What is on this server, by name.
    ///
    /// Read-only, and here for the settings dialog: *"`figy_atlas` does not
    /// exist yet and will be created on the first index"* is a sentence that
    /// tells somebody their configuration is right **and** that nothing has
    /// happened yet, which is two questions answered at once.
    pub async fn collections(&self) -> Result<Vec<String>, String> {
        let listed = self
            .client
            .list_collections(
                sdk::request::collection::ListCollectionsRequest::builder()
                    .build()
                    .map_err(|e| e.to_string())?,
            )
            .await
            .map_err(|error| format!("Milvus would not list its collections: {error}"))?;
        Ok(listed.collection_names().to_vec())
    }

    /// The databases on this server, by name.
    ///
    /// Here so that nobody has to guess one. Zilliz Cloud refuses the
    /// `default` database with a message naming a database the user never
    /// typed, and the only way to act on it is to know what else is there.
    /// Asking is one round trip.
    ///
    /// `Err` is not fatal to anything that calls this: a server may refuse
    /// to list databases to a token that can still use one, so the caller
    /// treats it as *nothing to add* rather than as a failed connection.
    pub async fn databases(&self) -> Result<Vec<String>, String> {
        let listed = self
            .client
            .list_databases(
                sdk::request::database::ListDatabasesRequest::builder()
                    .build()
                    .map_err(|e| e.to_string())?,
            )
            .await
            .map_err(|error| format!("Milvus would not list its databases: {error}"))?;
        Ok(listed.database_names().to_vec())
    }

    /// Creates the collection and its indexes if they are not there, then
    /// loads it.
    ///
    /// Idempotent, and called before every indexing run rather than once at
    /// setup. The collection is on somebody else's server: it can be dropped,
    /// a cluster can be replaced, a URI can be re-pointed at an empty one.
    /// Checking costs one round trip and removes the whole class of failure
    /// where the index silently writes nothing.
    /// The other databases, for a message about a refusal in this one.
    ///
    /// The failure this exists for is subtle and costs money to discover.
    /// Somebody builds the collection by hand — because their key may not
    /// create one — in the database their credentials own. Figy Atlas,
    /// with no database named, is in `default`. `has_collection` there is
    /// honestly `false`, so the run tries to create it, and is refused.
    /// The server's words are about a privilege, so it reads as a
    /// permissions problem, and the collection that would have worked is
    /// sitting one field away.
    ///
    /// So it **goes and looks**, rather than listing databases and leaving
    /// somebody to try them. A collection of this name in another database
    /// is not a hint, it is the answer, and `list_collections` takes the
    /// database to ask about — so finding it costs one round trip per
    /// database and turns a refusal into an instruction.
    ///
    /// Silence when the listing fails: a server may let a token use a
    /// database it may not enumerate, and the failure being reported is
    /// the create, not this.
    async fn where_else_to_look(&self) -> String {
        let Ok(names) = self.databases().await else {
            return String::new();
        };
        let elsewhere: Vec<&String> = names.iter().filter(|name| *name != &self.database).collect();
        if elsewhere.is_empty() {
            return String::new();
        }

        if let Some(database) = self.found_elsewhere().await {
            return format!(
                ". `{}` already exists in `{database}` — set that as the database in \
                 settings and nothing will need creating.",
                self.collection
            );
        }

        format!(
            ". It is not in {} either. This server has {} — if your credentials belong to \
             one of those, set it as the database in settings.",
            if elsewhere.len() == 1 { "the other database" } else { "the other databases" },
            elsewhere
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        )
    }

    /// Which other database holds a collection of this name, if one does.
    ///
    /// The question behind every version of this problem: *is it missing,
    /// or am I in the wrong place?* Worth asking before a message says the
    /// collection does not exist, because to somebody who built it by hand
    /// ten minutes ago that sentence reads as the app having lost it.
    pub async fn found_elsewhere(&self) -> Option<String> {
        let names = self.databases().await.ok()?;
        for database in names.iter().filter(|name| *name != &self.database) {
            if self.collection_lives_in(database).await {
                return Some(database.clone());
            }
        }
        None
    }

    /// Whether this collection is in that database. `false` for a database
    /// we may not read, which is the same answer as "it is not there" for
    /// every purpose this has.
    async fn collection_lives_in(&self, database: &str) -> bool {
        let Ok(request) = sdk::request::collection::ListCollectionsRequest::builder()
            .database_name(database)
            .build()
        else {
            return false;
        };
        self.client
            .list_collections(request)
            .await
            .map(|listed| listed.collection_names().contains(&self.collection))
            .unwrap_or(false)
    }

    pub async fn ensure(&self, dimensions: usize) -> Result<Made, String> {
        let exists = self
            .client
            .has_collection(
                HasCollectionRequest::builder()
                    .collection_name(&self.collection)
                    .build()
                    .map_err(|e| e.to_string())?,
            )
            .await
            .map(|response| response.exists())
            .map_err(|error| format!("Milvus would not say whether the collection exists: {error}"))?;

        if !exists {
            let made = self
                .client
                .create_collection(
                    sdk::request::collection::CreateCollectionRequest::builder()
                        .collection_name(&self.collection)
                        .schema(schema(dimensions))
                        .index_params(indexes())
                        .build()
                        .map_err(|e| e.to_string())?,
                )
                .await;

            if let Err(error) = made {
                return Err(format!(
                    "the collection `{}` could not be created in {}: {error}{}",
                    self.collection,
                    super::probe::named(&self.database),
                    self.where_else_to_look().await
                ));
            }
        }

        self.client
            .load_collection(
                sdk::request::collection::LoadCollectionRequest::builder()
                    .collection_name(&self.collection)
                    .build()
                    .map_err(|e| e.to_string())?,
            )
            .await
            .map_err(|error| {
                format!("the collection {} could not be loaded: {error}", self.collection)
            })?;

        Ok(if exists { Made::AlreadyThere } else { Made::Created })
    }

    /// Writes rows, replacing any that were already there.
    ///
    /// `upsert` rather than `insert`. See the module docs: with `insert` a
    /// re-index doubles the collection instead of refreshing it, and nothing
    /// reports an error.
    pub async fn put(&self, workspace: &str, rows: &[Row]) -> Result<u64, String> {
        if rows.is_empty() {
            return Ok(0);
        }
        let written = self
            .client
            .upsert(
                UpsertRequest::builder()
                    .insert(
                        InsertRequest::builder()
                            .collection_name(&self.collection)
                            .rows(rows.iter().map(|row| row.json(workspace)).collect::<Vec<_>>())
                            .build()
                            .map_err(|e| e.to_string())?,
                    )
                    .build()
                    .map_err(|e| e.to_string())?,
            )
            .await
            .map_err(|error| format!("Milvus would not take the rows: {error}"))?;
        Ok(written.upsert_count().max(0) as u64)
    }

    /// Both halves of the hybrid search, fused by Milvus.
    ///
    /// The dense vector goes against `dense`; the **raw query text** goes
    /// against `text_sparse`, where Milvus runs it through the same analyzer
    /// it used to build the index. That is the payoff of having the server
    /// own BM25: there is no tokeniser of ours to keep in step, and the query
    /// side cannot drift from the index side because neither is ours.
    ///
    /// Fused with `RRFRerank`. Reciprocal rank fusion needs no scale
    /// agreement between the two halves — cosine similarity and a BM25 score
    /// are not comparable numbers, and a weighted sum of them is a number
    /// with no meaning. RRF compares *ranks*, which are.
    pub async fn search(
        &self,
        workspace: &str,
        query: &str,
        dense: Vec<f32>,
        limit: usize,
    ) -> Result<Vec<Hit>, String> {
        let filter = filter_for_workspace(workspace);
        let wanted = limit.max(1) as i64;

        let by_vector = SubSearchRequest::builder()
            .vector_field(DENSE)
            .vectors(SearchVectors::Float(vec![dense]))
            .filter(&filter)
            .limit(wanted)
            .build()
            .map_err(|e| e.to_string())?;

        let by_words = SubSearchRequest::builder()
            .vector_field(TEXT_SPARSE)
            // The query as somebody typed it. Milvus analyses it.
            .vectors(SearchVectors::EmbeddedText(vec![query.to_string()]))
            .filter(&filter)
            .limit(wanted)
            .build()
            .map_err(|e| e.to_string())?;

        let answered = self
            .client
            .hybrid_search(
                HybridSearchRequest::builder()
                    .collection_name(&self.collection)
                    .sub_requests(vec![by_vector, by_words])
                    .rerank(RRFRerank::new().k(super::search::RRF_K))
                    .output_fields([PATH, SYMBOL, KIND, LANG, START_LINE, END_LINE, TEXT])
                    .limit(wanted)
                    .build()
                    .map_err(|e| e.to_string())?,
            )
            .await
            .map_err(|error| format!("Milvus would not answer the search: {error}"))?;

        let mut hits = Vec::new();
        for result in answered.results().iter() {
            let rows = result
                .rows()
                .map_err(|error| format!("Milvus answered with rows this cannot read: {error}"))?;
            for row in rows {
                let Ok(entity) = row.to_entity_row() else {
                    continue;
                };
                hits.push(hit_of(&entity));
            }
        }
        Ok(hits)
    }

    /// Every chunk of one file, gone. The first half of re-indexing it.
    ///
    /// Delete-then-upsert rather than upsert alone, because a file that lost
    /// a function has rows that upsert will never touch: nothing writes over
    /// them, so the index keeps answering with a function that no longer
    /// exists. That is the failure mode an index has that a grep does not.
    pub async fn forget_file(&self, workspace: &str, path: &str) -> Result<(), String> {
        self.delete(&filter_for_file(workspace, path)).await
    }

    /// Every chunk of one project, gone.
    pub async fn forget_workspace(&self, workspace: &str) -> Result<(), String> {
        self.delete(&filter_for_workspace(workspace)).await
    }

    async fn delete(&self, filter: &str) -> Result<(), String> {
        self.client
            .delete(
                DeleteRequest::builder()
                    .collection_name(&self.collection)
                    .filter(filter)
                    .build()
                    .map_err(|e| e.to_string())?,
            )
            .await
            .map_err(|error| format!("Milvus would not delete the rows: {error}"))?;
        Ok(())
    }
}

/// One returned row, read out of the JSON Milvus hands back.
///
/// **Every field defaults rather than failing.** A row written by an older
/// build, or by a schema that has since gained a column, should cost its own
/// detail and not the whole search — a result list that is one field poorer
/// is useful, and an error is not. The two that cannot default usefully,
/// `path` and the lines, are exactly the ones a missing value makes obvious
/// on sight.
fn hit_of(entity: &serde_json::Map<String, serde_json::Value>) -> Hit {
    let string = |key: &str| {
        entity
            .get(key)
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let number = |key: &str| {
        entity
            .get(key)
            .and_then(serde_json::Value::as_i64)
            .unwrap_or(0) as u32
    };

    Hit {
        id: string(ID),
        path: string(PATH),
        symbol: string(SYMBOL),
        kind: string(KIND),
        lang: string(LANG),
        start_line: number(START_LINE),
        end_line: number(END_LINE),
        text: string(TEXT),
        score: entity
            .get("score")
            .and_then(serde_json::Value::as_f64)
            .unwrap_or(0.0) as f32,
    }
}

/// A connection failure, as a sentence naming where it was trying to go.
///
/// The URI and never the token. A gRPC error from `tonic` is long and
/// mentions a transport; the one thing it does not say is which server the
/// person meant, which is the only thing they can act on.
fn reached(uri: &str, error: &impl std::fmt::Display) -> String {
    format!("Milvus at {uri} could not be reached: {error}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn chunk() -> Chunk {
        Chunk {
            symbol: Some("refreshToken".into()),
            kind: "function".into(),
            start_line: 10,
            end_line: 24,
            text: "fn refreshToken() {}".into(),
        }
    }

    /// The page somebody builds a collection from, by hand, once.
    const BY_HAND: &str = include_str!(
        "../../../../docs/code-intillegence-idea/milvus-collection-by-hand.md"
    );

    /// A collection built from a stale page is not a collection that fails
    /// — it is one that indexes happily and answers half of every search,
    /// because the field nobody noticed was missing is the one Milvus
    /// fills in. The page says the code is the truth; this is what makes
    /// that more than a sentence.
    #[test]
    fn the_page_for_building_this_by_hand_still_describes_this_schema() {
        for field in [
            ID,
            WORKSPACE,
            PATH,
            SYMBOL,
            KIND,
            LANG,
            START_LINE,
            END_LINE,
            TEXT,
            TEXT_SPARSE,
            DENSE,
        ] {
            assert!(
                BY_HAND.contains(&format!("`{field}`")),
                "milvus-collection-by-hand.md does not mention the field `{field}`"
            );
        }

        for (what, bytes) in [
            ("the id", ID_BYTES),
            ("a path", PATH_BYTES),
            ("a name", NAME_BYTES),
            ("the text", TEXT_BYTES),
        ] {
            assert!(
                BY_HAND.contains(&bytes.to_string()),
                "the page does not give {what} length, {bytes}"
            );
        }

        for detail in [
            "atlas_bm25",
            SPARSE_ALGORITHM,
            "SPARSE_INVERTED_INDEX",
            "HNSW",
            "COSINE",
            "enable_analyzer",
            // The partition key is the easiest thing to leave out and the
            // hardest to notice: without it every project's rows are read
            // by every other project's search.
            "partition key",
            MINIMUM_SERVER,
        ] {
            assert!(
                BY_HAND.contains(detail),
                "the page does not mention {detail}, which a collection needs to be right"
            );
        }
    }

    #[test]
    fn an_api_key_on_its_own_goes_as_a_token() {
        assert_eq!(credential("", Some("zilliz-api-key")), Credential::Token("zilliz-api-key"));
    }

    #[test]
    fn a_username_makes_the_same_secret_a_password() {
        // The same stored secret, read two ways. `user:password` pasted
        // into the token box is a third thing and is not either of them.
        assert_eq!(
            credential("db_admin", Some("hunter2")),
            Credential::UserAndPassword("db_admin", "hunter2")
        );
        assert_eq!(credential("", Some("db_admin:hunter2")), Credential::Token("db_admin:hunter2"));
    }

    #[test]
    fn a_server_with_authentication_switched_off_is_a_real_configuration() {
        assert_eq!(credential("", None), Credential::None);
        assert_eq!(credential("", Some("   ")), Credential::None);
    }

    /// Sending an empty password gets back a refusal that blames the
    /// password, which sends somebody looking at the one field that is not
    /// the problem.
    #[test]
    fn a_username_with_nothing_to_send_is_not_a_login() {
        assert_eq!(credential("db_admin", None), Credential::None);
        assert_eq!(credential("db_admin", Some("")), Credential::None);
    }

    #[test]
    fn a_pasted_credential_is_trimmed_before_it_is_believed() {
        assert_eq!(credential("  db_admin  ", Some(" hunter2 ")), Credential::UserAndPassword("db_admin", "hunter2"));
    }

    #[test]
    fn a_row_never_carries_the_field_milvus_computes() {
        /*
          The single most likely mistake in this file. `text_sparse` is a
          function output: Milvus builds it from `text` on the way in and
          refuses any row that supplies one. A row shaped by hand that
          includes it fails every write, with an error about a field rather
          than about a function.
        */
        let row = Row::of("abc".into(), "src/auth.rs", Some("rust"), &chunk(), vec![0.1, 0.2]);
        let json = row.json("ws");

        assert!(json.get(TEXT_SPARSE).is_none(), "{json}");
        assert_eq!(json[TEXT], "fn refreshToken() {}");
        assert_eq!(json[WORKSPACE], "ws");
        assert_eq!(json[SYMBOL], "refreshToken");
        assert_eq!(json[START_LINE], 10);
    }

    #[test]
    fn a_window_chunk_has_an_empty_symbol_rather_than_a_missing_field() {
        // Milvus has no opinion about `None`; a missing column is a rejected
        // row. An empty string is a window, and phase 7 reads it as one.
        let windowed = Chunk {
            symbol: None,
            kind: "window".into(),
            ..chunk()
        };
        let row = Row::of("abc".into(), "src/a.js", None, &windowed, vec![0.0]);

        assert_eq!(row.symbol, "");
        assert_eq!(row.lang, "");
        assert_eq!(row.json("ws")[SYMBOL], "");
    }

    #[test]
    fn a_chunk_over_the_varchar_ceiling_is_stored_short_rather_than_not_at_all() {
        let huge = Chunk {
            text: "x".repeat(TEXT_BYTES as usize + 5_000),
            ..chunk()
        };
        let row = Row::of("abc".into(), "src/big.js", None, &huge, vec![0.0]);
        assert_eq!(row.text.len(), TEXT_BYTES as usize);
    }

    #[test]
    fn clamping_never_lands_inside_a_character() {
        // Three bytes a character, so a naive cut lands mid-character two
        // times in three — and slicing a `&str` there is a panic.
        let bengali = "টোকেন".repeat(100);
        let cut = clamp(&bengali, 50);
        assert!(cut.len() <= 50);
        assert!(bengali.starts_with(&cut));
    }

    #[test]
    fn a_path_with_a_quote_in_it_cannot_end_the_filter_early() {
        /*
          The one that matters. `say "hi".js` is a legal filename on every
          platform this runs on. Unescaped it closes the literal and the rest
          is parsed as expression syntax — a delete that fails, or worse, one
          that matches rows it was never meant to.
        */
        let filter = filter_for_file("ws", r#"src/say "hi".js"#);
        assert!(filter.contains(r#"\"hi\""#), "{filter}");
        // The literal opens and closes exactly twice over the whole filter.
        assert_eq!(filter.matches('"').count() - filter.matches("\\\"").count(), 4);
    }

    #[test]
    fn a_backslash_is_escaped_too() {
        // Windows paths arrive normalised, but a filename may still hold one.
        assert_eq!(literal(r"a\b"), r#""a\\b""#);
    }

    #[test]
    fn a_filter_names_the_project_and_the_file() {
        assert_eq!(
            filter_for_file("abc123", "src/auth.rs"),
            r#"workspace == "abc123" && path == "src/auth.rs""#
        );
        assert_eq!(filter_for_workspace("abc123"), r#"workspace == "abc123""#);
    }

    #[test]
    fn a_server_too_old_is_refused_with_both_versions_in_the_sentence() {
        // "Unsupported version" alone sends somebody to a changelog to work
        // out which half of it is wrong.
        let failed = version_supported("2.4.9").unwrap_err();
        assert!(failed.contains("2.4.9"), "{failed}");
        assert!(failed.contains(MINIMUM_SERVER), "{failed}");
        assert!(failed.contains("BM25"), "{failed}");
    }

    #[test]
    fn a_server_new_enough_is_accepted_however_it_spells_itself() {
        for version in ["2.5.0", "2.5.14", "v2.6.0", "2.6.0-dev", " 3.0.1 "] {
            assert!(version_supported(version).is_ok(), "{version} was refused");
        }
    }

    #[test]
    fn a_version_string_nobody_can_parse_is_allowed_through() {
        // A nightly or a vendor fork is not a reason to stop. The real
        // failure is one request away and says so in plain words.
        assert!(version_supported("milvus-enterprise-2024Q4").is_ok());
        assert!(version_supported("").is_ok());
    }

    #[test]
    fn the_schema_holds_every_field_phase_seven_searches() {
        let schema = schema(1_536);
        let names: Vec<&str> = schema
            .get_fields()
            .iter()
            .map(|field| field.get_name())
            .collect();

        for wanted in [
            ID, WORKSPACE, PATH, SYMBOL, KIND, LANG, START_LINE, END_LINE, TEXT, TEXT_SPARSE,
            DENSE,
        ] {
            assert!(names.contains(&wanted), "{wanted} is missing from {names:?}");
        }
    }

    #[test]
    fn the_workspace_is_the_partition_key_and_the_id_is_the_primary_one() {
        // The claim the module docs make about isolation, as an assertion.
        let schema = schema(768);
        let partition: Vec<&str> = schema
            .get_fields()
            .iter()
            .filter(|field| field.is_partition_key())
            .map(|field| field.get_name())
            .collect();
        let primary: Vec<&str> = schema
            .get_fields()
            .iter()
            .filter(|field| field.is_primary_key())
            .map(|field| field.get_name())
            .collect();

        assert_eq!(partition, vec![WORKSPACE]);
        assert_eq!(primary, vec![ID]);
    }

    #[test]
    fn the_text_field_has_an_analyzer_and_the_function_reads_it() {
        // Without `enable_analyzer` the BM25 function is rejected at create
        // time, with an error that does not mention the analyzer.
        let schema = schema(768);
        let text = schema
            .get_fields()
            .iter()
            .find(|field| field.get_name() == TEXT)
            .expect("the text field");
        assert!(text.is_analyzer_enabled());

        let functions = schema.get_functions();
        assert_eq!(functions.len(), 1);
        assert_eq!(functions[0].get_function_type(), FunctionType::Bm25);
        assert_eq!(functions[0].get_input_fields(), [TEXT.to_string()]);
        assert_eq!(functions[0].get_output_fields(), [TEXT_SPARSE.to_string()]);
    }

    #[test]
    fn the_dense_field_is_as_wide_as_the_user_said() {
        // A collection built for 1,536 cannot hold a 768-wide vector, which
        // is why the width is settings and not a constant.
        for width in [256u32, 768, 1_536, 3_072] {
            let schema = schema(width as usize);
            let dense = schema
                .get_fields()
                .iter()
                .find(|field| field.get_name() == DENSE)
                .expect("the dense field");
            assert_eq!(dense.get_dimension(), width);
        }
    }

    #[test]
    fn the_indexes_are_the_two_phase_seven_searches_against() {
        let indexes = indexes();
        assert_eq!(indexes.len(), 2);

        let dense = &indexes[0];
        assert_eq!(dense.get_field_name(), DENSE);
        assert_eq!(dense.get_index_type(), IndexType::Hnsw);
        assert_eq!(dense.get_metric_type(), Some(MetricType::Cosine));

        let sparse = &indexes[1];
        assert_eq!(sparse.get_field_name(), TEXT_SPARSE);
        assert_eq!(sparse.get_index_type(), IndexType::SparseInvertedIndex);
        assert_eq!(sparse.get_metric_type(), Some(MetricType::Bm25));
        assert_eq!(
            sparse.get_extra_params().get("inverted_index_algo").map(String::as_str),
            Some(SPARSE_ALGORITHM)
        );
    }
}
