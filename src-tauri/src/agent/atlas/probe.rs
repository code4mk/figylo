//! Testing the two connections before anybody's code depends on them.
//!
//! A settings form with a Save button and no Test button is a form that is
//! wrong silently. The URI with the typo, the token that was revoked last
//! month, the base URL pointing at a proxy that is down — each of those looks
//! identical to a correct configuration until an index is half-built.
//!
//! So both services are asked, once, cheaply, and the answer is a sentence
//! rather than a status code. `agent_test_router` in `commands/agent.rs` set
//! this pattern and the reasoning is the same: *"a router that falls back
//! silently is right during a turn and wrong on the bill."*
//!
//! ## What a failure has to say
//!
//! The name of the thing that failed, what happened, and what to do. `401`
//! is not a sentence. "Milvus refused the token — check it has not been
//! revoked" is one, and the difference is whether the person closes the
//! dialog knowing their next move.
//!
//! ## The version check, and where it came from
//!
//! The task list asks for a Milvus **server-version** check, because hybrid
//! search needs the built-in BM25 `Function`, which landed in 2.5. Phase 5
//! could not do it and said so: **Milvus has no documented REST endpoint that
//! reports its version.** Every client reads it over gRPC, and phase 5
//! deliberately did not pull a gRPC stack in for one field.
//!
//! Phase 6 brings `milvus-sdk-rust`, so the check is real now. [`milvus()`]
//! connects through [`super::store::Store::connect`], which asks the server
//! what it is and refuses anything older than
//! [`super::store::MINIMUM_SERVER`] with both versions in the sentence. The
//! test and the indexer therefore fail in exactly the same place for exactly
//! the same reason, which is the property worth having: a Test button that
//! passes and an index that then fails is worse than no Test button.

use serde::Serialize;
use serde_json::json;

use super::settings::AtlasSettings;
use super::store::Store;

/// How long either service gets before we call it unreachable.
///
/// Short on purpose. This runs with somebody watching a spinner in a dialog,
/// and a URI with a typo in it usually fails by timing out rather than by
/// refusing — thirty seconds of nothing is how a form teaches people that the
/// Test button does not work.
const TIMEOUT_SECONDS: u64 = 10;

/// What a test came to. One shape for both services.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Check {
    pub ok: bool,
    /// One sentence, for a person, whether it worked or not.
    pub message: String,
    /// The embedding model's vector width, from the call that just ran.
    /// `None` for Milvus, and for any failure.
    pub dimensions: Option<usize>,
}

impl Check {
    fn ok(message: impl Into<String>) -> Self {
        Self {
            ok: true,
            message: message.into(),
            dimensions: None,
        }
    }

    fn failed(message: impl Into<String>) -> Self {
        Self {
            ok: false,
            message: message.into(),
            dimensions: None,
        }
    }
}

fn client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(TIMEOUT_SECONDS))
        .build()
        .map_err(|error| format!("The HTTP client would not start: {error}"))
}

/// Connects to Milvus, checks what it is, and lists its collections.
///
/// Three things proved by two cheap calls: the host is reachable with the
/// token given, the server is new enough to do what phase 7 needs, and the
/// collection either exists or does not. Both calls are read-only and create
/// nothing — a Test button that left a collection behind would be a test
/// nobody could run twice.
///
/// It goes through [`Store::connect`] rather than reimplementing the
/// handshake, so that passing this test and succeeding at an index are the
/// same thing rather than two things that happen to agree today.
pub async fn milvus(settings: &AtlasSettings, token: Option<&str>) -> Check {
    if settings.milvus_uri.trim().is_empty() {
        return Check::failed("No Milvus URI is set.");
    }

    let store = match Store::connect(settings, token).await {
        Ok(store) => store,
        Err(why) => return Check::failed(why),
    };

    let listed = match store.collections().await {
        Ok(names) => names,
        Err(why) => return Check::failed(why),
    };

    let has_ours = listed.iter().any(|name| name == &settings.milvus_collection);
    let about_ours = if has_ours {
        format!("`{}` is already there.", settings.milvus_collection)
    } else if let Some(database) = store.found_elsewhere().await {
        // Said here rather than left to the first run, because somebody who
        // built the collection by hand reads "does not exist" as the app
        // having lost it, and the next thing they do costs money.
        format!(
            "`{}` is **not here**, but there is one in `{database}` — set that as the \
             database above.",
            settings.milvus_collection
        )
    } else {
        format!(
            "`{}` does not exist yet — “Create collection” makes it, and so does the \
             first index.",
            settings.milvus_collection
        )
    };

    Check::ok(format!(
        "Connected to Milvus {} in {}. {} collection{} here — {about_ours}{}",
        store.version,
        named(settings.milvus_database.trim()),
        listed.len(),
        if listed.len() == 1 { "" } else { "s" },
        elsewhere(&store, settings.milvus_database.trim()).await,
    ))
}

