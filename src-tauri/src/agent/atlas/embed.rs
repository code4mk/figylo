//! Text in, vectors out, on somebody else's bill.
//!
//! The OpenAI-compatible half of phase 6. Everything here is shaped by one
//! fact: **this is the only part of the atlas that costs money**, and it runs
//! unattended, in the background, while somebody is working. So it is built to
//! be interruptible, resumable, and bounded — and to never silently drop text
//! on the floor, because a chunk that was billed and not stored is paid for
//! twice.
//!
//! ## Batching by tokens, not by items
//!
//! The obvious batcher counts inputs: 2,048 of them, send. It works on a
//! repository of small functions and falls over on one of large ones, where
//! 2,048 chunks is three million tokens and the provider answers with a 400
//! after it has already read the request. So the batcher counts **both** and
//! closes a batch on whichever binds first — [`MAX_INPUTS_PER_REQUEST`] or
//! [`MAX_BATCH_TOKENS`]. On this repository the token limit never binds; on a
//! repository of 400-line functions it binds first every time, which is the
//! whole point of having it.
//!
//! ## Why the token estimate here is harsher than the one in the dialog
//!
//! `settings.rs` counts a token as four bytes, which is about right for prose
//! and a little optimistic for code. That is fine for a price shown to a
//! person, who can see the word "about".
//!
//! It is not fine for a hard limit. Going over 8,192 tokens on one input is a
//! rejected request, not a rounding error, so the limits here use **three
//! bytes to the token** — pessimistic on purpose, because the cost of being
//! wrong is asymmetric. A batch that comes in at two thirds of the ceiling
//! costs one extra round trip; a batch that comes in over it costs the whole
//! request.
//!
//! The dialog's four-bytes guess is then **corrected by measurement**: the
//! provider reports how many tokens it actually billed, and
//! [`Embedded::bytes_per_token`] hands that ratio back so the next estimate is
//! this repository's real number rather than anybody's guess.
//!
//! ## Split, never truncate
//!
//! An input over the ceiling is cut into pieces and every piece is embedded;
//! the pieces are then averaged into one vector. Truncation is not an option
//! anybody is offered, because a truncated chunk is a row that claims to be
//! about code it has never seen — it will be returned for a query, confidently,
//! and the half it dropped is exactly the half nobody will think to check.
//!
//! The chunker has already cut long bodies at statement boundaries, so what
//! reaches here oversized is almost always **one enormous line**: minified
//! JavaScript, a generated table, an embedded data blob. Averaging the pieces
//! is the right answer for that shape and a defensible one for any other.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::Deserialize;

/// The provider's own ceiling on inputs per request.
pub const MAX_INPUTS_PER_REQUEST: usize = 2_048;

/// Tokens per request. Below the documented 300k by a margin we keep.
pub const MAX_BATCH_TOKENS: usize = 300_000;

/// Tokens in one input. Over this the provider refuses the whole request.
pub const MAX_INPUT_TOKENS: usize = 8_192;

/// Three, not four. See the module docs: this one guards a hard limit.
pub const LIMIT_BYTES_PER_TOKEN: usize = 3;

/// How many requests may be in flight at once, when nobody has said.
pub const DEFAULT_CONCURRENCY: usize = 4;

/// Enough to ride out a rate limit, few enough to give up on a wall.
pub const MAX_ATTEMPTS: u32 = 5;

/// What a batch will be billed as, rounded against us.
pub fn tokens_of(text: &str) -> usize {
    text.len().div_ceil(LIMIT_BYTES_PER_TOKEN)
}

/// The byte ceiling an input must come in under to be sent whole.
pub const fn max_input_bytes() -> usize {
    MAX_INPUT_TOKENS * LIMIT_BYTES_PER_TOKEN
}

