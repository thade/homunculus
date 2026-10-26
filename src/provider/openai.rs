//! OpenAI-compatible chat completions: OpenAI, OpenRouter, Ollama, LM Studio, vLLM.
//! Native function calling by default; a plain JSON reply protocol when
//! `json_fallback` is set, for models that call tools badly.

use std::time::Duration;

use serde_json::{Value, json};

use crate::model::{Context, Proposal, Request};
use crate::provider::{
    Caller, Config, Effort, Error, Host, Http, Provider, Transport, merge_extra, prompt,
};

/// Malformed tool calls tolerated per request before giving up.
const MAX_STRIKES: u32 = 2;

pub struct OpenAi {
    caller: Caller,
    key: Option<String>,
    url: String,
    model: String,
    json_fallback: bool,
    max_lookups: usize,
    effort: Option<Effort>,
    extra: serde_json::Map<String, Value>,
}

impl OpenAi {
    pub fn new(cfg: &Config) -> Result<Self, Error> {
        let http = Http::new(Duration::from_secs(cfg.timeout_s))?;
        // The key is optional: local servers ignore it, and a remote one
        // without it answers 401, which says more than we could guess here.
        let var = cfg.api_key_env.as_deref().unwrap_or("OPENAI_API_KEY");
        Ok(Self::with_transport(
            cfg,
            Box::new(http),
            std::env::var(var).ok(),
        ))
    }

    pub(crate) fn with_transport(
        cfg: &Config,
        transport: Box<dyn Transport>,
        key: Option<String>,
    ) -> Self {
        Self {
            caller: Caller {
                transport,
                max_retries: cfg.max_retries,
            },
            key,
            url: format!("{}/chat/completions", cfg.base_url.trim_end_matches('/')),
            model: cfg.model.clone(),
            json_fallback: cfg.json_fallback,
            max_lookups: cfg.max_lookups,
            effort: cfg.effort,
            extra: cfg.extra.clone(),
        }
    }

    fn tools() -> Value {
        json!([
            {"type": "function", "function": {"name": prompt::LOOKUP,
                "description": "Run a read-only command and get its output.",
                "parameters": prompt::lookup_schema()}},
            {"type": "function", "function": {"name": prompt::PROPOSE,
                "description": "Give the final shell command.",
                "parameters": prompt::propose_schema()}}
        ])
    }

    /// Returns `choices[0].message` after checking `finish_reason`.
    fn send(&self, host: &mut dyn Host, messages: &[Value]) -> Result<Value, Error> {
        let mut body = json!({"model": self.model, "messages": messages});
        if !self.json_fallback {
            body["tools"] = Self::tools();
            body["tool_choice"] = json!("auto");
        }
        if let Some(e) = self.effort {
            body["reasoning_effort"] = json!(e);
        }
        merge_extra(&mut body, &self.extra);
        let auth;
        let mut headers = Vec::new();
        if let Some(k) = &self.key {
            auth = format!("Bearer {k}");
            headers.push(("authorization", auth.as_str()));
        }
        let reply = self.caller.call(host, &self.url, &headers, &body)?;
        let choice = &reply["choices"][0];
        match choice["finish_reason"].as_str() {
            Some("content_filter") => return Err(Error::Refusal(None)),
            Some("length") => return Err(Error::Truncated),
            _ => {}
        }
        if choice["message"]["refusal"]
            .as_str()
            .is_some_and(|s| !s.is_empty())
        {
            return Err(Error::Refusal(None));
        }
        Ok(choice["message"].clone())
    }

