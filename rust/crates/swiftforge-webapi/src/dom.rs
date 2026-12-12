//! DOM bindings: represent DOM nodes as tagged JS objects and expose the
//! `document` and element APIs used by M2 workloads.
//!
//! Nodes carry `__nodeId` + `__docKey`. `DOMHandle` routes `get`/`set`/`call`
//! to the correct per-document `SharedDom` in a shared registry keyed by
//! `docKey` (0 = main document, >0 = nested iframe documents).

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId, NodeKind};
use swiftforge_js::{Function, Object, Value};

/// The class tag used for DOM node wrapper objects.
pub const DOM_NODE_CLASS: &str = "DOMNode";
/// Property holding the wrapped NodeId (as a number).
pub const NODE_ID_PROP: &str = "__nodeId";
/// Property holding which document (SharedDom) the node belongs to.
pub const DOC_KEY_PROP: &str = "__docKey";

/// A shared, mutable DOM plus the next JS-visible id allocator.
pub type SharedDom = Rc<RefCell<Document>>;
/// Registry of documents keyed by docKey.
pub type DocRegistry = Rc<RefCell<Vec<SharedDom>>>;

/// Wrap a NodeId as a JS object tagged as a DOM node. `doc_key` records which
/// document the node belongs to. `dom` is that document (for tag caching).
pub fn wrap_node(dom: &SharedDom, id: NodeId) -> Value {
    wrap_node_keyed(dom, dom.borrow().doc_key, id)
}

/// Upper bound on the wrapper cache. A page that detaches many nodes would
/// otherwise leave one dead entry per node for the life of the thread.
const NODE_WRAPPER_CAPACITY: usize = 65_536;

thread_local! {
    /// One wrapper per node, so a JS property set through one reference is
    /// visible through every other (`el === document.querySelector(sel)`, and
    /// React's `__reactFiber$…` markers). A weak entry: the wrapper lives as
    /// long as JS holds it, and a collected one is simply built again.
    static NODE_WRAPPERS: RefCell<std::collections::HashMap<(usize, NodeId), std::rc::Weak<RefCell<Object>>>> =
        RefCell::new(std::collections::HashMap::new());
}

/// Store one wrapper, keeping the map bounded. At the limit, entries whose
/// wrapper JS no longer holds are dropped first. If none are dead, the map is
/// cleared: a fresh wrapper is always correct, only its JS properties are lost.
fn cache_wrapper(key: (usize, NodeId), o: &Rc<RefCell<Object>>) {
    NODE_WRAPPERS.with(|c| {
        let mut map = c.borrow_mut();
        if map.len() >= NODE_WRAPPER_CAPACITY {
            map.retain(|_, w| w.strong_count() > 0);
            if map.len() >= NODE_WRAPPER_CAPACITY {
                map.clear();
            }
        }
        map.insert(key, Rc::downgrade(o));
    });
}

/// Wrap a NodeId with an explicit docKey.
pub fn wrap_node_keyed(dom: &SharedDom, doc_key: usize, id: NodeId) -> Value {
    let key = (doc_key, id);
    if let Some(existing) = NODE_WRAPPERS.with(|c| c.borrow().get(&key).and_then(|w| w.upgrade())) {
        return Value::Object(existing);
    }
    let obj = Value::Object(Rc::new(RefCell::new(Object::new(DOM_NODE_CLASS))));
    obj.as_object()
        .borrow_mut()
        .set(NODE_ID_PROP, Value::Number(id.0 as f64));
    obj.as_object()
        .borrow_mut()
        .set(DOC_KEY_PROP, Value::Number(doc_key as f64));
    let tag = dom.borrow().node(id).tag().map(|s| s.to_string());
    if let Some(tag) = tag {
        obj.as_object()
            .borrow_mut()
            .set("__tag", Value::string(tag));
    }
    if let Value::Object(o) = &obj {
        cache_wrapper(key, o);
    }
    obj
}

