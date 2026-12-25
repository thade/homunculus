//! The tool loop, and the policy in it: how many lookups, how many mistakes,
//! one nudge. It is the same for every wire, which only says how each step is
//! written down.

use crate::model::{Context, Proposal, Request};
use crate::provider::http::{Caller, Transport};
use crate::provider::{Call, Config, Error, Host, Provider, ToolResult, Turn, Wire, prompt};
use crate::redact::redact;

/// Turns with a bad call (an unknown tool, malformed arguments, a lookup past
/// the limit) tolerated per request. Each is reported back so the model can
/// correct itself; bounded, or one that never does would loop forever.
const MAX_STRIKES: u32 = 2;

/// A wire and a transport, made into a provider.
pub(crate) struct Conversation {
    caller: Caller,
    wire: Box<dyn Wire>,
    max_lookups: usize,
}

impl Conversation {
    pub fn new(cfg: &Config, wire: Box<dyn Wire>, transport: Box<dyn Transport>) -> Self {
        Self {
            caller: Caller {
                transport,
                max_retries: cfg.max_retries,
            },
            wire,
            max_lookups: cfg.max_lookups,
        }
    }

    fn offers_lookups(&self, host: &dyn Host) -> bool {
        self.max_lookups > 0 && host.can_lookup()
    }

    /// Runs one call that did not end the conversation. `Ok` is what a lookup
    /// gave, failed or not; `Err` is a mistake by the model, worth a strike.
    /// A lookup that was never on offer is an unknown tool like any other.
    fn run(
        &self,
        call: &Call,
        lookups: &mut usize,
        host: &mut dyn Host,
    ) -> Result<Result<String, String>, Error> {
        let input = || call.input.as_ref().map_err(|e| Error::Parse(e.clone()));
        match call.name.as_str() {
            prompt::LOOKUP if self.offers_lookups(host) => {
                let command = prompt::lookup_arg(input()?)?;
                if *lookups >= self.max_lookups {
                    return Err(Error::TooManyLookups(self.max_lookups));
                }
                *lookups += 1;
                Ok(host.lookup(command))
            }
            // Only a proposal that does not parse gets here.
            prompt::PROPOSE => Err(prompt::parse_proposal(input()?)
                .err()
                .unwrap_or(Error::NoProposal)),
            other => Err(Error::UnknownTool(other.to_owned())),
        }
    }
}

/// The proposal among the calls, if there is a well-formed one.
fn proposal(calls: &[Call]) -> Option<Proposal> {
    calls
        .iter()
        .filter(|c| c.name == prompt::PROPOSE)
        .filter_map(|c| c.input.as_ref().ok())
        .find_map(|input| prompt::parse_proposal(input).ok())
}

/// A strike, as the model is told of it.
fn complaint(e: &Error) -> String {
    match e {
        Error::Parse(e) => format!("arguments did not match the schema: {e}"),
        Error::TooManyLookups(_) => "no lookups left; propose a command now".into(),
        Error::UnknownTool(_) => "unknown tool".into(),
        Error::NoCommand(_) => "the command is empty; propose one that can run".into(),
        e => e.to_string(),
    }
}

