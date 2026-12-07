//! Real HTTP/HTTPS fetcher backed by ureq + rustls.
//!
//! TLS certificate validation is always on (ureq/rustls defaults). Redirects
//! are followed manually so the engine's [`RedirectPolicy`] is enforced and the
//! final URL is known. Cookies belong to the engine's `CookieJar`: this fetcher
//! only relays through the [`HopJar`] it is given — storing each hop's
//! `set-cookie` against the URL that sent it, and asking for the next hop's
//! cookie header — so a session set on a redirect is sent on where it goes.
//!
//! A 4xx/5xx is a response, not a transport error: its status, headers and body
//! reach the engine, because a page's own 404 or a login form on a 401 is
//! something a browser has to render.
//!
//! Identity headers (`Origin`, `Referer`) come from [`FetchRequest`]; the page
//! can never set them.

use std::time::Duration;

use crate::fetcher::{FetchError, FetchRequest, Fetcher, HopJar, Method, RedirectPolicy};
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
            // Status codes are answers: keeping them out of the error path is
            // what lets an error page (or a 401 carrying a form) be rendered
            // instead of being replaced by an empty body.
            .http_status_as_error(false)
            // Redirects are followed here, not inside the client: this loop is
            // the one that enforces the engine's policy, knows each hop's URL
            // (the final one resolves relative URLs, and is where a cookie is
            // stored) and can report the cookies the hops set.
            .max_redirects(0)
            .build();
        UreqFetcher {
            agent: config.new_agent(),
        }
    }

    /// Shared implementation: fetch `url`, adding `extra` headers to every hop.
    ///
    /// What a redirect does to the request depends on its status, as in a
    /// browser: `307`/`308` re-send it as it was; `303` asks for a `get`; and
    /// `301`/`302` turn only a `post` into a bodyless `get` — a `put`, `patch`
    /// or `delete` keeps its method and its body.
    ///
    /// Returns the final response and every hop's `Set-Cookie` with the URL that
    /// answered it, in arrival order. With a `jar`, each hop's cookies are
    /// stored as they arrive and the next hop's `cookie` header comes from it.
    fn fetch_with(
        &self,
        url: &str,
        policy: RedirectPolicy,
        extra: &[(String, String)],
        method: Method,
        body: Option<&[u8]>,
        jar: Option<&dyn HopJar>,
    ) -> Result<(Response, Vec<(String, String)>), FetchError> {
        let mut current = url.to_string();
        let mut method = method;
        let mut body = body;
        let mut hops = 0;
        let mut set_cookies: Vec<(String, String)> = Vec::new();
        // Whether a redirect took the body away (a `post` turned into a `get`).
        // Only then does the submission's content type leave with it: a request
        // that never had a body keeps whatever the page chose to send.
        let mut dropped_body = false;
        loop {
            let parsed = url::Url::parse(&current).map_err(|e| FetchError::BadUrl(e.to_string()))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(FetchError::UnsupportedScheme(parsed.scheme().to_string()));
            }
            const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
            const ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
            const ACCEPT_LANG: &str = "fr-FR,fr;q=0.9,en;q=0.8";
            // ureq's builders are distinct types per method, so the header setup
            // is spelled out for each. With a jar, it answers for `current`: a
            // redirect may have set a cookie on the way here, or moved to a host
            // that must not receive the one the first hop carried.
            let hop_cookie: Option<String> = jar.and_then(|jar| jar.header(&current));
            let hop_headers: Vec<(&str, &str)> = extra
                .iter()
                .filter(|(name, _)| jar.is_none() || !name.eq_ignore_ascii_case("cookie"))
                .filter(|(name, _)| !dropped_body || !name.eq_ignore_ascii_case("content-type"))
                .map(|(name, value)| (name.as_str(), value.as_str()))
                .chain(hop_cookie.iter().map(|c| ("cookie", c.as_str())))
                .collect();
            macro_rules! call {
                ($builder:expr) => {{
                    let mut request = $builder;
                    for (name, value) in &hop_headers {
                        request = request.header(*name, *value);
                    }
                    request.call()
                }};
            }
            macro_rules! send {
                ($builder:expr) => {{
                    let mut request = $builder;
                    for (name, value) in &hop_headers {
                        request = request.header(*name, *value);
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
                    for (name, value) in &hop_headers {
                        builder = builder.header(*name, *value);
                    }
                    match builder.body(()) {
                        Ok(request) => self.agent.run(request),
                        Err(e) => return Err(FetchError::Transport(e.to_string())),
                    }
                }
            };
            let http_resp = match http_resp {
                Ok(r) => r,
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

            // A cookie belongs to the URL that answered, and any hop may answer
            // with one: read them here, before a redirect moves `current` on.
            // The jar stores them at once, so the next hop can carry them.
            for (name, value) in &headers {
                if name.eq_ignore_ascii_case("set-cookie") {
                    set_cookies.push((current.clone(), value.clone()));
                    if let Some(jar) = jar {
                        jar.store(value, &current);
                    }
                }
            }

            let location = http_resp
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .map(|s| s.to_string());

            // Only the statuses that mean "ask somewhere else" are followed;
            // `300`/`304` are answers in their own right, and a `304` without a
            // cache to consult is still a response, never a transport failure.
            if matches!(status, 301 | 302 | 303 | 307 | 308) {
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
                // `307`/`308` re-send the request as it was; `303` asks for a
                // `get` (`head` stays `head`); `301`/`302` follow the browser
                // rule and change only a `post` into a bodyless `get`.
                let keeps_request = status == 307
                    || status == 308
                    || (matches!(status, 301 | 302) && method != Method::Post)
                    || (status == 303 && method == Method::Head);
                if !keeps_request {
                    method = Method::Get;
                    dropped_body = body.is_some();
                    body = None;
                }
                continue;
            }

            // Read the body.
            let mut body = Vec::new();
            http_resp
                .into_body()
                .into_reader()
                .read_to_end(&mut body)
                .map_err(|e| FetchError::Transport(e.to_string()))?;

            return Ok((
                Response {
                    status,
                    url: current,
                    headers,
                    body,
                },
                set_cookies,
            ));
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
        Ok(self.fetch_with(url, policy, &[], Method::Get, None, None)?.0)
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        Ok(self
            .fetch_with(
                &req.url,
                req.policy,
                &req.headers(),
                req.method,
                req.body.as_deref(),
                None,
            )?
            .0)
    }

    fn fetch_chain(
        &self,
        req: &FetchRequest,
    ) -> Result<(Response, Vec<(String, String)>), FetchError> {
        self.fetch_with(
            &req.url,
            req.policy,
            &req.headers(),
            req.method,
            req.body.as_deref(),
            None,
        )
    }

    /// The chain keeps the jar current hop by hop: what a hop sets is stored
    /// before the next request is built, and the next request carries whatever
    /// the jar holds for its own URL.
    fn fetch_chain_with_jar(
        &self,
        req: &FetchRequest,
        jar: &dyn HopJar,
    ) -> Result<Response, FetchError> {
        Ok(self
            .fetch_with(
                &req.url,
                req.policy,
                &req.headers(),
                req.method,
                req.body.as_deref(),
                Some(jar),
            )?
            .0)
    }
}

use std::io::Read as _;