/// How to say which database, including the one nobody typed.
pub fn named(database: &str) -> String {
    if database.is_empty() {
        "the server's default database".to_string()
    } else {
        format!("`{database}`")
    }
}

/// The other databases on the server, where that is worth saying.
///
/// This exists because of one error message. Zilliz Cloud answers the
/// first write to `default` with *"permission deny to db_… in the
/// `default` database"* — which names a database the user never chose,
/// does not say that the right one exists, and leaves somebody looking at
/// a settings panel with no field to put it in and no idea what to put
/// there.
///
/// So when no database has been named, the Test button says what is
/// actually on the server. A failure to list is silence rather than an
/// error: plenty of servers let a token use a database it may not
/// enumerate, and a connection that works is not worth calling broken
/// over a sentence that would have been a nicety.
async fn elsewhere(store: &Store, database: &str) -> String {
    if !database.is_empty() {
        return String::new();
    }
    match store.databases().await {
        Ok(names) if names.len() > 1 => format!(
            " This server has {}. If a write is refused here, name the right one above.",
            names
                .iter()
                .map(|name| format!("`{name}`"))
                .collect::<Vec<_>>()
                .join(", ")
        ),
        _ => String::new(),
    }
}

/// Embeds one short string, to find out three things at once.
///
/// Whether the key works, whether the model name is real, and — the reason
/// this is a call rather than a form field — **how wide the vectors are**.
/// The dimension count decides the Milvus schema, and asking the provider is
/// the only way to know it that does not involve a table going stale.
///
/// The input is one word, so the call costs a fraction of a cent at any
/// provider's price.
pub async fn embedder(settings: &AtlasSettings, key: Option<&str>) -> Check {
    if settings.embed_model.trim().is_empty() {
        return Check::failed("No embedding model is set.");
    }

    let client = match client() {
        Ok(client) => client,
        Err(error) => return Check::failed(error),
    };

    let mut request = client
        .post(settings.embeddings_url())
        .json(&json!({ "model": settings.embed_model, "input": "figy" }));
    if let Some(key) = key.filter(|key| !key.trim().is_empty()) {
        request = request.bearer_auth(key);
    }

    let response = match request.send().await {
        Ok(response) => response,
        Err(error) => {
            return Check::failed(unreachable(
                "The embedding provider",
                &settings.embed_base_url,
                &error,
            ))
        }
    };

    let status = response.status();
    let body = response.text().await.unwrap_or_default();

    if !status.is_success() {
        return Check::failed(refused("The embedding provider", status.as_u16(), &body));
    }

    let parsed: serde_json::Value = serde_json::from_str(&body).unwrap_or_default();
    let Some(dimensions) = parsed
        .get("data")
        .and_then(serde_json::Value::as_array)
        .and_then(|data| data.first())
        .and_then(|first| first.get("embedding"))
        .and_then(serde_json::Value::as_array)
        .map(Vec::len)
        .filter(|width| *width > 0)
    else {
        // A 200 with no vector in it. Usually a proxy or a gateway that
        // answered on the provider's behalf.
        return Check::failed(
            "That endpoint answered, but not with an embedding — check the base URL \
             points at an OpenAI-compatible API."
                .to_string(),
        );
    };

    Check {
        ok: true,
        message: format!(
            "`{}` answered with {dimensions}-dimension vectors.",
            settings.embed_model
        ),
        dimensions: Some(dimensions),
    }
}

/// What to say when the host never answered.
fn unreachable(who: &str, url: &str, error: &reqwest::Error) -> String {
    if error.is_timeout() {
        return format!(
            "{who} did not answer within {TIMEOUT_SECONDS} seconds. Check the URI and \
             whether anything is listening at {}.",
            url.trim()
        );
    }
    if error.is_connect() {
        return format!("{who} could not be reached at {}. Check the URI.", url.trim());
    }
    format!("{who} could not be reached: {error}")
}

/// What to say when it answered and said no.
///
/// The status code is translated, because `401` means something precise and
/// the precise thing is what the person needs. The body is appended, clipped,
/// for the cases the code does not cover — but **never the request**, which
/// carried the key.
fn refused(who: &str, status: u16, body: &str) -> String {
    let because = match status {
        400 => "the request was rejected — the model name is probably wrong",
        401 => "the key was refused — check it has not been revoked",
        403 => "the key is not allowed to do this",
        404 => "there is nothing at that URL — check the base URL",
        429 => "the rate limit was hit; this usually means the key works",
        500..=599 => "the service is having trouble; try again shortly",
        _ => "it refused the request",
    };

    let detail = detail_of(body);
    if detail.is_empty() {
        format!("{who} answered {status}: {because}.")
    } else {
        format!("{who} answered {status}: {because}. It said: {detail}")
    }
}

