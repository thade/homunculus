//! Talking to a model. One trait, two wire formats. See docs/design.md § Providers.
//!
//! The provider owns the tool loop: send the request, run any `lookup` calls the
//! model makes through the [`Host`] the binary supplies, retry transient HTTP
//! failures, and return the final `Proposal`. The binary owns everything the
//! loop must not: the lookup allowlist, time limits, redaction of what goes out,
//! and parsing of what comes back. Anything the user should see while the loop
//! runs (a retry, a lookup) goes through [`Host::notify`].

mod anthropic;
mod openai;
mod prompt;
mod session;

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::model::{Context, Proposal, Request};

pub use anthropic::Anthropic;
pub use openai::OpenAi;
pub use prompt::refine;

// ---------------------------------------------------------------------------
// Wire: what differs between formats. The loop (to come) owns the policy —
// lookups, strikes, nudges — and treats everything below as opaque.

/// One message of the conversation, in the wire's own JSON shape. The loop
/// stores these and hands them back unchanged; only the wire that made a
/// message ever reads it.
pub type Message = Value;

/// One tool call the model made in its turn.
pub struct Call {
    /// The server's id for this call, echoed back verbatim with its result.
    pub id: String,
    /// `lookup` or `propose`, or something the model made up.
    pub name: String,
    /// The tool's input object (`{"command": …}` for lookup, the whole
    /// proposal for propose), or why it could not be parsed. A parse failure
    /// stays attached to its call so the loop can report it back by id.
    pub input: Result<Value, String>,
}

/// What the model did with its turn. Refusal and truncation are not turns;
/// `Wire::decode` returns them as `Error`.
pub enum Turn {
    /// It called tools. `assistant` is its whole message, to be appended to
    /// the history as-is (thinking blocks included) before any results.
    Calls {
        assistant: Message,
        calls: Vec<Call>,
    },
    /// It answered in text without calling a tool.
    Text { assistant: Message },
}

/// The outcome of running one call, to send back.
pub struct ToolResult {
    pub id: String,
    pub content: String,
    pub is_error: bool,
}

/// One outgoing HTTP request, ready for `Transport::post`.
pub struct HttpRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

/// A wire format: Anthropic Messages, OpenAI chat completions, or the plain
/// JSON reply protocol. Stateless; everything it needs is set at construction.
pub trait Wire {
    /// The request for the next turn, `extra` already merged into the body.
    fn request(&self, system: &str, history: &[Message]) -> HttpRequest;

    /// Read the model's turn out of a reply body.
    fn decode(&self, reply: &Value) -> Result<Turn, Error>;

    /// Messages to append after the turn's calls have run, in order. One
    /// result per call; the wire chooses the grouping (Anthropic puts them
    /// all in one user message, OpenAI sends one `tool` message each).
    fn results(&self, results: Vec<ToolResult>) -> Vec<Message>;

    /// A plain user message, for the nudge.
    fn user(&self, text: &str) -> Message;
}

/// What the binary gives the provider for the duration of one request.
pub trait Host {
    /// Run one safe lookup on behalf of the model. The binary checks the
    /// allowlist and tier; an `Err` is fed back to the model as a failed tool
    /// result rather than aborting the request.
    fn lookup(&mut self, command: &str) -> Result<String, String>;

    /// Something happened the user may want to see. Default: ignore.
    fn notify(&mut self, _event: Event) {}
}

/// Progress the provider reports while a request is in flight.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A transient failure; the provider will try again after `delay`.
    Retrying {
        cause: Cause,
        attempt: u32,
        delay: Duration,
    },
}

/// Why a request is being retried.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cause {
    /// 429 or 5xx.
    Status(u16),
    /// Timeout, dropped connection, DNS failure.
    Network(String),
}

impl std::fmt::Display for Cause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Cause::Status(s) => write!(f, "API returned {s}"),
            Cause::Network(e) => write!(f, "network error: {e}"),
        }
    }
}

