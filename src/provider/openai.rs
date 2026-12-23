//! OpenAI-compatible chat completions with native function calling: OpenAI,
//! OpenRouter, Ollama, LM Studio, vLLM. [`Endpoint`] is the part that does not
//! depend on tools, shared with [`json_reply`](super::json_reply).

use serde_json::{Value, json};

use crate::provider::http::truncate;
use crate::provider::{
    Call, Config, Effort, Error, HttpRequest, Message, ToolResult, Turn, Wire, merge_extra, prompt,
};

/// Where requests go, and what goes in every one of them.
pub(crate) struct Endpoint {
    key: Option<String>,
    url: String,
    model: String,
    effort: Option<Effort>,
    extra: serde_json::Map<String, Value>,
}

impl Endpoint {
    /// The key is optional: local servers ignore it, and a remote one without
    /// it answers 401, which says more than we could guess here.
    pub fn from_env(cfg: &Config) -> Self {
        let var = cfg.api_key_env.as_deref().unwrap_or("OPENAI_API_KEY");
        Self::new(cfg, std::env::var(var).ok())
    }

    pub fn new(cfg: &Config, key: Option<String>) -> Self {
        Self {
            key,
            url: format!("{}/chat/completions", cfg.base_url.trim_end_matches('/')),
            model: cfg.model.clone(),
            effort: cfg.effort,
            extra: cfg.extra.clone(),
        }
    }

    pub fn request(&self, system: &str, history: &[Message], tools: Option<Value>) -> HttpRequest {
        let mut messages = vec![json!({"role": "system", "content": system})];
        messages.extend_from_slice(history);
        let mut body = json!({"model": self.model, "messages": messages});
        if let Some(tools) = tools {
            body["tools"] = tools;
            body["tool_choice"] = json!("auto");
        }
        if let Some(e) = self.effort {
            body["reasoning_effort"] = json!(e);
        }
        merge_extra(&mut body, &self.extra);
        HttpRequest {
            url: self.url.clone(),
            headers: self
                .key
                .iter()
                .map(|k| ("authorization".into(), format!("Bearer {k}")))
                .collect(),
            body,
        }
    }
}

/// `choices[0].message`, after checking the ways a reply says there is none.
pub(crate) fn message(reply: &Value) -> Result<&Value, Error> {
    let choice = &reply["choices"][0];
    // OpenRouter reports a failure upstream with status 200 and the error in
    // the body, or in the choice.
    for error in [&reply["error"], &choice["error"]] {
        if !error.is_null() {
            return Err(Error::Api {
                status: error["code"]
                    .as_u64()
                    .and_then(|c| u16::try_from(c).ok())
                    .unwrap_or(200),
                body: truncate(
                    error["message"]
                        .as_str()
                        .map_or_else(|| error.to_string(), str::to_owned),
                    500,
                ),
            });
        }
    }
    match choice["finish_reason"].as_str() {
        Some("content_filter") => return Err(Error::Refusal(None)),
        Some("length") => return Err(Error::Truncated),
        _ => {}
    }
    let message = &choice["message"];
    if !message.is_object() {
        return Err(Error::Parse("the reply has no message in it".into()));
    }
    if message["refusal"].as_str().is_some_and(|s| !s.is_empty()) {
        return Err(Error::Refusal(None));
    }
    Ok(message)
}

pub(crate) struct OpenAi {
    endpoint: Endpoint,
}

impl OpenAi {
    pub fn from_env(cfg: &Config) -> Self {
        Self {
            endpoint: Endpoint::from_env(cfg),
        }
    }

    fn tools(lookups: bool) -> Value {
        let lookup = json!({"type": "function", "function": {"name": prompt::LOOKUP,
            "description": "Run a read-only command and get its output.",
            "parameters": prompt::lookup_schema()}});
        let propose = json!({"type": "function", "function": {"name": prompt::PROPOSE,
            "description": "Give the final shell command.",
            "parameters": prompt::propose_schema()}});
        if lookups {
            json!([lookup, propose])
        } else {
            json!([propose])
        }
    }
}

