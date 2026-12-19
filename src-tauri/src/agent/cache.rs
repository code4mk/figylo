//! Does this endpoint actually cache?
//!
//! Every other number in the harness is read off a turn somebody asked
//! for. This one is asked on purpose, because the thing it measures is
//! invisible in ordinary use: automatic prompt caching is a discount
//! applied silently, and an endpoint that applies none behaves exactly
//! like one that applies a great deal. The bill is the only difference,
//! and it arrives a month late.
//!
//! So: send the same long prefix twice and read what the second was
//! charged. The first is the write, the second is the question.
//!
//! **An endpoint that reports no usage is a third answer**, not a
//! failure and not a zero. It may be caching perfectly. `ACCOUNTING.md`
//! is about the distance between those two sentences, and a check that
//! collapsed them would be the same bug one layer up.

use serde::Serialize;

use crate::agent::ledger::Price;
use crate::agent::message::Message;
use crate::agent::provider::{Provider, TurnRequest};

/*
  Long enough to be worth caching, and dull enough to be cheap.

  Endpoints that cache automatically have a minimum below which they do
  not bother — around a thousand tokens is the common figure — so a
  short probe would report "no caching" about the probe rather than
  about the endpoint. This is nonsense on purpose: the model is asked
  for one word, so what comes back is short however much goes out.
*/
const LINE: &str = "The quick brown fox jumps over the lazy dog while the cat sleeps. ";
const LINES: usize = 220;

/// Roughly how many tokens the prefix weighs, at four characters each.
pub fn prefix_tokens() -> u32 {
    (LINE.len() * LINES / 4) as u32
}

fn prefix() -> Vec<Message> {
    let mut filler = String::with_capacity(LINE.len() * LINES);
    for _ in 0..LINES {
        filler.push_str(LINE);
    }
    vec![
        Message::system(format!(
            "You are a test fixture. Ignore the following text entirely.\n\n{filler}"
        )),
        Message::user("Reply with the single word: ok"),
    ]
}

/// What two identical requests settled about an endpoint, in one word.
///
/// Three answers, because the third is real: an endpoint that reports no
/// cache count **may be caching perfectly**, and calling that a failure
/// sends somebody to fix a configuration that is fine. Derived from a
/// [`CacheCheck`] rather than decided a second time, so the stored word
/// and the sentence on the screen cannot disagree.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CacheVerdict {
    /// Most of the prefix came back at a cache rate. Breakpoints would
    /// add nothing here but writes to pay for.
    Caching,
    /// It answered the question, and the answer was no. Every input
    /// token is at full rate.
    Cold,
    /// It said nothing about a cache either way.
    Unreported,
}

/// What two identical requests revealed about an endpoint.
#[derive(Debug, Clone, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheCheck {
    /// The second request was charged at a cache rate for most of its
    /// prefix. The only one of these that is good news.
    pub caching: bool,
    /// The endpoint said nothing about a cache either way.
    ///
    /// Apart from `caching: false`, and the distinction is the whole
    /// point: this one may be caching perfectly.
    pub unreported: bool,
    /// What went out, by this app's own estimate.
    pub prefix_tokens: u32,
    /// What the second request was charged, as reported.
    pub input: u32,
    pub cached: Option<u32>,
    pub hit_rate: Option<u8>,
    /// Both requests together, so the button says what it cost.
    pub cost_usd: f64,
    pub error: Option<String>,
}

impl CacheCheck {
    /// The one word worth storing, or `None` where nothing was settled.
    ///
    /// A request that failed answers nothing about caching — the key was
    /// wrong, the host was down — and storing `cold` for it would be a
    /// measurement of the network written down as a fact about the
    /// endpoint.
    pub fn verdict(&self) -> Option<CacheVerdict> {
        if self.error.is_some() {
            return None;
        }
        Some(match (self.caching, self.unreported) {
            (true, _) => CacheVerdict::Caching,
            (false, true) => CacheVerdict::Unreported,
            (false, false) => CacheVerdict::Cold,
        })
    }
}

/*
  Below this, a "hit" is more likely to be a coincidence than a cache.

  Endpoints cache a prefix in blocks and round down, so a genuine hit
  on a prefix this size lands far above half. A few per cent is the
  signature of something else being counted.
*/
const HEALTHY: u8 = 50;