/// The scroll methods, which exist on every element and do nothing: the page's
/// layout has no scroll position of its own, but a page calls them outright
/// (`ref.current.scrollTo({top: 0})` on a route change) and a missing one is a
/// crash rather than a silent no-op.
pub(crate) fn scroll_noop(key: &str) -> Option<Value> {
    if !matches!(
        key,
        "scrollTo" | "scroll" | "scrollBy" | "scrollIntoView" | "scrollIntoViewIfNeeded"
    ) {
        return None;
    }
    Some(Value::Function(Rc::new(Function::Native(Box::new(
        |_i, _t, _a| Ok(Value::Undefined),
    )))))
}

/// Whether `node` exists in the document `doc_key` resolves to. A wrapper can
/// outlive the document it came from (a JS value kept across a page load, a
/// node read after its frame is gone), and a stale id must answer as a missing
/// member, not index past the end of the arena.
pub(crate) fn node_in_range(handle: &DOMHandle, doc_key: usize, node: NodeId) -> bool {
    (node.0 as usize) < handle.doc(doc_key).borrow().node_count()
}

/// Drop every cached wrapper. A new page reuses `docKey` 0, so a wrapper left
/// by the previous page would answer for the new page's node ids — and read
/// past the end of its arena when the old id is larger. One page per thread
/// (the Speedometer harness runs twenty in one process) makes this a page-load
/// step, not a memory leak.
pub(crate) fn clear_wrappers() {
    NODE_WRAPPERS.with(|c| c.borrow_mut().clear());
}

/// Extract the NodeId from a wrapped DOM node, if it is one.
pub fn unwrap_node(v: &Value) -> Option<NodeId> {
    let obj = match v {
        Value::Object(o) => o,
        _ => return None,
    };
    let o = obj.borrow();
    if o.class != DOM_NODE_CLASS {
        return None;
    }
    match o.get(NODE_ID_PROP) {
        Some(Value::Number(n)) => Some(NodeId(*n as u32)),
        _ => None,
    }
}

/// Which document key a wrapped node belongs to (0 = main document).
pub fn unwrap_doc_key(v: &Value) -> usize {
    let obj = match v {
        Value::Object(o) => o,
        _ => return 0,
    };
    match obj.borrow().get(DOC_KEY_PROP) {
        Some(Value::Number(n)) => *n as usize,
        _ => 0,
    }
}

/// Define a native method on a DOM wrapper object.
pub fn set_method<F>(obj: &Value, name: &str, f: F)
where
    F: Fn(&mut dyn swiftforge_js::NativeHost, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    obj.as_object().borrow_mut().set(
        name,
        Value::Function(Rc::new(Function::Native(Box::new(f)))),
    );
}

/// The backing stores and the source decoder canvas drawing shares with the
/// host: one registry per `DOMHandle`, cloned into every binding. The surfaces
/// and the rasteriser are `swiftforge-canvas` (ADR 0047: a crate owns one family).
pub(crate) type SharedCanvases = swiftforge_canvas::SharedCanvases;

/// Handle type for a DOM node in the web context. Holds the shared document
/// registry keyed by `docKey`.
#[derive(Clone)]
pub struct DOMHandle {
    /// Main document (docKey 0).
    pub dom: SharedDom,
    /// docKey -> document registry.
    pub docs: DocRegistry,
    /// Canvas surfaces by (docKey, node), plus the host's image decoder.
    pub(crate) canvases: SharedCanvases,
}

pub(crate) mod attr_node;
mod bind;
mod canvas_handle;
pub(crate) mod dialog;
pub(crate) mod focus;
mod html_document;
pub(crate) use html_document::create_html_document;
pub(crate) mod popover;
mod handle;
mod selector;
mod serialize;
mod snapshot;
mod style;

pub use bind::*;
pub(crate) use canvas_handle::CanvasNodes;
pub(crate) use swiftforge_canvas::CanvasRegistry;
pub use swiftforge_canvas::ImageDecoder;
pub(crate) use selector::*;
pub(crate) use serialize::*;
pub(crate) use snapshot::*;
pub(crate) use style::*;
