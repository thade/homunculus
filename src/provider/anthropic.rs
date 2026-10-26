//! Anthropic Messages API with native tool use.

use std::time::Duration;

use serde_json::{Value, json};

use crate::model::{Context, Proposal, Request};
use crate::provider::{
    Caller, Config, Effort, Error, Host, Http, Provider, Transport, key_from_env, merge_extra,
    prompt,
};

const URL: &str = "https://api.anthropic.com/v1/messages";
const VERSION: &str = "2026-10-21";
/// A ceiling, not a cost. Thinking tokens count against it, so leave room.
const MAX_TOKENS: u32 = 16_000;

pub struct Anthropic {
    caller: Caller,
    key: String,
    model: String,
    effort: Effort,
    extra: serde_json::Map<String, Value>,
    max_lookups: usize,
}

impl Anthropic {
    pub fn new(cfg: &Config) -> Result<Self, Error> {
        let http = Http::new(Duration::from_secs(cfg.timeout_s))?;
        let key = key_from_env(cfg.api_key_env.as_deref().unwrap_or("ANTHROPIC_API_KEY"))?;
        Ok(Self::with_transport(cfg, Box::new(http), key))
    }

    pub(crate) fn with_transport(cfg: &Config, transport: Box<dyn Transport>, key: String) -> Self {
        Self {
            caller: Caller {
                transport,
                max_retries: cfg.max_retries,
            },
            key,
            model: cfg.model.clone(),
            effort: cfg.effort.unwrap_or(Effort::Low),
            extra: cfg.extra.clone(),
            max_lookups: cfg.max_lookups,
        }
    }

    fn tools() -> Value {
        json!([
            {"name": prompt::LOOKUP, "description": "Run a read-only command and get its output.",
             "input_schema": prompt::lookup_schema(), "strict": true},
            {"name": prompt::PROPOSE, "description": "Give the final shell command.",
             "input_schema": prompt::propose_schema(), "strict": true}
        ])
    }

    fn send(&self, host: &mut dyn Host, system: &str, messages: &[Value]) -> Result<Value, Error> {
        let mut body = json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "system": system,
            "output_config": {"effort": self.effort},
            "tools": Self::tools(),
            "messages": messages,
        });
        merge_extra(&mut body, &self.extra);
        let headers = [
            ("x-api-key", self.key.as_str()),
            ("anthropic-version", VERSION),
        ];
        self.caller.call(host, URL, &headers, &body)
    }
}

