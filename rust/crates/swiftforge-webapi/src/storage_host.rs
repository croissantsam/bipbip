//! The page host's half of the two origin-private storage contracts:
//! `swiftforge_opfs::Host` and `swiftforge_cache_storage::Host`.
//!
//! Both families live in their own crates (ADR 0052). Each one takes only the
//! facts it needs from the host that owns a document; this is where `WebState`
//! answers them, and no other field of `WebState` crosses the boundary.

use swiftforge_origin::Origin;

use crate::context::{resolve_against, WebState};

impl swiftforge_opfs::Host for WebState {
    fn origin(&self) -> Option<Origin> {
        self.document_origin.borrow().clone()
    }
}

impl swiftforge_cache_storage::Host for WebState {
    fn origin(&self) -> Option<Origin> {
        self.document_origin.borrow().clone()
    }

    fn document_url(&self) -> String {
        self.page_url.borrow().clone()
    }

    fn resolve(&self, url: &str) -> String {
        // One URL resolution for the whole host: `fetch`, `location` and Cache
        // Storage must not disagree about what `'/a'` names.
        resolve_against(&self.page_url.borrow(), url)
    }
}
