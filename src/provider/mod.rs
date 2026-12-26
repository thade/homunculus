//! Talking to a model. One tool loop, three wire formats. See docs/design.md
//! § Providers.
//!
//! [`conversation`] is the loop: send the request, run any `lookup` calls the
//! model makes through the [`Host`] the binary supplies, and return the final
//! `Proposal`. A [`Wire`] is what differs between APIs, and [`http`] sends and
//! retries. The loop takes secrets out of what goes out. The binary owns what
//! the loop must not: the lookup allowlist, time limits, and rating the command
//! that comes back. Anything the user should see while the loop runs (a retry, a
//! lookup) goes through [`Host::notify`].

mod anthropic;
mod conversation;
mod http;
mod json_reply;
mod openai;
mod prompt;

use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::model::{Context, Proposal, Request};

use anthropic::Anthropic;
use conversation::Conversation;
use http::{Http, HttpRequest};
use json_reply::JsonReply;
use openai::OpenAi;
pub use prompt::{fix, refine};

// ---------------------------------------------------------------------------
// Wire: what differs between formats. The loop owns the policy (lookups,
// strikes, nudges) and treats messages and ids as opaque.

/// One message of the conversation, in the wire's own JSON shape. The loop
/// stores these and hands them back unchanged; only the wire that made a
/// message ever reads it.
pub(crate) type Message = Value;

/// One tool call the model made in its turn.
pub(crate) struct Call {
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
pub(crate) enum Turn {
    /// It called tools. `assistant` is its whole message, to be appended to
    /// the history as-is (thinking blocks included) before any results.
    Calls {
        assistant: Message,
        calls: Vec<Call>,
    },
    /// It called nothing. `assistant` is `None` when there is no message
    /// worth keeping: APIs reject an empty one, or one cut off mid-schema.
    Text { assistant: Option<Message> },
}

/// The outcome of running one call, to send back.
pub(crate) struct ToolResult {
    pub id: String,
    pub content: String,
    pub is_error: bool,
}

/// A wire format: Anthropic Messages, OpenAI chat completions, or the plain
/// JSON reply protocol. Stateless; everything it needs is set at construction.
pub(crate) trait Wire {
    /// How the model is to answer, and to look things up first if `lookups`
    /// are on offer, for the system prompt.
    fn protocol(&self, lookups: bool) -> &'static str;

    /// Sent once when the model ends a turn without looking up or answering.
    fn nudge(&self) -> &'static str;

    /// The request for the next turn, `extra` already merged into the body.
    fn request(&self, system: &str, history: &[Message], lookups: bool) -> HttpRequest;

    /// Read the model's turn out of a reply body.
    fn decode(&self, reply: &Value) -> Result<Turn, Error>;

    /// Messages to append after the turn's calls have run, in order. One
    /// result per call; the wire chooses the grouping (Anthropic puts them
    /// all in one user message, OpenAI sends one `tool` message each).
    fn results(&self, results: Vec<ToolResult>) -> Vec<Message>;

    /// A plain user message: the request, or the nudge.
    fn user(&self, text: &str) -> Message;
}

/// What the binary gives the provider for the duration of one request.
pub trait Host {
    /// Whether lookups can be run at all. If not, the model never hears of
    /// them: offered and then refused, they cost a round trip and leave it
    /// doubting what is installed.
    fn can_lookup(&self) -> bool;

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
    /// 429 or 5xx, but for 501.
    Status(u16),
    /// Dropped connection, DNS failure.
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
    #[error(transparent)]
    Http(#[from] reqwest::Error),
    #[error("no answer from {host} in {secs}s; timeout_s in the config sets how long hm waits")]
    Timeout { host: String, secs: u64 },
    #[error("API returned {status}: {body}")]
    Api { status: u16, body: String },
    #[error("model declined the request{}", .0.as_deref().map(|c| format!(" ({c})")).unwrap_or_default())]
    Refusal(Option<String>),
    #[error("model hit the output token limit before proposing")]
    Truncated,
    #[error("model finished without proposing a command")]
    NoProposal,
    /// With what the model said instead.
    #[error("model gave no command{}", said(.0))]
    NoCommand(String),
    #[error("the command has a NUL character in it, which no shell can run")]
    Nul,
    #[error("model exceeded {0} lookups")]
    TooManyLookups(usize),
    #[error("model called an unknown tool: {0}")]
    UnknownTool(String),
    #[error("could not parse model reply: {0}")]
    Parse(String),
    #[error("{0} is not set")]
    MissingKey(String),
}

fn said(why: &str) -> String {
    let why = why.split_whitespace().collect::<Vec<_>>().join(" ");
    if why.is_empty() {
        why
    } else {
        format!(": {why}")
    }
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
    /// `ANTHROPIC_API_KEY`. The OpenAI-compatible default is
    /// `OPENAI_API_KEY` for OpenAI itself, and none for any other server:
    /// that key is not for them, and local ones need none.
    pub api_key_env: Option<String>,
    /// Anthropic: `output_config.effort`, default `low`. OpenAI-compatible:
    /// sent as `reasoning_effort` only when set, since not every server
    /// accepts it. A shell command does not need deep thought.
    pub effort: Option<Effort>,
    /// OpenAI-compatible only: use the plain JSON reply protocol instead of
    /// native tool calling, for models that do it badly.
    pub json_fallback: bool,
    /// 0 turns lookups off: the model is not told of them.
    pub max_lookups: usize,
    /// Per-request HTTP timeout.
    pub timeout_s: u64,
    /// Retries on 429, 5xx and network errors before giving up. Not after
    /// `timeout_s`: the server may still be at work on the first one.
    pub max_retries: u32,
    /// Merged into every request body as-is, for fields one server wants
    /// and others reject: Z.ai `thinking = { type = "disabled" }`, Ollama
    /// `think = false`. Overrides anything the provider set.
    pub extra: serde_json::Map<String, Value>,
}

impl Config {
    /// The environment variable the API key is read from. `None` if no key is
    /// to be sent.
    pub fn key_var(&self) -> Option<&str> {
        let default = match self.kind {
            Kind::Anthropic => Some("ANTHROPIC_API_KEY"),
            Kind::OpenAi => is_openai(&self.base_url).then_some("OPENAI_API_KEY"),
        };
        self.api_key_env.as_deref().or(default)
    }

