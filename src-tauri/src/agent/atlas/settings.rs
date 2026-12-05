//! What the user has to decide before any of their code leaves the machine.
//!
//! Everything in phases 1–4 is local and free: the walk, the Merkle tree, the
//! symbols, the card. This is the boundary. Past here the atlas talks to two
//! services the user pays for and trusts, and the rule `FIGY-ATLAS.md` sets is
//! that neither is reached until somebody has said so in as many words.
//!
//! ## Default off, and off means off
//!
//! Not "off until a key is found", not "on if a URI happens to be set".
//! [`AtlasSettings::default`] is disabled, and a disabled atlas makes no
//! network call of any kind — there is a test for exactly that, because this
//! is the sort of promise that decays silently.
//!
//! ## Why the model is a text field and not a list
//!
//! A fixed list of embedding models is a list that is wrong the week after a
//! release, and it makes an OpenAI-compatible endpoint of somebody's own
//! unusable for no reason. So the model is typed, the base URL is typed, and
//! what the app knows about them comes from asking rather than from a table
//! it maintains.
//!
//! **Dimensions are discovered. Price is declared.** The first halves of that
//! sentence is the task as written — a successful embedding call returns a
//! vector, and its length is the dimension count, so there is nothing to
//! configure and nothing to get wrong. The second half is a correction to it:
//! **no embedding API returns its own price.** Asking for one would mean a
//! table in the binary, out of date on release, which is the thing this was
//! avoiding. So price is a number the user sets, exactly as the chat models'
//! prices already are — `ProviderModel` carries `input_price` for the same
//! reason and says so.
//!
//! ## Where the secrets are not
//!
//! Not here. [`AtlasSettings`] is written to the settings file as JSON and
//! holds no key material at all — see `secrets/mod.rs`, which is the only
//! place a token or an API key is stored. A struct that *could* hold a key is
//! a struct somebody eventually puts one in, so this one cannot.

use serde::{Deserialize, Serialize};

/// Four bytes to the token, which is the conservative end for source code.
///
/// Rounded against ourselves on purpose. A quote that comes in under what the
/// provider bills is a worse failure than one that comes in over: the first
/// is a surprise on an invoice, the second is a pleasant one.
const BYTES_PER_TOKEN: usize = 4;

/// The collection every project shares unless somebody says otherwise.
pub const DEFAULT_COLLECTION: &str = "figy_atlas";

/// The provider assumed when nobody has typed one.
///
/// A default, not a restriction: any OpenAI-compatible endpoint works, which
/// is the whole reason this is a field.
pub const DEFAULT_EMBED_BASE_URL: &str = "https://api.openai.com/v1";
pub const DEFAULT_EMBED_MODEL: &str = "text-embedding-3-small";

/// `text-embedding-3-small`'s price on 2026-12-04, in dollars per million
/// tokens, offered as the starting value of a field the user owns.
///
/// Not a table being consulted: it is the initial contents of a text box,
/// shown so that the first cost estimate says a number rather than "unknown",
/// and overwritten by anybody using a different model. It being stale is
/// visible and fixable, where a hardcoded lookup would be neither.
pub const SUGGESTED_PRICE_PER_MILLION: f64 = 0.02;

