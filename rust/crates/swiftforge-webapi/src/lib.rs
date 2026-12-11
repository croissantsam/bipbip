//! Web APIs: DOM bindings, events, timers, and the task/microtask queues.
//!
//! This layer bridges the JS runtime to the live DOM and provides the host
//! [`Context`] implementation. It owns the event loop used by the page.

mod audio_host;
mod capture;
mod clipboard;
mod context;
mod dom;
mod event;
mod eventloop;
mod fetch_async;
mod fullscreen;
mod geolocation;
mod indexed_db_host;
mod media_host;
mod media_source;
mod messaging;
mod notifications;
mod picture_in_picture;
mod observers;
/// The edit model: a text control's own selection, a `contenteditable` caret,
/// an IME composition, and the `beforeinput` → mutation → `input` order. The
/// family lives in its own crate (ADR 0071); the name stays here because the
/// bindings call it.
pub use swiftforge_editing as editing;
pub mod permissions;
mod selection_host;
pub mod service_worker;
pub mod worker_host;
pub mod forms;
pub mod sourcemap;
mod storage_host;
mod timers;
mod timing;
mod websocket;
mod webgpu;
mod worker;
mod worker_fetch;

pub use context::{NavigationRequest, WebContext, WebState};
pub use timing::{dom_nanos, dom_ops, set_dom_timing};
pub use dom::{bind_dom, unwrap_doc_key, unwrap_node, DOMHandle};
pub use event::{dispatch_dom_event_with, fire_document_ready};
pub use eventloop::{default_pump_budget, EventLoop, PUMP_BUDGET, PUMP_MS};
pub use observers::{LayoutBoxRect, LayoutSnapshot};
pub use fetch_async::Dispatch;
pub use timers::TimerQueue;

/// Move `document.activeElement` in `doc_key` to `node`, or clear it.
///
/// The shell's Tab handling calls this, so the element a key moves to is the
/// one a script reads back, not a second focus of the page's own.
pub fn set_active_element(doc_key: usize, node: Option<swiftforge_dom::NodeId>) {
    crate::dom::focus::set_focused(doc_key, node);
}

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
