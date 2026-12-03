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

use crate::fetcher::{FetchError, FetchRequest, Fetcher, Method, RedirectPolicy};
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
    /// A redirect after a `post` becomes a `get` with no body, as in a browser.
    fn fetch_with(
        &self,
        url: &str,
        policy: RedirectPolicy,
        extra: &[(String, String)],
        method: Method,
        body: Option<&[u8]>,
    ) -> Result<Response, FetchError> {
        let mut current = url.to_string();
        let mut method = method;
        let mut body = body;
        let mut hops = 0;
        loop {
            let parsed = url::Url::parse(&current).map_err(|e| FetchError::BadUrl(e.to_string()))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(FetchError::UnsupportedScheme(parsed.scheme().to_string()));
            }
            // `get` and `post` builders are different types in ureq, so the
            // header setup is spelled out for each.
            const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
            const ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
            const ACCEPT_LANG: &str = "fr-FR,fr;q=0.9,en;q=0.8";
            // ureq's builders are distinct types per method, so the header setup
            // is spelled out for each. `OPTIONS` (a CORS preflight) is not
            // available here: an engine-level preflight over the real client is
            // refused rather than silently sent as something else.
            macro_rules! call {
                ($builder:expr) => {{
                    let mut request = $builder;
                    for (name, value) in extra {
                        request = request.header(name, value);
                    }
                    request.call()
                }};
            }
            macro_rules! send {
                ($builder:expr) => {{
                    let mut request = $builder;
                    for (name, value) in extra {
                        request = request.header(name, value);
                    }
                    request.send(body.unwrap_or(&[]))
                }};
            }
            let http_resp = match method {
                Method::Get => call!(self
                    .agent
                    .get(current.clone())
                    .header("user-agent", UA)
                    .header("accept", ACCEPT)
                    .header("accept-language", ACCEPT_LANG)),
                Method::Head => call!(self
                    .agent
                    .head(current.clone())
                    .header("user-agent", UA)
                    .header("accept", ACCEPT)
                    .header("accept-language", ACCEPT_LANG)),
                Method::Post => send!(self
                    .agent
                    .post(current.clone())
                    .header("user-agent", UA)
                    .header("accept", ACCEPT)
                    .header("accept-language", ACCEPT_LANG)),
                Method::Put => send!(self
                    .agent
                    .put(current.clone())
                    .header("user-agent", UA)
                    .header("accept", ACCEPT)
                    .header("accept-language", ACCEPT_LANG)),
                Method::Delete => call!(self
                    .agent
                    .delete(current.clone())
                    .header("user-agent", UA)
                    .header("accept", ACCEPT)
                    .header("accept-language", ACCEPT_LANG)),
                Method::Patch => send!(self
                    .agent
                    .patch(current.clone())
                    .header("user-agent", UA)
                    .header("accept", ACCEPT)
                    .header("accept-language", ACCEPT_LANG)),
                Method::Options => {
                    // ureq has no `options` builder: the preflight is assembled
                    // from its `http` types, the only way to send it over the
                    // real client. A failure here fails closed (the caller treats
                    // it as a refused preflight).
                    let mut builder = ureq::http::Request::builder()
                        .method("OPTIONS")
                        .uri(current.as_str())
                        .header("user-agent", UA)
                        .header("accept", ACCEPT)
                        .header("accept-language", ACCEPT_LANG);
                    for (name, value) in extra {
                        builder = builder.header(name, value);
                    }
                    match builder.body(()) {
                        Ok(request) => self.agent.run(request),
                        Err(e) => return Err(FetchError::Transport(e.to_string())),
                    }
                }
            };
            let http_resp = match http_resp {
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
                // Follow-up hops after a submission are plain GETs.
                method = Method::Get;
                body = None;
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
        self.fetch_with(url, policy, &[], Method::Get, None)
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.fetch_with(
            &req.url,
            req.policy,
            &req.headers(),
            req.method,
            req.body.as_deref(),
        )
    }
}

use std::io::Read as _;