impl Wire for OpenAi {
    fn protocol(&self, lookups: bool) -> &'static str {
        if lookups {
            prompt::TOOLS_WITH_LOOKUP
        } else {
            prompt::TOOLS
        }
    }

    fn nudge(&self) -> &'static str {
        prompt::TOOLS_NUDGE
    }

    fn request(&self, system: &str, history: &[Message], lookups: bool) -> HttpRequest {
        self.endpoint
            .request(system, history, Some(Self::tools(lookups)))
    }

    fn decode(&self, reply: &Value) -> Result<Turn, Error> {
        let message = message(reply)?;
        let calls: Vec<Call> = message["tool_calls"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|c| Call {
                id: c["id"].as_str().unwrap_or_default().to_owned(),
                name: c["function"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                input: arguments(&c["function"]["arguments"]),
            })
            .collect();
        if !calls.is_empty() {
            return Ok(Turn::Calls {
                assistant: message.clone(),
                calls,
            });
        }
        let empty = matches!(&message["content"], Value::Null)
            || message["content"].as_str().is_some_and(str::is_empty);
        Ok(Turn::Text {
            assistant: (!empty).then(|| message.clone()),
        })
    }

    fn results(&self, results: Vec<ToolResult>) -> Vec<Message> {
        results
            .into_iter()
            .map(|r| {
                // No error flag on this wire, so the text says it.
                let content = if r.is_error {
                    format!("error: {}", r.content)
                } else {
                    r.content
                };
                json!({"role": "tool", "tool_call_id": r.id, "content": content})
            })
            .collect()
    }

    fn user(&self, text: &str) -> Message {
        json!({"role": "user", "content": text})
    }
}