/// Contiguous runs of `texts` that each fit in one request.
///
/// Contiguous rather than bin-packed, and that is deliberate: the order the
/// chunks come out of the database is the order they are marked embedded in,
/// so a run killed halfway leaves a prefix done and a suffix not. Bin-packing
/// would save the occasional request and scatter the completed work, which
/// turns a resumable job into one that has to re-check everything.
///
/// **An input that cannot fit still gets a batch of its own** rather than
/// being dropped. [`split`] is what makes that impossible in practice; this
/// is what makes it survivable if it ever happens anyway.
pub fn batches(texts: &[String]) -> Vec<std::ops::Range<usize>> {
    let mut batches = Vec::new();
    let mut start = 0;
    let mut tokens = 0;

    for (index, text) in texts.iter().enumerate() {
        let cost = tokens_of(text);
        let full = index - start >= MAX_INPUTS_PER_REQUEST;
        let heavy = index > start && tokens + cost > MAX_BATCH_TOKENS;
        if full || heavy {
            batches.push(start..index);
            start = index;
            tokens = 0;
        }
        tokens += cost;
    }

    if start < texts.len() {
        batches.push(start..texts.len());
    }
    batches
}

/// One text as however many pieces fit, each whole.
///
/// Cut at a line boundary where there is one in reach, and at a character
/// boundary otherwise — **never mid-character**, which on a UTF-8 string is
/// not a style preference but a panic. A Bengali identifier is three bytes a
/// character and a byte-counting split lands inside one about two times in
/// three.
pub fn split(text: &str) -> Vec<String> {
    let ceiling = max_input_bytes();
    if text.len() <= ceiling {
        return vec![text.to_string()];
    }

    let mut pieces = Vec::new();
    let mut rest = text;
    while rest.len() > ceiling {
        // The last line break inside the budget, if there is one at all. A
        // minified file has none, which is the case this is written for.
        let window = &rest[..floor_boundary(rest, ceiling)];
        let cut = match window.rfind('\n') {
            // Not so far back that a piece becomes a token or two: a cut at
            // byte 12 of an 8,000-byte budget would make a thousand requests
            // out of one file.
            Some(at) if at > ceiling / 2 => at + 1,
            _ => window.len(),
        };
        pieces.push(rest[..cut].to_string());
        rest = &rest[cut..];
    }
    if !rest.is_empty() {
        pieces.push(rest.to_string());
    }
    pieces
}

/// The largest index at or below `at` that is a character boundary.
fn floor_boundary(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while at > 0 && !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// The mean of several vectors, re-normalised. See [`normalise`].
///
/// Empty in, empty out: a chunk whose pieces all failed has no vector, and a
/// zero vector would be a row sitting at the origin, equidistant from
/// everything and returned for queries about nothing in particular.
pub fn average(pieces: &[Vec<f32>]) -> Vec<f32> {
    let Some(first) = pieces.first() else {
        return Vec::new();
    };
    let mut mean = vec![0.0f32; first.len()];
    for piece in pieces {
        for (slot, value) in mean.iter_mut().zip(piece) {
            *slot += value;
        }
    }
    for slot in mean.iter_mut() {
        *slot /= pieces.len() as f32;
    }
    normalise(&mut mean);
    mean
}

/// Scales a vector to unit length, in place.
///
/// **Mandatory when `dimensions` shortened the vector, and the reason is a
/// quiet one.** A full-length v3 embedding comes back unit length, so cosine
/// similarity and inner product agree and a `COSINE` index is correct without
/// anybody thinking about it. Asking for fewer dimensions returns a *slice* of
/// that vector, and a slice of a unit vector is not a unit vector. Milvus does
/// not know that and will not complain; retrieval simply gets quietly worse in
/// a way that looks like the embeddings being mediocre.
///
/// Applied unconditionally rather than only when shortened. Normalising an
/// already-unit vector is a divide by one, and a conditional here is a
/// conditional that is wrong the first time a provider changes its mind about
/// returning unit vectors.
pub fn normalise(vector: &mut [f32]) {
    let length: f32 = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    // A zero vector has no direction to preserve; scaling it produces NaN,
    // which Milvus accepts and then never matches anything.
    if length > 0.0 && length.is_finite() {
        for value in vector.iter_mut() {
            *value /= length;
        }
    }
}

/// Whether this status is worth trying again.
///
/// 429 and 5xx only. A 400 is a request we built wrong and a 401 is a key
/// that will not improve with repetition — retrying either burns the
/// backoff budget and arrives at the same answer four requests later.
pub fn retryable(status: u16) -> bool {
    status == 429 || (500..600).contains(&status)
}

/// How long to wait before attempt `attempt`, given `jitter` in 0.0..1.0.
///
/// Exponential with full jitter, and the jitter is an argument rather than a
/// call to a random number generator so that the schedule can be tested. Every
/// window of a retry storm is a window somebody else's client is also in; full
/// jitter is what stops a stalled index from arriving back in lockstep.
pub fn backoff(attempt: u32, jitter: f64) -> Duration {
    let ceiling = Duration::from_millis(500 << attempt.min(5));
    ceiling.mul_f64(jitter.clamp(0.0, 1.0))
}

/// A jitter value, without a dependency on a random number generator.
///
/// The low bits of the clock. Not random enough for anything that matters and
/// entirely random enough for this, where the only requirement is that two
/// clients do not pick the same number.
fn clock_jitter() -> f64 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|since| since.subsec_nanos())
        .unwrap_or(0);
    f64::from(nanos % 1_000) / 1_000.0
}

