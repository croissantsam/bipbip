//! Cache Storage in the browser: the one store a page and the worker that
//! answers for it both use, whichever processes they run in (ADR 0010).
//!
//! A page runs in a renderer, and its worker may run in a host process of its
//! own (ADR 0058, D2), so neither can own the store: the browser does, and both
//! sides reach it over their pipe. This module holds the store and runs one
//! operation per call; it never decides what a page may do.

use std::sync::{Arc, Mutex};

use swiftforge_ipc::{CacheEntry, CacheOp, CacheResult};
use swiftforge_origin::storage::{CacheKey, StorageManager, StoredResponse};
use swiftforge_origin::Origin;

/// The browser's Cache Storage, shared by every tab and every worker host.
pub struct CacheStore {
    manager: Mutex<StorageManager>,
}

impl Default for CacheStore {
    fn default() -> Self {
        CacheStore {
            manager: Mutex::new(StorageManager::new()),
        }
    }
}

impl CacheStore {
    pub fn new() -> Arc<CacheStore> {
        Arc::new(CacheStore::default())
    }

    /// Run one operation for `origin`. A refusal is the message the page sees.
    pub fn apply(&self, origin: &Origin, op: &CacheOp) -> CacheResult {
        let mut manager = self.manager.lock().unwrap_or_else(|e| e.into_inner());
        let refused = |e: String| CacheResult::Error(e);
        match op {
            CacheOp::Open { name } => match manager.open(origin, name) {
                Ok(()) => CacheResult::Unit,
                Err(e) => refused(e.to_string()),
            },
            CacheOp::Names => CacheResult::Names(manager.cache_names(origin)),
            CacheOp::DeleteCache { name } => match manager.delete_cache(origin, name) {
                Ok(removed) => CacheResult::Bool(removed),
                Err(e) => refused(e.to_string()),
            },
            CacheOp::Put {
                name,
                method,
                url,
                status,
                content_type,
                body,
            } => {
                let key = CacheKey::new(method, url);
                let stored = StoredResponse::new(*status, content_type, body.clone());
                match manager.put(origin, name, key, stored) {
                    Ok(()) => CacheResult::Unit,
                    Err(e) => refused(e.to_string()),
                }
            }
            CacheOp::Match { name, method, url } => {
                let key = CacheKey::new(method, url);
                CacheResult::Entry(manager.get(origin, name, &key).map(entry_of))
            }
            CacheOp::MatchAll { method, url } => {
                let key = CacheKey::new(method, url);
                let found = manager.cache_names(origin).into_iter().find_map(|name| {
                    manager.get(origin, &name, &key).map(entry_of)
                });
                CacheResult::Entry(found)
            }
            CacheOp::Delete { name, method, url } => {
                let key = CacheKey::new(method, url);
                match manager.delete(origin, name, &key) {
                    Ok(removed) => CacheResult::Bool(removed),
                    Err(e) => refused(e.to_string()),
                }
            }
            CacheOp::Keys { name } => match manager.keys(origin, name) {
                Ok(keys) => CacheResult::Keys(
                    keys.into_iter().map(|key| (key.method, key.url)).collect(),
                ),
                Err(e) => refused(e.to_string()),
            },
        }
    }
}

fn entry_of(stored: &StoredResponse) -> CacheEntry {
    CacheEntry {
        status: stored.status,
        content_type: stored.headers.iter().find(|(n, _)| n.eq_ignore_ascii_case("content-type")).map(|(_, v)| v.clone()).unwrap_or_default(),
        body: stored.body.clone(),
    }
}
