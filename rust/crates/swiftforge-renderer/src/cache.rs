//! The renderer's end of Cache Storage: the browser owns the store (ADR 0010),
//! so a page's `caches` call is one round-trip on the same pipe as its `fetch`.
//!
//! The call runs inside the page's script, on the loop's thread, so it reads
//! the answer itself and defers every message that is not its own — exactly as
//! a brokered `fetch` does.

use std::cell::Cell;

use swiftforge_cache_storage::Backend;
use swiftforge_ipc::{CacheOp, CacheResult, Message};
use swiftforge_origin::storage::{CacheKey, StoredResponse};
use swiftforge_origin::Origin;

use crate::link::Link;

/// A page's cache calls, answered by the browser.
pub struct BrokeredCache {
    link: Link,
    next: Cell<u64>,
}

impl BrokeredCache {
    pub fn new(link: Link) -> BrokeredCache {
        BrokeredCache {
            link,
            next: Cell::new(1),
        }
    }

    /// One round-trip. A pipe that closed is a store that refused the call.
    fn call(&self, origin: &Origin, op: CacheOp) -> CacheResult {
        let request_id = self.next.get();
        self.next.set(request_id + 1);
        if self
            .link
            .send(&Message::CacheRequest {
                request_id,
                origin: origin.key(),
                op,
            })
            .is_err()
        {
            return CacheResult::Error("UnknownError: the browser is gone".to_string());
        }
        loop {
            match self.link.next_raw() {
                Ok(Some(Message::CacheAnswer {
                    request_id: id,
                    result,
                })) if id == request_id => return result,
                Ok(Some(other)) => self.link.defer(other),
                Ok(None) | Err(_) => {
                    return CacheResult::Error("UnknownError: the browser is gone".to_string())
                }
            }
        }
    }
}

fn refused(result: CacheResult) -> String {
    match result {
        CacheResult::Error(why) => why,
        _ => "UnknownError: the browser answered a different operation".to_string(),
    }
}

fn stored(entry: swiftforge_ipc::CacheEntry) -> StoredResponse {
    StoredResponse::new(entry.status, &entry.content_type, entry.body)
}

impl Backend for BrokeredCache {
    fn open(&self, origin: &Origin, name: &str) -> Result<(), String> {
        match self.call(origin, CacheOp::Open { name: name.to_string() }) {
            CacheResult::Unit => Ok(()),
            other => Err(refused(other)),
        }
    }
    fn put(
        &self,
        origin: &Origin,
        name: &str,
        key: CacheKey,
        response: StoredResponse,
    ) -> Result<(), String> {
        let op = CacheOp::Put {
            name: name.to_string(),
            method: key.method.clone(),
            url: key.url.clone(),
            status: response.status,
            content_type: String::new(),
            body: response.body,
        };
        match self.call(origin, op) {
            CacheResult::Unit => Ok(()),
            other => Err(refused(other)),
        }
    }
    fn get(&self, origin: &Origin, name: &str, key: &CacheKey) -> Option<StoredResponse> {
        let op = CacheOp::Match {
            name: name.to_string(),
            method: key.method.clone(),
            url: key.url.clone(),
        };
        match self.call(origin, op) {
            CacheResult::Entry(Some(entry)) => Some(stored(entry)),
            _ => None,
        }
    }
    fn delete(&self, origin: &Origin, name: &str, key: &CacheKey) -> Result<bool, String> {
        let op = CacheOp::Delete {
            name: name.to_string(),
            method: key.method.clone(),
            url: key.url.clone(),
        };
        match self.call(origin, op) {
            CacheResult::Bool(removed) => Ok(removed),
            other => Err(refused(other)),
        }
    }
    fn delete_cache(&self, origin: &Origin, name: &str) -> Result<bool, String> {
        let op = CacheOp::DeleteCache {
            name: name.to_string(),
        };
        match self.call(origin, op) {
            CacheResult::Bool(removed) => Ok(removed),
            other => Err(refused(other)),
        }
    }
    fn cache_names(&self, origin: &Origin) -> Vec<String> {
        match self.call(origin, CacheOp::Names) {
            CacheResult::Names(names) => names,
            _ => Vec::new(),
        }
    }
    fn keys(&self, origin: &Origin, name: &str) -> Result<Vec<CacheKey>, String> {
        let op = CacheOp::Keys {
            name: name.to_string(),
        };
        match self.call(origin, op) {
            CacheResult::Keys(keys) => Ok(keys
                .into_iter()
                .map(|(method, url)| CacheKey::new(&method, &url))
                .collect()),
            other => Err(refused(other)),
        }
    }
}