    /// `key_var` for the screen. `None` if it does not look like the name of
    /// a variable: it may be the key itself, put there by mistake.
    pub fn key_var_shown(&self) -> Option<&str> {
        let var = self.key_var()?;
        let plain = |c: char| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_';
        (var.chars().all(plain) || std::env::var_os(var).is_some()).then_some(var)
    }
}

/// Whether requests go to OpenAI, and encrypted. It has a host for each
/// region too, such as `eu.api.openai.com`.
fn is_openai(base_url: &str) -> bool {
    reqwest::Url::parse(base_url).is_ok_and(|url| {
        let host = url.host_str().unwrap_or_default();
        url.scheme() == "https" && (host == "api.openai.com" || host.ends_with(".api.openai.com"))
    })
}

/// Apply `extra` on top of a request body.
pub(crate) fn merge_extra(body: &mut Value, extra: &serde_json::Map<String, Value>) {
    if let Some(obj) = body.as_object_mut() {
        for (k, v) in extra {
            obj.insert(k.clone(), v.clone());
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, serde::Serialize)]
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
    let wire: Box<dyn Wire> = match cfg.kind {
        Kind::Anthropic => Box::new(Anthropic::from_env(cfg)?),
        Kind::OpenAi if cfg.json_fallback => Box::new(JsonReply::from_env(cfg)),
        Kind::OpenAi => Box::new(OpenAi::from_env(cfg)),
    };
    let http = Http::new(Duration::from_secs(cfg.timeout_s))?;
    Ok(Box::new(Conversation::new(cfg, wire, Box::new(http))))
}

fn key_from_env(cfg: &Config) -> Result<String, Error> {
    let key = cfg.key_var().and_then(|var| std::env::var(var).ok());
    key.ok_or_else(|| {
        let shown = cfg.key_var_shown();
        Error::MissingKey(
            shown
                .unwrap_or("the variable that api_key_env names")
                .into(),
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn openais_key_is_for_openai() {
        let cfg = |base_url: &str, api_key_env: Option<&str>| Config {
            kind: Kind::OpenAi,
            base_url: base_url.into(),
            api_key_env: api_key_env.map(str::to_owned),
            ..Config::default()
        };
        for url in [
            "https://api.openai.com/v1",
            "https://api.openai.com:443/v1/",
            "https://API.OpenAI.com/v1",
            "https://eu.api.openai.com/v1",
        ] {
            assert_eq!(cfg(url, None).key_var(), Some("OPENAI_API_KEY"), "{url}");
        }
        for url in [
            "https://openrouter.ai/api/v1",
            "http://localhost:11434/v1",
            "http://api.openai.com/v1",
            "https://api.openai.com.example.com/v1",
            "https://api.openai.com@example.com/v1",
            "https://example.com/api.openai.com/v1",
            "https://example.com?https://api.openai.com",
            "https://notapi.openai.com.evil/v1",
            "https://myapi.openai.com/v1",
            "api.openai.com/v1",
            "",
        ] {
            assert_eq!(cfg(url, None).key_var(), None, "{url}");
            // Unless the config says so.
            for var in ["OPENAI_API_KEY", "OTHER_KEY"] {
                assert_eq!(cfg(url, Some(var)).key_var(), Some(var), "{url}");
            }
        }
        // `base_url` means nothing to Anthropic.
        let cfg = Config {
            base_url: "https://example.com".into(),
            ..Config::default()
        };
        assert_eq!(cfg.key_var(), Some("ANTHROPIC_API_KEY"));
    }
}

#[cfg(test)]
pub(crate) mod testing {
    //! A transport that replays canned responses, and a host that records.

    use std::cell::RefCell;
    use std::rc::Rc;

    use super::http::{Response, Transport};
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
        fn post(&self, req: &HttpRequest) -> Result<Response, Error> {
            self.sent.borrow_mut().push(req.body.clone());
            let mut r = self.responses.borrow_mut();
            assert!(
                !r.is_empty(),
                "provider made more requests than the test scripted"
            );
            Ok(r.remove(0))
        }
    }

    pub fn req() -> (Request, Context) {
        (
            Request {
                text: "list mp3s".into(),
                follow_up: false,
                read_only: false,
            },
            Context::default(),
        )
    }

    pub struct RecordingHost {
        pub lookups: Vec<String>,
        pub events: Vec<Event>,
        pub lookup_result: Result<String, String>,
        pub no_lookups: bool,
    }

    impl Default for RecordingHost {
        fn default() -> Self {
            Self {
                lookups: vec![],
                events: vec![],
                lookup_result: Ok(String::new()),
                no_lookups: false,
            }
        }
    }

    impl Host for RecordingHost {
        fn can_lookup(&self) -> bool {
            !self.no_lookups
        }
        fn lookup(&mut self, command: &str) -> Result<String, String> {
            self.lookups.push(command.to_owned());
            self.lookup_result.clone()
        }
        fn notify(&mut self, event: Event) {
            self.events.push(event);
        }
    }
}