pub trait Provider {
    /// Ask the model for a command. May call `host.lookup` up to `max_lookups` times.
    fn propose(&self, req: &Request, ctx: &Context, host: &mut dyn Host)
    -> Result<Proposal, Error>;
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{0}")]
    Http(#[from] reqwest::Error),
    #[error("API returned {status}: {body}")]
    Api { status: u16, body: String },
    #[error("model declined the request{}", .0.as_deref().map(|c| format!(" ({c})")).unwrap_or_default())]
    Refusal(Option<String>),
    #[error("model hit the output token limit before proposing")]
    Truncated,
    #[error("model finished without proposing a command")]
    NoProposal,
    #[error("model exceeded {0} lookups")]
    TooManyLookups(usize),
    #[error("could not parse model reply: {0}")]
    Parse(String),
    #[error("{0} is not set")]
    MissingKey(String),
}

/// The `[provider]` table of config.toml.
#[derive(Debug, Clone, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Config {
    pub kind: Kind,
    pub model: String,
    /// OpenAI-compatible only. Ollama: `http://localhost:11434/v1`.
    pub base_url: String,
    /// Environment variable holding the API key. Anthropic default
    /// `ANTHROPIC_API_KEY`, OpenAI-compatible default `OPENAI_API_KEY`.
    /// Optional for the OpenAI-compatible provider: local servers need none.
    pub api_key_env: Option<String>,
    /// Anthropic: `output_config.effort`, default `low`. OpenAI-compatible:
    /// sent as `reasoning_effort` only when set, since not every server
    /// accepts it. A shell command does not need deep thought.
    pub effort: Option<Effort>,
    /// OpenAI-compatible only: use the plain JSON reply protocol instead of
    /// native tool calling, for models that do it badly.
    pub json_fallback: bool,
    pub max_lookups: usize,
    /// Per-request HTTP timeout.
    pub timeout_s: u64,
    /// Retries on 429 / 5xx before giving up.
    pub max_retries: u32,
    /// Merged into every request body as-is, for fields one server wants
    /// and others reject: Z.ai `thinking = { type = "disabled" }`, Ollama
    /// `think = false`. Overrides anything the provider set.
    pub extra: serde_json::Map<String, Value>,
}

/// Apply `extra` on top of a request body.
pub(crate) fn merge_extra(body: &mut Value, extra: &serde_json::Map<String, Value>) {
    if let Some(obj) = body.as_object_mut() {
        for (k, v) in extra {
            obj.insert(k.clone(), v.clone());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Anthropic,
    OpenAi,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Effort {
    Low,
    Medium,
    High,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            kind: Kind::Anthropic,
            model: "claude-haiku-5-5".into(),
            base_url: "https://api.openai.com/v1".into(),
            api_key_env: None,
            effort: None,
            json_fallback: false,
            max_lookups: 5,
            timeout_s: 60,
            max_retries: 2,
            extra: serde_json::Map::new(),
        }
    }
}

pub fn from_config(cfg: &Config) -> Result<Box<dyn Provider>, Error> {
    Ok(match cfg.kind {
        Kind::Anthropic => Box::new(Anthropic::new(cfg)?),
        Kind::OpenAi => Box::new(OpenAi::new(cfg)?),
    })
}

fn key_from_env(var: &str) -> Result<String, Error> {
    std::env::var(var).map_err(|_| Error::MissingKey(var.to_owned()))
}

// ---------------------------------------------------------------------------
// Transport: the one place HTTP happens, so the loops can be tested without it.

pub(crate) struct Response {
    pub status: u16,
    pub body: String,
    /// `Retry-After` in seconds, if the server sent one.
    pub retry_after: Option<u64>,
}

pub(crate) trait Transport {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &Value) -> Result<Response, Error>;
}

pub(crate) struct Http {
    client: reqwest::blocking::Client,
}

impl Http {
    pub fn new(timeout: Duration) -> Result<Self, Error> {
        let client = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .build()?;
        Ok(Self { client })
    }
}

impl Transport for Http {
    fn post(&self, url: &str, headers: &[(&str, &str)], body: &Value) -> Result<Response, Error> {
        let mut req = self.client.post(url).json(body);
        for (k, v) in headers {
            req = req.header(*k, *v);
        }
        let resp = req.send()?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse().ok());
        let body = resp.text()?;
        Ok(Response {
            status,
            body,
            retry_after,
        })
    }
}