/// Everything the atlas needs that is not a secret.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AtlasSettings {
    /// **Default false.** Nothing reaches the network until this is true.
    pub enabled: bool,
    /// `https://in01-….aws-eu-central-1.zillizcloud.com` or
    /// `http://localhost:19530`.
    pub milvus_uri: String,
    pub milvus_collection: String,
    /// Which database on that server. Empty means the server's own default.
    ///
    /// Not optional on Zilliz Cloud, whatever the quickstart implies. A
    /// serverless cluster gives its token rights over *its* database and
    /// none over `default`, and connecting without naming one lands in
    /// `default` — where the first thing anybody does fails with
    /// *"PrivilegeCreateCollection: permission deny to db_… in the
    /// `default` database"*. That sentence names a database the user never
    /// chose and does not say the right one exists, so there was no way to
    /// act on it from here. [`super::probe::milvus`] now lists what is
    /// actually there.
    pub milvus_database: String,
    /// A Milvus user, where the server authenticates by user rather than by
    /// API key. Empty is the ordinary case: Zilliz Cloud issues a key, and
    /// a key is a token on its own.
    ///
    /// The *password* is not here — it is in the keychain, in the same slot
    /// the token uses, because they are the same secret playing the same
    /// part. What changes is how it is sent: a token goes as a token, and a
    /// username and password go as a pair, which the wire format encodes
    /// differently. Typing `user:password` into the token box does not work
    /// and never will, which is exactly why this field exists rather than a
    /// hint telling somebody to try it.
    pub milvus_username: String,
    /// An OpenAI-compatible base URL, ending before `/embeddings`.
    pub embed_base_url: String,
    pub embed_model: String,
    /// Discovered from the first successful call, never typed. `None` until
    /// one has succeeded — which is also how the UI knows the provider has
    /// not been reached yet.
    pub embed_dimensions: Option<usize>,
    /// Dollars per million tokens, declared by the user. See the module docs
    /// for why this is not discovered.
    pub embed_price_per_million: Option<f64>,
    /// How many embedding requests may be in flight at once.
    ///
    /// Settable because the right number depends on somebody's rate limit,
    /// not on anything this app can see. Clamped where it is read — see
    /// `run::concurrency` — because a settings file is editable by hand and
    /// zero would index nothing, for ever, silently.
    pub embed_concurrency: usize,
}

impl Default for AtlasSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            milvus_uri: String::new(),
            milvus_collection: DEFAULT_COLLECTION.to_string(),
            milvus_database: String::new(),
            milvus_username: String::new(),
            embed_base_url: DEFAULT_EMBED_BASE_URL.to_string(),
            embed_model: DEFAULT_EMBED_MODEL.to_string(),
            embed_dimensions: None,
            embed_price_per_million: Some(SUGGESTED_PRICE_PER_MILLION),
            embed_concurrency: super::embed::DEFAULT_CONCURRENCY,
        }
    }
}

impl AtlasSettings {
    /// Whether this is complete enough to send anything anywhere.
    ///
    /// `enabled` alone is not enough, and that is the point: a half-filled
    /// form with the switch on must behave exactly like a switch that is off,
    /// rather than failing at the first embedding call with somebody's
    /// repository already half-walked.
    pub fn usable(&self) -> bool {
        self.enabled
            && !self.milvus_uri.trim().is_empty()
            && !self.milvus_collection.trim().is_empty()
            && !self.embed_base_url.trim().is_empty()
            && !self.embed_model.trim().is_empty()
    }

