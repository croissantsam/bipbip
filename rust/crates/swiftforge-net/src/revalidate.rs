//! Revalidation through the disk cache (ETag / `Last-Modified`).
//!
//! A cached body is only worth keeping if the next request can ask whether it
//! is still current. This wrapper sends the stored validators as
//! `If-None-Match` / `If-Modified-Since`; a `304` then answers with the stored
//! bytes under the fresh headers, so the body crosses the wire once.
//!
//! The wrapper revalidates whenever an entry has a validator. Freshness
//! (`Cache-Control: max-age`) is decided before a fetcher is consulted, by
//! [`crate::Cache`]; this layer is what happens when the answer is stale.

use std::cell::Cell;

use crate::disk_cache::{now_seconds, DiskCache};
use crate::fetcher::{FetchError, FetchRequest, Fetcher, Method, RedirectPolicy};
use crate::response::Response;

/// A fetcher that keeps a [`DiskCache`] current.
pub struct RevalidatingFetcher<F> {
    inner: F,
    cache: DiskCache,
    /// A frozen clock, or `None` for the system clock.
    now: Cell<Option<i64>>,
}

impl<F: Fetcher> RevalidatingFetcher<F> {
    pub fn new(inner: F, cache: DiskCache) -> Self {
        RevalidatingFetcher {
            inner,
            cache,
            now: Cell::new(None),
        }
    }

    /// Freeze the clock used to stamp entries (tests).
    pub fn set_now(&self, now: i64) {
        self.now.set(Some(now));
    }

    pub fn cache(&self) -> &DiskCache {
        &self.cache
    }

    fn now(&self) -> i64 {
        self.now.get().unwrap_or_else(now_seconds)
    }

    /// Store a response worth keeping: a `200` whose `Cache-Control` does not
    /// forbid it.
    fn store(&self, url: &str, response: &Response) {
        if response.status != 200 {
            return;
        }
        let cache_control = response.header("cache-control").unwrap_or("");
        if cache_control
            .split(',')
            .any(|d| d.trim().eq_ignore_ascii_case("no-store"))
        {
            return;
        }
        let _ = self.cache.put(url, response, self.now());
    }

    /// Fetch from the network and keep the answer when it is cacheable.
    fn network(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        let response = self.inner.fetch_request(req)?;
        self.store(&req.url, &response);
        Ok(response)
    }
}

impl<F: Fetcher> Fetcher for RevalidatingFetcher<F> {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        // Only a bodyless `get` has a stored body to revalidate.
        if req.method != Method::Get {
            return self.inner.fetch_request(req);
        }
        let Some(stored) = self.cache.get(&req.url) else {
            return self.network(req);
        };
        let validators = stored.validators();
        if validators.is_empty() {
            return self.network(req);
        }
        let mut conditional = req.clone();
        conditional.extra_headers.extend(validators);
        match self.inner.fetch_request(&conditional) {
            Ok(response) if response.status == 304 => {
                let answer = stored.answered_with(&response);
                let _ = self.cache.put(&req.url, &answer, self.now());
                Ok(answer)
            }
            Ok(response) => {
                self.store(&req.url, &response);
                Ok(response)
            }
            Err(error) => Err(error),
        }
    }
}
