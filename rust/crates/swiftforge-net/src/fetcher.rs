//! The Fetcher trait and redirect policy.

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

/// A resource fetcher. Implementations must validate TLS and never silently
/// ignore certificate errors.
pub trait Fetcher {
    /// Fetch `url` as a GET request, following redirects per `policy`.
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError>;
}