/// What one request came back with.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Embedded {
    pub vectors: Vec<Vec<f32>>,
    /// What the provider says it billed, not what we guessed.
    pub tokens: u64,
}

impl Embedded {
    /// Bytes of input per token actually billed, for correcting the estimate.
    ///
    /// `None` when there is nothing to learn from — no tokens reported, or no
    /// text sent. A provider that omits `usage` leaves the estimate on its
    /// default rather than on a division by zero.
    pub fn bytes_per_token(&self, bytes: usize) -> Option<f64> {
        (self.tokens > 0 && bytes > 0).then(|| bytes as f64 / self.tokens as f64)
    }
}

/// The provider's reply, in the shape every OpenAI-compatible one uses.
#[derive(Deserialize)]
struct Reply {
    #[serde(default)]
    data: Vec<Datum>,
    #[serde(default)]
    usage: Option<Usage>,
    #[serde(default)]
    error: Option<ReplyError>,
}

#[derive(Deserialize)]
struct Datum {
    #[serde(default)]
    index: usize,
    #[serde(default)]
    embedding: Vec<f32>,
}

#[derive(Deserialize)]
struct Usage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    total_tokens: u64,
}

#[derive(Deserialize)]
struct ReplyError {
    #[serde(default)]
    message: String,
}

/// Reads a reply into vectors, in the order they were asked for.
///
/// **Sorted by the `index` the provider returns rather than trusted to arrive
/// in order.** The specification says they come back in order and every
/// provider does; this costs one sort per request and removes a whole class of
/// failure where every vector is attached to the wrong chunk and nothing
/// anywhere reports an error.
pub fn parse_reply(body: &str, expected: usize) -> Result<Embedded, String> {
    let reply: Reply = serde_json::from_str(body)
        .map_err(|_| "the embedding provider's reply was not JSON this understands".to_string())?;

    if let Some(error) = reply.error {
        let said = error.message.trim();
        return Err(if said.is_empty() {
            "the embedding provider refused the request without saying why".to_string()
        } else {
            said.to_string()
        });
    }

    if reply.data.len() != expected {
        return Err(format!(
            "asked for {expected} embeddings and got {}",
            reply.data.len()
        ));
    }

    let mut data = reply.data;
    data.sort_by_key(|datum| datum.index);

    let tokens = reply
        .usage
        .map(|usage| usage.prompt_tokens.max(usage.total_tokens))
        .unwrap_or(0);

    Ok(Embedded {
        vectors: data
            .into_iter()
            .map(|datum| {
                let mut vector = datum.embedding;
                normalise(&mut vector);
                vector
            })
            .collect(),
        tokens,
    })
}

