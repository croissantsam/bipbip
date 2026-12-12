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
//! Time is spent from one budget per chain, not one per hop: a redirect target
//! only gets what the hops before it left, so a chain of slow hops cannot hold
//! a navigation for its length times the timeout.
//!
//! Identity headers (`Origin`, `Referer`) come from [`FetchRequest`]; the page
//! can never set them.

use std::collections::HashMap;
use std::io::Read;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::download::{self, DownloadReport};
use crate::fetcher::{FetchError, FetchRequest, Fetcher, HopJar, Method, RedirectPolicy};
use crate::response::Response;

/// How long a whole chain — every hop of it — has to finish.
const CHAIN_TIMEOUT: Duration = Duration::from_secs(30);

const UA: &str =
    "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0 Safari/537.36";
const ACCEPT: &str = "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8";
const ACCEPT_LANG: &str = "fr-FR,fr;q=0.9,en;q=0.8";

/// A response whose body is still arriving.
///
/// Streaming is for a body that has no useful end: an event stream, a download
/// of unknown length. A caller that wants the bytes in memory uses
/// [`Fetcher::fetch`].
pub struct StreamResponse {
    pub status: u16,
    pub url: String,
    pub headers: Vec<(String, String)>,
    /// `Send` because a page's event stream is read by a thread of its own
    /// while the page keeps running (ADR 0010's renderer does the same across
    /// the pipe, not here).
    reader: Box<dyn Read + Send>,
}

impl StreamResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(n, _)| n.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }

    /// The body, read as it arrives. Dropping it closes the connection.
    pub fn into_reader(self) -> Box<dyn Read + Send> {
        self.reader
    }
}

/// Whether the caller asked to stop this request.
///
/// Read between hops and between body chunks: a request that was cancelled
/// while it waited for an answer ends without waiting for the rest of it.
fn cancelled(cancel: Option<&std::sync::Arc<std::sync::atomic::AtomicBool>>) -> bool {
    cancel.is_some_and(|flag| flag.load(std::sync::atomic::Ordering::Relaxed))
}

/// Whether a chain that has already made its request has spent its budget.
///
/// The only thing a reader can report is an IO error, so this is what separates
/// a body that never arrived from a connection that broke while it did.
fn budget_spent(deadline: Option<Instant>) -> bool {
    deadline.is_some_and(|at| Instant::now() >= at)
}


/// A ureq-backed fetcher. Cheap to clone (shares an agent/connection pool).
#[derive(Clone)]
pub struct UreqFetcher {
    agent: ureq::Agent,
    /// The budget for one chain, shared by all its hops.
    chain_timeout: Duration,
    /// Hosts that asked for HTTPS only, shared by every clone: one transport is
    /// the browser's session, so a pin read on one page holds for the next.
    hsts: std::sync::Arc<std::sync::Mutex<crate::hsts::HstsStore>>,
    /// HTTP/2 over ALPN. Built with the fetcher, because which authorities
    /// answered `http/1.1` has to outlive one request.
    #[cfg(feature = "http2")]
    http2: std::sync::Arc<crate::http2::Http2Client>,
    /// HTTP/3, used only by a request that asked for it (`prefer_http3`).
    #[cfg(feature = "http3")]
    http3: std::sync::Arc<crate::http3::Http3Client>,
    /// The proxy every hop takes, if any. Kept so a setter can rebuild the
    /// agent without losing the choice.
    proxy: Option<ureq::Proxy>,
    /// An extra root the caller trusts, kept for the same reason.
    root_der: Option<Vec<u8>>,
    /// The DoH resolver in front of every transport, when one is configured.
    doh: Option<crate::doh::DohResolver>,
    /// Authorities that announced HTTP/3 with `Alt-Svc`, and when that
    /// announcement expires. Shared by clones, like the HSTS store: one
    /// transport is the browser's session, so a discovery made on one page
    /// holds for the next (ADR 0064).
    alt_svc: std::sync::Arc<std::sync::Mutex<HashMap<String, Instant>>>,
    /// Whether every hop leaves through a proxy (the standard proxy variables
    /// or `with_proxy`). The HTTP/2 and HTTP/3 transports dial the origin
    /// themselves, so a proxied fetcher keeps every hop on HTTP/1.1: a
    /// connection the proxy never saw would leave the network unproxied.
    proxied: bool,
}