impl Provider for Conversation {
    fn propose(
        &self,
        req: &Request,
        ctx: &Context,
        host: &mut dyn Host,
    ) -> Result<Proposal, Error> {
        let offer = self.offers_lookups(host);
        // All that goes out is one of these two or a lookup's output, below.
        let system = redact(&prompt::system(ctx, self.wire.protocol(offer), offer));
        let mut history = vec![self.wire.user(&redact(&prompt::user(req)))];
        let mut lookups = 0;
        let mut strikes = 0;
        let mut nudged = false;

        loop {
            let request = self.wire.request(&system, &history, offer);
            let reply = self.caller.call(host, &request)?;
            let (assistant, calls) = match self.wire.decode(&reply)? {
                Turn::Calls { assistant, calls } => (assistant, calls),
                Turn::Text { assistant } => {
                    if nudged {
                        return Err(Error::NoProposal);
                    }
                    nudged = true;
                    history.extend(assistant);
                    history.push(self.wire.user(self.wire.nudge()));
                    continue;
                }
            };

            // A proposal settles it: lookups made beside it have no reader.
            if let Some(p) = proposal(&calls) {
                return Ok(p);
            }

            // Every call gets a result, bad ones included: the APIs reject a
            // history with a call left unanswered.
            let mut mistake = None;
            let mut results = Vec::with_capacity(calls.len());
            for call in calls {
                let (content, is_error) = match self.run(&call, &mut lookups, host) {
                    Ok(Ok(out)) => (out, false),
                    Ok(Err(why)) => (why, true),
                    Err(e) => {
                        let told = complaint(&e);
                        mistake = Some(e);
                        (told, true)
                    }
                };
                results.push(ToolResult {
                    id: call.id,
                    content: redact(&content),
                    is_error,
                });
            }
            if let Some(e) = mistake {
                strikes += 1;
                if strikes > MAX_STRIKES {
                    return Err(e);
                }
            }
            history.push(assistant);
            history.extend(self.wire.results(results));
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::provider::testing::{Fake, RecordingHost, req};
    use crate::provider::{HttpRequest, Message};

    /// A wire format small enough to script a test in. A reply is one of
    /// `{"calls": [{"id", "name", "input"}]}`, `{"text": …}` or
    /// `{"stop": "refusal" | "truncated"}`, or `{}` for an empty turn; a call with `bad_input` instead
    /// of `input` is one whose arguments would not parse.
    struct MockWire;

    impl Wire for MockWire {
        fn protocol(&self, lookups: bool) -> &'static str {
            if lookups {
                "PROTOCOL+LOOKUP"
            } else {
                "PROTOCOL"
            }
        }

        fn nudge(&self) -> &'static str {
            "NUDGE"
        }

        fn request(&self, system: &str, history: &[Message], lookups: bool) -> HttpRequest {
            HttpRequest {
                url: "mock://wire".into(),
                headers: vec![],
                body: json!({"system": system, "messages": history, "lookups": lookups}),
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
                return Ok(Turn::Text {
                    assistant: reply.get("text").map(|_| assistant),
                });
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

    fn conversation(transport: Box<dyn Transport>) -> Conversation {
        Conversation::new(&Config::default(), Box::new(MockWire), transport)
    }

    /// The outcome of a scripted conversation and the requests it made.
    fn play(replies: &[Value], host: &mut RecordingHost) -> (Result<Proposal, Error>, Vec<Value>) {
        let (fake, sent) = Fake::ok_recording(replies);
        let (r, c) = req();
        let out = conversation(fake).propose(&r, &c, host);
        (out, sent.take())
    }

    fn call(id: &str, name: &str, input: Value) -> Value {
        json!({"id": id, "name": name, "input": input})
    }

    fn calls(calls: &[Value]) -> Value {
        json!({"calls": calls})
    }

    fn lookup(id: &str) -> Value {
        call(
            id,
            prompt::LOOKUP,
            json!({"command": format!("command -v {id}")}),
        )
    }

    fn propose(id: &str) -> Value {
        call(
            id,
            prompt::PROPOSE,
            json!({"command": "ls", "explanation": "x"}),
        )
    }

    #[test]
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

        let out = conversation(fake).propose(&r, &c, &mut host).unwrap();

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

    #[test]
    fn the_first_request_carries_the_protocol_and_the_request() {
        let (_, sent) = play(&[calls(&[propose("a")])], &mut RecordingHost::default());
        assert!(sent[0]["system"].as_str().unwrap().contains("PROTOCOL"));
        assert_eq!(
            sent[0]["messages"],
            json!([{"role": "user", "content": "list mp3s"}])
        );
    }

    #[test]
    fn nothing_goes_out_with_a_secret_in_it() {
        let secret = "DB_PASSWORD=hunter2";
        let (fake, sent) = Fake::ok_recording(&[calls(&[lookup("a")]), calls(&[propose("b")])]);
        let req = Request {
            text: format!("run it with {secret}"),
            follow_up: false,
            read_only: false,
        };
        let ctx = Context {
            ls: secret.into(),
            practices: secret.into(),
            cwd: secret.into(),
            ..Default::default()
        };
        let mut host = RecordingHost {
            lookup_result: Ok(secret.into()),
            ..Default::default()
        };
        conversation(fake).propose(&req, &ctx, &mut host).unwrap();
        let sent = Value::from(sent.take()).to_string();
        assert!(!sent.contains("hunter2"), "{sent}");
        // The system prompt and the request twice, the lookup's output once.
        assert_eq!(sent.matches("DB_PASSWORD=[redacted]").count(), 9, "{sent}");
    }

    #[test]
    fn lookups_are_offered_only_when_the_host_and_the_limit_allow() {
        let offered = |max_lookups, no_lookups| {
            let (fake, sent) = Fake::ok_recording(&[calls(&[propose("a")])]);
            let cfg = Config {
                max_lookups,
                ..Config::default()
            };
            let mut host = RecordingHost {
                no_lookups,
                ..Default::default()
            };
            let (r, c) = req();
            Conversation::new(&cfg, Box::new(MockWire), fake)
                .propose(&r, &c, &mut host)
                .unwrap();
            let sent = sent.borrow();
            let told = sent[0]["system"].as_str().unwrap().contains("+LOOKUP");
            assert_eq!(sent[0]["lookups"], told, "prompt and tools agree");
            told
        };
        assert!(offered(5, false));
        assert!(!offered(5, true));
        assert!(!offered(0, false));
    }

    #[test]
    fn a_lookup_that_was_not_offered_is_a_mistake_and_not_run() {
        let mut host = RecordingHost {
            no_lookups: true,
            ..Default::default()
        };
        let (out, sent) = play(&[calls(&[lookup("a")]), calls(&[propose("b")])], &mut host);
        assert!(out.is_ok());
        assert!(host.lookups.is_empty());
        assert_eq!(sent[1]["messages"][2]["content"], "unknown tool");
    }

    #[test]
    fn a_text_turn_gets_one_nudge() {
        let text = json!({"text": "ls"});
        let mut host = RecordingHost::default();
        let (out, sent) = play(&[text.clone(), calls(&[propose("a")])], &mut host);
        assert!(out.is_ok());
        assert_eq!(sent[1]["messages"][1], text);
        assert_eq!(sent[1]["messages"][2]["content"], "NUDGE");

        let (out, _) = play(&[text.clone(), text], &mut host);
        assert!(matches!(out, Err(Error::NoProposal)));
    }

    #[test]
    fn an_empty_turn_is_nudged_and_not_echoed() {
        let (out, sent) = play(
            &[json!({}), calls(&[propose("a")])],
            &mut RecordingHost::default(),
        );
        assert!(out.is_ok());
        let history = sent[1]["messages"].as_array().unwrap();
        assert_eq!(history.len(), 2);
        assert_eq!(history[1]["content"], "NUDGE");
    }

    #[test]
    fn refusal_and_truncation_end_it() {
        let mut host = RecordingHost::default();
        let (out, _) = play(&[json!({"stop": "refusal"})], &mut host);
        assert!(matches!(out, Err(Error::Refusal(None))));
        let (out, _) = play(&[json!({"stop": "truncated"})], &mut host);
        assert!(matches!(out, Err(Error::Truncated)));
    }

    #[test]
    fn mistakes_are_reported_back_then_fatal() {
        let malformed = json!({"id": "a", "name": prompt::PROPOSE, "bad_input": "not json"});
        let incomplete = call("a", prompt::PROPOSE, json!({"explanation": "x"}));
        let unknown = call("a", "bash", json!({"command": "ls"}));
        for (bad, told) in [
            (malformed, "arguments did not match the schema: not json"),
            (incomplete, "arguments did not match the schema: missing"),
            (unknown, "unknown tool"),
        ] {
            let bad = calls(&[bad]);
            let mut host = RecordingHost::default();
            let good = calls(&[propose("b")]);
            let (out, sent) = play(&[bad.clone(), bad.clone(), good], &mut host);
            assert!(out.is_ok(), "two strikes are forgiven");
            let result = &sent[1]["messages"][2];
            assert_eq!(result["id"], "a");
            assert_eq!(result["is_error"], true);
            assert!(
                result["content"].as_str().unwrap().starts_with(told),
                "{result}"
            );

            // The third is not. The fake panics on a fourth request.
            let (out, _) = play(&[bad.clone(), bad.clone(), bad], &mut host);
            assert!(matches!(
                out,
                Err(Error::Parse(_)) | Err(Error::UnknownTool(_))
            ));
        }
    }

    #[test]
    fn past_the_lookup_limit_the_model_is_told_to_propose() {
        // The default limit is 5: the sixth is not run, and says so.
        let mut host = RecordingHost::default();
        let six = calls(&["a", "b", "c", "d", "e", "f"].map(lookup));
        let (out, sent) = play(&[six, calls(&[propose("g")])], &mut host);
        assert!(out.is_ok());
        assert_eq!(host.lookups.len(), 5);
        let results = &sent[1]["messages"].as_array().unwrap()[2..];
        assert_eq!(results.len(), 6);
        assert_eq!(results[4]["is_error"], false);
        assert_eq!(results[5]["is_error"], true);

        // A model that does nothing else is stopped: five, then three strikes.
        let mut host = RecordingHost::default();
        let (out, sent) = play(&vec![calls(&[lookup("a")]); 8], &mut host);
        assert!(matches!(out, Err(Error::TooManyLookups(5))));
        assert_eq!((host.lookups.len(), sent.len()), (5, 8));
    }

    #[test]
    fn a_failed_lookup_is_an_error_result_but_not_a_mistake() {
        let mut host = RecordingHost {
            lookup_result: Err("not allowed".into()),
            ..Default::default()
        };
        let mut replies = vec![calls(&[lookup("a")]); 5];
        replies.push(calls(&[propose("b")]));
        let (out, sent) = play(&replies, &mut host);
        assert!(out.is_ok());
        assert_eq!(
            sent[1]["messages"][2],
            json!({"id": "a", "content": "not allowed", "is_error": true})
        );
    }

    #[test]
    fn a_proposal_wins_over_lookups_beside_it() {
        let mut host = RecordingHost::default();
        let (out, _) = play(&[calls(&[lookup("a"), propose("b")])], &mut host);
        assert_eq!(out.unwrap().command, "ls");
        assert!(host.lookups.is_empty());
    }

    #[test]
    fn a_malformed_proposal_still_leaves_every_call_answered() {
        let bad = call("b", prompt::PROPOSE, json!({}));
        let mut host = RecordingHost::default();
        let (out, sent) = play(
            &[calls(&[bad, lookup("a")]), calls(&[propose("c")])],
            &mut host,
        );
        assert!(out.is_ok());
        let results = &sent[1]["messages"].as_array().unwrap()[2..];
        assert_eq!(
            (&results[0]["id"], &results[1]["id"]),
            (&json!("b"), &json!("a"))
        );
        assert_eq!(host.lookups.len(), 1);
    }
}
