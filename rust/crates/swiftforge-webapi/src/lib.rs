//! Web APIs: DOM bindings, events, timers, and the task/microtask queues.
//!
//! This layer bridges the JS runtime to the live DOM and provides the host
//! [`Context`] implementation. It owns the event loop used by the page.

mod audio_host;
mod clipboard;
mod context;
mod dom;
mod event;
mod eventloop;
mod geolocation;
mod indexed_db_host;
mod media_host;
mod notifications;
mod observers;
pub mod permissions;
mod selection_host;
mod service_worker;
pub mod forms;
pub mod sourcemap;
mod storage_host;
mod timers;
mod timing;

pub use context::{NavigationRequest, WebContext, WebState};
pub use timing::{dom_nanos, dom_ops, set_dom_timing};
pub use dom::{bind_dom, unwrap_doc_key, unwrap_node, DOMHandle};
pub use event::{dispatch_dom_event_with, fire_document_ready};
pub use eventloop::{default_pump_budget, EventLoop, PUMP_BUDGET, PUMP_MS};
pub use observers::{LayoutBoxRect, LayoutSnapshot};
pub use timers::TimerQueue;

/// A nested document frame (iframe). Each frame gets its own `Document` and
/// `WebContext`-like window. NOTE: full per-frame `DOMNode` identity and
/// `frame.src` resource loading through `Fetcher` are not yet wired; see
/// `docs/performance/speedometer-run.md`.
pub struct Frame {
    pub document: std::rc::Rc<std::cell::RefCell<swiftforge_dom::Document>>,
    pub window: swiftforge_js::Value,
    pub src: String,
}

impl Frame {
    pub fn new() -> Self {
        Frame {
            document: std::rc::Rc::new(std::cell::RefCell::new(swiftforge_dom::Document::new())),
            window: swiftforge_js::Value::object(),
            src: String::new(),
        }
    }

    /// Load HTML into this frame's nested document (no resource fetching).
    /// `frame.src` loading through a `Fetcher` is not yet wired.
    pub fn load_html(&mut self, html: &str) {
        self.document = std::rc::Rc::new(std::cell::RefCell::new(swiftforge_html::parse(html)));
    }
}