/// The headers a browser adds on its own, before the caller's: the identity a
/// site sees over every transport.
#[cfg(feature = "http2")]
fn agent_headers() -> Vec<(String, String)> {
    vec![
        ("user-agent".to_string(), UA.to_string()),
        ("accept".to_string(), ACCEPT.to_string()),
        ("accept-language".to_string(), ACCEPT_LANG.to_string()),
    ]
}

/// One hop's answer when the transport read it whole.
///
/// HTTP/2 hands status, headers and body back at once. The HTTP/1.1 answer is
/// kept as a live response below, because a redirect's body must not be read.
struct WholeAnswer {
    status: u16,
    headers: Vec<(String, String)>,
    body: Vec<u8>,
}

impl UreqFetcher {
    /// Build a fetcher whose chains get 30 seconds in total.
    ///
    /// `SF_DOH` names a DoH endpoint (`https://…`) and makes every name go
    /// through it. `SF_DOH_ROOT` names a DER certificate to trust for that
    /// endpoint (a private resolver). A value that is not a usable endpoint is
    /// logged and the fetcher keeps the platform lookup: a typo in the
    /// environment must not leave the browser unable to open a page.
    pub fn new() -> Self {
        let fetcher = Self::with_chain_timeout(CHAIN_TIMEOUT);
        let endpoint = match std::env::var("SF_DOH") {
            Ok(value) if !value.trim().is_empty() => value.trim().to_string(),
            _ => return fetcher,
        };
        let root = match std::env::var("SF_DOH_ROOT") {
            Ok(path) if !path.trim().is_empty() => match std::fs::read(path.trim()) {
                Ok(der) => Some(der),
                Err(error) => {
                    tracing::warn!(%error, "SF_DOH_ROOT unreadable; the platform roots are used");
                    None
                }
            },
            _ => None,
        };
        let configured = match root {
            Some(der) => fetcher
                .clone()
                .with_doh_trusting_endpoint_root(&endpoint, der),
            None => fetcher.clone().with_doh(&endpoint),
        };
        match configured {
            Ok(configured) => configured,
            Err(error) => {
                tracing::warn!(%error, endpoint, "SF_DOH ignored");
                fetcher
            }
        }
    }

    /// Build a fetcher whose whole chain gets `timeout`.
    ///
    /// The budget is not per hop: ten redirects that each take four seconds
    /// would otherwise hold a navigation for forty. Each hop is left with what
    /// the deadline has not already spent, and the chain stops where it stands.
    ///
    /// A budget too long for the clock to represent is read as "no deadline"
    /// rather than as a panic: only a caller handing over something like
    /// `Duration::MAX` asks for that, and taking the engine down is no answer
    /// to it.
    pub fn with_chain_timeout(timeout: Duration) -> Self {
        Self::build(timeout, None, None, None)
            .expect("the default TLS roots build a client")
    }

    /// Build from the pieces a setter may change, so a setter rebuilds the
    /// agent and the transports together and none keeps a stale choice.
    fn build(
        timeout: Duration,
        proxy: Option<ureq::Proxy>,
        root_der: Option<Vec<u8>>,
        doh: Option<crate::doh::DohResolver>,
    ) -> Result<Self, FetchError> {
        let config = config_for(proxy.clone());
        let proxied = config.proxy().is_some();
        // With DoH, the HTTP/1.1 agent resolves through it: ureq hands the
        // socket the resolver's address and keeps the URI's name for `Host`
        // and TLS (ADR 0063).
        let agent = match &doh {
            Some(resolver) => ureq::Agent::with_parts(
                config,
                ureq::unversioned::transport::DefaultConnector::new(),
                resolver.clone(),
            ),
            None => config.new_agent(),
        };
        Ok(UreqFetcher {
            agent,
            chain_timeout: timeout,
            proxy,
            root_der: root_der.clone(),
            doh: doh.clone(),
            proxied,
            alt_svc: std::sync::Arc::new(std::sync::Mutex::new(HashMap::new())),
            hsts: std::sync::Arc::new(std::sync::Mutex::new(crate::hsts::HstsStore::new())),
            #[cfg(feature = "http2")]
            http2: std::sync::Arc::new(crate::http2::Http2Client::with_parts(
                root_der.clone(),
                doh.clone(),
            )?),
            #[cfg(feature = "http3")]
            http3: std::sync::Arc::new(crate::http3::Http3Client::with_parts(root_der, doh)?),
        })
    }