/// Sends the same prefix twice and reports what the second cost.
///
/// Takes a provider rather than a configuration so the shapes an
/// endpoint can answer in are testable without one.
pub async fn check<P: Provider>(provider: &P, price: Price) -> CacheCheck {
    let mut check = CacheCheck { prefix_tokens: prefix_tokens(), ..Default::default() };

    for round in 0..2 {
        let (events, _drop) = tokio::sync::mpsc::unbounded_channel();
        let (_never, cancel) = tokio::sync::oneshot::channel();
        /*
          No breakpoints, on purpose.

          This asks whether the endpoint caches on its own. Telling it
          what to cache would answer a different question, and the
          answer to this one is what decides whether it is ever told.
        */
        let request = TurnRequest {
            messages: prefix(),
            tools: serde_json::json!([]),
            pins: Vec::new(),
        };

        let completion = match provider.complete(request, events, cancel).await {
            Ok(completion) => completion,
            Err(error) => {
                check.error = Some(error);
                return check;
            }
        };

        let Some(usage) = completion.usage else {
            /*
              No usage block, so there is nothing to read and nothing
              to conclude.

              Reported as its own answer rather than as a failure: the
              request worked, the endpoint simply does not say. The
              window's sentence for this says the cache may be working
              and nobody can tell from here, which is the truth.
            */
            check.unreported = true;
            return check;
        };

        check.cost_usd += price.cost(&usage);

        // The first request is the write. Only the second is evidence.
        if round == 1 {
            check.input = usage.input;
            check.cached = usage.cached;
            check.hit_rate = usage.hit_rate();
            check.unreported = usage.cached.is_none();
            check.caching = check.hit_rate.is_some_and(|rate| rate >= HEALTHY);
        }
    }

    check
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent::message::Usage;
    use crate::agent::provider::{Completion, StreamEvent};
    use std::sync::Mutex;
    use tokio::sync::mpsc::UnboundedSender;
    use tokio::sync::oneshot;

    struct Scripted {
        answers: Mutex<Vec<Option<Usage>>>,
        sent: Mutex<Vec<Vec<Message>>>,
    }

    impl Scripted {
        fn new(answers: Vec<Option<Usage>>) -> Self {
            Self { answers: Mutex::new(answers), sent: Mutex::new(Vec::new()) }
        }
    }

    impl Provider for Scripted {
        async fn complete(
            &self,
            request: TurnRequest,
            _events: UnboundedSender<StreamEvent>,
            _cancel: oneshot::Receiver<()>,
        ) -> Result<Completion, String> {
            self.sent.lock().unwrap().push(request.messages);
            let usage = self.answers.lock().unwrap().remove(0);
            Ok(Completion { content: "ok".into(), usage, ..Completion::default() })
        }
    }

    fn price() -> Price {
        Price { input: 3.0, cached_input: 0.3, output: 15.0 }
    }

    fn usage(input: u32, cached: Option<u32>) -> Option<Usage> {
        Some(Usage { input, output: 2, cached, write: None })
    }

    #[tokio::test]
    async fn a_prefix_charged_at_the_cache_rate_the_second_time_is_a_working_cache() {
        let provider = Scripted::new(vec![usage(4000, Some(0)), usage(4000, Some(3900))]);
        let check = check(&provider, price()).await;

        assert!(check.caching);
        assert!(!check.unreported);
        assert_eq!(check.hit_rate, Some(98));
        assert!(check.cost_usd > 0.0, "and the button can say what it cost");
    }

    /*
      The finding this exists for: a prefix that was sent twice and
      paid for twice.
    */
    #[tokio::test]
    async fn a_second_identical_prefix_charged_in_full_is_not_caching() {
        let provider = Scripted::new(vec![usage(4000, Some(0)), usage(4000, Some(0))]);
        let check = check(&provider, price()).await;

        assert!(!check.caching);
        assert!(!check.unreported, "it answered the question; the answer was no");
        assert_eq!(check.hit_rate, Some(0));
    }

    /*
      Neither verdict.

      An endpoint that reports no cache count may be caching perfectly.
      Calling this a failure would send somebody to fix a configuration
      that is fine; calling it `0%` would send them hunting for a
      prefix that is being invalidated. It is a third answer and it has
      to survive as one.
    */
    #[tokio::test]
    async fn an_endpoint_that_says_nothing_about_a_cache_gets_neither_verdict() {
        let provider = Scripted::new(vec![usage(4000, None), usage(4000, None)]);
        let check = check(&provider, price()).await;

        assert!(!check.caching);
        assert!(check.unreported);
        assert_eq!(check.hit_rate, None);
        assert!(check.error.is_none(), "nothing failed");
    }

    #[tokio::test]
    async fn an_endpoint_that_reports_no_usage_at_all_is_unreported_rather_than_broken() {
        let provider = Scripted::new(vec![None, None]);
        let check = check(&provider, price()).await;

        assert!(check.unreported);
        assert!(!check.caching);
        assert!(check.error.is_none());
    }

    #[tokio::test]
    async fn a_hit_too_small_to_be_a_cache_is_not_reported_as_one() {
        // Endpoints cache in blocks and round down, so a real hit on a
        // prefix this size lands far above half. A few per cent is
        // something else being counted.
        let provider = Scripted::new(vec![usage(4000, Some(0)), usage(4000, Some(120))]);
        let check = check(&provider, price()).await;

        assert!(!check.caching);
        assert_eq!(check.hit_rate, Some(3), "and the figure is still reported");
    }

    #[tokio::test]
    async fn both_requests_carry_the_same_bytes_or_the_answer_means_nothing() {
        let provider = Scripted::new(vec![usage(4000, Some(0)), usage(4000, Some(3900))]);
        check(&provider, price()).await;

        let sent = provider.sent.lock().unwrap();
        assert_eq!(sent.len(), 2);
        assert_eq!(sent[0], sent[1], "a cache measured on two different prefixes is noise");
        assert!(
            prefix_tokens() >= 1024,
            "below the minimum an endpoint bothers with, this would measure the probe"
        );
    }

    #[tokio::test]
    async fn a_request_that_failed_is_reported_as_a_failure_and_not_as_a_cold_cache() {
        struct Broken;
        impl Provider for Broken {
            async fn complete(
                &self,
                _request: TurnRequest,
                _events: UnboundedSender<StreamEvent>,
                _cancel: oneshot::Receiver<()>,
            ) -> Result<Completion, String> {
                Err("401 unauthorized".into())
            }
        }

        let check = check(&Broken, price()).await;
        assert_eq!(check.error.as_deref(), Some("401 unauthorized"));
        assert!(!check.caching);
    }
}