/// Shared by both providers: post, retry on transient failures (telling the
/// host each time), reject non-2xx, parse JSON.
pub(crate) struct Caller {
    pub transport: Box<dyn Transport>,
    pub max_retries: u32,
}

impl Caller {
    pub fn call(
        &self,
        host: &mut dyn Host,
        url: &str,
        headers: &[(&str, &str)],
        body: &Value,
    ) -> Result<Value, Error> {
        let mut attempt = 0;
        loop {
            let resp = match self.transport.post(url, headers, body) {
                Ok(r) => r,
                Err(Error::Http(e)) if is_transient_network(&e) && attempt < self.max_retries => {
                    attempt += 1;
                    let delay = backoff(attempt, None);
                    host.notify(Event::Retrying {
                        cause: Cause::Network(e.to_string()),
                        attempt,
                        delay,
                    });
                    std::thread::sleep(delay);
                    continue;
                }
                Err(e) => return Err(e),
            };
            if is_transient(resp.status) && attempt < self.max_retries {
                attempt += 1;
                let delay = backoff(attempt, resp.retry_after);
                host.notify(Event::Retrying {
                    cause: Cause::Status(resp.status),
                    attempt,
                    delay,
                });
                std::thread::sleep(delay);
                continue;
            }
            if !(200..300).contains(&resp.status) {
                return Err(Error::Api {
                    status: resp.status,
                    body: truncate(resp.body, 500),
                });
            }
            return serde_json::from_str(&resp.body).map_err(|e| Error::Parse(e.to_string()));
        }
    }
}

fn is_transient(status: u16) -> bool {
    matches!(status, 429 | 500 | 502 | 503 | 529)
}

/// Anything that might succeed on a second try. Builder errors never will.
fn is_transient_network(e: &reqwest::Error) -> bool {
    !e.is_builder() && !e.is_redirect()
}

/// `Retry-After` if given, else 2, 4, 8… seconds, capped at 30.
fn backoff(attempt: u32, retry_after: Option<u64>) -> Duration {
    Duration::from_secs(retry_after.unwrap_or(1u64 << attempt.min(5)).min(30))
}

fn truncate(mut s: String, max: usize) -> String {
    if s.len() > max {
        let cut = (0..=max)
            .rev()
            .find(|&i| s.is_char_boundary(i))
            .unwrap_or(0);
        s.truncate(cut);
        s.push('…');
    }
    s
}

#[cfg(test)]
pub(crate) mod testing {
    //! A transport that replays canned responses, and a host that records.

    use std::cell::RefCell;
    use std::rc::Rc;

    use super::*;

    /// Every request body the provider sent, shared with the test.
    pub type Sent = Rc<RefCell<Vec<Value>>>;

    pub struct Fake {
        responses: RefCell<Vec<Response>>,
        sent: Sent,
    }

    impl Fake {
        pub fn ok(bodies: &[Value]) -> Box<dyn Transport> {
            Self::ok_recording(bodies).0
        }

        pub fn ok_recording(bodies: &[Value]) -> (Box<dyn Transport>, Sent) {
            let responses = bodies
                .iter()
                .map(|b| Response {
                    status: 200,
                    body: b.to_string(),
                    retry_after: None,
                })
                .collect();
            Self::with_recording(responses)
        }

        pub fn with(responses: Vec<Response>) -> Box<dyn Transport> {
            Self::with_recording(responses).0
        }

        fn with_recording(responses: Vec<Response>) -> (Box<dyn Transport>, Sent) {
            let sent: Sent = Rc::default();
            let fake = Self {
                responses: RefCell::new(responses),
                sent: Rc::clone(&sent),
            };
            (Box::new(fake), sent)
        }
    }

    impl Transport for Fake {
        fn post(
            &self,
            _url: &str,
            _headers: &[(&str, &str)],
            body: &Value,
        ) -> Result<Response, Error> {
            self.sent.borrow_mut().push(body.clone());
            let mut r = self.responses.borrow_mut();
            assert!(
                !r.is_empty(),
                "provider made more requests than the test scripted"
            );
            Ok(r.remove(0))
        }
    }

    pub struct RecordingHost {
        pub lookups: Vec<String>,
        pub events: Vec<Event>,
        pub lookup_result: Result<String, String>,
    }