    /// Rebuild from the current choices.
    fn rebuilt(&self) -> Result<Self, FetchError> {
        Self::build(
            self.chain_timeout,
            self.proxy.clone(),
            self.root_der.clone(),
            self.doh.clone(),
        )
    }

    /// Send every hop through `proxy` (for example `http://127.0.0.1:8080`).
    ///
    /// Without this call the transport still reads the standard variables
    /// (`ALL_PROXY`, `HTTPS_PROXY`, `HTTP_PROXY`, and `NO_PROXY` for the hosts
    /// that stay direct), so a shell that sets one gets the same behaviour.
    /// This entry point is for a host or a test that owns the choice, and it
    /// does not depend on process-wide environment state.
    ///
    /// A proxied fetcher keeps every hop on HTTP/1.1: the HTTP/2 and HTTP/3
    /// transports open their own connection to the origin, which a proxy would
    /// not carry.
    pub fn with_proxy(mut self, url: &str) -> Result<Self, FetchError> {
        let proxy = ureq::Proxy::new(url)
            .map_err(|e| FetchError::Transport(format!("proxy {url}: {e}")))?;
        self.proxy = Some(proxy);
        self.rebuilt()
    }

    /// Whether every hop leaves through a proxy.
    pub fn uses_proxy(&self) -> bool {
        self.proxied
    }

    /// Resolve every name through the DoH endpoint `endpoint` (an `https://`
    /// URL), in front of all three transports.
    ///
    /// The socket goes to the address the endpoint answers; the `Host` header
    /// and the TLS name stay the origin's. A request to a name the endpoint
    /// does not know fails instead of falling back to the platform lookup: a
    /// silent fallback would put the name on the wire the caller asked to keep
    /// off it.
    pub fn with_doh(mut self, endpoint: &str) -> Result<Self, FetchError> {
        self.doh = Some(crate::doh::DohResolver::new(endpoint)?);
        self.rebuilt()
    }

    /// The same, also trusting `der` for the connection to the endpoint.
    ///
    /// Trust is replaced, not added: this is for a DoH endpoint the caller owns
    /// (a private server, or a loopback test). The default path trusts the
    /// platform roots.
    pub fn with_doh_trusting_endpoint_root(
        mut self,
        endpoint: &str,
        der: Vec<u8>,
    ) -> Result<Self, FetchError> {
        self.doh = Some(crate::doh::DohResolver::with_extra_root(endpoint, der)?);
        self.rebuilt()
    }

    /// Whether names are resolved through a DoH endpoint.
    pub fn uses_doh(&self) -> bool {
        self.doh.is_some()
    }

    /// Open `url` and hand back its head with the body still arriving.
    ///
    /// Redirects are not followed and no budget covers the body: a stream has
    /// no natural end, so its reader ends at the end of the body (or when it is
    /// dropped, which closes the connection). A body with no length — an event
    /// stream — is why this exists.
    ///
    /// A server that chose `h2` serves the stream over the same connection as
    /// the rest of the page ([`crate::Http2Client::open`]); only a proxied
    /// fetcher and an HTTP/1.1 authority reach the ureq path below.
    pub fn open(&self, url: &str) -> Result<StreamResponse, FetchError> {
        // The upgrade the in-memory path applies, so a stream or a download to
        // a pinned host never leaves in the clear either.
        let url = self.hsts_upgraded(url);
        let parsed = url::Url::parse(&url).map_err(|e| FetchError::BadUrl(e.to_string()))?;
        if !matches!(parsed.scheme(), "http" | "https") {
            return Err(FetchError::UnsupportedScheme(parsed.scheme().to_string()));
        }
        // The head has a deadline; the body has none, because an event stream
        // has no end to wait for and a download stops when its reader drops.
        #[cfg(feature = "http2")]
        if !self.proxied {
            let headers = agent_headers();
            if let Some(stream) = self.http2.open(&url, &headers, Some(self.chain_timeout))? {
                return Ok(StreamResponse {
                    status: stream.status,
                    url,
                    headers: stream.headers,
                    reader: stream.reader,
                });
            }
        }
        let mut request = self.agent.get(url.clone()).config().build();
        request = request.header("user-agent", UA);
        request = request.header("accept", ACCEPT);
        request = request.header("accept-language", ACCEPT_LANG);
        let response = request.call().map_err(|e| match e {
            ureq::Error::Timeout(_) => FetchError::Timeout,
            other => FetchError::Transport(other.to_string()),
        })?;
        let status = response.status().as_u16();
        let headers: Vec<(String, String)> = response
            .headers()
            .iter()
            .map(|(name, value)| (name.to_string(), value.to_str().unwrap_or("").to_string()))
            .collect();
        self.note_hsts(&url, &headers);
        Ok(StreamResponse {
            status,
            url,
            headers,
            reader: Box::new(response.into_body().into_reader()),
        })
    }

