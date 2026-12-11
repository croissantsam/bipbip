//! The Fetcher trait, request description, and redirect policy.

use swiftforge_origin::Origin;

use crate::response::Response;

/// Errors from fetching.
#[derive(Debug, Clone)]
pub enum FetchError {
    /// A transport/protocol/TLS error.
    Transport(String),
    /// Too many redirects.
    TooManyRedirects,
    /// The chain of requests did not finish within the time the engine allows.
    /// The budget belongs to the chain: a slow hop is cut against what is left
    /// of it, not against a fresh allowance.
    Timeout,
    /// The caller cancelled the request while it was on the wire.
    Cancelled,
    /// An unsupported URL scheme.
    UnsupportedScheme(String),
    /// The URL could not be parsed.
    BadUrl(String),
}

impl std::fmt::Display for FetchError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            FetchError::Transport(s) => write!(f, "transport error: {s}"),
            FetchError::TooManyRedirects => write!(f, "too many redirects"),
            FetchError::Timeout => write!(f, "timed out"),
            FetchError::Cancelled => write!(f, "cancelled"),
            FetchError::UnsupportedScheme(s) => write!(f, "unsupported scheme: {s}"),
            FetchError::BadUrl(s) => write!(f, "bad url: {s}"),
        }
    }
}

impl std::error::Error for FetchError {}

/// How many redirects to follow.
#[derive(Debug, Clone, Copy)]
pub struct RedirectPolicy {
    pub max: u32,
}

impl Default for RedirectPolicy {
    fn default() -> Self {
        RedirectPolicy { max: 10 }
    }
}

/// The method of a navigation or a fetch. Only a form can send a body; every
/// resource the engine loads itself is a `get`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Get,
    Head,
    Post,
    Put,
    Delete,
    Patch,
    Options,
}

impl Method {
    /// The wire method.
    pub fn as_str(&self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Head => "HEAD",
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Delete => "DELETE",
            Method::Patch => "PATCH",
            Method::Options => "OPTIONS",
        }
    }

    /// A CORS-simple method: a cross-origin request using it needs no preflight
    /// (page script cannot set headers, so headers never trigger one either).
    pub fn is_simple(&self) -> bool {
        matches!(self, Method::Get | Method::Head | Method::Post)
    }

    /// Parse an HTTP method name, case-insensitively. Unknown names are `None`,
    /// never a silently coerced `GET`.
    pub fn parse(name: &str) -> Option<Method> {
        match name.to_ascii_uppercase().as_str() {
            "GET" => Some(Method::Get),
            "HEAD" => Some(Method::Head),
            "POST" => Some(Method::Post),
            "PUT" => Some(Method::Put),
            "DELETE" => Some(Method::Delete),
            "PATCH" => Some(Method::Patch),
            "OPTIONS" => Some(Method::Options),
            _ => None,
        }
    }
}

/// A fetch request as described by the engine, never by page script.
///
/// The engine — not the renderer — decides which identity headers a request
/// carries, so a page cannot forge `Origin` or `Referer`. The `Referer` follows
/// the document's `Referrer-Policy` (ADR 0010); CORS `mode` and credentials
/// remain engine-side policy too, never request fields a page can set.
#[derive(Debug, Clone)]
pub struct FetchRequest {
    /// Absolute URL to fetch.
    pub url: String,
    pub method: Method,
    /// Request body (`post` only).
    pub body: Option<Vec<u8>>,
    /// `Content-Type` of `body`, if the request has one.
    pub content_type: Option<String>,
    /// Origin of the document that initiated the request, if known.
    pub origin: Option<Origin>,
    /// Referrer URL to send, if the caller decided one is appropriate.
    pub referer: Option<String>,
    /// Additional engine-set headers (currently the `Cookie` header).
    pub extra_headers: Vec<(String, String)>,
    pub policy: RedirectPolicy,
    /// Ask for HTTP/3 first. Off by default: QUIC needs a UDP path, and a
    /// request that did not ask for it must keep the HTTP/2/1.1 behaviour.
    /// Only a build with the `http3` feature can honour it.
    pub prefer_http3: bool,
    /// Set by the caller to stop a request already on the wire. The transports
    /// read it between hops and between body chunks, so a page that navigates
    /// away does not keep a connection busy (ADR 0056, D7).
    pub cancel: Option<std::sync::Arc<std::sync::atomic::AtomicBool>>,
}

impl FetchRequest {
    /// A GET request for `url` with no identity headers.
    pub fn get(url: impl Into<String>) -> Self {
        FetchRequest {
            url: url.into(),
            method: Method::Get,
            body: None,
            content_type: None,
            origin: None,
            referer: None,
            extra_headers: Vec::new(),
            policy: RedirectPolicy::default(),
            prefer_http3: false,
            cancel: None,
        }
    }

    /// Ask for HTTP/3 first (a no-op in a build without the `http3` feature).
    pub fn preferring_http3(mut self) -> Self {
        self.prefer_http3 = true;
        self
    }

