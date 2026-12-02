//! Real HTTP/HTTPS fetcher backed by ureq + rustls.
//!
//! TLS certificate validation is always on (ureq/rustls defaults). Redirects
//! are followed manually so the engine's [`RedirectPolicy`] is enforced and the
//! final URL is known. Cookies are handled by the engine's `CookieJar`, not
//! here, so this fetcher is stateless per call except for the connection pool.
//!
//! Identity headers (`Origin`, `Referer`) come from [`FetchRequest`]; the page
//! can never set them.

use std::time::Duration;

use crate::fetcher::{FetchError, FetchRequest, Fetcher, RedirectPolicy};
use crate::response::Response;

/// A ureq-backed fetcher. Cheap to clone (shares an agent/connection pool).
#[derive(Clone)]
pub struct UreqFetcher {
    agent: ureq::Agent,
}

impl UreqFetcher {
    /// Build a fetcher with a global timeout.
    pub fn new() -> Self {
        let config = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(30)))
            .build();
        UreqFetcher {
            agent: config.new_agent(),
        }
    }

    /// Shared implementation: fetch `url`, adding `extra` headers to every hop.
    fn fetch_with(
        &self,
        url: &str,
        policy: RedirectPolicy,
        extra: &[(String, String)],
    ) -> Result<Response, FetchError> {
        let mut current = url.to_string();
        let mut hops = 0;
        loop {
            let parsed = url::Url::parse(&current).map_err(|e| FetchError::BadUrl(e.to_string()))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(FetchError::UnsupportedScheme(parsed.scheme().to_string()));
            }
            let mut request = self
                .agent
                .get(current.clone())
                .header(
                    "user-agent",
                    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36",
                )
                .header("accept", "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8")
                .header("accept-language", "fr-FR,fr;q=0.9,en;q=0.8");
            for (name, value) in extra {
                request = request.header(name, value);
            }

            let http_resp = match request.call() {
                Ok(r) => r,
                Err(ureq::Error::StatusCode(code)) => {
                    // Surface 4xx/5xx as a response with that status.
                    return Ok(Response {
                        status: code,
                        url: current,
                        headers: Vec::new(),
                        body: Vec::new(),
                    });
                }
                Err(e) => return Err(FetchError::Transport(e.to_string())),
            };

            let status = http_resp.status().as_u16();
            let headers: Vec<(String, String)> = http_resp
                .headers()
                .iter()
                .map(|(name, value)| {
                    (name.to_string(), value.to_str().unwrap_or("").to_string())
                })
                .collect();

            let location = http_resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());

            if (300..400).contains(&status) {
                hops += 1;
                if hops > policy.max {
                    return Err(FetchError::TooManyRedirects);
                }
                let loc = location
                    .ok_or_else(|| FetchError::Transport("redirect without location".into()))?;
                let joined = parsed
                    .join(&loc)
                    .map(|u| u.to_string())
                    .unwrap_or(loc);
                current = joined;
                continue;
            }

            // Read the body.
            let mut body = Vec::new();
            http_resp
                .into_body()
                .into_reader()
                .read_to_end(&mut body)
                .map_err(|e| FetchError::Transport(e.to_string()))?;

            return Ok(Response {
                status,
                url: current,
                headers,
                body,
            });
        }
    }
}

impl Default for UreqFetcher {
    fn default() -> Self {
        Self::new()
    }
}

impl Fetcher for UreqFetcher {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_with(url, policy, &[])
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.fetch_with(&req.url, req.policy, &req.headers())
    }
}

use std::io::Read as _;
