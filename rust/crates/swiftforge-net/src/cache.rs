//! A basic resource cache honoring `Cache-Control: max-age` (M3 subset).
//!
//! The engine has no wall clock; entries are stored with a logical timestamp
//! provided by the caller (`now` seconds). This keeps caching testable and
//! deterministic while still enforcing max-age semantics.

use std::collections::HashMap;

use crate::response::Resource;

/// A cache entry with its logical insertion time and max-age.
#[derive(Debug, Clone)]
pub struct CacheEntry {
    pub resource: Resource,
    pub stored_at: i64,
    pub max_age: Option<i64>,
}

impl CacheEntry {
    pub fn is_fresh(&self, now: i64) -> bool {
        match self.max_age {
            Some(age) => now - self.stored_at < age,
            None => false,
        }
    }
}

/// A URL-keyed resource cache.
#[derive(Default)]
pub struct Cache {
    entries: HashMap<String, CacheEntry>,
}

impl Cache {
    pub fn new() -> Self {
        Cache::default()
    }

    /// Parse max-age from a Cache-Control header value.
    pub fn parse_max_age(cache_control: Option<&str>) -> Option<i64> {
        let cc = cache_control?;
        for directive in cc.split(',') {
            let d = directive.trim();
            if let Some(v) = d.strip_prefix("max-age=") {
                return v.trim().parse().ok();
            }
        }
        None
    }

    /// Insert a resource with the given logical time and cache-control.
    pub fn insert(&mut self, url: String, resource: Resource, now: i64, cache_control: Option<&str>) {
        let max_age = Self::parse_max_age(cache_control);
        self.entries.insert(
            url,
            CacheEntry {
                resource,
                stored_at: now,
                max_age,
            },
        );
    }

    /// Look up a fresh entry at logical time `now`.
    pub fn get(&self, url: &str, now: i64) -> Option<&Resource> {
        self.entries
            .get(url)
            .filter(|e| e.is_fresh(now))
            .map(|e| &e.resource)
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }
}