    /// Stop this request when `cancel` is set.
    pub fn with_cancel(mut self, cancel: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Self {
        self.cancel = Some(cancel);
        self
    }

    /// A request with an explicit method and no body yet.
    pub fn new(url: impl Into<String>, method: Method) -> Self {
        FetchRequest {
            url: url.into(),
            method,
            body: None,
            content_type: None,
            origin: None,
            referer: None,
            extra_headers: Vec::new(),
            policy: RedirectPolicy::default(),
            prefer_http3: false,
            cancel: None,
        }
    }

    /// A form submission: a `post` with its encoded body.
    pub fn post(
        url: impl Into<String>,
        body: impl Into<Vec<u8>>,
        content_type: impl Into<String>,
    ) -> Self {
        FetchRequest {
            url: url.into(),
            method: Method::Post,
            body: Some(body.into()),
            content_type: Some(content_type.into()),
            origin: None,
            referer: None,
            extra_headers: Vec::new(),
            policy: RedirectPolicy::default(),
            prefer_http3: false,
            cancel: None,
        }
    }

    /// Attach the initiating document's origin (sent as the `Origin` header).
    pub fn with_origin(mut self, origin: Origin) -> Self {
        self.origin = Some(origin);
        self
    }

    /// Attach a referrer (sent as the `Referer` header).
    pub fn with_referer(mut self, referer: impl Into<String>) -> Self {
        self.referer = Some(referer.into());
        self
    }

    /// Override the redirect policy.
    pub fn with_policy(mut self, policy: RedirectPolicy) -> Self {
        self.policy = policy;
        self
    }

    /// Add an engine-set header (e.g. `cookie`). Duplicate names are allowed on
    /// purpose: the cookie jar decides what goes in.
    pub fn with_header(mut self, name: impl Into<String>, value: impl Into<String>) -> Self {
        self.extra_headers.push((name.into(), value.into()));
        self
    }

    /// Headers the engine adds itself. Opaque origins send `Origin: null`.
    pub fn headers(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        if let Some(origin) = &self.origin {
            out.push(("origin".to_string(), origin.header_value()));
        }
        if let Some(referer) = &self.referer {
            out.push(("referer".to_string(), referer.clone()));
        }
        if let Some(content_type) = &self.content_type {
            out.push(("content-type".to_string(), content_type.clone()));
        }
        out.extend(self.extra_headers.iter().cloned());
        out
    }
}

/// The engine's cookie jar, seen from a redirect chain: store what a hop
/// answered with, and ask what the next hop should carry.
///
/// The jar is engine state — partitioned, expiry-checked, invisible to page
/// script — so a transport only relays through it: it never decides what a
/// cookie is, and the engine never hands the jar itself to it.
pub trait HopJar {
    /// Store a `set-cookie` header `value` that `answered_by` sent.
    fn store(&self, value: &str, answered_by: &str);
    /// The `cookie` header `url` should carry, if the jar holds one in scope.
    fn header(&self, url: &str) -> Option<String>;
}

/// Every cookie a chain reported, or — when a transport follows redirects
/// itself and reports no hop — the final response's own, attributed to the URL
/// that answered it.
pub fn final_hop_cookies(
    response: &Response,
    cookies: Vec<(String, String)>,
) -> Vec<(String, String)> {
    if !cookies.is_empty() {
        return cookies;
    }
    let url = response.url.clone();
    response
        .headers
        .iter()
        .filter(|(name, _)| name.eq_ignore_ascii_case("set-cookie"))
        .map(|(_, value)| (url.clone(), value.clone()))
        .collect()
}

/// A resource fetcher. Implementations must validate TLS and never silently
/// ignore certificate errors.
pub trait Fetcher {
    /// Fetch `url` as a GET request, following redirects per `policy`.
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError>;

    /// Fetch `url` for a navigation that named a policy of its own
    /// (`rel="noreferrer"` on the link asks for `no-referrer`). Only a fetcher
    /// that decides referrers itself has anything to do with it; the default
    /// just fetches, which is right for a transport without identity.
    fn fetch_with_referrer_policy(
        &self,
        url: &str,
        policy: RedirectPolicy,
        _referrer_policy: Option<swiftforge_origin::ReferrerPolicy>,
    ) -> Result<Response, FetchError> {
        self.fetch(url, policy)
    }

    /// Fetch a described request. The default implementation ignores the
    /// request's identity headers; transports that can send them override this.
    /// A transport that cannot send a body must refuse one rather than drop it.
    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        match req.method {
            Method::Get => self.fetch(&req.url, req.policy),
            _ => Err(FetchError::Transport(
                "this transport cannot send a request body".into(),
            )),
        }
    }

    /// The same, with every `Set-Cookie` the redirect chain set, paired with the
    /// URL that sent it.
    ///
    /// A transport that follows redirects itself answers one `Response`, so an
    /// intermediate hop's `Set-Cookie` would be lost — and the final URL is the
    /// wrong place to attribute one. A cookie jar needs both facts: a login that
    /// sets its session on a redirect must store it for the host that answered.
    ///
    /// The default reports none, which is right for a transport that does not
    /// follow redirects: its one response is also its last hop.
    fn fetch_chain(
        &self,
        req: &FetchRequest,
    ) -> Result<(Response, Vec<(String, String)>), FetchError> {
        Ok((self.fetch_request(req)?, Vec::new()))
    }

    /// The same, with the engine's jar in hand, so a chain can keep it current
    /// as it goes.
    ///
    /// A hop that sets a session cookie must have it sent on the next hop: a
    /// login that posts to one URL and greets the user on the redirect target
    /// only works if the jar is consulted again there. A transport that can
    /// send a second request (a `307`, a `301` keeping its `PUT`) overrides
    /// this and asks the jar per hop; the default stores the chain's cookies
    /// once, at the end, which is all a transport that sends one request needs.
    fn fetch_chain_with_jar(
        &self,
        req: &FetchRequest,
        jar: &dyn HopJar,
    ) -> Result<Response, FetchError> {
        let (response, cookies) = self.fetch_chain(req)?;
        for (url, value) in final_hop_cookies(&response, cookies) {
            jar.store(&value, &url);
        }
        Ok(response)
    }
}