/// The provider's own message, clipped.
///
/// Clipped because an HTML error page from a proxy is four kilobytes of
/// `<head>`, and pasting that into a dialog tells the person nothing.
fn detail_of(body: &str) -> String {
    let parsed: serde_json::Value = serde_json::from_str(body).unwrap_or_default();
    let message = parsed
        .get("error")
        .and_then(|error| error.get("message"))
        .or_else(|| parsed.get("message"))
        .and_then(serde_json::Value::as_str)
        .unwrap_or("");

    let message = if message.is_empty() {
        body.trim()
    } else {
        message
    };

    // Not an HTML page, and not an essay.
    if message.is_empty() || message.starts_with('<') {
        return String::new();
    }
    let clipped: String = message.chars().take(200).collect();
    clipped
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings() -> AtlasSettings {
        AtlasSettings {
            enabled: true,
            milvus_uri: "http://127.0.0.1:1".into(),
            embed_base_url: "http://127.0.0.1:1".into(),
            ..AtlasSettings::default()
        }
    }

    #[test]
    fn a_status_code_is_translated_into_a_next_step() {
        // `401` is not a sentence. This is the difference between a person
        // closing the dialog knowing what to do and not.
        assert!(refused("Milvus", 401, "").contains("revoked"));
        assert!(refused("The provider", 404, "").contains("base URL"));
        assert!(refused("The provider", 400, "").contains("model name"));
        // A rate limit means the credential is good, which is worth saying
        // rather than reporting as a failure of the key.
        assert!(refused("The provider", 429, "").contains("key works"));
    }

    #[test]
    fn the_providers_own_words_are_kept_when_it_gave_any() {
        let said = refused(
            "The embedding provider",
            400,
            r#"{"error": {"message": "The model `text-embedding-9` does not exist"}}"#,
        );
        assert!(said.contains("text-embedding-9"), "{said}");
    }

    #[test]
    fn an_html_error_page_is_not_pasted_into_a_dialog() {
        // A proxy in front of the real service answers with four kilobytes
        // of markup. None of it helps.
        let page = "<html><head><title>502 Bad Gateway</title></head></html>";
        assert_eq!(detail_of(page), "");
        assert!(!refused("Milvus", 502, page).contains("<html>"));
    }

    #[test]
    fn a_long_message_is_clipped() {
        let long = format!(r#"{{"message": "{}"}}"#, "x".repeat(5000));
        assert!(detail_of(&long).chars().count() <= 200);
    }

    #[test]
    fn a_nonsense_body_is_no_detail_rather_than_a_crash() {
        assert_eq!(detail_of(""), "");
        assert_eq!(detail_of("   "), "");
        assert_eq!(detail_of("{ not json"), "{ not json");
    }

    #[tokio::test]
    async fn an_unset_milvus_uri_is_answered_without_a_request() {
        let settings = AtlasSettings::default();
        let check = milvus(&settings, None).await;
        assert!(!check.ok);
        assert!(check.message.contains("No Milvus URI"));
    }

    #[tokio::test]
    async fn an_unset_model_is_answered_without_a_request() {
        let settings = AtlasSettings {
            embed_model: String::new(),
            ..AtlasSettings::default()
        };
        let check = embedder(&settings, None).await;
        assert!(!check.ok);
        assert!(check.message.contains("No embedding model"));
    }

    #[tokio::test]
    async fn a_host_that_is_not_listening_says_so_and_names_the_uri() {
        // Port 1 on loopback: nothing is ever there, and the connection is
        // refused immediately rather than timing out, so this stays fast.
        let check = milvus(&settings(), Some("token")).await;
        assert!(!check.ok);
        assert!(
            check.message.contains("127.0.0.1:1"),
            "the message must name what it tried: {}",
            check.message
        );
    }

    #[tokio::test]
    async fn no_failure_message_ever_contains_the_credential() {
        /*
          The guard for the promise in the task list: no key material in an
          error, a log line or the ledger. Errors are the easy one to get
          wrong, because the obvious way to write a connection failure is to
          include the request that failed.
        */
        let secret = "sk-do-not-leak-me-0123456789";
        for check in [
            milvus(&settings(), Some(secret)).await,
            embedder(&settings(), Some(secret)).await,
        ] {
            assert!(!check.ok);
            assert!(
                !check.message.contains(secret),
                "a credential reached an error message: {}",
                check.message
            );
            assert!(
                !check.message.contains("Bearer"),
                "an authorization header reached an error message: {}",
                check.message
            );
        }
    }

    /// The database somebody never typed still has to be nameable, or the
    /// sentence reads "connected to Milvus 2.5 in ``".
    #[test]
    fn the_unnamed_database_is_described_rather_than_left_blank() {
        assert_eq!(named(""), "the server's default database");
        assert_eq!(named("db_d0209902631e849"), "`db_d0209902631e849`");
    }
}