    impl Default for RecordingHost {
        fn default() -> Self {
            Self {
                lookups: vec![],
                events: vec![],
                lookup_result: Ok(String::new()),
            }
        }
    }

    impl Host for RecordingHost {
        fn lookup(&mut self, command: &str) -> Result<String, String> {
            self.lookups.push(command.to_owned());
            self.lookup_result.clone()
        }
        fn notify(&mut self, event: Event) {
            self.events.push(event);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use testing::{Fake, RecordingHost};

    #[test]
    fn retries_transient_then_succeeds_and_reports() {
        let caller = Caller {
            transport: Fake::with(vec![
                Response {
                    status: 529,
                    body: "overloaded".into(),
                    retry_after: Some(0),
                },
                Response {
                    status: 200,
                    body: r#"{"ok":true}"#.into(),
                    retry_after: None,
                },
            ]),
            max_retries: 2,
        };
        let mut host = RecordingHost::default();
        let v = caller.call(&mut host, "u", &[], &Value::Null).unwrap();
        assert_eq!(v["ok"], true);
        assert_eq!(
            host.events,
            vec![Event::Retrying {
                cause: Cause::Status(529),
                attempt: 1,
                delay: Duration::from_secs(0)
            }]
        );
    }

    #[test]
    fn gives_up_after_max_retries() {
        let overloaded = || Response {
            status: 429,
            body: "slow down".into(),
            retry_after: Some(0),
        };
        let caller = Caller {
            transport: Fake::with(vec![overloaded(), overloaded()]),
            max_retries: 1,
        };
        let mut host = RecordingHost::default();
        let err = caller.call(&mut host, "u", &[], &Value::Null).unwrap_err();
        assert!(matches!(err, Error::Api { status: 429, .. }));
        assert_eq!(host.events.len(), 1);
    }

    #[test]
    fn non_transient_errors_do_not_retry() {
        let caller = Caller {
            transport: Fake::with(vec![Response {
                status: 400,
                body: "bad".into(),
                retry_after: None,
            }]),
            max_retries: 2,
        };
        let mut host = RecordingHost::default();
        assert!(matches!(
            caller.call(&mut host, "u", &[], &Value::Null),
            Err(Error::Api { status: 400, .. })
        ));
        assert!(host.events.is_empty());
    }

    #[test]
    fn backoff_never_overflows_and_caps() {
        assert_eq!(backoff(1, None), Duration::from_secs(2));
        assert_eq!(backoff(4, None), Duration::from_secs(16));
        assert_eq!(backoff(64, None), Duration::from_secs(30));
        assert_eq!(backoff(1, Some(90)), Duration::from_secs(30));
        assert_eq!(backoff(1, Some(3)), Duration::from_secs(3));
    }

    #[test]
    fn network_errors_are_retried_and_reported() {
        struct Flaky(std::cell::Cell<u32>);
        impl Transport for Flaky {
            fn post(&self, _: &str, _: &[(&str, &str)], _: &Value) -> Result<Response, Error> {
                self.0.set(self.0.get() + 1);
                if self.0.get() == 1 {
                    // A real reqwest error: an unreachable loopback port.
                    let e = reqwest::blocking::Client::new()
                        .get("http://127.0.0.1:9")
                        .timeout(Duration::from_millis(200))
                        .send()
                        .unwrap_err();
                    return Err(Error::Http(e));
                }
                Ok(Response {
                    status: 200,
                    body: "{}".into(),
                    retry_after: Some(0),
                })
            }
        }
        let caller = Caller {
            transport: Box::new(Flaky(std::cell::Cell::new(0))),
            max_retries: 1,
        };
        let mut host = RecordingHost::default();
        // The retry sleeps backoff(1) = 2s; acceptable for one test.
        caller.call(&mut host, "u", &[], &Value::Null).unwrap();
        assert!(matches!(
            host.events[0],
            Event::Retrying {
                cause: Cause::Network(_),
                attempt: 1,
                ..
            }
        ));
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        assert_eq!(truncate("héllo".into(), 2), "h…");
        assert_eq!(truncate("hi".into(), 5), "hi");
    }
}