    /// Stream `url` into `path`, calling `progress` with the running total.
    pub fn download(
        &self,
        url: &str,
        path: &Path,
        progress: impl FnMut(u64),
    ) -> Result<DownloadReport, FetchError> {
        let response = self.open(url)?;
        if !(200..300).contains(&response.status) {
            return Err(FetchError::Transport(format!(
                "{url} answered {} to a download",
                response.status
            )));
        }
        download::download(response.into_reader(), path, progress)
            .map_err(|e| FetchError::Transport(e.to_string()))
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
        prefer_http3: bool,
        cancel: Option<&std::sync::Arc<std::sync::atomic::AtomicBool>>,
    ) -> Result<(Response, Vec<(String, String)>), FetchError> {
        // One deadline for the chain: what a hop may spend is what the earlier
        // hops left of it, so a chain cannot outlive its budget by multiplying
        // it by the number of redirects. `None` is a budget the clock cannot
        // reach, which is the same as having none.
        let deadline = Instant::now().checked_add(self.chain_timeout);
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
            let remaining = deadline.map(|at| at.saturating_duration_since(Instant::now()));
            if remaining.is_some_and(|left| left.is_zero()) {
                return Err(FetchError::Timeout);
            }
            // HSTS (RFC 6797): a host that answered over HTTPS with the header
            // is asked over HTTPS from then on, even when a link, a redirect or
            // a subresource names `http`. The upgrade happens before the scheme
            // check, so the plain URL is never sent in the clear.
            current = self.hsts_upgraded(&current);
            let parsed = url::Url::parse(&current).map_err(|e| FetchError::BadUrl(e.to_string()))?;
            if !matches!(parsed.scheme(), "http" | "https") {
                return Err(FetchError::UnsupportedScheme(parsed.scheme().to_string()));
            }
            // ureq's builders are distinct types per method, so the header setup
            // is spelled out for each. With a jar, it answers for `current`: a
            // redirect may have set a cookie on the way here, or moved to a host
            // that must not receive the one the first hop carried.
            // A page that navigated away stops its requests: end the chain
            // here rather than run it to a timeout.
            if cancelled(cancel) {
                return Err(FetchError::Cancelled);
            }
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
                    let mut request = $builder.config().timeout_global(remaining).build();
                    for (name, value) in &hop_headers {
                        request = request.header(*name, *value);
                    }
                    request.call()
                }};
            }
            macro_rules! send {
                ($builder:expr) => {{
                    let mut request = $builder.config().timeout_global(remaining).build();
                    for (name, value) in &hop_headers {
                        request = request.header(*name, *value);
                    }
                    request.send(body.unwrap_or(&[]))
                }};
            }
            // A server that offers `h2` is answered by the HTTP/2 transport; it
            // reports one hop whole, body and all. The loop below owns the
            // redirect, cookie and budget rules for both transports.
            //
            // HTTP/3 first, but only for a request that asked for it: a QUIC
            // handshake is a UDP attempt, and guessing one for every resource
            // would slow a site that has no QUIC path at all. A request with a
            // body stays on the transports that can send one: this HTTP/3 path
            // asks a question, and dropping a body to answer it over QUIC would
            // be worse than a slower hop.
            //
            // A request that did not ask for HTTP/3 still tries it on an
            // authority whose answer announced it with `Alt-Svc`: that is the
            // standard way a site tells a browser QUIC is worth a try.
            let announced_h3 = self.alt_svc_h3(&current);
            #[cfg(feature = "http3")]
            let whole = if !self.proxied && (prefer_http3 || announced_h3) && body.is_none() {
                self.http3_hop(&current, method, &hop_headers, remaining)?
            } else {
                None
            };
            #[cfg(not(feature = "http3"))]
            let whole: Option<WholeAnswer> = {
                // Without the transport, neither flag can be acted on.
                let _ = (prefer_http3, announced_h3);
                None
            };
            // A proxied fetcher never takes the HTTP/2 path: that transport
            // dials the origin itself, and the hop would leave the proxy's
            // back. HTTP/1.1 is the one form every proxy carries.
            let whole = if whole.is_some() || self.proxied {
                whole
            } else {
                self.whole_hop(&current, method, &hop_headers, body, remaining)?
            };
            let http_resp = if whole.is_some() {
                None
            } else {
                let sent = match method {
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
                    Method::Options => call!(self
                        .agent
                        .options(current.as_str())
                        .header("user-agent", UA)
                        .header("accept", ACCEPT)
                        .header("accept-language", ACCEPT_LANG)),
                };
                match sent {
                    Ok(r) => Some(r),
                    Err(ureq::Error::Timeout(_)) => return Err(FetchError::Timeout),
                    Err(e) => return Err(FetchError::Transport(e.to_string())),
                }
            };

            let (status, headers): (u16, Vec<(String, String)>) = match &whole {
                Some(answer) => (answer.status, answer.headers.clone()),
                None => {
                    // Only taken when the HTTP/2 transport did not answer, so
                    // the HTTP/1.1 response is the one in hand.
                    let resp = http_resp
                        .as_ref()
                        .ok_or_else(|| FetchError::Transport("no transport answered".into()))?;
                    let status = resp.status().as_u16();
                    let headers = resp
                        .headers()
                        .iter()
                        .map(|(name, value)| {
                            (name.to_string(), value.to_str().unwrap_or("").to_string())
                        })
                        .collect();
                    (status, headers)
                }
            };

            // Any hop that answered over HTTPS with the header pins its host:
            // a redirect's answer counts as much as the document's.
            self.note_hsts(&current, &headers);
            // The same for `Alt-Svc`: an HTTPS answer that names `h3` makes the
            // next request to this authority try QUIC first.
            self.note_alt_svc(&current, &headers);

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

            let location = headers
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case("location"))
                .map(|(_, value)| value.clone());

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

            // Read the body. Once the headers are in, ureq reports an expired
            // budget as a plain IO error, like any other read failure: what
            // tells the two apart is the clock, and a chain whose budget is
            // spent ran out of time rather than meeting a broken connection.
            // HTTP/2 hands the body over with the headers, so it is only the
            // HTTP/1.1 response that has anything left to read here.
            let body = match whole {
                Some(answer) => answer.body,
                None => {
                    let mut reader = http_resp
                        .ok_or_else(|| FetchError::Transport("no transport answered".into()))?
                        .into_body()
                        .into_reader();
                    let mut body = Vec::new();
                    let mut chunk = vec![0u8; 64 * 1024];
                    loop {
                        // A body can take a long time: the flag is read between
                        // chunks, so a cancel does not wait for the last byte.
                        if cancelled(cancel) {
                            return Err(FetchError::Cancelled);
                        }
                        match reader.read(&mut chunk) {
                            Ok(0) => break,
                            Ok(n) => body.extend_from_slice(&chunk[..n]),
                            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                            Err(e) => {
                                return Err(
                                    if matches!(e.kind(), std::io::ErrorKind::TimedOut)
                                        || budget_spent(deadline)
                                    {
                                        FetchError::Timeout
                                    } else {
                                        FetchError::Transport(e.to_string())
                                    },
                                )
                            }
                        }
                    }
                    body
                }
            };

            // gzip and brotli were decoded by the HTTP/1.1 client itself; zstd
            // was not, and the HTTP/2 transport hands its body over raw. One
            // call here covers both transports, and a body that does not
            // decode is an error rather than an empty document.
            let mut headers = headers;
            let body = crate::encoding::decode_zstd(&mut headers, body)?;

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

