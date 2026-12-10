//! Where a navigation's loads meet the network cache.
//!
//! A browser keeps what it fetched: a second visit should not download the same
//! image, stylesheet or script again. This module puts the page's fetcher behind
//! [`swiftforge_net::RevalidatingFetcher`], so a stale entry is revalidated with
//! its `ETag`/`Last-Modified` and a `304` comes back as the stored bytes.
//!
//! A stored entry that is still fresh (`Cache-Control: max-age`, counted from
//! when it was written) answers with no request at all. That check is here, in
//! front of the fetcher, because that is where `swiftforge_net` puts it: a
//! [`swiftforge_net::Cache`] decides freshness *before* a fetcher runs.
//!
//! The cache is off unless `SF_CACHE_DIR` names a directory. A test run, and a
//! host that says nothing, must not write to the user's disk; `navigate` reads
//! the variable, and `navigate_with_cache` takes a cache explicitly.
//!
//! Parallel loading is not this module's job: the images of one navigation are
//! dispatched through [`swiftforge_net::ResourceScheduler`] by
//! [`crate::navigate_with_options`], which is also where a navigation's
//! [`swiftforge_net::LoadGroup`] is cancelled. Scripts and stylesheets stay in
//! document order, because their order is what a page depends on.

use std::path::PathBuf;
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Arc;

use swiftforge_net::disk_cache::now_seconds;
use swiftforge_net::{
    Cache, DiskCache, FetchError, FetchRequest, Fetcher, Method, RevalidatingFetcher, Response,
    DEFAULT_LIMIT,
};
use swiftforge_net::RedirectPolicy;

/// The cache `navigate` uses: `Some` only when `SF_CACHE_DIR` names a
/// directory.
pub fn cache_from_env() -> Option<DiskCache> {
    let dir = std::env::var_os("SF_CACHE_DIR")?;
    Some(DiskCache::new(PathBuf::from(dir), DEFAULT_LIMIT))
}

/// A navigation's fetcher with the HTTP cache in front of it.
///
/// `Uncached` is the broker itself, so a navigation without a cache behaves
/// exactly as before one existed — it is not a cache that happens to be empty.
#[derive(Clone)]
pub enum Loads<F: Fetcher> {
    Uncached(F),
    Cached(Cached<F>),
}

impl<F: Fetcher> Loads<F> {
    pub fn new(inner: F, cache: Option<DiskCache>) -> Self {
        match cache {
            Some(cache) => Loads::Cached(Cached {
                inner,
                cache,
                now: Arc::new(AtomicI64::new(UNFROZEN)),
            }),
            None => Loads::Uncached(inner),
        }
    }

    /// The cache in use, for a caller that wants to inspect it.
    pub fn cache(&self) -> Option<&DiskCache> {
        match self {
            Loads::Uncached(_) => None,
            Loads::Cached(cached) => Some(&cached.cache),
        }
    }

    /// Freeze the clock freshness is measured against (tests).
    pub fn set_now(&self, now: i64) {
        if let Loads::Cached(cached) = self {
            cached.now.store(now, Ordering::Relaxed);
        }
    }
}

/// The `now` value that means "not frozen, read the system clock".
const UNFROZEN: i64 = i64::MIN;

/// One navigation's cache: a fresh entry is served, a stale one revalidated.
#[derive(Clone)]
pub struct Cached<F: Fetcher> {
    inner: F,
    cache: DiskCache,
    /// A frozen clock, or `UNFROZEN` for the system clock. An atomic in an
    /// `Arc`, not a `Cell`: the image batch fetches on worker threads and shares
    /// this, and a clone must freeze the same clock.
    now: Arc<AtomicI64>,
}

impl<F: Fetcher + Clone> Cached<F> {
    /// The revalidating wrapper for one request. It owns its transport, so it
    /// is built per call rather than kept: a navigation's loads are cheap and
    /// the cache clone shares nothing mutable.
    fn revalidating(&self) -> RevalidatingFetcher<F> {
        RevalidatingFetcher::new(self.inner.clone(), self.cache.clone())
    }

