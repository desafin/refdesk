//! [`HttpFetch`]: the only code of refdesk that connects to the internet (rule R-12,
//! `docs/ARCHITECTURE.md` §4.19). It is called for a model download the user agreed to and for
//! nothing else.
//!
//! * HTTPS only, including every redirect (Hugging Face sends the file from its CDN); up to 10
//!   redirects. TLS is rustls with the `webpki-roots` certificates ureq is built with.
//! * A proxy from the environment as ureq reads it: `ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`
//!   (and their lowercase forms), with `NO_PROXY`. Windows' own proxy setting (Internet
//!   Options) is not read.
//! * 15 s to resolve and to connect, 60 s for each read; no limit for the whole transfer.

use std::time::Duration;

use super::{DownloadError, Fetch, FetchResponse};

/// Time to resolve the host name, and again to connect.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Time one read of the answer may wait.
const READ_TIMEOUT: Duration = Duration::from_secs(60);
/// Redirects followed.
const MAX_REDIRECTS: u32 = 10;

/// Fetches over HTTPS with ureq.
pub struct HttpFetch {
    agent: ureq::Agent,
}

impl Default for HttpFetch {
    fn default() -> HttpFetch {
        HttpFetch::new()
    }
}

impl HttpFetch {
    /// HTTPS only, the proxy of the environment.
    pub fn new() -> HttpFetch {
        HttpFetch::with(true, ureq::Proxy::try_from_env())
    }

    /// Plain `http://` allowed and no proxy: for the tests' own server on `127.0.0.1`, whatever
    /// proxy the machine that runs them has set.
    #[cfg(test)]
    pub(crate) fn local() -> HttpFetch {
        HttpFetch::with(false, None)
    }

    fn with(https_only: bool, proxy: Option<ureq::Proxy>) -> HttpFetch {
        let config = ureq::Agent::config_builder()
            .https_only(https_only)
            .proxy(proxy)
            .http_status_as_error(false)
            .max_redirects(MAX_REDIRECTS)
            .user_agent(format!("refdesk/{}", env!("CARGO_PKG_VERSION")))
            .timeout_resolve(Some(CONNECT_TIMEOUT))
            .timeout_connect(Some(CONNECT_TIMEOUT))
            .timeout_per_read(Some(READ_TIMEOUT))
            .build();
        HttpFetch {
            agent: ureq::Agent::new_with_config(config),
        }
    }
}

impl Fetch for HttpFetch {
    fn get(&self, url: &str, from: u64) -> Result<FetchResponse, DownloadError> {
        let mut request = self.agent.get(url);
        if from > 0 {
            request = request.header("range", format!("bytes={from}-"));
        }
        let response = request.call().map_err(|e| network_error(&e))?;
        let status = response.status().as_u16();
        let range = response
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .and_then(parse_content_range);
        let body = response.into_body();
        let length = body.content_length();
        Ok(FetchResponse {
            status,
            length,
            range,
            body: Box::new(body.into_reader()),
        })
    }
}

/// `bytes <start>-<end>/<total>` (`total` may be `*`): the start and the total. Anything else,
/// including `bytes */<total>` (the form of a 416), is `None`.
pub(crate) fn parse_content_range(value: &str) -> Option<(u64, Option<u64>)> {
    let rest = value.trim().strip_prefix("bytes")?.trim_start();
    let (span, total) = rest.split_once('/')?;
    let (start, end) = span.trim().split_once('-')?;
    let (start, end): (u64, u64) = (start.trim().parse().ok()?, end.trim().parse().ok()?);
    if end < start {
        return None;
    }
    let total = match total.trim() {
        "*" => None,
        t => Some(t.parse().ok()?),
    };
    Some((start, total))
}

/// A failure before an answer came.
fn network_error(e: &ureq::Error) -> DownloadError {
    match e {
        ureq::Error::Timeout(_) => DownloadError::Network(format!("no answer in time ({e})")),
        other => DownloadError::Network(other.to_string()),
    }
}
