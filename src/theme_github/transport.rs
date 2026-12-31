//! The injectable HTTP boundary: [`HttpResponse`], the [`HttpTransport`]
//! trait, and the production [`UreqTransport`] (ureq). Moved verbatim
//! from the `theme_github` module root (issue #225, move-only split).

use std::error::Error as _;
use std::io::Read;
use std::time::Duration;

use super::GitHubError;
/// One raw HTTP response as seen by the fetch layer.
///
/// Every status is returned as `Ok` (including 3xx and 4xx/5xx); the fetch
/// layer classifies statuses via [`status_error`] and follows redirects
/// itself so every hop can be re-validated (REQ-009).
#[derive(Debug, Clone, PartialEq)]
pub struct HttpResponse {
    /// The HTTP status code.
    pub status: u16,
    /// The `Location` header of a redirect, when present.
    pub location: Option<String>,
    /// The `Retry-After` header in seconds, when present and numeric.
    pub retry_after: Option<u64>,
    /// The response body, already capped by the transport.
    pub body: Vec<u8>,
}

/// The injectable network boundary (design §4: "HTTP testability").
///
/// Implementations must:
/// - fetch the given URL once and return **every** status as `Ok`, including
///   3xx (with `location` set) and 4xx/5xx;
/// - enforce `max_bytes` while streaming the body ([`GitHubError::TooLarge`])
///   and the `timeout` budget ([`GitHubError::Timeout`]);
/// - map transport-level failures (DNS, connection, TLS) to
///   [`GitHubError::Network`].
///
/// URL validation (https + allowlist) happens in this module before every
/// call, so transports receive already-approved URLs.
pub trait HttpTransport: Send + Sync {
    /// Fetch `url`, aborting cleanly at `max_bytes` and `timeout`.
    fn get(
        &self,
        url: &str,
        max_bytes: usize,
        timeout: Duration,
    ) -> Result<HttpResponse, GitHubError>;
}

/// The production HTTPS transport (REQ-009). The only code in this module
/// that opens a socket; issue #149 wires it into the `Themes` picker, so it
/// stays `allow(dead_code)` until then.
///
/// Redirects are disabled at the agent level (`redirects(0)`) so every hop
/// comes back as a plain response for [`get_with_redirects`] to re-validate;
/// 4xx/5xx statuses are unwrapped from `ureq::Error::Status` and returned as
/// `Ok` so [`status_error`] stays the single classification point.
#[allow(dead_code)]
pub struct UreqTransport;

#[allow(dead_code)]
impl HttpTransport for UreqTransport {
    fn get(
        &self,
        url: &str,
        max_bytes: usize,
        timeout: Duration,
    ) -> Result<HttpResponse, GitHubError> {
        let agent = ureq::AgentBuilder::new()
            .timeout(timeout)
            .redirects(0)
            .build();
        let response = match agent.get(url).call() {
            Ok(response) => response,
            Err(ureq::Error::Status(_, response)) => response,
            Err(err) => return Err(classify_transport_error(err)),
        };
        let location = response
            .header("location")
            .map(|location| location.to_string());
        let retry_after = response
            .header("retry-after")
            .and_then(|value| value.trim().parse::<u64>().ok());
        let status = response.status();
        let body = read_capped(response.into_reader(), max_bytes)?;
        Ok(HttpResponse {
            status,
            location,
            retry_after,
            body,
        })
    }
}

/// Map a ureq transport failure onto the REQ-010 error vocabulary: ureq
/// surfaces timeouts as `ErrorKind::Io` with an `io::ErrorKind::TimedOut`
/// source; everything else is a network failure carrying ureq's message.
fn classify_transport_error(err: ureq::Error) -> GitHubError {
    match err {
        ureq::Error::Transport(transport) => {
            let timed_out = transport
                .source()
                .and_then(|source| source.downcast_ref::<std::io::Error>())
                .is_some_and(|io| io.kind() == std::io::ErrorKind::TimedOut);
            if timed_out {
                GitHubError::Timeout
            } else {
                GitHubError::Network(transport.message().unwrap_or("transport error").to_string())
            }
        }
        ureq::Error::Status(code, _) => GitHubError::Network(format!("HTTP {code}")),
    }
}

/// Stream `reader` to the end, aborting as soon as one byte past `max_bytes`
/// arrives (REQ-009 "streaming abort" — no unbounded buffering).
fn read_capped(mut reader: impl Read, max_bytes: usize) -> Result<Vec<u8>, GitHubError> {
    let mut body = Vec::new();
    reader
        .by_ref()
        .take(max_bytes.saturating_add(1) as u64)
        .read_to_end(&mut body)
        .map_err(|err| {
            if err.kind() == std::io::ErrorKind::TimedOut {
                GitHubError::Timeout
            } else {
                GitHubError::Network(format!("response body read failed: {err}"))
            }
        })?;
    if body.len() > max_bytes {
        return Err(GitHubError::TooLarge {
            limit_bytes: max_bytes,
        });
    }
    Ok(body)
}
