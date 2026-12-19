//! The conversation, and what it looks like on the wire.
//!
//! One shape for both halves: what the loop holds in memory and what goes to
//! the provider are the same list, serialised. The format is OpenAI's
//! `/v1/chat/completions`, which is not the best shape anyone has designed
//! but is the one every provider and every router accepts — so the provider
//! is a base URL and a key rather than a rewrite.
//!
//! ## The rule the whole file is arranged around
//!
//! **History is append-only, and a message's bytes never change once sent.**
//!
//! The API is stateless: turn 20 re-sends turns 1–19, and caching is a prefix
//! match over exactly those bytes. Rewriting an earlier message — tidying a
//! tool result, re-serialising arguments, renumbering an id — invalidates
//! every cached token after it, costs 1.25× to write the prefix again, and
//! says nothing at all while it happens. It is the most expensive silent bug
//! in an agent, and the defence against it is this type: nothing here has a
//! mutating method, and [`ToolCall::arguments`] is kept as the raw string the
//! model produced rather than as parsed JSON that would be re-serialised,
//! byte-for-byte differently, on the next turn.

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

/// One call the model asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolCall {
    /// The provider's id, which the result must quote back.
    pub id: String,
    pub name: String,
    /// **The raw JSON text the model produced.** Not a `Value`: parsing and
    /// re-serialising would change the bytes — key order, spacing, number
    /// formatting — and those bytes are in the prefix of every later turn.
    pub arguments: String,
}

impl ToolCall {
    /// The arguments as JSON, for dispatch. Malformed JSON is a tool result
    /// rather than a crash: the model can be told and try again.
    pub fn parsed(&self) -> Result<Value, String> {
        if self.arguments.trim().is_empty() {
            return Ok(json!({}));
        }
        serde_json::from_str(&self.arguments)
            .map_err(|e| format!("{}: the arguments were not valid JSON ({e})", self.name))
    }
}

/// A picture, as the wire wants it.
///
/// Base64 without the `data:` prefix, which is added when the message
/// is serialised — storing the whole data URL would mean the prefix
/// is in the conversation, in the snapshot and in every later
/// request, which is sixty bytes to say what `mime` already says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Image {
    /// `image/png`, `image/jpeg`, `image/webp`, `image/gif`.
    pub mime: String,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    pub role: Role,
    pub content: String,
    /// Pictures sent with this message.
    ///
    /// User messages only, and in practice only ones a person
    /// attached: the OpenAI wire format carries images on `user` and
    /// nowhere else, so a tool cannot hand the model one. That is a
    /// format constraint rather than a decision, and it is the
    /// reason there is no `view_image` tool.
    ///
    /// Skipped when empty, which is the whole of the compatibility
    /// story: a conversation with no pictures in it serialises to
    /// exactly the bytes it did before this field existed, so no
    /// cached prefix and no stored snapshot is disturbed by its
    /// arrival.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Image>,
    /// Assistant turns only.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<ToolCall>,
    /// Tool results only: which call this answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
    /// Tool results only: where this result's headline ends.
    ///
    /// **Not part of the conversation.** `as_openai` never writes it,
    /// so the model is handed exactly the bytes it was before — this
    /// exists so a *resumed* transcript can draw the row the same way
    /// a live one does.
    ///
    /// Without it, picking a conversation back up means guessing that
    /// the first line is the summary, which is the guess this whole
    /// change was about removing: a resumed `git_log` of ten commits
    /// opened to nine, because line 1 went on the row and the body
    /// started at line 2.
    ///
    /// Skipped when absent, exactly as `images` is, so a snapshot
    /// written before this field existed still loads and one with no
    /// headline in it serialises to the bytes it always did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headline: Option<String>,
}

impl Message {
    pub fn system(content: impl Into<String>) -> Self {
        Self::plain(Role::System, content)
    }

    pub fn user(content: impl Into<String>) -> Self {
        Self::plain(Role::User, content)
    }

    /// What somebody typed, and what they attached to it.
    pub fn user_seeing(content: impl Into<String>, images: Vec<Image>) -> Self {
        Self {
            role: Role::User,
            content: content.into(),
            images,
            tool_calls: Vec::new(),
            tool_call_id: None,
            headline: None,
        }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self::plain(Role::Assistant, content)
    }

