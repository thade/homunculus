//! Anthropic Messages API with native tool use.

use serde_json::{Value, json};

use crate::provider::{
    Call, Config, Effort, Error, HttpRequest, Message, ToolResult, Turn, Wire, key_from_env,
    merge_extra, prompt,
};

const URL: &str = "https://api.anthropic.com/v1/messages";
const VERSION: &str = "2026-10-21";
/// A ceiling, not a cost. Thinking tokens count against it, so leave room.
const MAX_TOKENS: u32 = 16_000;

pub(crate) struct Anthropic {
    key: String,
    model: String,
    effort: Effort,
    extra: serde_json::Map<String, Value>,
}

impl Anthropic {
    pub fn from_env(cfg: &Config) -> Result<Self, Error> {
        let key = key_from_env(cfg.api_key_env.as_deref().unwrap_or("ANTHROPIC_API_KEY"))?;
        Ok(Self::new(cfg, key))
    }

    pub fn new(cfg: &Config, key: String) -> Self {
        Self {
            key,
            model: cfg.model.clone(),
            effort: cfg.effort.unwrap_or(Effort::Low),
            extra: cfg.extra.clone(),
        }
    }

    fn tools(lookups: bool) -> Value {
        let lookup = json!({"name": prompt::LOOKUP,
            "description": "Run a read-only command and get its output.",
            "input_schema": prompt::lookup_schema(), "strict": true});
        let propose = json!({"name": prompt::PROPOSE,
            "description": "Give the final shell command.",
            "input_schema": prompt::propose_schema(), "strict": true});
        if lookups {
            json!([lookup, propose])
        } else {
            json!([propose])
        }
    }
}

impl Wire for Anthropic {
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
        let mut body = json!({
            "model": self.model,
            "max_tokens": MAX_TOKENS,
            "system": system,
            "output_config": {"effort": self.effort},
            "tools": Self::tools(lookups),
            "messages": history,
        });
        merge_extra(&mut body, &self.extra);
        HttpRequest {
            url: URL.into(),
            headers: vec![
                ("x-api-key".into(), self.key.clone()),
                ("anthropic-version".into(), VERSION.into()),
            ],
            body,
        }
    }

    fn decode(&self, reply: &Value) -> Result<Turn, Error> {
        match reply["stop_reason"].as_str() {
            Some("refusal") => {
                let category = reply["stop_details"]["category"].as_str();
                return Err(Error::Refusal(category.map(str::to_owned)));
            }
            Some("max_tokens" | "model_context_window_exceeded") => return Err(Error::Truncated),
            // Models after Claude 5.5 give up on a strict schema this way. The
            // reply is to be discarded, any calls in it included.
            Some("schema_enforcement_failed") => return Ok(Turn::Text { assistant: None }),
            _ => {}
        }

        let blocks = reply["content"].as_array().map_or(&[][..], Vec::as_slice);
        let calls: Vec<Call> = blocks
            .iter()
            .filter(|b| b["type"] == "tool_use")
            .map(|b| Call {
                id: b["id"].as_str().unwrap_or_default().to_owned(),
                name: b["name"].as_str().unwrap_or_default().to_owned(),
                input: Ok(b["input"].clone()),
            })
            .collect();
        // The whole turn goes back unchanged, thinking blocks included.
        let assistant = json!({"role": "assistant", "content": blocks});
        if !calls.is_empty() {
            return Ok(Turn::Calls { assistant, calls });
        }
        let said_something = blocks
            .iter()
            .any(|b| b["type"] != "thinking" && b["type"] != "redacted_thinking");
        Ok(Turn::Text {
            assistant: said_something.then_some(assistant),
        })
    }

    fn results(&self, results: Vec<ToolResult>) -> Vec<Message> {
        let blocks: Vec<Value> = results
            .into_iter()
            .map(|r| {
                let mut block =
                    json!({"type": "tool_result", "tool_use_id": r.id, "content": r.content});
                if r.is_error {
                    block["is_error"] = json!(true);
                }
                block
            })
            .collect();
        vec![json!({"role": "user", "content": blocks})]
    }

    fn user(&self, text: &str) -> Message {
        json!({"role": "user", "content": text})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::provider::http::Transport;
    use crate::provider::testing::{Fake, RecordingHost, req};
    use crate::provider::{Conversation, Provider};

    fn wire() -> Anthropic {
        Anthropic::new(&Config::default(), "test".into())
    }

    fn provider(transport: Box<dyn Transport>) -> Conversation {
        Conversation::new(&Config::default(), Box::new(wire()), transport)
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
    fn the_lookup_tool_is_there_only_when_offered() {
        let names = |lookups| {
            let tools = wire().request("s", &[], lookups).body["tools"].take();
            let tools = tools.as_array().unwrap().clone();
            tools.iter().map(|t| t["name"].clone()).collect::<Vec<_>>()
        };
        assert_eq!(names(true), [prompt::LOOKUP, prompt::PROPOSE]);
        assert_eq!(names(false), [prompt::PROPOSE]);
    }

    #[test]
    fn key_and_version_go_in_the_headers() {
        let r = wire().request("s", &[], false);
        assert_eq!(r.url, URL);
        assert!(r.headers.contains(&("x-api-key".into(), "test".into())));
        assert!(
            r.headers
                .contains(&("anthropic-version".into(), VERSION.into()))
        );
    }

    #[test]
    fn replies_with_nothing_to_keep_are_not_echoed() {
        for reply in [
            json!({"stop_reason": "end_turn", "content": []}),
            json!({"stop_reason": "end_turn", "content": [
                {"type": "thinking", "thinking": "", "signature": "sig"}]}),
            // A call that survived a failed schema must not be run.
            json!({"stop_reason": "schema_enforcement_failed", "content": [
                tool_use(prompt::LOOKUP, json!({"command": "ls"}))]}),
        ] {
            assert!(
                matches!(wire().decode(&reply), Ok(Turn::Text { assistant: None })),
                "{reply}"
            );
        }
    }

    #[test]
    fn results_share_one_user_message() {
        let result = |id: &str, is_error| ToolResult {
            id: id.into(),
            content: "out".into(),
            is_error,
        };
        assert_eq!(
            wire().results(vec![result("a", false), result("b", true)]),
            [json!({"role": "user", "content": [
                {"type": "tool_result", "tool_use_id": "a", "content": "out"},
                {"type": "tool_result", "tool_use_id": "b", "content": "out", "is_error": true},
            ]})]
        );
    }
}