/// OpenAI sends `arguments` as a JSON string; some compatible servers send
/// the object itself.
fn arguments(v: &Value) -> Result<Value, String> {
    match v {
        Value::String(s) => serde_json::from_str(s).map_err(|e| e.to_string()),
        Value::Null => Ok(json!({})),
        other => Ok(other.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::http::Transport;
    use crate::provider::testing::{Fake, RecordingHost, req};
    use crate::provider::{Conversation, Provider};

    fn provider(cfg: &Config, transport: Box<dyn Transport>) -> Conversation {
        let wire = OpenAi {
            endpoint: Endpoint::new(cfg, None),
        };
        Conversation::new(cfg, Box::new(wire), transport)
    }

    fn choice(finish: &str, message: Value) -> Value {
        json!({"choices": [{"finish_reason": finish, "message": message}]})
    }

    fn call(name: &str, args: Value) -> Value {
        json!({"id": "c1", "type": "function", "function": {"name": name, "arguments": args}})
    }

    #[test]
    fn effort_and_extra_land_in_the_body() {
        let (fake, sent) = Fake::ok_recording(&[choice(
            "tool_calls",
            json!({"role": "assistant", "content": null,
                "tool_calls": [call(prompt::PROPOSE, json!({"command": "ls", "explanation": "x"}))]}),
        )]);
        let mut extra = serde_json::Map::new();
        extra.insert("thinking".into(), json!({"type": "disabled"}));
        let cfg = Config {
            effort: Some(Effort::Low),
            extra,
            ..Config::default()
        };
        let p = provider(&cfg, fake);
        let (r, c) = req();
        p.propose(&r, &c, &mut RecordingHost::default()).unwrap();
        let body = &sent.borrow()[0];
        assert_eq!(body["reasoning_effort"], "low");
        assert_eq!(body["thinking"]["type"], "disabled");

        // Unset effort sends nothing, so servers that reject it are fine.
        let (fake, sent) = Fake::ok_recording(&[choice(
            "tool_calls",
            json!({"role": "assistant", "content": null,
                "tool_calls": [call(prompt::PROPOSE, json!({"command": "ls", "explanation": "x"}))]}),
        )]);
        let p = provider(&Config::default(), fake);
        p.propose(&r, &c, &mut RecordingHost::default()).unwrap();
        assert!(sent.borrow()[0].get("reasoning_effort").is_none());
    }

    #[test]
    fn native_lookup_then_propose_with_string_and_object_arguments() {
        let p = provider(
            &Config::default(),
            Fake::ok(&[
                choice(
                    "tool_calls",
                    json!({"role": "assistant", "content": null,
                    "tool_calls": [call(prompt::LOOKUP, json!("{\"command\": \"command -v jq\"}"))]}),
                ),
                choice(
                    "tool_calls",
                    json!({"role": "assistant", "content": null,
                    "tool_calls": [call(prompt::PROPOSE, json!({"command": "ls", "explanation": "x"}))]}),
                ),
            ]),
        );
        let (r, c) = req();
        let mut host = RecordingHost::default();
        assert_eq!(p.propose(&r, &c, &mut host).unwrap().command, "ls");
        assert_eq!(host.lookups, vec!["command -v jq"]);
    }

    #[test]
    fn malformed_arguments_are_fed_back_then_fatal() {
        let bad = choice(
            "tool_calls",
            json!({"role": "assistant", "content": null,
            "tool_calls": [call(prompt::PROPOSE, json!("{not json"))]}),
        );
        let good = choice(
            "tool_calls",
            json!({"role": "assistant", "content": null,
            "tool_calls": [call(prompt::PROPOSE, json!({"command": "ls", "explanation": "x"}))]}),
        );
        let (r, c) = req();

        let (fake, sent) = Fake::ok_recording(&[bad.clone(), good]);
        let p = provider(&Config::default(), fake);
        assert_eq!(
            p.propose(&r, &c, &mut RecordingHost::default())
                .unwrap()
                .command,
            "ls"
        );
        let second = &sent.borrow()[1]["messages"];
        assert_eq!(second[3]["role"], "tool");
        assert!(
            second[3]["content"]
                .as_str()
                .unwrap()
                .starts_with("error: arguments")
        );

        let p = provider(
            &Config::default(),
            Fake::ok(&[bad.clone(), bad.clone(), bad]),
        );
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::Parse(_))
        ));
    }

    #[test]
    fn content_filter_and_length_are_errors() {
        let (r, c) = req();
        let p = provider(
            &Config::default(),
            Fake::ok(&[choice(
                "content_filter",
                json!({"role": "assistant", "content": null}),
            )]),
        );
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::Refusal(None))
        ));

        let p = provider(
            &Config::default(),
            Fake::ok(&[choice(
                "length",
                json!({"role": "assistant", "content": "ls"}),
            )]),
        );
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::Truncated)
        ));

        let p = provider(
            &Config::default(),
            Fake::ok(&[choice(
                "stop",
                json!({"role": "assistant", "content": null, "refusal": "no"}),
            )]),
        );
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::Refusal(None))
        ));
    }

    #[test]
    fn an_error_with_status_200_is_an_error() {
        let wire = OpenAi {
            endpoint: Endpoint::new(&Config::default(), None),
        };
        let error = json!({"code": 502, "message": "upstream down"});
        for reply in [
            json!({"error": error}),
            json!({"choices": [{"finish_reason": "error", "error": error}]}),
        ] {
            match wire.decode(&reply) {
                Err(Error::Api { status: 502, body }) => assert_eq!(body, "upstream down"),
                _ => panic!("{reply}"),
            }
        }
        assert!(matches!(wire.decode(&json!({})), Err(Error::Parse(_))));
        // A null error beside a good message is not one.
        let mut fine = choice("stop", json!({"role": "assistant", "content": "hi"}));
        fine["error"] = Value::Null;
        assert!(matches!(
            wire.decode(&fine),
            Ok(Turn::Text { assistant: Some(_) })
        ));
        let empty = choice("stop", json!({"role": "assistant", "content": null}));
        assert!(matches!(
            wire.decode(&empty),
            Ok(Turn::Text { assistant: None })
        ));
    }

    #[test]
    fn the_lookup_tool_is_there_only_when_offered() {
        let wire = OpenAi {
            endpoint: Endpoint::new(&Config::default(), None),
        };
        let names = |lookups| {
            let tools = wire.request("s", &[], lookups).body["tools"].take();
            let tools = tools.as_array().unwrap().clone();
            tools
                .iter()
                .map(|t| t["function"]["name"].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(names(true), [prompt::LOOKUP, prompt::PROPOSE]);
        assert_eq!(names(false), [prompt::PROPOSE]);
    }

    #[test]
    fn the_key_is_a_bearer_token_and_optional() {
        let cfg = Config {
            base_url: "http://localhost:1/v1/".into(),
            ..Config::default()
        };
        let r = Endpoint::new(&cfg, Some("k".into())).request("s", &[], None);
        assert_eq!(r.url, "http://localhost:1/v1/chat/completions");
        assert_eq!(r.headers, [("authorization".into(), "Bearer k".into())]);
        assert!(r.body.get("tools").is_none());
        assert!(
            Endpoint::new(&cfg, None)
                .request("s", &[], None)
                .headers
                .is_empty()
        );
    }
}
