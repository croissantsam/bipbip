//! Networking and resource loading.
//!
//! The engine talks to the network through the [`Fetcher`] trait, which keeps
//! the rest of the engine independent of any particular HTTP client and makes
//! tests offline and reproducible (see [`MockFetcher`]). A real ureq-backed
//! [`UreqFetcher`] is provided behind the `ureq` feature.
//!
//! Responsibilities: HTTP/HTTPS GET, redirects, request/response headers,
//! content types, basic cache-control, and a cookie jar. TLS validation is
//! always on; certificate errors are never silently ignored.

mod cache;
pub mod csp;
mod cookies;
mod broker;
mod fetcher;
#[cfg(feature = "ureq")]
mod fetcher_ureq;
mod file;
mod mock;
mod response;

pub use cache::{Cache, CacheEntry};
pub use broker::{Credentials, FetcherBroker, ResourceKind, ResourceRequest};
pub use cookies::CookieJar;
/// The document policy the broker applies to the requests it makes.
pub use swiftforge_origin::ReferrerPolicy;
pub use csp::{framing_refused, FrameAncestors, Source};
pub use fetcher::{final_hop_cookies, FetchError, FetchRequest, Fetcher, HopJar, Method, RedirectPolicy};
pub use file::FileFetcher;
pub use mock::MockFetcher;
pub use response::{Resource, Response};

#[cfg(feature = "ureq")]
pub use fetcher_ureq::UreqFetcher;