#[cfg(feature = "http2")]
impl UreqFetcher {
    /// Also trust `der` (an enterprise root, or a test server).
    ///
    /// Trust is added, never relaxed: an unknown certificate still fails, and
    /// the ALPN list keeps offering `h2` before `http/1.1`.
    pub fn with_extra_root_der(mut self, der: Vec<u8>) -> Result<Self, FetchError> {
        self.root_der = Some(der);
        self.rebuilt()
    }
}

impl UreqFetcher {
    /// The HTTP/2 path for one hop, or `None` when the server did not pick
    /// `h2` — then the HTTP/1.1 transport sends the request instead.
    ///
    /// An error from a server that *did* pick `h2` is reported, never retried
    /// over HTTP/1.1: a second attempt would hide the defect behind a protocol
    /// the server did not choose.
    fn whole_hop(
        &self,
        url: &str,
        method: Method,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        timeout: Option<Duration>,
    ) -> Result<Option<WholeAnswer>, FetchError> {
        #[cfg(feature = "http2")]
        {
            // The identity a browser sends over HTTP/1.1 too: the caller's
            // headers are the engine's own, not the whole request.
            let mut all = agent_headers();
            all.extend(headers.iter().map(|(name, value)| (name.to_string(), value.to_string())));
            let answer = self.http2.request(url, method, &all, body, timeout)?;
            return Ok(answer.map(|answer| WholeAnswer {
                status: answer.status,
                headers: answer.headers,
                body: answer.body,
            }));
        }
        #[cfg(not(feature = "http2"))]
        {
            let _ = (url, method, headers, body, timeout);
            Ok(None)
        }
    }
}

