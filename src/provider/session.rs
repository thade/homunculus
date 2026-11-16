use crate::provider::{Caller, Error, Provider, Wire};

pub(crate) struct Session {
    pub caller: Caller,
    pub wire: Box<dyn Wire>,
    /// Steps kept per session.
    pub session_steps: usize,
    /// Wall clock for all lookups in one request.
    pub lookup_timeout_s: u64,
}

impl Provider for Session {
    fn propose(
        &self,
        req: &crate::model::Request,
        ctx: &crate::model::Context,
        host: &mut dyn super::Host,
    ) -> Result<crate::model::Proposal, super::Error> {
        // run loop
        Err(Error::Truncated)
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::model::{Context, Request};
    use crate::provider::testing::{Fake, RecordingHost};
    use crate::provider::{Call, HttpRequest, Message, ToolResult, Transport, Turn, prompt};

    /// A wire format small enough to script a test in. A reply is one of
    /// `{"calls": [{"id", "name", "input"}]}`, `{"text": …}` or
    /// `{"stop": "refusal" | "truncated"}`; a call with `bad_input` instead
    /// of `input` is one whose arguments would not parse.
    struct MockWire;

    impl Wire for MockWire {
        fn request(&self, system: &str, history: &[Message]) -> HttpRequest {
            HttpRequest {
                url: "mock://wire".into(),
                headers: vec![],
                body: json!({"system": system, "messages": history}),
            }
        }

        fn decode(&self, reply: &Value) -> Result<Turn, Error> {
            match reply["stop"].as_str() {
                Some("refusal") => return Err(Error::Refusal(None)),
                Some("truncated") => return Err(Error::Truncated),
                _ => {}
            }
            let assistant = reply.clone();
            let Some(calls) = reply["calls"].as_array() else {
                return Ok(Turn::Text { assistant });
            };
            let calls = calls
                .iter()
                .map(|c| Call {
                    id: c["id"].as_str().unwrap_or_default().to_owned(),
                    name: c["name"].as_str().unwrap_or_default().to_owned(),
                    input: match c["bad_input"].as_str() {
                        Some(why) => Err(why.to_owned()),
                        None => Ok(c["input"].clone()),
                    },
                })
                .collect();
            Ok(Turn::Calls { assistant, calls })
        }

        fn results(&self, results: Vec<ToolResult>) -> Vec<Message> {
            results
                .into_iter()
                .map(|r| json!({"id": r.id, "content": r.content, "is_error": r.is_error}))
                .collect()
        }

        fn user(&self, text: &str) -> Message {
            json!({"role": "user", "content": text})
        }
    }

    fn session(transport: Box<dyn Transport>) -> Session {
        Session {
            caller: Caller {
                transport,
                max_retries: 0,
            },
            wire: Box::new(MockWire),
            session_steps: 8,
            lookup_timeout_s: 30,
        }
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

    fn call(id: &str, name: &str, input: Value) -> Value {
        json!({"id": id, "name": name, "input": input})
    }

    #[test]
    #[ignore = "needs the run loop in Session::propose"]
    fn lookup_then_propose() {
        let lookup = json!({"calls": [
            call("c1", prompt::LOOKUP, json!({"command": "command -v ffmpeg"}))
        ]});
        let propose = json!({"calls": [call("c2", prompt::PROPOSE, json!({
            "command": "ls *.mp3", "explanation": "x", "warnings": [], "placeholders": []
        }))]});
        let (fake, sent) = Fake::ok_recording(&[lookup.clone(), propose]);
        let (r, c) = req();
        let mut host = RecordingHost {
            lookup_result: Ok("/opt/bin/ffmpeg".into()),
            ..Default::default()
        };

        let out = session(fake).propose(&r, &c, &mut host).unwrap();

        assert_eq!(out.command, "ls *.mp3");
        assert_eq!(host.lookups, vec!["command -v ffmpeg"]);

        // The second request carries the assistant turn as-is, then its result.
        let sent = sent.borrow();
        assert_eq!(sent.len(), 2);
        let history = &sent[1]["messages"];
        assert_eq!(history[1], lookup);
        assert_eq!(
            history[2],
            json!({"id": "c1", "content": "/opt/bin/ffmpeg", "is_error": false})
        );
    }
}