    /// What is still missing, as something a person can act on.
    ///
    /// Returned as a list rather than a first-failure so the form can mark
    /// every empty field at once. Being told about one missing field, filling
    /// it, and being told about the next is a form that takes four tries.
    pub fn missing(&self) -> Vec<&'static str> {
        let mut missing = Vec::new();
        if self.milvus_uri.trim().is_empty() {
            missing.push("the Milvus URI");
        }
        if self.milvus_collection.trim().is_empty() {
            missing.push("a collection name");
        }
        if self.embed_base_url.trim().is_empty() {
            missing.push("the embedding provider's base URL");
        }
        if self.embed_model.trim().is_empty() {
            missing.push("an embedding model");
        }
        missing
    }

    /// `https://host/v1` + `embeddings`, with however many slashes the user
    /// typed.
    ///
    /// Trivial, and worth having because the alternative is a support
    /// conversation about a trailing slash. A URL pasted from a dashboard has
    /// one about half the time.
    pub fn embeddings_url(&self) -> String {
        format!("{}/embeddings", self.embed_base_url.trim_end_matches('/'))
    }

    /// Why `atlas_search` is not in the model's tool list, if it is not.
    ///
    /// Four conditions have to hold before that tool exists, each of them
    /// a good rule on its own and each of them silent: the switch, a
    /// filled-in form, a key in the keychain, and a project to index. Miss
    /// one and the tool is simply absent — the model never sees it, never
    /// mentions it, and answers with `grep` as though nothing were wrong.
    /// Which is correct behaviour and indistinguishable from the feature
    /// being broken.
    ///
    /// So the conditions answer for themselves. `None` means it is
    /// offered; anything else is the first thing to go and fix, in the
    /// order somebody would fix them.
    pub fn why_not_offered(&self, has_embedding_key: bool) -> Option<String> {
        if !self.enabled {
            return Some(
                "“Send code to an embedding provider” is off, so only the free \
                 `atlas_symbol` is offered."
                    .into(),
            );
        }
        let missing = self.missing();
        if !missing.is_empty() {
            return Some(format!("{} is not filled in.", missing.join(", ")));
        }
        if !has_embedding_key {
            return Some(
                "no embedding API key is saved — a search has to embed the question \
                 before it can ask Milvus anything."
                    .into(),
            );
        }
        None
    }
}

/// What the first index of a project will cost, worked out before it starts.
///
/// Every number here is **measured, not projected**. The walk and the chunker
/// have already run by the time this is built — they are local and free — so
/// the chunk count is the real one and the byte count is the real one. The
/// only estimate is bytes-to-tokens, and that is rounded against us.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    pub files: usize,
    pub chunks: usize,
    pub tokens: usize,
    /// `None` when no price has been set, which is a thing to say rather than
    /// a zero to show. "$0.00" on a confirmation dialog is a promise.
    pub dollars: Option<f64>,
    /// Where the vectors go, and where the text goes to be turned into them.
    /// Named, because "this will send your code to a third party" is a
    /// sentence that has to name the party.
    pub milvus: String,
    pub embedder: String,
    pub model: String,
}

impl Estimate {
    pub fn new(settings: &AtlasSettings, files: usize, chunks: usize, bytes: usize) -> Self {
        let tokens = bytes / BYTES_PER_TOKEN;
        Self {
            files,
            chunks,
            tokens,
            dollars: settings
                .embed_price_per_million
                .map(|price| tokens as f64 / 1_000_000.0 * price),
            milvus: host_of(&settings.milvus_uri),
            embedder: host_of(&settings.embed_base_url),
            model: settings.embed_model.clone(),
        }
    }

    /// The confirmation, as one paragraph somebody can decide on.
    ///
    /// `FIGY-ATLAS.md` is specific about what this has to contain, and the
    /// reason is that it is the only moment the user is asked. It names the
    /// volume, the money, and **both destinations by name** — an estimate
    /// that says "about $0.03" without saying who receives the code is not
    /// consent, it is a price tag.
    pub fn sentence(&self) -> String {
        let money = match self.dollars {
            Some(dollars) if dollars >= 0.01 => format!("about ${dollars:.2}"),
            // Below a cent, two decimal places say "$0.00", which reads as
            // free. It is not free; it is small.
            Some(dollars) => format!("about ${dollars:.4}"),
            None => "an unknown amount — no price is set".to_string(),
        };

        format!(
            "{} files, {} chunks, ~{} tokens → {} ({}), {money}. \
             The chunks and their embeddings will be stored in Milvus at {}.",
            thousands(self.files),
            thousands(self.chunks),
            thousands(self.tokens),
            self.embedder,
            self.model,
            self.milvus,
        )
    }
}

/// `https://api.openai.com/v1` → `api.openai.com`.
///
/// The host alone, because that is the part that answers "who is this going
/// to". A URL with a path and a port is harder to read at the moment it most
/// needs reading.
pub fn host_of(url: &str) -> String {
    let without_scheme = url
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(url);
    let host = without_scheme
        .split(['/', '?'])
        .next()
        .unwrap_or(without_scheme);
    if host.is_empty() {
        "an unnamed host".to_string()
    } else {
        host.to_string()
    }
}

