//! Event dispatch for DOM nodes.
//!
//! Handlers are stored in the [`super::WebContext`] keyed by (NodeId, type).
//! Dispatch walks the ancestor chain (bubbling) and invokes each handler with a
//! JS event object.

use swiftforge_dom::{Document, NodeId};
use swiftforge_js::{Context, Interpreter, Object, Value};
use std::cell::RefCell;
use std::rc::Rc;

use crate::dom::wrap_node;

/// Dispatch a DOM event of `event_type` to `target`, bubbling to ancestors.
/// `handlers` maps (NodeId, type) -> Vec<callback Value>.
pub fn dispatch_dom_event(
    interp: &mut Interpreter,
    dom: &Rc<RefCell<Document>>,
    target: NodeId,
    event_type: &str,
    handlers: &[(usize, NodeId, String, Value)],
) {
    dispatch_dom_event_with(interp, dom, target, event_type, handlers, &[]);
}

/// Dispatch, with extra string fields on the event object (`key` for keys, so a
/// handler can read `event.key` the way it would in a browser).
pub fn dispatch_dom_event_with(
    interp: &mut Interpreter,
    dom: &Rc<RefCell<Document>>,
    target: NodeId,
    event_type: &str,
    handlers: &[(usize, NodeId, String, Value)],
    fields: &[(&str, &str)],
) {
    // Build the event object.
    let event = Value::Object(Rc::new(RefCell::new(Object::new("Event"))));
    event
        .as_object()
        .borrow_mut()
        .set("type", Value::string(event_type));
    for (name, value) in fields {
        event
            .as_object()
            .borrow_mut()
            .set(*name, Value::string(*value));
    }
    // build target value
    let target_val = wrap_node(dom, target);
    event.as_object().borrow_mut().set("target", target_val.clone());

    // Collect the propagation path: target then ancestors.
    let mut path = vec![target];
    {
        let d = dom.borrow();
        let mut cur = d.node(target).parent();
        while let Some(p) = cur {
            path.push(p);
            cur = d.node(p).parent();
        }
    }

    let doc_key = dom.borrow().doc_key;
    for node in path {
        let node_val = wrap_node(dom, node);
        for (k, nid, ty, cb) in handlers {
            if *k == doc_key && *nid == node && ty == event_type {
                let _ = interp.call_method_dispatch(node_val.clone(), cb.clone(), vec![event.clone()]);
            }
        }
    }
}

/// Helper trait to invoke a callback value with a `this`.
pub trait DispatchExt {
    fn call_method_dispatch(&mut self, this: Value, f: Value, args: Vec<Value>) -> swiftforge_js::Result<Value>;
}

impl<'a> DispatchExt for Interpreter<'a> {
    fn call_method_dispatch(&mut self, this: Value, f: Value, args: Vec<Value>) -> swiftforge_js::Result<Value> {
        // Reuse the public call path by wrapping in a 0-arg member call is not
        // exposed; instead call via the Context by treating f as callee.
        // The interpreter exposes `call` only internally, so we go through a
        // tiny shim: define a temp and call. Simpler: use eval of a Call is not
        // available here, so we rely on Interpreter::invoke (added below).
        self.invoke(this, f, args)
    }
}

/// Silence unused import warning for Context in this module.
#[allow(unused_imports)]
use Context as _Context;