    /// What the model said, plus what it asked to run.
    pub fn assistant_calling(content: impl Into<String>, tool_calls: Vec<ToolCall>) -> Self {
        Self {
            role: Role::Assistant,
            content: content.into(),
            images: Vec::new(),
            tool_calls,
            tool_call_id: None,
            headline: None,
        }
    }

    /// A tool's answer, quoting the id of the call it answers.
    pub fn tool_result(id: impl Into<String>, content: impl Into<String>) -> Self {
        Self {
            role: Role::Tool,
            content: content.into(),
            images: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: Some(id.into()),
            headline: None,
        }
    }

    /// The same, with the line the tool called its headline.
    ///
    /// Only the turn loop has that — an error, or a result rebuilt
    /// from somewhere else, has no headline and keeps `None`, which
    /// is the resumed window's cue to fall back to the first line.
    pub fn with_headline(mut self, headline: impl Into<String>) -> Self {
        self.headline = Some(headline.into());
        self
    }

    fn plain(role: Role, content: impl Into<String>) -> Self {
        Self {
            role,
            content: content.into(),
            images: Vec::new(),
            tool_calls: Vec::new(),
            tool_call_id: None,
            headline: None,
        }
    }

    /// The OpenAI form.
    ///
    /// Written by hand rather than derived, because the shape differs per
    /// role in ways serde attributes would express badly: an assistant turn
    /// that only calls tools sends `content: null`, and a tool result sends
    /// no `tool_calls` key at all rather than an empty array. Providers are
    /// forgiving about the first and several are not about the second.
    pub fn as_openai(&self) -> Value {
        let role = match self.role {
            Role::System => "system",
            Role::User => "user",
            Role::Assistant => "assistant",
            Role::Tool => "tool",
        };

        let mut out = json!({ "role": role });
        let object = out.as_object_mut().expect("just built");

        /*
          Three shapes for `content`, and only the last of them is new.

          A message with pictures sends the parts array the format
          wants; everything else sends exactly what it sent before.
          That ordering is deliberate: a conversation with no images
          in it produces byte-identical requests to the ones it
          produced before this existed, so no cached prefix is
          disturbed by a feature nobody used.
        */
        if !self.images.is_empty() {
            let mut parts: Vec<Value> = Vec::with_capacity(self.images.len() + 1);
            if !self.content.is_empty() {
                parts.push(json!({ "type": "text", "text": self.content }));
            }
            for image in &self.images {
                parts.push(json!({
                    "type": "image_url",
                    "image_url": {
                        "url": format!("data:{};base64,{}", image.mime, image.data)
                    }
                }));
            }
            object.insert("content".into(), Value::Array(parts));
        } else if self.role == Role::Assistant
            && self.content.is_empty()
            && !self.tool_calls.is_empty()
        {
            object.insert("content".into(), Value::Null);
        } else {
            object.insert("content".into(), Value::String(self.content.clone()));
        }

        if !self.tool_calls.is_empty() {
            object.insert(
                "tool_calls".into(),
                Value::Array(
                    self.tool_calls
                        .iter()
                        .map(|call| {
                            json!({
                                "id": call.id,
                                "type": "function",
                                "function": {
                                    "name": call.name,
                                    "arguments": call.arguments,
                                }
                            })
                        })
                        .collect(),
                ),
            );
        }

        if let Some(id) = &self.tool_call_id {
            object.insert("tool_call_id".into(), Value::String(id.clone()));
        }

        out
    }
}

/// The spellings that mean **input tokens served from a cache, as a subset
/// of `prompt_tokens`**.
///
/// How a cache hit is reported was never part of the chat-completions
/// format. It arrived after it, and every endpoint that offers caching
/// added it on its own, so conforming endpoints report the same fact under
/// different names — nested under `prompt_tokens_details`, at the top
/// level, or as one half of a hit/miss pair.
///
/// Every entry here must mean *a subset of `prompt_tokens`*, because
/// [`Price::cost`](crate::agent::ledger::Price::cost) separates them by
/// subtraction. A name that meant a *separate total* would be billed at the
/// cached rate and then not billed at all.
///
/// A miss count is deliberately absent even where an endpoint sends one: it
/// is `prompt_tokens` minus the hit, and deriving one number two ways is how
/// the two drift.
///
/// **Short on purpose.** A spelling is added here once it has been seen in a
/// captured response, not in anticipation — an unknown one is already safe,
/// because [`Usage::from_json`] reports it as unknown rather than as zero.
const CACHED_KEYS: [&str; 1] = ["cached_tokens"];

