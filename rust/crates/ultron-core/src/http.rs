//! HTTP in one place (Python: `ultron/core/http.py`), with the rule from the 12 Dec 2026 bug report built in:
//!
//! * a **safe** request (GET, HEAD, OPTIONS, or one the caller marks safe, like a report download sent as a POST)
//!   is sent again after any passing failure: a dropped connection, a timeout, a 5xx answer or a 429;
//! * a request that **changes something** (creates a ticket, posts a claim, pushes stock) is sent again **only when
//!   it provably never reached the server**: the connection was never made. After a read timeout, a dropped
//!   connection or a 5xx answer the server may already have acted on it, and a second send would make a duplicate.
//!
//! [`Request::send`] is the one way to send with retries; [`resend_on`] is the rule itself, kept separate so a
//! portal client that needs its own loop (OMSGuru's halving list) applies the same rule.

use std::time::Duration;

use reqwest::Method;
use reqwest::blocking::{Client, RequestBuilder, Response};

use crate::retry::{Policy, retry};

/// Methods that change nothing on the server (RFC 9110 safe methods).
pub const SAFE_METHODS: [&str; 3] = ["GET", "HEAD", "OPTIONS"];

/// A reusable client: connection pool, cookies kept between calls, redirects followed (as Python's), a default
/// timeout for every call.
pub fn client(timeout: Duration) -> reqwest::Result<Client> {
    Client::builder()
        .timeout(timeout)
        .cookie_store(true)
        .redirect(reqwest::redirect::Policy::limited(10))
        .build()
}

/// Whether sending the request twice is harmless: `safe` when the caller says so, else by its method.
pub fn is_safe(method: &Method, safe: Option<bool>) -> bool {
    safe.unwrap_or_else(|| SAFE_METHODS.contains(&method.as_str()))
}

/// Whether this failure proves the request never reached the server: no connection was made, so nothing was sent.
pub fn not_sent(err: &reqwest::Error) -> bool {
    err.is_connect()
}

/// Whether this failure is worth sending the request again for: any passing failure for a safe request, only a
/// never-sent one for a request that changes something.
pub fn resend_on(err: &reqwest::Error, safe: bool) -> bool {
    if safe {
        err.is_connect() || err.is_timeout() || err.is_request() || err.is_body()
    } else {
        not_sent(err)
    }
}

/// An answer that says "try again later": a 5xx or 429. Only a safe request is sent again for one.
pub fn passing_status(status: reqwest::StatusCode) -> bool {
    status.is_server_error() || status == reqwest::StatusCode::TOO_MANY_REQUESTS
}

/// Why a request failed after its retries.
#[derive(Debug, thiserror::Error)]
pub enum HttpError {
    #[error("{0}")]
    Transport(#[from] reqwest::Error),
    #[error("HTTP {status}: {body}")]
    Status { status: u16, body: String },
}

impl HttpError {
    fn worth_another_try(&self, safe: bool) -> bool {
        match self {
            HttpError::Transport(e) => resend_on(e, safe),
            HttpError::Status { status, .. } => {
                safe && reqwest::StatusCode::from_u16(*status)
                    .map(passing_status)
                    .unwrap_or(false)
            }
        }
    }
}

/// One request with its retry policy. `build` adds the query, headers and body each time it is sent.
pub struct Request<'a, F: Fn(RequestBuilder) -> RequestBuilder> {
    pub client: &'a Client,
    pub method: Method,
    pub url: &'a str,
    pub safe: Option<bool>,
    pub policy: Policy,
    pub build: F,
}

impl<F: Fn(RequestBuilder) -> RequestBuilder> Request<'_, F> {
    /// Sends it, again only as the module rule allows. A passing status (5xx, 429) on the last try, or on a request
    /// that changes something, comes back as [`HttpError::Status`]; any other status is the caller's to judge.
    pub fn send(&self) -> Result<Response, HttpError> {
        let safe = is_safe(&self.method, self.safe);
        let what = format!("{} {}", self.method, short(self.url));
        retry(
            &self.policy,
            &what,
            |e: &HttpError| e.worth_another_try(safe),
            || {
                let r = (self.build)(self.client.request(self.method.clone(), self.url)).send()?;
                if passing_status(r.status()) {
                    let status = r.status().as_u16();
                    let body: String = r.text().unwrap_or_default().chars().take(300).collect();
                    return Err(HttpError::Status { status, body });
                }
                Ok(r)
            },
        )
    }
}

/// The URL without its query, at most 80 characters, for logs (a query can hold ids).
pub fn short(url: &str) -> String {
    let base = url.split('?').next().unwrap_or(url);
    let n = base.chars().count();
    if n > 80 {
        base.chars().skip(n - 80).collect()
    } else {
        base.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A server that answers every request with `status` and counts them.
    fn server(status: u16) -> (String, Arc<AtomicU32>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/x", listener.local_addr().expect("addr"));
        let hits = Arc::new(AtomicU32::new(0));
        let count = hits.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { continue };
                let mut buf = [0u8; 4096];
                let _ = s.read(&mut buf);
                count.fetch_add(1, Ordering::SeqCst);
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\ncontent-length: 2\r\nconnection: close\r\n\r\nno"
                );
            }
        });
        (url, hits)
    }

    fn send(url: &str, method: Method, safe: Option<bool>) -> Result<Response, HttpError> {
        let c = client(Duration::from_secs(5)).expect("client");
        Request {
            client: &c,
            method,
            url,
            safe,
            policy: Policy::backoff(3, 0.0, 0.0),
            build: |b| b,
        }
        .send()
    }

    #[test]
    fn safe_methods() {
        assert!(is_safe(&Method::GET, None));
        assert!(!is_safe(&Method::POST, None));
        assert!(is_safe(&Method::POST, Some(true)));
    }

    #[test]
    fn a_get_is_tried_again_after_a_5xx() {
        let (url, hits) = server(502);
        assert!(matches!(
            send(&url, Method::GET, None),
            Err(HttpError::Status { status: 502, .. })
        ));
        assert_eq!(hits.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn a_post_is_sent_once_after_a_5xx() {
        let (url, hits) = server(503);
        assert!(send(&url, Method::POST, None).is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_post_marked_safe_is_tried_again() {
        let (url, hits) = server(500);
        assert!(send(&url, Method::POST, Some(true)).is_err());
        assert_eq!(hits.load(Ordering::SeqCst), 3);
    }

    #[test]
    fn other_statuses_are_the_callers() {
        let (url, hits) = server(404);
        let r = send(&url, Method::GET, None).expect("answer");
        assert_eq!(r.status().as_u16(), 404);
        assert_eq!(hits.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn a_post_that_never_connected_is_sent_again() {
        // nothing listens on this port: every try fails before anything is sent
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let url = format!("http://{}/x", listener.local_addr().expect("addr"));
        drop(listener);
        let err = send(&url, Method::POST, None).expect_err("no server");
        match err {
            HttpError::Transport(e) => assert!(not_sent(&e)),
            other => panic!("unexpected {other}"),
        }
    }
}
