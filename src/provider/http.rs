//! The one place HTTP happens, behind [`Transport`] so the conversation can be
//! tested without it, and the retry policy around it.

use std::time::Duration;

use serde_json::Value;

use crate::provider::{Cause, Error, Event, Host};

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
    fn post(&self, req: &HttpRequest) -> Result<Response, Error> {
        let mut out = self.client.post(&req.url).json(&req.body);
        for (k, v) in &req.headers {
            out = out.header(k, v);
        }
        let resp = out.send()?;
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

pub(crate) fn truncate(mut s: String, max: usize) -> String {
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