fn thousands(count: usize) -> String {
    super::map::thousands(count)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn configured() -> AtlasSettings {
        AtlasSettings {
            enabled: true,
            milvus_uri: "https://in01-abc.aws.zillizcloud.com:19530".into(),
            ..AtlasSettings::default()
        }
    }

    #[test]
    fn the_default_is_off_and_holds_no_endpoint() {
        let settings = AtlasSettings::default();
        assert!(!settings.enabled, "the atlas must not be on by default");
        assert!(!settings.usable());
        assert!(settings.milvus_uri.is_empty());
    }

    #[test]
    fn a_half_filled_form_with_the_switch_on_is_still_not_usable() {
        // The failure this prevents: the switch flipped, the URI not yet
        // typed, and an index starting that fails at the first call with the
        // repository already walked.
        let settings = AtlasSettings {
            enabled: true,
            ..AtlasSettings::default()
        };
        assert!(!settings.usable());
        assert_eq!(settings.missing(), vec!["the Milvus URI"]);
    }

    #[test]
    fn everything_missing_is_reported_at_once() {
        // A form that reports one missing field at a time takes four tries.
        let settings = AtlasSettings {
            enabled: true,
            milvus_collection: String::new(),
            embed_base_url: String::new(),
            embed_model: String::new(),
            ..AtlasSettings::default()
        };
        assert_eq!(settings.missing().len(), 4);
    }

    #[test]
    fn whitespace_is_not_a_configuration() {
        let settings = AtlasSettings {
            enabled: true,
            milvus_uri: "   ".into(),
            ..AtlasSettings::default()
        };
        assert!(!settings.usable());
    }

    #[test]
    fn the_settings_struct_cannot_hold_a_secret() {
        /*
          The guard for the promise in the module docs, and it is a real one:
          this is the struct that gets written to a JSON file. A field called
          `token` or `api_key` added here would put a credential on disk in
          plaintext, and nothing else in the build would object.

          Serialising it and looking at the keys is the only check that
          survives somebody adding a field without reading the comment.
        */
        let json = serde_json::to_string(&configured()).unwrap();
        for forbidden in ["token", "key", "secret", "password", "credential"] {
            assert!(
                !json.to_lowercase().contains(forbidden),
                "{forbidden:?} is a field of the struct that gets written to disk: {json}"
            );
        }
    }

    #[test]
    fn a_pasted_url_works_with_or_without_its_trailing_slash() {
        let mut settings = AtlasSettings::default();
        let want = "https://api.openai.com/v1/embeddings";

        assert_eq!(settings.embeddings_url(), want);
        settings.embed_base_url = "https://api.openai.com/v1/".into();
        assert_eq!(settings.embeddings_url(), want);
        settings.embed_base_url = "https://api.openai.com/v1///".into();
        assert_eq!(settings.embeddings_url(), want);
    }

    #[test]
    fn the_estimate_is_built_from_measurements_and_one_rounding() {
        let settings = configured();
        // 4 MiB of chunk text at four bytes to the token.
        let estimate = Estimate::new(&settings, 497, 6_272, 4_000_000);

        assert_eq!(estimate.chunks, 6_272);
        assert_eq!(estimate.tokens, 1_000_000);
        assert_eq!(estimate.dollars, Some(0.02));
    }

    #[test]
    fn the_confirmation_names_both_destinations_and_the_model() {
        // The sentence is the only moment consent is asked for, so it has to
        // name who receives the code — not just what it costs.
        let said = Estimate::new(&configured(), 497, 6_272, 4_000_000).sentence();

        assert!(said.contains("api.openai.com"), "{said}");
        assert!(said.contains("in01-abc.aws.zillizcloud.com:19530"), "{said}");
        assert!(said.contains("text-embedding-3-small"), "{said}");
        assert!(said.contains("6,272 chunks"), "{said}");
        assert!(said.contains("$0.02"), "{said}");
    }

    #[test]
    fn a_tiny_cost_is_not_rounded_to_free() {
        // "$0.00" on a confirmation reads as a promise that it costs nothing.
        // Checked as a whole number rather than as a substring, because
        // "$0.0002" contains "$0.00" and the naive assertion fails on the
        // very value it is meant to allow.
        let said = Estimate::new(&configured(), 10, 20, 40_000).sentence();
        assert!(!said.contains("$0.00."), "{said}");
        assert!(!said.contains("$0.00 "), "{said}");
        assert!(said.contains("$0.0002"), "{said}");
    }

    #[test]
    fn no_price_set_says_so_rather_than_showing_a_zero() {
        let settings = AtlasSettings {
            embed_price_per_million: None,
            ..configured()
        };
        let estimate = Estimate::new(&settings, 1, 1, 1000);
        assert_eq!(estimate.dollars, None);
        assert!(estimate.sentence().contains("no price is set"));
    }

    #[test]
    fn a_host_is_named_the_way_somebody_would_read_it() {
        assert_eq!(host_of("https://api.openai.com/v1"), "api.openai.com");
        assert_eq!(host_of("http://localhost:19530"), "localhost:19530");
        assert_eq!(host_of("localhost:19530"), "localhost:19530");
        assert_eq!(host_of(""), "an unnamed host");
    }

    #[test]
    fn settings_written_before_a_field_existed_still_load() {
        // `serde(default)` on the struct, and the test that says why: a
        // settings file from an earlier build must not read as a reset.
        let old = r#"{"enabled": true, "milvusUri": "http://localhost:19530"}"#;
        let settings: AtlasSettings = serde_json::from_str(old).unwrap();

        assert!(settings.enabled);
        assert_eq!(settings.milvus_uri, "http://localhost:19530");
        // And the fields that did not exist came back as their defaults
        // rather than as empty strings.
        assert_eq!(settings.milvus_collection, DEFAULT_COLLECTION);
        assert_eq!(settings.embed_model, DEFAULT_EMBED_MODEL);
    }

    /// A configured atlas with a key says nothing, because there is
    /// nothing to say.
    #[test]
    fn a_working_configuration_has_no_complaint() {
        let mut settings = AtlasSettings {
            enabled: true,
            milvus_uri: "https://in03-x.serverless.cloud.zilliz.com".into(),
            milvus_database: "db_x".into(),
            ..AtlasSettings::default()
        };
        settings.embed_dimensions = Some(1536);
        assert_eq!(settings.why_not_offered(true), None);
    }

    /// The four silences, each of which looks exactly like the feature
    /// being broken: the tool is absent, the model greps instead, and
    /// nothing anywhere says why.
    #[test]
    fn every_reason_the_tool_is_absent_says_so_in_words() {
        let working = AtlasSettings {
            enabled: true,
            milvus_uri: "https://in03-x.serverless.cloud.zilliz.com".into(),
            ..AtlasSettings::default()
        };

        let off = AtlasSettings { enabled: false, ..working.clone() };
        assert!(off.why_not_offered(true).unwrap().contains("is off"));

        let blank = AtlasSettings { milvus_uri: String::new(), ..working.clone() };
        assert!(blank.why_not_offered(true).unwrap().contains("Milvus URI"));

        let keyless = working.clone();
        assert!(keyless.why_not_offered(false).unwrap().contains("embedding API key"));
    }

    /// The switch is reported before the empty fields, because turning it
    /// on is what makes the fields matter and a form told to fill itself
    /// in while the feature is off is an instruction to nowhere.
    #[test]
    fn the_switch_is_the_first_thing_reported_not_the_last() {
        let nothing = AtlasSettings::default();
        assert!(nothing.why_not_offered(false).unwrap().contains("is off"));
    }
}
