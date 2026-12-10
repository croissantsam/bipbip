//! The page host's half of the IndexedDB contract (`swiftforge_indexeddb::Host`).
//!
//! IndexedDB lives in its own crate (ADR 0048). It needs two things from the
//! host that owns a document: the document's origin, and a way to run a task
//! later. This is where `WebState` answers them; no other field of `WebState`
//! crosses the boundary.

use swiftforge_js::Value;
use swiftforge_origin::Origin;

use crate::context::WebState;

impl swiftforge_indexeddb::Host for WebState {
    fn origin(&self) -> Option<Origin> {
        self.document_origin.borrow().clone()
    }

    fn schedule_task(&self, callback: Value) {
        // The page's timer queue stays the task source, as before the split: an
        // IndexedDB event and `setTimeout(…, 0)` keep the order a page sees.
        self.timers.borrow_mut().schedule(0.0, None, callback);
    }
}
