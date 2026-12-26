//! The one place HTTP happens, behind [`Transport`] so the conversation can be
//! tested without it, and the retry policy around it.

use std::time::Duration;

use serde_json::Value;

use crate::provider::{Cause, Error, Event, Host};
use crate::redact::{self, redact};

/// One outgoing HTTP request, as a wire builds it.
pub(crate) struct HttpRequest {
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Value,
}

pub(crate) struct Response {
    pub status: u16,
    pub body: String,
    /// `Retry-After` in seconds, if the server sent one.
    pub retry_after: Option<u64>,
}

pub(crate) trait Transport {
    fn post(&self, req: &HttpRequest) -> Result<Response, Error>;
}

pub(crate) struct Http {
    client: reqwest::blocking::Client,
    timeout: Duration,
}

impl Http {
    pub fn new(timeout: Duration) -> Result<Self, Error> {
        let client = reqwest::blocking::Client::builder()
            .timeout(timeout)
            // A request goes where the config says and no further: it has the
            // user's words in it, and reqwest would pass `x-api-key` on too.
            .redirect(reqwest::redirect::Policy::none())
            .build()?;
        Ok(Self { client, timeout })
    }

    /// Why there was no reply, without what is secret in the URL.
    fn failed(&self, e: reqwest::Error) -> Error {
        if e.is_timeout() {
            let host = e.url().and_then(|u| u.host_str());
            return Error::Timeout {
                host: host.unwrap_or("the server").to_owned(),
                secs: self.timeout.as_secs(),
            };
        }
        without_secrets(e).into()
    }
}

impl Transport for Http {
    fn post(&self, req: &HttpRequest) -> Result<Response, Error> {
        let mut out = self.client.post(&req.url).json(&req.body);
        for (k, v) in &req.headers {
            out = out.header(k, v);
        }
        let resp = out.send().map_err(|e| self.failed(e))?;
        let status = resp.status().as_u16();
        if let Some(to) = redirect(&resp) {
            return Ok(Response {
                status,
                body: format!("it redirects to {to}, and hm does not follow"),
                retry_after: None,
            });
        }
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse().ok());
        let body = resp.text().map_err(|e| self.failed(e))?;
        Ok(Response {
            status,
            body,
            retry_after,
        })
    }
}

/// Where a reply sends the client instead, less any query.
fn redirect(resp: &reqwest::blocking::Response) -> Option<String> {
    let to = resp.headers().get("location")?.to_str().ok()?;
    let to = to.split(['?', '#']).next().unwrap_or_default();
    resp.status().is_redirection().then(|| to.to_owned())
}

/// The error names the URL, and there may be a key or a password in that.
fn without_secrets(mut e: reqwest::Error) -> reqwest::Error {
    if let Some(url) = e.url_mut() {
        url.set_query(None);
        // These fail for a URL that has no host, and so no user either.
        let _ = url.set_password(None);
        let _ = url.set_username("");
    }
    e
}

/// `text` without the key that the request had, whatever that looks like: a
/// server may quote it back. Short ones are left: see `redact::keep_secret`.
fn without_key(mut text: String, req: &HttpRequest) -> String {
    for (name, value) in &req.headers {
        let key = value.strip_prefix("Bearer ").unwrap_or(value);
        if is_key(name) && key.len() >= redact::LEAST_KEY && text.contains(key) {
            text = text.replace(key, redact::MARK);
        }
    }
    text
}

fn is_key(header: &str) -> bool {
    matches!(header, "authorization" | "x-api-key")
}

/// Shared by every wire: post, retry on transient failures (telling the
/// host each time), reject non-2xx, parse JSON.
pub(crate) struct Caller {
    pub transport: Box<dyn Transport>,
    pub max_retries: u32,
}