    fn propose_native(
        &self,
        system: String,
        user: String,
        host: &mut dyn Host,
    ) -> Result<Proposal, Error> {
        let mut messages = vec![
            json!({"role": "system", "content": system}),
            json!({"role": "user", "content": user}),
        ];
        let mut lookups = 0;
        let mut nudged = false;
        // Malformed tool calls go back to the model as tool errors so it can
        // correct itself, as unknown tools and failed lookups do. Bounded,
        // or a model that never gets it right would loop forever.
        let mut strikes = 0;
        loop {
            let msg = self.send(host, &messages)?;
            messages.push(msg.clone());

            let calls = msg["tool_calls"].as_array().cloned().unwrap_or_default();
            if calls.is_empty() {
                if nudged {
                    return Err(Error::NoProposal);
                }
                nudged = true;
                messages.push(json!({"role": "user", "content": prompt::NUDGE}));
                continue;
            }
            for call in calls {
                let id = &call["id"];
                let name = call["function"]["name"].as_str().unwrap_or("");
                let result: Result<Option<Proposal>, Error> = arguments(&call["function"]["arguments"]).and_then(|args| match name {
                    prompt::PROPOSE => prompt::parse_proposal(&args).map(Some),
                    prompt::LOOKUP => {
                        lookups += 1;
                        if lookups > self.max_lookups {
                            return Err(Error::TooManyLookups(self.max_lookups));
                        }
                        let out = host.lookup(prompt::lookup_arg(&args)?).unwrap_or_else(|e| format!("error: {e}"));
                        messages.push(json!({"role": "tool", "tool_call_id": id, "content": out}));
                        Ok(None)
                    }
                    _ => {
                        messages.push(json!({"role": "tool", "tool_call_id": id, "content": "error: unknown tool"}));
                        Ok(None)
                    }
                });
                match result {
                    Ok(Some(proposal)) => return Ok(proposal),
                    Ok(None) => {}
                    Err(Error::Parse(e)) => {
                        strikes += 1;
                        if strikes > MAX_STRIKES {
                            return Err(Error::Parse(e));
                        }
                        messages.push(json!({"role": "tool", "tool_call_id": id,
                            "content": format!("error: arguments did not match the schema: {e}")}));
                    }
                    Err(e) => return Err(e),
                }
            }
        }
    }

    /// No tools. The model replies with one JSON object per turn: either
    /// `{"lookup": "<cmd>"}` or the propose schema. Lookup output goes back as
    /// a user message. One retry on a reply that is not JSON.
    fn propose_json(
        &self,
        mut system: String,
        user: String,
        host: &mut dyn Host,
    ) -> Result<Proposal, Error> {
        system.push_str(
            "\n\nReply with a single JSON object and nothing else. \
             To check something first: {\"lookup\": \"<read-only command>\"}. \
             To answer: {\"command\": ..., \"explanation\": ..., \"warnings\": [...], \"placeholders\": [...]}.",
        );
        let mut messages = vec![
            json!({"role": "system", "content": system}),
            json!({"role": "user", "content": user}),
        ];
        let mut lookups = 0;
        let mut nudged = false;
        loop {
            let msg = self.send(host, &messages)?;
            let text = msg["content"].as_str().unwrap_or("").trim();
            messages.push(json!({"role": "assistant", "content": text}));

            let obj: Value = match serde_json::from_str(extract_json(text)) {
                Ok(v) => v,
                Err(e) if nudged => return Err(Error::Parse(e.to_string())),
                Err(_) => {
                    nudged = true;
                    messages.push(json!({"role": "user", "content": "That was not a JSON object. Reply with only the JSON object."}));
                    continue;
                }
            };

            if let Some(cmd) = obj["lookup"].as_str() {
                lookups += 1;
                if lookups > self.max_lookups {
                    return Err(Error::TooManyLookups(self.max_lookups));
                }
                let out = host.lookup(cmd).unwrap_or_else(|e| format!("error: {e}"));
                messages.push(json!({"role": "user", "content": prompt::lookup_reply(&out)}));
                continue;
            }
            return prompt::parse_proposal(&obj);
        }
    }
}

