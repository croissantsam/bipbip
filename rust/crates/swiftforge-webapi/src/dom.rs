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

/// Wrap a NodeId with an explicit docKey.
pub fn wrap_node_keyed(dom: &SharedDom, doc_key: usize, id: NodeId) -> Value {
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
    obj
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
    F: Fn(&mut swiftforge_js::Interpreter, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    obj.as_object().borrow_mut().set(
        name,
        Value::Function(Rc::new(Function::Native(Box::new(f)))),
    );
}

/// Handle type for a DOM node in the web context. Holds the shared document
/// registry keyed by `docKey`.
#[derive(Clone)]
pub struct DOMHandle {
    /// Main document (docKey 0).
    pub dom: SharedDom,
    /// docKey -> document registry.
    pub docs: DocRegistry,
}

mod bind;
mod handle;
mod selector;
mod serialize;
mod snapshot;
mod style;

pub use bind::*;
pub(crate) use selector::*;
pub(crate) use serialize::*;
pub(crate) use snapshot::*;
pub(crate) use style::*;