/// The spellings that mean **input tokens written into a cache**.
///
/// Kept apart from [`CACHED_KEYS`] because the two are priced in opposite
/// directions, and because a wrong entry here is cheap in a way a wrong
/// entry there is not: [`Price::cost`](crate::agent::ledger::Price::cost)
/// separates reads from the rest *by subtraction*, so a name that meant
/// something else would corrupt the arithmetic. A write count is read, and
/// charged at its own rate, and nothing is derived from it.
///
/// `cache_creation_input_tokens` is the only spelling in use, and it is
/// read here on the same terms as every other key: where it is absent the
/// answer is `None`. Until this harness sends a breakpoint, no endpoint
/// has a reason to send it — which is why nothing above treats its absence
/// as a cache that wrote nothing.
const WRITE_KEYS: [&str; 1] = ["cache_creation_input_tokens"];

/// Whether this block says anything about a cache at all.
///
/// The difference between *it did not cache* and *we cannot read what it
/// said*, which is the whole reason [`CACHED_KEYS`] is allowed to be
/// incomplete.
fn mentions_a_cache(usage: &Value) -> bool {
    let cacheish = |value: &Value| {
        value
            .as_object()
            .is_some_and(|map| map.keys().any(|key| key.to_ascii_lowercase().contains("cache")))
    };
    cacheish(usage) || usage.get("prompt_tokens_details").is_some_and(cacheish)
}

/// What a turn cost, as the endpoint reports it.
///
/// `cached` is the number worth watching: a healthy long session reads
/// 70–95% of its input from cache, and zero across turns with an identical
/// prefix means something is invalidating it. That is a bug, not a tuning
/// opportunity, and it is invisible without this field.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Every token of the request, **including** any served from cache.
    pub input: u32,
    pub output: u32,
    /// Input tokens served from the endpoint's cache.
    ///
    /// `None` is not zero. See [`Usage::from_json`].
    pub cached: Option<u32>,
    /// Input tokens the endpoint **wrote into** its cache, where it says.
    ///
    /// A write is a read's opposite number and costs the opposite way: a
    /// premium now against a discount later. Summed into `cached` it would
    /// make a cache that writes every turn and reads nothing look like a
    /// cache that is working — which is the one failure explicit
    /// breakpoints can introduce, so it has to be countable apart from the
    /// reads before any are added.
    ///
    /// `None` on every endpoint that says nothing, which today is all of
    /// them: nothing here asks for a cache to be written yet.
    pub write: Option<u32>,
}

impl Usage {
    /// Reads one convention: this format's own `usage` block.
    ///
    /// `prompt_tokens` and `completion_tokens` are the format and are taken
    /// as they come. **`prompt_tokens` is inclusive** — the cached count is
    /// a subset of it, never a second total to add — and every caller
    /// downstream depends on that.
    ///
    /// Other formats spell these `input_tokens` and `cache_read_input_tokens`
    /// and mean something different by them: there the counts are *disjoint*,
    /// so reading them into this struct produces a number that is wrong by
    /// however well the session cached. Those names are deliberately not
    /// read. Accepting a key from a format we do not support is strictly
    /// worse than not understanding it, because only the second can be
    /// reported.
    ///
    /// Three answers, and the distinction between the last two is the point:
    ///
    /// - `None` — no usage worth the name. The turn was **not measured**,
    ///   which is not the same as a turn that cost nothing, and the caller
    ///   has to say so rather than record a free turn.
    /// - `cached: Some(0)` — measured, and it did not cache.
    /// - `cached: None` — it said something about a cache in words this does
    ///   not know. **Not zero**, because zero is believed: `cache 0%` is the
    ///   signature of caching being broken, and sending somebody to look for
    ///   a fault that is really a missing line in [`CACHED_KEYS`] is the
    ///   expensive kind of wrong.
    pub fn from_json(usage: &Value) -> Option<Self> {
        let number = |value: Option<&Value>| value.and_then(Value::as_u64).map(|n| n as u32);

        let input = number(usage.get("prompt_tokens"));
        let output = number(usage.get("completion_tokens"));
        // Neither total: whatever this is, it is not this format's usage.
        input.or(output)?;

        let details = usage.get("prompt_tokens_details");
        let cached = CACHED_KEYS
            .iter()
            .find_map(|key| number(usage.get(*key)).or_else(|| number(details?.get(*key))));
        let write = WRITE_KEYS
            .iter()
            .find_map(|key| number(usage.get(*key)).or_else(|| number(details?.get(*key))));

        Some(Self {
            input: input.unwrap_or(0),
            output: output.unwrap_or(0),
            cached: match cached {
                found @ Some(_) => found,
                None if mentions_a_cache(usage) => None,
                None => Some(0),
            },
            /*
              Absent means absent, and there is no `Some(0)` branch here.

              The reasoning that gives `cached` one does not transfer: a
              block that mentions a cache at all has said something about
              reads, so silence about them is a gap worth marking. Nothing
              has yet asked this endpoint to *write* one, so silence about
              writes is the ordinary case rather than a gap, and `Some(0)`
              would be a measurement nobody took.
            */
            write,
        })
    }