    fn now(&self) -> i64 {
        match self.now.load(Ordering::Relaxed) {
            UNFROZEN => now_seconds(),
            frozen => frozen,
        }
    }

    /// The stored answer for `url` while its `max-age` still holds.
    ///
    /// An entry with no `max-age` is not fresh: it needs a request, either the
    /// revalidation below (when it has a validator) or a full fetch.
    fn fresh_entry(&self, url: &str) -> Option<Response> {
        let entry = self.cache.get(url)?;
        let max_age = Cache::parse_max_age(entry.header("cache-control"))?;
        if self.now().saturating_sub(entry.stored_at) >= max_age {
            return None;
        }
        Some(Response {
            status: entry.status,
            url: entry.url.clone(),
            headers: entry.headers.clone(),
            body: entry.body.clone(),
        })
    }
}

impl<F: Fetcher + Clone> Fetcher for Loads<F> {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        match self {
            Loads::Uncached(inner) => inner.fetch(url, policy),
            Loads::Cached(cached) => cached.fetch(url, policy),
        }
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        match self {
            Loads::Uncached(inner) => inner.fetch_request(req),
            Loads::Cached(cached) => cached.fetch_request(req),
        }
    }

    fn fetch_with_referrer_policy(
        &self,
        url: &str,
        policy: RedirectPolicy,
        referrer_policy: Option<swiftforge_origin::ReferrerPolicy>,
    ) -> Result<Response, FetchError> {
        match self {
            Loads::Uncached(inner) => {
                inner.fetch_with_referrer_policy(url, policy, referrer_policy)
            }
            Loads::Cached(cached) => {
                cached.fetch_with_referrer_policy(url, policy, referrer_policy)
            }
        }
    }

    fn fetch_chain(
        &self,
        req: &FetchRequest,
    ) -> Result<(Response, Vec<(String, String)>), FetchError> {
        match self {
            Loads::Uncached(inner) => inner.fetch_chain(req),
            Loads::Cached(cached) => cached.fetch_chain(req),
        }
    }

    fn fetch_chain_with_jar(
        &self,
        req: &FetchRequest,
        jar: &dyn swiftforge_net::HopJar,
    ) -> Result<Response, FetchError> {
        match self {
            Loads::Uncached(inner) => inner.fetch_chain_with_jar(req, jar),
            Loads::Cached(cached) => cached.fetch_chain_with_jar(req, jar),
        }
    }
}

impl<F: Fetcher + Clone> Fetcher for Cached<F> {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        // Only a bodyless `get` has a stored body to answer with.
        if req.method == Method::Get {
            if let Some(response) = self.fresh_entry(&req.url) {
                return Ok(response);
            }
        }
        self.revalidating().fetch_request(req)
    }

    /// A fresh entry answers here too: the broker above this layer asks for a
    /// chain, and taking the default would send the request after the freshness
    /// check said not to. A cached answer has no hop cookies to report — they
    /// were stored when the body was first fetched.
    fn fetch_chain(
        &self,
        req: &FetchRequest,
    ) -> Result<(Response, Vec<(String, String)>), FetchError> {
        if req.method == Method::Get {
            if let Some(response) = self.fresh_entry(&req.url) {
                return Ok((response, Vec::new()));
            }
        }
        self.revalidating().fetch_chain(req)
    }

    fn fetch_chain_with_jar(
        &self,
        req: &FetchRequest,
        jar: &dyn swiftforge_net::HopJar,
    ) -> Result<Response, FetchError> {
        if req.method == Method::Get {
            if let Some(response) = self.fresh_entry(&req.url) {
                return Ok(response);
            }
        }
        self.revalidating().fetch_chain_with_jar(req, jar)
    }
}