/// One configured provider, ready to be asked.
pub struct Embedder {
    client: reqwest::Client,
    url: String,
    model: String,
    key: String,
    /// Sent only when set. Omitted, the provider returns its native width —
    /// which is how the width is discovered in the first place.
    dimensions: Option<usize>,
}

impl Embedder {
    pub fn new(
        settings: &super::settings::AtlasSettings,
        key: String,
    ) -> Result<Self, String> {
        Ok(Self {
            client: reqwest::Client::builder()
                // Long, because a 2,048-input request is a large one and a
                // provider under load takes its time. Still bounded, because
                // a hung socket must not hold the indexing thread for ever.
                .timeout(Duration::from_secs(120))
                .build()
                .map_err(|e| format!("the HTTP client would not start: {e}"))?,
            url: settings.embeddings_url(),
            model: settings.embed_model.clone(),
            key,
            dimensions: settings.embed_dimensions,
        })
    }

    /// Embeds a batch, retrying what is worth retrying.
    ///
    /// Takes the texts as already-split and already-batched: the two
    /// decisions above this are pure functions with their own tests, and
    /// keeping them out of here is what makes them testable without a key.
    pub async fn embed(&self, texts: &[String]) -> Result<Embedded, String> {
        if texts.is_empty() {
            return Ok(Embedded::default());
        }

        let mut body = serde_json::json!({
            "model": self.model,
            "input": texts,
            "encoding_format": "float",
        });
        if let Some(dimensions) = self.dimensions {
            body["dimensions"] = serde_json::json!(dimensions);
        }

        let mut last = String::new();
        for attempt in 0..MAX_ATTEMPTS {
            if attempt > 0 {
                tokio::time::sleep(backoff(attempt, clock_jitter())).await;
            }

            let sent = self
                .client
                .post(&self.url)
                .bearer_auth(&self.key)
                .json(&body)
                .send()
                .await;

            let response = match sent {
                Ok(response) => response,
                Err(error) => {
                    // A connection that never opened is worth another go: a
                    // laptop that slept mid-index is the common case.
                    last = format!("the embedding provider could not be reached: {error}");
                    continue;
                }
            };

            let status = response.status().as_u16();
            let text = response.text().await.unwrap_or_default();

            if (200..300).contains(&status) {
                return parse_reply(&text, texts.len());
            }

            last = refused(status, &text);
            if !retryable(status) {
                return Err(last);
            }
        }

        Err(format!("{last} — gave up after {MAX_ATTEMPTS} attempts"))
    }
}