    /// What share of the input came from cache, 0–100, or `None` where the
    /// endpoint did not say in words this understands.
    pub fn hit_rate(&self) -> Option<u8> {
        let cached = self.cached?;
        if self.input == 0 {
            return Some(0);
        }
        /*
          A tripwire, not a guard.

          `cached` is a subset of `input` under this format, so a ratio
          over 1 means a key reached `CACHED_KEYS` that means a separate
          total — the one mistake that list must never make. It used to
          be reachable, and `as u8` saturates, so the status bar read
          `cache 255%` and looked like a rendering fault.
        */
        debug_assert!(
            cached <= self.input,
            "cached ({cached}) must be a subset of input ({}): see CACHED_KEYS",
            self.input
        );
        Some((((cached as f64 / self.input as f64) * 100.0).round() as u32).min(100) as u8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /*
      The compatibility story, as an assertion.

      Images arrived as a field on every message. If a message
      without any serialised differently afterwards, every cached
      prefix in every open session would have been invalidated by a
      feature nobody had used yet — and nothing would have said so.
    */
    #[test]
    fn a_message_with_no_pictures_is_the_bytes_it_always_was() {
        let plain = Message::user("fix the test");
        assert_eq!(
            plain.as_openai(),
            json!({ "role": "user", "content": "fix the test" })
        );

        // And in the stored shape too, which the snapshots hold.
        assert_eq!(
            serde_json::to_string(&plain).unwrap(),
            r#"{"role":"user","content":"fix the test"}"#
        );
    }

    #[test]
    fn a_message_with_a_picture_sends_the_parts_the_format_wants() {
        let message = Message::user_seeing(
            "why is this misaligned?",
            vec![Image {
                mime: "image/png".into(),
                data: "iVBORw0KGgo=".into(),
            }],
        );
        let wire = message.as_openai();
        let parts = wire["content"].as_array().expect("an array, not a string");

        assert_eq!(parts[0], json!({ "type": "text", "text": "why is this misaligned?" }));
        assert_eq!(parts[1]["type"], "image_url");
        // The `data:` prefix is built here rather than stored, so the
        // conversation carries the bytes and not the ceremony.
        assert_eq!(
            parts[1]["image_url"]["url"],
            "data:image/png;base64,iVBORw0KGgo="
        );
    }

    #[test]
    fn a_picture_with_no_words_sends_the_picture_alone() {
        let message = Message::user_seeing(
            "",
            vec![Image { mime: "image/jpeg".into(), data: "/9j/".into() }],
        );
        let parts = message.as_openai()["content"].as_array().unwrap().clone();
        assert_eq!(parts.len(), 1, "no empty text part");
        assert_eq!(parts[0]["type"], "image_url");
    }

    #[test]
    fn an_assistant_turn_that_only_calls_tools_sends_a_null_content() {
        let message = Message::assistant_calling(
            "",
            vec![ToolCall {
                id: "call_1".into(),
                name: "read".into(),
                arguments: r#"{"path":"src/main.rs"}"#.into(),
            }],
        );
        let json = message.as_openai();
        assert!(json["content"].is_null());
        assert_eq!(json["tool_calls"][0]["type"], "function");
        assert_eq!(json["tool_calls"][0]["function"]["name"], "read");
    }

    #[test]
    fn a_tool_result_quotes_the_call_it_answers_and_sends_no_tool_calls_key() {
        let json = Message::tool_result("call_1", "src/main.rs (2 lines)").as_openai();
        assert_eq!(json["role"], "tool");
        assert_eq!(json["tool_call_id"], "call_1");
        assert!(json.get("tool_calls").is_none());
    }

    /// The headline is for the window, and it must not cost a token.
    ///
    /// It rides in the stored message so a resumed transcript can draw
    /// its rows properly — but the conversation the model re-reads has
    /// to be the same conversation it was, or every prefix cached
    /// against it is thrown away the day this shipped.
    #[test]
    fn a_stored_headline_never_reaches_the_provider() {
        let plain = Message::tool_result("call_1", "src/main.rs (2 lines)\nfn main() {}");
        let with = plain.clone().with_headline("src/main.rs (2 lines)");

        assert_eq!(with.as_openai(), plain.as_openai());
        assert!(with.as_openai().get("headline").is_none());
        // And the content is untouched: the headline is a marker into
        // the text, not a piece taken out of it.
        assert_eq!(with.as_openai()["content"], plain.content);
    }

    /// A snapshot written before the field existed still loads, and one
    /// without a headline serialises to the bytes it always did.
    #[test]
    fn the_stored_shape_survives_the_field_arriving() {
        let old = r#"{"role":"tool","content":"ok","tool_call_id":"c1"}"#;
        let back: Message = serde_json::from_str(old).expect("an older snapshot still loads");
        assert_eq!(back.headline, None);
        assert_eq!(serde_json::to_string(&back).unwrap(), old);
    }

    #[test]
    fn an_ordinary_turn_sends_a_string_content_even_when_empty() {
        let json = Message::user("").as_openai();
        assert_eq!(json["content"], "");
    }

    #[test]
    fn arguments_are_kept_as_the_model_wrote_them() {
        /*
          The bytes go back out on every later turn, and caching is a prefix
          match over them. Re-serialising `{"b":1,"a":2}` as `{"a":2,"b":1}`
          is a different prefix and a silently rewritten cache.
        */
        let raw = r#"{ "b": 1,  "a": 2 }"#;
        let call = ToolCall {
            id: "c".into(),
            name: "read".into(),
            arguments: raw.into(),
        };
        let json = Message::assistant_calling("", vec![call.clone()]).as_openai();
        assert_eq!(json["tool_calls"][0]["function"]["arguments"], raw);
        // And it still parses for dispatch.
        assert_eq!(call.parsed().unwrap()["a"], 2);
    }

    #[test]
    fn empty_arguments_parse_as_an_empty_object() {
        // A tool with no required parameters is called with `""` by several
        // providers, and refusing that would fail a legal call.
        let call = ToolCall {
            id: "c".into(),
            name: "git_status".into(),
            arguments: String::new(),
        };
        assert_eq!(call.parsed().unwrap(), json!({}));
    }

    #[test]
    fn malformed_arguments_are_an_answerable_error() {
        let call = ToolCall {
            id: "c".into(),
            name: "read".into(),
            arguments: "{not json".into(),
        };
        let err = call.parsed().unwrap_err();
        assert!(err.starts_with("read: the arguments were not valid JSON"));
    }

    /*
      The fixtures, by the shape of the block rather than by who sent it.

      A shape outlives the endpoint it was captured from; a fixture named
      for a company is a list of supported vendors hiding in a test file.
      Each is a real response's `usage`, and the comment says which shape
      it stands for.
    */

    /* ─── Captured, verbatim ──────────────────────────────────────────

       Below are `usage` blocks copied from real streamed responses, by
       the shape they stand for and the date they were taken. The ones
       above are hand-built and prove the parser's rules; these prove
       the rules are about something that happens.

       Every endpoint reached that reported a cache at all spelled it
       `prompt_tokens_details.cached_tokens` — the format's own. That is
       why `CACHED_KEYS` still holds one entry: not an oversight, a
       result.
    */

    /// Cold, cache count nested, reported zero. Captured 2026-12-19.
    ///
    /// The baseline the warm one is read against: the same request had
    /// not been made before, so there was nothing to hit. A parser that
    /// could not tell this from a cache that is broken would make every
    /// first turn look like a fault.
    #[test]
    fn a_captured_cold_turn_reads_as_measured_and_uncached() {
        let usage = json!({
            "prompt_tokens": 3110,
            "completion_tokens": 4,
            "total_tokens": 3114,
            "prompt_tokens_details": { "cached_tokens": 0, "audio_tokens": 0 },
            "completion_tokens_details": {
                "reasoning_tokens": 0,
                "audio_tokens": 0,
                "accepted_prediction_tokens": 0,
                "rejected_prediction_tokens": 0
            }
        });
        let read = Usage::from_json(&usage).unwrap();
        assert_eq!(read, Usage { input: 3110, output: 4, cached: Some(0), write: None });
        assert_eq!(read.hit_rate(), Some(0), "measured, and nothing cached");
    }

    /// Warm, cache count nested. Captured 2026-12-19.
    ///
    /// The second of two identical requests. This is the shape the
    /// whole harness is built around — a long frozen prefix charged at
    /// the cache rate — and until this was captured it was an
    /// assumption.
    #[test]
    fn a_captured_warm_turn_reads_the_nested_cache_count() {
        let usage = json!({
            "prompt_tokens": 3110,
            "completion_tokens": 4,
            "total_tokens": 3114,
            "prompt_tokens_details": { "cached_tokens": 2816, "audio_tokens": 0 },
            "completion_tokens_details": {
                "reasoning_tokens": 0,
                "audio_tokens": 0,
                "accepted_prediction_tokens": 0,
                "rejected_prediction_tokens": 0
            }
        });
        let read = Usage::from_json(&usage).unwrap();
        assert_eq!(read, Usage { input: 3110, output: 4, cached: Some(2816), write: None });
        assert_eq!(read.hit_rate(), Some(91));
    }

    /// Warm, nested, from a block carrying fields we do not know.
    /// Captured 2026-12-19.
    ///
    /// `video_tokens` and `image_tokens` are not in the format this
    /// parser was written against. They are ignored, which is the only
    /// thing that keeps a parser working as endpoints grow fields.
    #[test]
    fn a_captured_block_with_fields_we_do_not_know_is_still_read() {
        let usage = json!({
            "prompt_tokens": 3337,
            "completion_tokens": 322,
            "total_tokens": 3659,
            "prompt_tokens_details": {
                "cached_tokens": 2112,
                "audio_tokens": 0,
                "video_tokens": 0
            },
            "completion_tokens_details": { "reasoning_tokens": 319, "image_tokens": 0 }
        });
        let read = Usage::from_json(&usage).unwrap();
        assert_eq!(read, Usage { input: 3337, output: 322, cached: Some(2112), write: None });
        assert_eq!(read.hit_rate(), Some(63));
    }

    /// Totals only, no cache fields anywhere. Captured 2026-12-19.
    ///
    /// Both requests of the pair came back like this, identical. The
    /// endpoint measured the turn and said nothing about a cache, which
    /// is *measured, did not cache* — not *nobody could tell*. Reading
    /// it as unknown would blank the figure for an endpoint that is
    /// answering the question perfectly well.
    #[test]
    fn a_captured_block_with_no_cache_fields_is_measured_rather_than_unknown() {
        let usage = json!({
            "completion_tokens": 50,
            "prompt_tokens": 3171,
            "total_tokens": 3221
        });
        let read = Usage::from_json(&usage).unwrap();
        assert_eq!(read, Usage { input: 3171, output: 50, cached: Some(0), write: None });
        assert_eq!(
            read.hit_rate(),
            Some(0),
            "a real zero, which is what sends somebody to look at the prefix"
        );
    }

    /*
      A write count is read where one is sent, and is not a read.

      The two are priced in opposite directions, so a block carrying both
      has to come out of here as two numbers. Folded together, a
      breakpoint that writes every turn and reads once would report a
      healthy hit rate for the session it was making more expensive.
    */
    #[test]
    fn a_block_that_reports_writing_a_cache_is_read_apart_from_one_that_reports_reading_it() {
        let usage = json!({
            "prompt_tokens": 4000,
            "completion_tokens": 50,
            "cached_tokens": 1000,
            "cache_creation_input_tokens": 2800
        });
        let read = Usage::from_json(&usage).unwrap();
        assert_eq!(read.cached, Some(1000));
        assert_eq!(read.write, Some(2800));
        assert_eq!(read.hit_rate(), Some(25), "the write is not a hit");
    }

    /*
      And silence about writes is `None`, not `Some(0)`.

      `cached` earns its zero from `mentions_a_cache`: a block that talks
      about a cache at all has spoken about reads. Nothing has asked any
      of these endpoints to *write* one, so silence there is the ordinary
      case — and `Some(0)` would be a measurement nobody took, which is
      the distinction this file is arranged around.
    */
    #[test]
    fn an_endpoint_that_says_nothing_about_writing_is_unknown_rather_than_zero() {
        let usage = json!({
            "prompt_tokens": 1000,
            "completion_tokens": 50,
            "prompt_tokens_details": { "cached_tokens": 800 }
        });
        assert_eq!(Usage::from_json(&usage).unwrap().write, None);
    }

    #[test]
    fn the_cache_count_nested_under_prompt_tokens_details_is_read() {
        let usage = json!({
            "prompt_tokens": 1000,
            "completion_tokens": 50,
            "prompt_tokens_details": { "cached_tokens": 800 }
        });
        assert_eq!(
            Usage::from_json(&usage),
            Some(Usage { input: 1000, output: 50, cached: Some(800), write: None })
        );
    }

    #[test]
    fn a_block_with_no_cache_fields_measured_that_it_did_not_cache() {
        // Zero here is a *measurement*: it said nothing about a cache
        // because it has none. That is not the same as the case below.
        let usage = json!({ "prompt_tokens": 1000, "completion_tokens": 50 });
        assert_eq!(
            Usage::from_json(&usage),
            Some(Usage { input: 1000, output: 50, cached: Some(0), write: None })
        );
    }

    /*
      The test that makes `CACHED_KEYS` safe to be incomplete — which it
      permanently will be, because the next endpoint spells this for
      itself and nothing tells us when.

      A list that has to be exhaustive to be correct is a list that is
      silently wrong between every release. This one is allowed to miss a
      spelling because missing one reads as *unknown*, not as zero.
    */
    #[test]
    fn a_cache_key_we_do_not_know_reads_as_unknown_and_never_as_zero() {
        let usage = json!({
            "prompt_tokens": 40500,
            "completion_tokens": 50,
            "prompt_cache_warm_tokens": 40000
        });
        let read = Usage::from_json(&usage).expect("the totals are this format's");
        assert_eq!(read.input, 40500);
        assert_eq!(read.cached, None, "an unread cache count is not a cache of zero");
        assert_eq!(read.hit_rate(), None, "and it has no hit rate to show");
    }

    /*
      The keys of a format this harness does not speak.

      There `input_tokens` *excludes* the cache reads — the counts are
      disjoint — so reading them into this struct produced a figure wrong
      by however well the session had cached, and reported it as fact.
      Refusing the block is the point: `None` is a turn somebody can be
      told about, and a plausible wrong number is not.
    */
    #[test]
    fn a_block_from_a_format_we_do_not_speak_is_refused_rather_than_half_read() {
        let foreign = json!({
            "input_tokens": 500,
            "output_tokens": 50,
            "cache_read_input_tokens": 40000
        });
        assert_eq!(Usage::from_json(&foreign), None);
    }

    #[test]
    fn a_missing_usage_block_is_not_a_turn_that_cost_nothing() {
        // The distinction phase 1c of `ACCOUNTING-TASKS.md` exists for: an
        // endpoint that never sent usage, recorded as free, is a session
        // reporting $0.00 and a budget ceiling that cannot be reached.
        assert_eq!(Usage::from_json(&json!({})), None);
        assert_eq!(Usage::from_json(&json!(null)), None);
    }

    #[test]
    fn the_hit_rate_is_the_number_a_broken_cache_shows_as_zero() {
        let usage = Usage { input: 1000, output: 10, cached: Some(850), write: None };
        assert_eq!(usage.hit_rate(), Some(85));

        let cold = Usage { input: 1000, output: 10, cached: Some(0), write: None };
        assert_eq!(cold.hit_rate(), Some(0), "measured, and it did not cache");
    }
}