impl UreqFetcher {
    /// The HTTP/3 path for one hop, or `None` when the server did not agree to
    /// `h3` in the QUIC handshake — then the HTTP/2 and HTTP/1.1 paths try.
    ///
    /// A failed QUIC attempt falls back rather than failing the request: a
    /// blocked UDP path is a network fact, and a browser does the same. The
    /// fallback is not silent in the log, and the answer that reaches the page
    /// is the one a transport actually returned.
    #[cfg(feature = "http3")]
    fn http3_hop(
        &self,
        url: &str,
        method: Method,
        headers: &[(&str, &str)],
        timeout: Option<Duration>,
    ) -> Result<Option<WholeAnswer>, FetchError> {
        let mut all = agent_headers();
        all.extend(headers.iter().map(|(name, value)| (name.to_string(), value.to_string())));
        let answer = match self.http3.request(url, method, &all, timeout) {
            Ok(answer) => answer,
            Err(e) => {
                tracing::debug!(%e, "http/3 attempt failed; falling back");
                return Ok(None);
            }
        };
        Ok(answer.map(|answer| WholeAnswer {
            status: answer.status,
            headers: answer.headers,
            body: answer.body,
        }))
    }
}

impl UreqFetcher {
    /// `url` with `http` upgraded to `https` when its host has pinned itself.
    ///
    /// Applied at the start of every hop, so a redirect that names `http` and
    /// each subresource URL are upgraded too, not only the first address.
    fn hsts_upgraded(&self, url: &str) -> String {
        let now = crate::disk_cache::now_seconds();
        self.hsts
            .lock()
            .ok()
            .and_then(|store| store.upgrade(url, now))
            .unwrap_or_else(|| url.to_string())
    }

    /// Read a hop's `Strict-Transport-Security` into the store.
    fn note_hsts(&self, url: &str, headers: &[(String, String)]) {
        if let Ok(mut store) = self.hsts.lock() {
            store.note(url, headers, crate::disk_cache::now_seconds());
        }
    }

    /// Whether `url`'s authority announced HTTP/3 and the announcement is
    /// still current.
    fn alt_svc_h3(&self, url: &str) -> bool {
        let Some(origin) = authority_of(url) else {
            return false;
        };
        let deadline = self
            .alt_svc
            .lock()
            .ok()
            .and_then(|store| store.get(&origin).copied());
        deadline.is_some_and(|at| Instant::now() < at)
    }