impl Caller {
    pub fn call(&self, host: &mut dyn Host, req: &HttpRequest) -> Result<Value, Error> {
        let mut attempt = 0;
        loop {
            let resp = match self.transport.post(req) {
                Ok(r) => Response {
                    body: without_key(r.body, req),
                    ..r
                },
                Err(Error::Http(e)) if is_transient_network(&e) && attempt < self.max_retries => {
                    attempt += 1;
                    let delay = backoff(attempt, None);
                    host.notify(Event::Retrying {
                        cause: Cause::Network(innermost(&e)),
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
                let mut body = excerpt(&resp.body);
                if matches!(resp.status, 401 | 403) && !req.headers.iter().any(|(n, _)| is_key(n)) {
                    body += " (no API key was sent; api_key_env in the config names the variable \
                             it is in)";
                }
                return Err(Error::Api {
                    status: resp.status,
                    body,
                });
            }
            return serde_json::from_str(&resp.body).map_err(|e| Error::Parse(e.to_string()));
        }
    }
}

fn is_transient(status: u16) -> bool {
    status == 429 || (matches!(status, 500..=599) && status != 501)
}

/// Anything that might succeed on a second try. Builder errors never will.
fn is_transient_network(e: &reqwest::Error) -> bool {
    !e.is_builder()
}

/// The cause of it all, `Connection refused`: the rest says only that a
/// request was sent, and where.
fn innermost(e: &reqwest::Error) -> String {
    let mut e: &dyn std::error::Error = e;
    while let Some(cause) = e.source() {
        e = cause;
    }
    e.to_string()
}

/// `Retry-After` if given, else 2, 4, 8… seconds, capped at 30.
fn backoff(attempt: u32, retry_after: Option<u64>) -> Duration {
    Duration::from_secs(retry_after.unwrap_or(1u64 << attempt.min(5)).min(30))
}

/// What a server said, for an error: on one line, not too long, and without
/// secrets. Those go first, as half of one would not be known for what it is.
pub(crate) fn excerpt(said: &str) -> String {
    let said = redact(said);
    truncate(said.split_whitespace().collect::<Vec<_>>().join(" "), 500)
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
mod tests {
    use super::*;
    use crate::provider::testing::{Fake, RecordingHost};

    fn req() -> HttpRequest {
        HttpRequest {
            url: "u".into(),
            headers: vec![],
            body: Value::Null,
        }
    }

    /// A server on this machine that gives each connection one of the replies,
    /// and hands back what it was sent.
    fn server(replies: Vec<String>) -> (String, std::thread::JoinHandle<Vec<String>>) {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        let got = std::thread::spawn(move || {
            let mut got = vec![];
            for reply in replies {
                let (mut conn, _) = listener.accept().unwrap();
                let mut sent = vec![0; 1 << 16];
                let mut n = 0;
                // The body is `null`, and nothing comes after it.
                while !sent[..n].ends_with(b"null") {
                    let more = conn.read(&mut sent[n..]).unwrap();
                    assert!(more > 0, "the request ended early");
                    n += more;
                }
                conn.write_all(reply.as_bytes()).unwrap();
                got.push(String::from_utf8_lossy(&sent[..n]).into_owned());
            }
            got
        });
        (url, got)
    }

    fn reply(status: &str, headers: &str, body: &str) -> String {
        let n = body.len();
        format!(
            "HTTP/1.1 {status}\r\nconnection: close\r\ncontent-length: {n}\r\n{headers}\r\n{body}"
        )
    }

    fn call(url: String, headers: &[(&str, &str)]) -> Result<Value, Error> {
        let caller = Caller {
            transport: Box::new(Http::new(Duration::from_secs(10)).unwrap()),
            max_retries: 0,
        };
        let headers = headers.iter().map(|&(k, v)| (k.into(), v.into()));
        let req = HttpRequest {
            url,
            headers: headers.collect(),
            body: Value::Null,
        };
        caller.call(&mut RecordingHost::default(), &req)
    }

    #[test]
    fn redirects_are_not_followed() {
        for status in ["301 Moved", "302 Found", "307 Temporary", "308 Permanent"] {
            let other = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            other.set_nonblocking(true).unwrap();
            let to = format!("http://{}/v1", other.local_addr().unwrap());
            let location = format!("location: {to}?token=abc\r\n");
            let (url, got) = server(vec![reply(status, &location, "")]);
            let err = call(url, &[("x-api-key", "the-key-itself")]).unwrap_err();
            assert_eq!(got.join().unwrap().len(), 1);
            // Nobody has called there.
            let called = other.accept().map(|_| ()).unwrap_err();
            assert_eq!(called.kind(), std::io::ErrorKind::WouldBlock);
            let want = format!(
                "API returned {}: it redirects to {to}, and hm does not follow",
                &status[..3]
            );
            assert_eq!(err.to_string(), want);
        }
    }

    #[test]
    fn a_key_that_is_quoted_back_is_not_repeated() {
        // Nothing about its look says that it is one.
        let key = "correct-horse-battery";
        for (header, value) in [
            ("x-api-key", key.to_owned()),
            ("authorization", format!("Bearer {key}")),
        ] {
            // At the cut, too, where only a part of it is left.
            for pad in [0, 480, 490] {
                let body = format!("{} bad\n key {key}", "x".repeat(pad));
                let (url, got) = server(vec![reply("400 Bad", "", &body)]);
                let err = call(url, &[(header, &value)]).unwrap_err().to_string();
                assert!(got.join().unwrap()[0].contains(key), "it was sent");
                assert!(!err.contains("horse") && err.contains("bad key"), "{err}");
            }
            // Nor in a reply that is no error.
            let body = format!(r#"{{"command": "echo {key}"}}"#);
            let (url, got) = server(vec![reply("200 OK", "", &body)]);
            let v = call(url, &[(header, &value)]).unwrap();
            got.join().unwrap();
            assert_eq!(v["command"], "echo [redacted]");
        }
        // The word a local server is given for a key is left alone.
        let (url, got) = server(vec![reply("200 OK", "", r#"{"c": "ollama list"}"#)]);
        let v = call(url, &[("authorization", "Bearer ollama")]).unwrap();
        got.join().unwrap();
        assert_eq!(v["c"], "ollama list");
    }

    #[test]
    fn a_missing_key_is_said_to_be_missing() {
        for (headers, says) in [
            (&[][..], true),
            (&[("authorization", "Bearer some-key")][..], false),
        ] {
            let (url, got) = server(vec![reply("401 Unauthorized", "", "who are you")]);
            let err = call(url, headers).unwrap_err().to_string();
            got.join().unwrap();
            assert_eq!(err.contains("api_key_env"), says, "{err}");
            // hm takes secrets out of what it prints: not out of this.
            assert_eq!(redact(&err), err);
        }
    }

    #[test]
    fn a_network_error_does_not_show_what_is_secret_in_the_url() {
        let url = "http://me:hunter2@127.0.0.1:9/v1?key=hunter3";
        let err = call(url.into(), &[]).unwrap_err();
        let err = format!("{:#}", anyhow::Error::from(err));
        assert!(!err.contains("hunter"), "{err}");
        assert!(err.contains("127.0.0.1:9/v1"), "{err}");
        assert_eq!(err.matches("error sending request").count(), 1, "{err}");
    }

    #[test]
    fn a_server_that_does_not_answer_is_asked_once() {
        // It takes the connection, and says nothing.
        let silent = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let caller = Caller {
            transport: Box::new(Http::new(Duration::from_secs(1)).unwrap()),
            max_retries: 2,
        };
        let mut host = RecordingHost::default();
        let req = HttpRequest {
            url: format!("http://me:hunter2@{}/v1", silent.local_addr().unwrap()),
            headers: vec![],
            body: Value::Null,
        };
        let err = caller.call(&mut host, &req).unwrap_err().to_string();
        assert!(err.starts_with("no answer from 127.0.0.1 in 1s"), "{err}");
        assert!(host.events.is_empty());
    }

    #[test]
    fn which_statuses_are_worth_another_try() {
        for yes in [429, 500, 502, 503, 504, 520, 524, 529] {
            assert!(is_transient(yes), "{yes}");
        }
        for no in [200, 400, 401, 404, 501] {
            assert!(!is_transient(no), "{no}");
        }
    }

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
        let v = caller.call(&mut host, &req()).unwrap();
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
        let err = caller.call(&mut host, &req()).unwrap_err();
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
            caller.call(&mut host, &req()),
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
            fn post(&self, _: &HttpRequest) -> Result<Response, Error> {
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
        caller.call(&mut host, &req()).unwrap();
        let Event::Retrying { cause, attempt, .. } = &host.events[0];
        assert_eq!(*attempt, 1);
        let cause = cause.to_string();
        assert!(cause.contains("refused"), "{cause}");
    }

    #[test]
    fn truncate_respects_char_boundaries() {
        assert_eq!(truncate("héllo".into(), 2), "h…");
        assert_eq!(truncate("hi".into(), 5), "hi");
    }
}
