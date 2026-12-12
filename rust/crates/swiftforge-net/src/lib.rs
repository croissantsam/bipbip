//! Networking and resource loading.
//!
//! The engine talks to the network through the [`Fetcher`] trait, which keeps
//! the rest of the engine independent of any particular HTTP client and makes
//! tests offline and reproducible (see [`MockFetcher`]). A real ureq-backed
//! [`UreqFetcher`] is provided behind the `ureq` feature.
//!
//! Responsibilities: HTTP/HTTPS GET, redirects, request/response headers,
//! content types, basic cache-control, and a cookie jar. TLS validation is
//! always on; certificate errors are never silently ignored. HTTP/2 comes from
//! the `http2` feature: the handshake offers `h2`, and a server that picks it
//! is spoken to with [`Http2Client`] instead of the HTTP/1.1 transport.
//!
//! A `Content-Encoding: zstd` body is decoded by the engine (see
//! [`encoding`]): ureq decodes gzip and brotli, and has no zstd feature. HTTP/3
//! is the default build's third transport (`http3`): [`Http3Client`] speaks
//! QUIC. A request opts in with `FetchRequest::preferring_http3`, and an
//! `Alt-Svc: h3` answer makes the next request to that authority try QUIC on
//! its own (ADR 0064). A request for an authority that did neither never opens
//! a QUIC connection.
//!
//! A proxy comes from the standard environment variables (`ALL_PROXY`,
//! `HTTPS_PROXY`, `HTTP_PROXY`, `NO_PROXY`) or from `UreqFetcher::with_proxy`.
//! A proxied fetcher keeps every hop on HTTP/1.1, because the HTTP/2 and HTTP/3
//! transports would dial the origin themselves (ADR 0062).
//!
//! Names are resolved by the platform lookup, or by [`DohResolver`] when a
//! DoH endpoint is set (`UreqFetcher::with_doh`). The resolver sits in front of
//! all three transports: the socket goes to the address it gives, and the
//! `Host` header and the TLS name stay the origin's (ADR 0063).
//!
//! WebSocket (RFC 6455) is the third framing: [`WebSocket`] opens `ws://` or
//! `wss://`, joins fragments, answers a ping and closes in order. It is a
//! transport: there is no `new WebSocket` binding yet, so a page cannot open
//! one.

mod cache;
pub mod charset;
pub mod csp;
mod cookies;
mod broker;
#[cfg(feature = "ureq")]
pub mod doh;
pub mod disk_cache;
pub mod download;
/// Decoding of a `Content-Encoding` the HTTP client does not do itself. Only
/// the fetcher reads it, so a build without that transport carries neither the
/// decoder nor its dependency.
#[cfg(feature = "ureq")]
mod encoding;
mod fetcher;
#[cfg(feature = "ureq")]
mod fetcher_ureq;
mod file;
pub mod hsts;
#[cfg(feature = "http2")]
mod http2;
/// The wire form of one HTTP/2 hop: its URI, its TLS config and its head.
#[cfg(feature = "http2")]
mod http2_hop;
/// The live body of an HTTP/2 response: what `UreqFetcher::open` hands back
/// when the server chose `h2`.
#[cfg(feature = "http2")]
mod http2_stream;
#[cfg(feature = "http3")]
mod http3;
mod mock;
#[cfg(feature = "websocket")]
mod websocket;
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
#[cfg(feature = "http2")]
pub use http2::{HopResponse, Http2Client};
#[cfg(feature = "http3")]
pub use http3::Http3Client;
pub use mock::MockFetcher;
#[cfg(feature = "websocket")]
pub use websocket::{accept_for, Message, Options, WebSocket};
pub use revalidate::RevalidatingFetcher;
pub use response::{Resource, Response};
pub use scheduler::{LoadGroup, LoadOutcome, LoadReport, ResourceScheduler};
pub use stream::{Event, EventStream};

#[cfg(feature = "ureq")]
pub use doh::DohResolver;
#[cfg(feature = "ureq")]
pub use fetcher_ureq::{StreamResponse, UreqFetcher};