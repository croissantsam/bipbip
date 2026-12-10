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
pub mod charset;
pub mod csp;
mod cookies;
mod broker;
pub mod disk_cache;
pub mod download;
mod fetcher;
#[cfg(feature = "ureq")]
mod fetcher_ureq;
mod file;
pub mod hsts;
mod mock;
mod revalidate;
mod response;
pub mod scheduler;
pub mod stream;

pub use cache::{Cache, CacheEntry};
pub use broker::{Credentials, FetcherBroker, ResourceKind, ResourceRequest};
pub use cookies::CookieJar;
pub use disk_cache::{CacheError, DiskCache, StoredEntry, DEFAULT_LIMIT};
pub use download::{download, DownloadReport};
/// The document policy the broker applies to the requests it makes.
pub use swiftforge_origin::ReferrerPolicy;
pub use csp::{framing_refused, FrameAncestors, Source};
pub use fetcher::{final_hop_cookies, FetchError, FetchRequest, Fetcher, HopJar, Method, RedirectPolicy};
pub use file::FileFetcher;
pub use hsts::{HstsFetcher, HstsStore};
pub use mock::MockFetcher;
pub use revalidate::RevalidatingFetcher;
pub use response::{Resource, Response};
pub use scheduler::{LoadGroup, LoadOutcome, LoadReport, ResourceScheduler};
pub use stream::{Event, EventStream};

#[cfg(feature = "ureq")]
pub use fetcher_ureq::{StreamResponse, UreqFetcher};