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

/// A fetch request as described by the engine, never by page script.
///
/// The engine — not the renderer — decides which identity headers a request
/// carries, so a page cannot forge `Origin` or `Referer`. Phase 1 covers the two
/// headers needed for origin-correct requests; CORS modes, credentials and
/// referrer policy are phase 5 (ADR 0010).
#[derive(Debug, Clone)]
pub struct FetchRequest {
    /// Absolute URL to fetch.
    pub url: String,
    /// Origin of the document that initiated the request, if known.
    pub origin: Option<Origin>,
    /// Referrer URL to send, if the caller decided one is appropriate.
    pub referer: Option<String>,
    /// Additional engine-set headers (currently the `Cookie` header).
    pub extra_headers: Vec<(String, String)>,
    pub policy: RedirectPolicy,
}

impl FetchRequest {
    /// A GET request for `url` with no identity headers.
    pub fn get(url: impl Into<String>) -> Self {
        FetchRequest {
            url: url.into(),
            origin: None,
            referer: None,
            extra_headers: Vec::new(),
            policy: RedirectPolicy::default(),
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
        out.extend(self.extra_headers.iter().cloned());
        out
    }
}

/// A resource fetcher. Implementations must validate TLS and never silently
/// ignore certificate errors.
pub trait Fetcher {
    /// Fetch `url` as a GET request, following redirects per `policy`.
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError>;

    /// Fetch a described request. The default implementation ignores the
    /// request's identity headers; transports that can send them override this.
    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        self.fetch(&req.url, req.policy)
    }
}