impl Provider for Anthropic {
    fn propose(
        &self,
        req: &Request,
        ctx: &Context,
        host: &mut dyn Host,
    ) -> Result<Proposal, Error> {
        let system = prompt::system(ctx, req);
        let mut messages = vec![json!({"role": "user", "content": prompt::user(req)})];
        let mut lookups = 0;
        let mut nudged = false;

        loop {
            let reply = self.send(host, &system, &messages)?;

            match reply["stop_reason"].as_str() {
                Some("refusal") => {
                    let cat = reply["stop_details"]["category"]
                        .as_str()
                        .map(str::to_owned);
                    return Err(Error::Refusal(cat));
                }
                Some("max_tokens") => return Err(Error::Truncated),
                _ => {}
            }

            // Echo the whole assistant turn back unchanged (thinking blocks included)
            // before adding tool results.
            let content = reply["content"].clone();
            messages.push(json!({"role": "assistant", "content": content}));

            let mut results = Vec::new();
            for block in content.as_array().into_iter().flatten() {
                if block["type"] != "tool_use" {
                    continue;
                }
                let id = &block["id"];
                match block["name"].as_str() {
                    Some(prompt::PROPOSE) => return prompt::parse_proposal(&block["input"]),
                    Some(prompt::LOOKUP) => {
                        lookups += 1;
                        if lookups > self.max_lookups {
                            return Err(Error::TooManyLookups(self.max_lookups));
                        }
                        let cmd = prompt::lookup_arg(&block["input"])?;
                        results.push(match host.lookup(cmd) {
                            Ok(out) => json!({"type": "tool_result", "tool_use_id": id, "content": out}),
                            Err(e) => json!({"type": "tool_result", "tool_use_id": id, "content": e, "is_error": true}),
                        });
                    }
                    _ => results.push(json!({"type": "tool_result", "tool_use_id": id,
                        "content": "unknown tool", "is_error": true})),
                }
            }

            if results.is_empty() {
                // Ended the turn with text only. One nudge, then give up.
                if nudged {
                    return Err(Error::NoProposal);
                }
                nudged = true;
                messages.push(json!({"role": "user", "content": prompt::NUDGE}));
                continue;
            }
            messages.push(json!({"role": "user", "content": results}));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::testing::{Fake, RecordingHost};

    fn provider(transport: Box<dyn Transport>) -> Anthropic {
        Anthropic::with_transport(&Config::default(), transport, "test".into())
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

    fn tool_use(name: &str, input: Value) -> Value {
        json!({"type": "tool_use", "id": "t1", "name": name, "input": input})
    }

    fn proposal() -> Value {
        json!({"command": "ls *.mp3", "explanation": "x", "warnings": [], "placeholders": []})
    }

    #[test]
    fn lookup_then_propose() {
        let p = provider(Fake::ok(&[
            json!({"stop_reason": "tool_use", "content": [
                {"type": "thinking", "thinking": "", "signature": "sig"},
                tool_use(prompt::LOOKUP, json!({"command": "command -v ffmpeg"}))]}),
            json!({"stop_reason": "tool_use", "content": [tool_use(prompt::PROPOSE, proposal())]}),
        ]));
        let (r, c) = req();
        let mut host = RecordingHost {
            lookup_result: Ok("/opt/bin/ffmpeg".into()),
            ..Default::default()
        };
        let out = p.propose(&r, &c, &mut host).unwrap();
        assert_eq!(out.command, "ls *.mp3");
        assert_eq!(host.lookups, vec!["command -v ffmpeg"]);
    }

    #[test]
    fn thinking_blocks_are_echoed_back_and_lookup_errors_are_tool_errors() {
        let (fake, sent) = Fake::ok_recording(&[
            json!({"stop_reason": "tool_use", "content": [
                {"type": "thinking", "thinking": "", "signature": "sig"},
                tool_use(prompt::LOOKUP, json!({"command": "rm -rf /"}))]}),
            json!({"stop_reason": "tool_use", "content": [tool_use(prompt::PROPOSE, proposal())]}),
        ]);
        let p = provider(fake);
        let (r, c) = req();
        let mut host = RecordingHost {
            lookup_result: Err("not allowed".into()),
            ..Default::default()
        };
        p.propose(&r, &c, &mut host).unwrap();

        let sent = sent.borrow();
        let second = &sent[1]["messages"];
        assert_eq!(second[1]["content"][0]["type"], "thinking");
        assert_eq!(second[2]["content"][0]["is_error"], true);
    }

    #[test]
    fn refusal_and_truncation_are_errors() {
        let (r, c) = req();
        let p = provider(Fake::ok(&[
            json!({"stop_reason": "refusal", "stop_details": {"category": "cyber"}, "content": []}),
        ]));
        assert!(
            matches!(p.propose(&r, &c, &mut RecordingHost::default()), Err(Error::Refusal(Some(ref s))) if s == "cyber")
        );

        let p = provider(Fake::ok(&[
            json!({"stop_reason": "max_tokens", "content": []}),
        ]));
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::Truncated)
        ));
    }

    #[test]
    fn text_only_turn_gets_one_nudge() {
        let text = json!({"stop_reason": "end_turn", "content": [{"type": "text", "text": "ls"}]});
        let (r, c) = req();

        let p = provider(Fake::ok(&[
            text.clone(),
            json!({"stop_reason": "tool_use", "content": [tool_use(prompt::PROPOSE, proposal())]}),
        ]));
        assert!(p.propose(&r, &c, &mut RecordingHost::default()).is_ok());

        let p = provider(Fake::ok(&[text.clone(), text]));
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::NoProposal)
        ));
    }

    #[test]
    fn too_many_lookups() {
        let lookup = json!({"stop_reason": "tool_use", "content": [tool_use(prompt::LOOKUP, json!({"command": "ls"}))]});
        let p = provider(Fake::ok(&[
            lookup.clone(),
            lookup.clone(),
            lookup.clone(),
            lookup.clone(),
            lookup.clone(),
            lookup,
        ]));
        let (r, c) = req();
        assert!(matches!(
            p.propose(&r, &c, &mut RecordingHost::default()),
            Err(Error::TooManyLookups(5))
        ));
    }
}
