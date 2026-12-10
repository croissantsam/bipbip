//! The page host's half of the Web Audio contract (`swiftforge_webaudio::Host`).
//!
//! The audio graph lives in its own crate (ADR 0051). It reads one thing from
//! the page that owns a document: the document's virtual clock, so a context
//! renders exactly the samples its `currentTime` reports. Nothing else of
//! `WebState` crosses the boundary.

use crate::context::WebState;

impl swiftforge_webaudio::Host for WebState {
    fn now_ms(&self) -> f64 {
        self.timers.borrow().now()
    }
}
