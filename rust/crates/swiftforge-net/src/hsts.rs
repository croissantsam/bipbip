//! HSTS: `Strict-Transport-Security` upgrades, remembered per host.
//!
//! A host that answered over HTTPS with the header is asked for over HTTPS
//! from then on, even when a link or a redirect names `http`. The rule is the
//! header's: `max-age` in seconds, `includeSubDomains` for its subtrees. A
//! `max-age=0` forgets the host.
//!
//! [`HstsFetcher`] wraps any transport: it upgrades the URL before the request
//! and reads the header off the answer, so a redirect chain ends on HTTPS too.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;

use url::Url;

use crate::disk_cache::now_seconds;
use crate::fetcher::{FetchError, FetchRequest, Fetcher, RedirectPolicy};
use crate::response::Response;

#[derive(Debug, Clone, Copy)]
struct Entry {
    expires_at: i64,
    include_subdomains: bool,
}

/// The hosts that have asked for HTTPS only.
#[derive(Debug, Default)]
pub struct HstsStore {
    entries: HashMap<String, Entry>,
}

impl HstsStore {
    pub fn new() -> Self {
        HstsStore::default()
    }

    /// Remember the `Strict-Transport-Security` header `headers` carried.
    ///
    /// Only a response received over HTTPS counts: a plain-`http` answer can be
    /// forged by anyone on the path, so its header must never pin the host.
    pub fn note(&mut self, url: &str, headers: &[(String, String)], now: i64) {
        let Ok(parsed) = Url::parse(url) else {
            return;
        };
        if parsed.scheme() != "https" {
            return;
        }
        let Some(host) = parsed.host_str().map(|h| h.to_ascii_lowercase()) else {
            return;
        };
        let Some(value) = header(headers, "strict-transport-security") else {
            return;
        };
        let mut max_age = None;
        let mut include_subdomains = false;
        for directive in value.split(';') {
            let directive = directive.trim();
            if let Some(v) = directive.strip_prefix("max-age") {
                let v = v.trim_start_matches(['=', ' ']);
                max_age = v.parse::<i64>().ok();
            } else if directive.eq_ignore_ascii_case("includeSubDomains") {
                include_subdomains = true;
            }
        }
        let Some(max_age) = max_age else {
            return;
        };
        if max_age <= 0 {
            self.entries.remove(&host);
            return;
        }
        self.entries.insert(
            host,
            Entry {
                expires_at: now.saturating_add(max_age),
                include_subdomains,
            },
        );
    }

    /// Whether `host` is pinned at `now`.
    pub fn is_pinned(&self, host: &str, now: i64) -> bool {
        let host = host.to_ascii_lowercase();
        for (pinned, entry) in &self.entries {
            if entry.expires_at <= now {
                continue;
            }
            if *pinned == host || (entry.include_subdomains && host.ends_with(&format!(".{pinned}"))) {
                return true;
            }
        }
        false
    }

    /// `url` with its scheme upgraded to `https` when its host is pinned.
    pub fn upgrade(&self, url: &str, now: i64) -> Option<String> {
        let mut parsed = Url::parse(url).ok()?;
        if parsed.scheme() != "http" {
            return None;
        }
        if !self.is_pinned(parsed.host_str()?, now) {
            return None;
        }
        parsed.set_scheme("https").ok()?;
        Some(parsed.to_string())
    }

    /// How many hosts are pinned at `now`.
    pub fn len(&self, now: i64) -> usize {
        self.entries
            .values()
            .filter(|entry| entry.expires_at > now)
            .count()
    }

    pub fn is_empty(&self, now: i64) -> bool {
        self.len(now) == 0
    }
}

fn header<'a>(headers: &'a [(String, String)], name: &str) -> Option<&'a str> {
    headers
        .iter()
        .find(|(n, _)| n.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.as_str())
}

/// A fetcher that applies and records HSTS.
pub struct HstsFetcher<F> {
    inner: F,
    store: RefCell<HstsStore>,
    now: Cell<Option<i64>>,
}

impl<F: Fetcher> HstsFetcher<F> {
    pub fn new(inner: F) -> Self {
        HstsFetcher {
            inner,
            store: RefCell::new(HstsStore::new()),
            now: Cell::new(None),
        }
    }

    /// Freeze the clock used to expire pins (tests).
    pub fn set_now(&self, now: i64) {
        self.now.set(Some(now));
    }

    /// Run `f` with the store, for inspection.
    pub fn with_store<R>(&self, f: impl FnOnce(&HstsStore) -> R) -> R {
        f(&self.store.borrow())
    }

    /// `url` upgraded by a current pin, if its host is pinned.
    pub fn upgrade(&self, url: &str) -> Option<String> {
        self.store.borrow().upgrade(url, self.now())
    }

    fn now(&self) -> i64 {
        self.now.get().unwrap_or_else(now_seconds)
    }
}

impl<F: Fetcher> Fetcher for HstsFetcher<F> {
    fn fetch(&self, url: &str, policy: RedirectPolicy) -> Result<Response, FetchError> {
        self.fetch_request(&FetchRequest::get(url).with_policy(policy))
    }

    fn fetch_request(&self, req: &FetchRequest) -> Result<Response, FetchError> {
        let now = self.now();
        let (target, upgraded) = match self.store.borrow().upgrade(&req.url, now) {
            Some(https) => (https, true),
            None => (req.url.clone(), false),
        };
        let mut request = if upgraded {
            let mut clone = req.clone();
            clone.url = target;
            clone
        } else {
            req.clone()
        };
        let response = self.inner.fetch_request(&request)?;
        self.store
            .borrow_mut()
            .note(&response.url, &response.headers, now);
        request.url = response.url.clone();
        Ok(response)
    }
}