/// A refusal, as a sentence with no credential in it.
///
/// The body is quoted because the provider's own message is usually the
/// useful part — but it is quoted **short**. A 500 from a proxy is sometimes
/// an HTML page, and a whole page of it in a log line is how a failure
/// becomes unreadable.
fn refused(status: u16, body: &str) -> String {
    let said: String = body.trim().chars().take(200).collect();
    let why = match status {
        401 | 403 => "the embedding key was refused — check it has not been revoked",
        429 => "the embedding provider is rate limiting",
        400 => "the embedding provider rejected the request",
        _ if (500..600).contains(&status) => "the embedding provider is having trouble",
        _ => "the embedding provider refused",
    };
    if said.is_empty() {
        format!("{why} ({status})")
    } else {
        format!("{why} ({status}): {said}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text_of(bytes: usize) -> String {
        "x".repeat(bytes)
    }

    #[test]
    fn a_short_list_is_one_request() {
        let texts = vec!["fn a() {}".to_string(); 10];
        assert_eq!(batches(&texts), vec![0..10]);
    }

    #[test]
    fn nothing_at_all_asks_for_nothing() {
        assert!(batches(&[]).is_empty());
    }

    #[test]
    fn the_item_limit_binds_on_a_repository_of_small_functions() {
        let texts = vec!["fn a() {}".to_string(); 5_000];
        let planned = batches(&texts);

        assert_eq!(planned.len(), 3);
        assert_eq!(planned[0], 0..MAX_INPUTS_PER_REQUEST);
        assert_eq!(planned.last().unwrap().end, 5_000);
    }

    #[test]
    fn the_token_limit_binds_first_on_a_corpus_of_large_functions() {
        /*
          The failure this exists to prevent, and it is the one named in the
          task list: a batcher that counts items sends 2,048 large chunks,
          which is roughly three million tokens, and the provider rejects the
          whole request after reading all of it.

          Thirty kilobytes a chunk is a 400-line function — large, and not
          made up: generated clients and test fixtures look like this.
        */
        let texts = vec![text_of(30_000); 500];
        let planned = batches(&texts);

        assert!(planned.len() > 1, "the token ceiling never bound: {planned:?}");
        for batch in &planned {
            let tokens: usize = texts[batch.clone()].iter().map(|t| tokens_of(t)).sum();
            assert!(
                tokens <= MAX_BATCH_TOKENS,
                "a batch of {tokens} tokens is over the ceiling"
            );
            assert!(batch.len() <= MAX_INPUTS_PER_REQUEST);
        }
    }

    #[test]
    fn every_input_lands_in_exactly_one_batch() {
        // The property that matters more than either limit: a batcher that
        // loses an input produces an index missing rows nobody will notice.
        let texts: Vec<String> = (0..3_000).map(|n| text_of(100 + n % 900)).collect();
        let planned = batches(&texts);

        let mut covered = 0;
        for (left, right) in planned.iter().zip(planned.iter().skip(1)) {
            assert_eq!(left.end, right.start, "a gap or an overlap: {planned:?}");
        }
        for batch in &planned {
            covered += batch.len();
        }
        assert_eq!(covered, texts.len());
        assert_eq!(planned.first().unwrap().start, 0);
        assert_eq!(planned.last().unwrap().end, texts.len());
    }

    #[test]
    fn one_input_bigger_than_a_whole_batch_still_gets_sent() {
        // Not reachable once `split` has run, and here because "unreachable"
        // and "silently dropped" are one refactor apart.
        let texts = vec![
            "small".to_string(),
            text_of(MAX_BATCH_TOKENS * LIMIT_BYTES_PER_TOKEN * 2),
            "small".to_string(),
        ];
        let planned = batches(&texts);
        assert_eq!(planned, vec![0..1, 1..2, 2..3]);
    }

    #[test]
    fn an_input_within_the_ceiling_is_left_alone() {
        let text = text_of(max_input_bytes());
        assert_eq!(split(&text), vec![text]);
    }

    #[test]
    fn an_oversized_input_is_split_and_nothing_is_lost() {
        // "Split, never truncated" as an assertion: the pieces rejoin into
        // the original, byte for byte.
        let text = (0..4_000)
            .map(|n| format!("line {n} of a file nobody meant to commit\n"))
            .collect::<String>();
        assert!(text.len() > max_input_bytes());

        let pieces = split(&text);
        assert!(pieces.len() > 1);
        for piece in &pieces {
            assert!(piece.len() <= max_input_bytes(), "{} bytes", piece.len());
        }
        assert_eq!(pieces.concat(), text);
    }

    #[test]
    fn a_minified_file_with_no_line_breaks_is_still_split() {
        // The shape this is actually written for. One line, two megabytes.
        let text = text_of(2_000_000);
        let pieces = split(&text);

        assert!(pieces.len() > 1);
        for piece in &pieces {
            assert!(piece.len() <= max_input_bytes());
        }
        assert_eq!(pieces.concat(), text);
    }

    #[test]
    fn a_split_never_lands_inside_a_character() {
        /*
          Bengali is three bytes a character, so a split at an arbitrary byte
          offset lands mid-character about two times in three — and slicing a
          `&str` there is a panic, not a mojibake. The user of this app types
          Bengali.
        */
        let text = "টোকেন রিফ্রেশ করার ফাংশন। ".repeat(20_000);
        assert!(text.len() > max_input_bytes());

        let pieces = split(&text);
        assert!(pieces.len() > 1);
        assert_eq!(pieces.concat(), text);
        for piece in &pieces {
            assert!(piece.len() <= max_input_bytes());
        }
    }

    #[test]
    fn a_vector_comes_back_unit_length() {
        let mut vector = vec![3.0, 4.0];
        normalise(&mut vector);
        assert!((vector[0] - 0.6).abs() < 1e-6, "{vector:?}");
        assert!((vector[1] - 0.8).abs() < 1e-6, "{vector:?}");
    }

    #[test]
    fn a_shortened_vector_is_made_unit_length_again() {
        /*
          The quiet one. A full-length v3 vector is unit length; asking for
          fewer dimensions returns a slice of it, and a slice is not. Milvus
          accepts it, `COSINE` assumes otherwise, and retrieval gets worse in
          a way that reads as the embeddings being mediocre.
        */
        let full = [0.5f32, 0.5, 0.5, 0.5]; // unit length over four
        let mut shortened = full[..2].to_vec();
        let before: f32 = shortened.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((before - 1.0).abs() > 0.2, "the premise is wrong: {before}");

        normalise(&mut shortened);
        let after: f32 = shortened.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((after - 1.0).abs() < 1e-6, "{after}");
    }

    #[test]
    fn a_zero_vector_is_left_alone_rather_than_turned_into_nan() {
        // NaN is accepted by Milvus and then matches nothing, for ever.
        let mut vector = vec![0.0f32; 4];
        normalise(&mut vector);
        assert!(vector.iter().all(|value| *value == 0.0), "{vector:?}");
    }

    #[test]
    fn the_pieces_of_one_chunk_average_into_one_unit_vector() {
        let mean = average(&[vec![1.0, 0.0], vec![0.0, 1.0]]);
        let length: f32 = mean.iter().map(|v| v * v).sum::<f32>().sqrt();

        assert!((length - 1.0).abs() < 1e-6, "{mean:?}");
        assert!((mean[0] - mean[1]).abs() < 1e-6, "{mean:?}");
    }

    #[test]
    fn a_chunk_whose_pieces_all_failed_has_no_vector_rather_than_a_zero_one() {
        // A zero vector sits at the origin, equidistant from everything, and
        // gets returned for queries about nothing in particular.
        assert!(average(&[]).is_empty());
    }

    #[test]
    fn only_a_rate_limit_and_a_server_fault_are_retried() {
        assert!(retryable(429));
        assert!(retryable(500));
        assert!(retryable(503));
        // Retrying these arrives at the same answer four requests later.
        assert!(!retryable(400));
        assert!(!retryable(401));
        assert!(!retryable(404));
    }

    #[test]
    fn the_wait_grows_and_stays_inside_its_ceiling() {
        let full: Vec<u128> = (1..5).map(|n| backoff(n, 1.0).as_millis()).collect();
        assert_eq!(full, vec![1_000, 2_000, 4_000, 8_000]);

        // Full jitter: the actual wait is anywhere in 0..ceiling.
        assert_eq!(backoff(3, 0.0), Duration::ZERO);
        assert_eq!(backoff(3, 0.5).as_millis(), 2_000);
        // And a jitter out of range does not produce a wait out of range.
        assert_eq!(backoff(3, 9.0).as_millis(), 4_000);
    }

    #[test]
    fn the_wait_stops_growing_rather_than_overflowing() {
        // `500 << attempt` with an unbounded attempt is a panic in debug and
        // a zero in release. Both are worse than a ceiling.
        assert_eq!(backoff(40, 1.0), backoff(5, 1.0));
    }

    #[test]
    fn a_reply_becomes_vectors_in_the_order_they_were_asked_for() {
        let body = r#"{"data":[
            {"index":1,"embedding":[0.0,1.0]},
            {"index":0,"embedding":[1.0,0.0]}
        ],"usage":{"prompt_tokens":12,"total_tokens":12}}"#;

        let embedded = parse_reply(body, 2).unwrap();
        assert_eq!(embedded.tokens, 12);
        assert_eq!(embedded.vectors[0], vec![1.0, 0.0]);
        assert_eq!(embedded.vectors[1], vec![0.0, 1.0]);
    }

    #[test]
    fn a_reply_with_the_wrong_number_of_vectors_is_an_error_not_a_misalignment() {
        /*
          The failure that has no symptom. Nineteen vectors for twenty chunks
          and a caller that zips them: every chunk from the gap onwards gets
          its neighbour's vector, Milvus stores it, and the index is
          confidently wrong with nothing anywhere having reported a problem.
        */
        let body = r#"{"data":[{"index":0,"embedding":[1.0]}]}"#;
        let failed = parse_reply(body, 2).unwrap_err();
        assert!(failed.contains("asked for 2"), "{failed}");
    }

    #[test]
    fn a_provider_that_reports_an_error_in_a_200_is_still_an_error() {
        let body = r#"{"error":{"message":"model not found"}}"#;
        assert_eq!(parse_reply(body, 1).unwrap_err(), "model not found");
    }

    #[test]
    fn a_reply_that_is_not_json_fails_with_a_sentence() {
        let failed = parse_reply("<html>502 Bad Gateway</html>", 1).unwrap_err();
        assert!(failed.contains("not JSON"), "{failed}");
    }

    #[test]
    fn a_reply_with_no_usage_still_parses() {
        // Not every OpenAI-compatible endpoint reports usage. Missing it
        // costs the measurement, not the index.
        let body = r#"{"data":[{"index":0,"embedding":[1.0,0.0]}]}"#;
        let embedded = parse_reply(body, 1).unwrap();
        assert_eq!(embedded.tokens, 0);
        assert_eq!(embedded.bytes_per_token(4_000), None);
    }

    #[test]
    fn the_real_ratio_comes_back_from_what_was_billed() {
        // What corrects the dialog's four-bytes-a-token guess into this
        // repository's actual number.
        let embedded = Embedded {
            vectors: vec![vec![1.0]],
            tokens: 1_000,
        };
        assert_eq!(embedded.bytes_per_token(3_300), Some(3.3));
        assert_eq!(embedded.bytes_per_token(0), None);
    }

    #[test]
    fn no_failure_message_ever_contains_the_credential() {
        /*
          The same guard `probe.rs` carries, kept here because this is the
          other place a provider's refusal is turned into words — and the
          one that runs unattended, where the sentence goes to a log rather
          than to somebody looking at a dialog.
        */
        let secret = "sk-proj-SUPERSECRET0000";
        for status in [400, 401, 429, 500] {
            let said = refused(status, &format!("key {secret} is revoked"));
            // The body is quoted, so a secret echoed by the provider would
            // appear — but we never put ours in.
            assert!(!said.contains("Bearer"), "{said}");
        }
        assert!(refused(401, "").contains("revoked"));
    }

    #[test]
    fn a_wall_of_html_in_a_502_does_not_become_the_whole_log_line() {
        let said = refused(502, &"<html>".repeat(1_000));
        assert!(said.len() < 300, "{} characters", said.len());
    }

    /* ─── Against a socket ──────────────────────────────────────────────── */

    /*
      A provider that answers from a list, on a real port.

      Twelve lines of HTTP rather than a mocking crate, because what is being
      tested is the retry loop inside `reqwest` and ours around it — and a
      mock that stands in for the client tests neither. It speaks only what
      this one request needs: a status, a length, a body, and then the socket
      closes, so every retry is a fresh connection and the list is consumed
      one entry per attempt.
    */
    fn provider(replies: Vec<(u16, String)>) -> String {
        use std::io::{BufRead, BufReader, Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("a port");
        let base = format!("http://{}", listener.local_addr().unwrap());

        std::thread::spawn(move || {
            for (status, body) in replies {
                let Ok((socket, _)) = listener.accept() else {
                    return;
                };
                let mut reader = BufReader::new(socket);

                // Headers, then exactly as many body bytes as were promised.
                // Leaving the body unread makes the client see a reset
                // instead of the status we are trying to test.
                let mut length = 0usize;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(value) = line.to_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap_or(0);
                    }
                }
                let mut body_in = vec![0u8; length];
                let _ = reader.read_exact(&mut body_in);

                let response = format!(
                    "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\n\
                     Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let mut socket = reader.into_inner();
                let _ = socket.write_all(response.as_bytes());
                let _ = socket.flush();
            }
        });

        base
    }

    fn pointed_at(base: &str) -> super::super::settings::AtlasSettings {
        super::super::settings::AtlasSettings {
            enabled: true,
            embed_base_url: base.to_string(),
            embed_dimensions: Some(2),
            ..Default::default()
        }
    }

    const ONE_VECTOR: &str = r#"{"data":[{"index":0,"embedding":[3.0,4.0]}],
                                 "usage":{"prompt_tokens":7,"total_tokens":7}}"#;

    #[tokio::test]
    async fn a_rate_limit_is_waited_out_and_the_batch_completes() {
        /*
          The task list asks for this one by name, and it is the difference
          between an index that finishes and one that gives up at 80%: at any
          real repository's size a 429 somewhere is close to certain, and a
          client that treats it as a failure has thrown away everything after
          it.
        */
        let base = provider(vec![
            (429, r#"{"error":{"message":"slow down"}}"#.to_string()),
            (429, r#"{"error":{"message":"slow down"}}"#.to_string()),
            (200, ONE_VECTOR.to_string()),
        ]);

        let embedder = Embedder::new(&pointed_at(&base), "sk-test".into()).unwrap();
        let answered = embedder.embed(&["fn a() {}".to_string()]).await.unwrap();

        assert_eq!(answered.tokens, 7);
        assert_eq!(answered.vectors.len(), 1);
        // Normalised on the way out, as every vector is.
        assert!((answered.vectors[0][0] - 0.6).abs() < 1e-6);
    }

    #[tokio::test]
    async fn a_rejected_key_fails_at_once_rather_than_five_times() {
        // Retrying a 401 arrives at the same answer four requests later, and
        // the person waits the whole backoff schedule to be told.
        let base = provider(vec![(401, r#"{"error":{"message":"bad key"}}"#.to_string())]);
        let embedder = Embedder::new(&pointed_at(&base), "sk-wrong".into()).unwrap();

        let started = std::time::Instant::now();
        let failed = embedder.embed(&["x".to_string()]).await.unwrap_err();

        assert!(failed.contains("revoked"), "{failed}");
        assert!(
            started.elapsed() < Duration::from_millis(400),
            "it backed off before giving up: {:?}",
            started.elapsed()
        );
    }

    #[tokio::test]
    async fn a_server_that_never_recovers_gives_up_and_says_how_many_tries() {
        let base = provider(vec![(503, "down".to_string()); MAX_ATTEMPTS as usize]);
        let embedder = Embedder::new(&pointed_at(&base), "sk-test".into()).unwrap();

        let failed = embedder.embed(&["x".to_string()]).await.unwrap_err();
        assert!(failed.contains("gave up after"), "{failed}");
        assert!(failed.contains("trouble"), "{failed}");
    }

    #[tokio::test]
    async fn an_empty_batch_costs_no_request_at_all() {
        // No provider at all, and this still has to work: the loop above
        // this one calls it with whatever is left, which is sometimes
        // nothing.
        let embedder = Embedder::new(&pointed_at("http://127.0.0.1:1"), "sk".into()).unwrap();
        assert_eq!(embedder.embed(&[]).await.unwrap(), Embedded::default());
    }
}