    /// Read a hop's `Alt-Svc` into the store.
    ///
    /// Only `h3` is understood, and only for the authority's own port: an
    /// announcement that names another port (a QUIC-only front end) needs a
    /// connection whose `:authority` differs from its address, which this
    /// transport does not build yet. It is skipped, not guessed at.
    fn note_alt_svc(&self, url: &str, headers: &[(String, String)]) {
        if !url.to_ascii_lowercase().starts_with("https://") {
            return;
        }
        let Ok(parsed) = url::Url::parse(url) else {
            return;
        };
        let (Some(host), Some(port)) = (parsed.host_str(), parsed.port_or_known_default()) else {
            return;
        };
        let Some(origin) = authority_of(url) else {
            return;
        };
        for value in headers
            .iter()
            .filter(|(name, _)| name.eq_ignore_ascii_case("alt-svc"))
            .map(|(_, value)| value)
        {
            for entry in value.split(',') {
                let Some((protocol, rest)) = entry.trim().split_once('=') else {
                    continue;
                };
                if !protocol.trim().eq_ignore_ascii_case("h3") {
                    continue;
                }
                let (authority, parameters) = match rest.split_once(';') {
                    Some((authority, parameters)) => (authority, parameters),
                    None => (rest, ""),
                };
                let Some((advertised_host, advertised_port)) =
                    split_authority(authority.trim().trim_matches('"'))
                else {
                    continue;
                };
                let same_host = advertised_host
                    .map(|advertised| advertised.eq_ignore_ascii_case(host))
                    .unwrap_or(true);
                if !same_host || advertised_port != port {
                    continue;
                }
                let lifetime = parameters
                    .split(';')
                    .find_map(|parameter| parameter.trim().strip_prefix("ma="))
                    .and_then(|seconds| seconds.trim().parse::<u64>().ok())
                    .unwrap_or(86_400);
                if lifetime == 0 {
                    continue;
                }
                if let Ok(mut store) = self.alt_svc.lock() {
                    store.insert(origin.clone(), Instant::now() + Duration::from_secs(lifetime));
                }
            }
        }
    }

    /// Whether `host` is pinned right now.
    pub fn hsts_pinned(&self, host: &str) -> bool {
        self.hsts
            .lock()
            .map(|store| store.is_pinned(host, crate::disk_cache::now_seconds()))
            .unwrap_or(false)
    }
}

impl Default for UreqFetcher {
    fn default() -> Self {
        Self::new()
    }
}

/// `host:port` of `url`, lowercased, with the scheme's default port filled in.
fn authority_of(url: &str) -> Option<String> {
    let parsed = url::Url::parse(url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    let port = parsed.port_or_known_default()?;
    Some(format!("{host}:{port}"))
}

/// An `Alt-Svc` authority: `":443"` names the origin's host, `"host:443"`
/// names both. Only a numeric port is understood.
fn split_authority(value: &str) -> Option<(Option<&str>, u16)> {
    let (host, port) = value.rsplit_once(':')?;
    let port = port.parse::<u16>().ok()?;
    let host = if host.is_empty() || host.starts_with('[') {
        None
    } else {
        Some(host)
    };
    Some((host, port))
}

/// Build the ureq configuration for this fetcher.
///
/// `None` keeps whatever the environment chose: ureq reads `ALL_PROXY`,
/// `HTTPS_PROXY`, `HTTP_PROXY` and `NO_PROXY` when the configuration is
/// default. An explicit proxy replaces that choice.
fn config_for(proxy: Option<ureq::Proxy>) -> ureq::config::Config {
    let mut builder = ureq::Agent::config_builder()
        // Status codes are answers: keeping them out of the error path is what
        // lets an error page (or a 401 carrying a form) be rendered instead of
        // being replaced by an empty body.
        .http_status_as_error(false)
        // Redirects are followed here, not inside the client: this loop is the
        // one that enforces the engine's policy, knows each hop's URL (the
        // final one resolves relative URLs, and is where a cookie is stored)
        // and can report the cookies the hops set.
        .max_redirects(0);
    if proxy.is_some() {
        builder = builder.proxy(proxy);
    }
    builder.build()
}

impl Fetcher for UreqFetcher {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        Ok(self
            .fetch_with(url, policy, &[], Method::Get, None, None, false, None)?
            .0)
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
                req.prefer_http3,
                req.cancel.as_ref(),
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
            req.prefer_http3,
            req.cancel.as_ref(),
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
                req.prefer_http3,
                req.cancel.as_ref(),
            )?
            .0)
    }
}
