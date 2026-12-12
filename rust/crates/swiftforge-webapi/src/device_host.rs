//! The page host's half of the device contract (`swiftforge_device::Host`).
//!
//! The device APIs — permissions, notifications, geolocation, the clipboard,
//! fullscreen and picture-in-picture — live in their own crate (ADR 0071). They
//! need six facts from the host that owns a document: the origin that asks, the
//! permission state, the element in fullscreen, the timer queue that makes an
//! answer the next task, the clock a position is stamped with, and the DOM
//! plumbing that wraps a node and fires an event at a document. This is where
//! `WebState` answers them; no other field crosses the boundary.

use swiftforge_dom::NodeId;
use swiftforge_js::{NativeHost, Value};

use crate::context::{WebContext, WebState};

impl swiftforge_device::Host for WebState {
    fn origin_key(&self) -> String {
        self.document_origin
            .borrow()
            .as_ref()
            .map(|o| o.key())
            .unwrap_or_else(|| "null".to_string())
    }

    fn permissions(&self) -> &std::cell::RefCell<swiftforge_device::Permissions> {
        &self.permissions
    }

    fn fullscreen(&self) -> &std::cell::RefCell<Option<(usize, NodeId)>> {
        &self.fullscreen
    }

    fn schedule_task(&self, callback: Value) {
        // A prompt's answer is a page task, so it shares the timer queue with
        // `setTimeout(…, 0)`: the order a page sees is the one it saw before the
        // split.
        self.timers.borrow_mut().schedule(0.0, None, callback);
    }

    fn elapsed_ms(&self) -> f64 {
        self.perf_start.elapsed().as_millis() as f64
    }

    fn wrap_node(&self, doc_key: usize, node: NodeId) -> Value {
        let dom = self.document_of(doc_key);
        crate::dom::wrap_node_keyed(&dom, doc_key, node)
    }

    fn fire_at_document(&self, interp: &mut dyn NativeHost, doc_key: usize, kind: &str) {
        let Some(dom) = self.documents.borrow().get(doc_key).cloned() else {
            return;
        };
        let root = dom.borrow().root();
        crate::event::dispatch_dom_event_with(interp, &dom, root, kind, &[]);
    }

    fn picture_in_picture_element(&self) -> Option<NodeId> {
        let dom = self.dom.clone();
        let nodes = crate::context::media_state::media_nodes(&dom.borrow());
        nodes.into_iter().find(|node| {
            matches!(
                swiftforge_media::element_property(&dom, *node, "pictureInPicture"),
                Some(Value::Bool(true))
            )
        })
    }

    fn leave_picture_in_picture(&self, doc_key: usize, node: NodeId) {
        let dom = self.document_of(doc_key);
        swiftforge_media::transport(&dom, node, "pip-exit", 0.0);
    }
}

impl WebState {
    /// The document `doc_key` names, or the main document when it is unknown: a
    /// node read after its frame is gone must answer, not index past the end.
    fn document_of(&self, doc_key: usize) -> crate::dom::SharedDom {
        self.documents
            .borrow()
            .get(doc_key)
            .cloned()
            .unwrap_or_else(|| self.dom.clone())
    }
}

impl WebContext {
    /// The element in fullscreen: its document and its node. The host reads
    /// this to size the page to the screen.
    pub fn fullscreen_element(&self) -> Option<(usize, NodeId)> {
        *self.state.fullscreen.borrow()
    }

    /// Record the element in fullscreen (or clear it), for a host that offers
    /// its own control. The script path goes through `requestFullscreen`.
    pub fn set_fullscreen_element(&self, held: Option<(usize, NodeId)>) {
        *self.state.fullscreen.borrow_mut() = held;
    }
}