/// OpenAI sends `arguments` as a JSON string; some compatible servers send
/// the object itself.
fn arguments(v: &Value) -> Result<Value, Error> {
    match v {
        Value::String(s) => serde_json::from_str(s).map_err(|e| Error::Parse(e.to_string())),
        Value::Null => Ok(json!({})),
        other => Ok(other.clone()),
    }
}

/// The outermost `{ … }` in a reply, so a leading sentence or a code fence
/// does not break parsing.
fn extract_json(s: &str) -> &str {
    match (s.find('{'), s.rfind('}')) {
        (Some(a), Some(b)) if a < b => &s[a..=b],
        _ => s,
    }
}

impl Provider for OpenAi {
    fn propose(
        &self,
        req: &Request,
        ctx: &Context,
        host: &mut dyn Host,
    ) -> Result<Proposal, Error> {
        let system = prompt::system(ctx, req);
        let user = prompt::user(req);
        if self.json_fallback {
            self.propose_json(system, user, host)
        } else {
            self.propose_native(system, user, host)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::testing::{Fake, RecordingHost};

    fn provider(transport: Box<dyn Transport>, json_fallback: bool) -> OpenAi {
        let cfg = Config {
            json_fallback,
            ..Config::default()
        };
        OpenAi::with_transport(&cfg, transport, None)
    }

    fn req() -> (Request, Context) {
        (
            Request {
                text: "list mp3s".into(),
                follow_up: false,
                read_only: false,
            },
            Context::default(),
        )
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
        let p = OpenAi::with_transport(&cfg, fake, None);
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
        let p = OpenAi::with_transport(&Config::default(), fake, None);
        p.propose(&r, &c, &mut RecordingHost::default()).unwrap();
        assert!(sent.borrow()[0].get("reasoning_effort").is_none());
    }

    #[test]
    fn extracts_json_from_prose_and_fences() {
        assert_eq!(extract_json("```json\n{\"a\":1}\n```"), "{\"a\":1}");
        assert_eq!(extract_json("Sure: {\"a\":1} there"), "{\"a\":1}");
        assert_eq!(extract_json("{\"a\":1}"), "{\"a\":1}");
    }

    #[test]
    fn native_lookup_then_propose_with_string_and_object_arguments() {
        let p = provider(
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
            false,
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
        let p = OpenAi::with_transport(&Config::default(), fake, None);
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

        let p = provider(Fake::ok(&[bad.clone(), bad.clone(), bad]), false);
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::Parse(_))
        ));
    }

    #[test]
    fn content_filter_and_length_are_errors() {
        let (r, c) = req();
        let p = provider(
            Fake::ok(&[choice(
                "content_filter",
                json!({"role": "assistant", "content": null}),
            )]),
            false,
        );
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::Refusal(None))
        ));

        let p = provider(
            Fake::ok(&[choice(
                "length",
                json!({"role": "assistant", "content": "ls"}),
            )]),
            false,
        );
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::Truncated)
        ));

        let p = provider(
            Fake::ok(&[choice(
                "stop",
                json!({"role": "assistant", "content": null, "refusal": "no"}),
            )]),
            false,
        );
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::Refusal(None))
        ));
    }

    #[test]
    fn json_fallback_lookup_then_propose_with_one_bad_reply() {
        let p = provider(
            Fake::ok(&[
                choice(
                    "stop",
                    json!({"role": "assistant", "content": "Let me think."}),
                ),
                choice(
                    "stop",
                    json!({"role": "assistant", "content": "```json\n{\"lookup\": \"command -v jq\"}\n```"}),
                ),
                choice(
                    "stop",
                    json!({"role": "assistant", "content": "{\"command\": \"jq . f\", \"explanation\": \"x\"}"}),
                ),
            ]),
            true,
        );
        let (r, c) = req();
        let mut host = RecordingHost::default();
        assert_eq!(p.propose(&r, &c, &mut host).unwrap().command, "jq . f");
        assert_eq!(host.lookups, vec!["command -v jq"]);
    }
}
