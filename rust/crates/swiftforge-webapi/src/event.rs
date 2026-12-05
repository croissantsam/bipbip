//! Event dispatch for DOM nodes.
//!
//! Handlers are stored in the [`super::WebContext`] keyed by
//! (docKey, NodeId, type, capture). Dispatch follows the DOM phases: capture
//! (root down to the target's parent), at the target (capture *and* bubble
//! listeners, in registration order), then bubbling (target's parent up to the
//! root) when `event.bubbles` is set. `event.target`, `event.currentTarget`,
//! `event.eventPhase` and `stopPropagation`/`stopImmediatePropagation` are
//! honoured.

use std::cell::RefCell;
use std::rc::Rc;
use swiftforge_dom::{Document, NodeId};
use swiftforge_js::{Context, Interpreter, Object, Value};

use crate::dom::wrap_node;

/// A registered listener: `(docKey, node, type, callback, capture)`.
pub type DomHandler = (usize, NodeId, String, Value, bool);

/// Dispatch a DOM event of `event_type` to `target`, bubbling to ancestors.
/// `handlers` maps (docKey, NodeId, type, capture) -> callback.
pub fn dispatch_dom_event(
    interp: &mut Interpreter,
    dom: &Rc<RefCell<Document>>,
    target: NodeId,
    event_type: &str,
    handlers: &[DomHandler],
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
    handlers: &[DomHandler],
    fields: &[(&str, &str)],
) {
    // Build the event object through `make_event`, so it carries the methods a
    // listener expects (`stopPropagation`, `preventDefault`, `currentTarget`).
    let event = crate::context::make_event(event_type, &Value::Undefined, "Event");
    for (name, value) in fields {
        ev_set(&event, name, Value::string(*value));
    }
    // Events raised by the host (click, keydown, input) are semantic UI events:
    // they bubble, as the browser's counterparts do.
    ev_set(&event, "bubbles", Value::Bool(true));
    dispatch_event_value(interp, dom, target, event, event_type, handlers);
}

fn ev_set(e: &Value, k: &str, v: Value) {
    if let Value::Object(o) = e {
        o.borrow_mut().set(k, v);
    }
}

fn ev_get(e: &Value, k: &str) -> Option<Value> {
    if let Value::Object(o) = e {
        o.borrow().get(k).cloned()
    } else {
        None
    }
}

fn ev_flag(e: &Value, k: &str) -> bool {
    matches!(ev_get(e, k), Some(v) if v.is_truthy())
}

/// Dispatch an existing event object (e.g. a JS `new CustomEvent(type, {detail})`)
/// at `target`: sets `target`, walks the propagation path and calls the
/// listeners registered on it.
pub fn dispatch_event_value(
    interp: &mut Interpreter,
    dom: &Rc<RefCell<Document>>,
    target: NodeId,
    event: Value,
    event_type: &str,
    handlers: &[DomHandler],
) {
    let target_val = wrap_node(dom, target);
    ev_set(&event, "target", target_val.clone());
    ev_set(&event, "currentTarget", Value::Null);
    ev_set(&event, "eventPhase", Value::Number(0.0));
    // Propagation state belongs to this dispatch, not to the object's creation.
    ev_set(&event, "__stopped", Value::Bool(false));
    ev_set(&event, "__immediate", Value::Bool(false));
    let bubbles = ev_flag(&event, "bubbles");

    let doc_key = dom.borrow().doc_key;
    // The propagation path: target, then its ancestors up to the document.
    let mut path = vec![target];
    {
        let d = dom.borrow();
        let mut cur = d.node(target).parent();
        while let Some(p) = cur {
            path.push(p);
            cur = d.node(p).parent();
        }
    }

    let mut stopped = false;
    // 1. Capture: root down to the target's parent.
    for &node in path.iter().skip(1).rev() {
        if stopped {
            break;
        }
        let node_val = wrap_node(dom, node);
        ev_set(&event, "currentTarget", node_val.clone());
        ev_set(&event, "eventPhase", Value::Number(1.0));
        for (k, nid, ty, cb, capture) in handlers {
            if !*capture || *k != doc_key || *nid != node || ty != event_type {
                continue;
            }
            let _ = interp.invoke(node_val.clone(), cb.clone(), vec![event.clone()]);
            if ev_flag(&event, "__immediate") {
                break;
            }
        }
        if ev_flag(&event, "__stopped") {
            stopped = true;
        }
    }
    // 2. At the target: capture and bubble listeners in registration order.
    if !stopped {
        ev_set(&event, "currentTarget", target_val.clone());
        ev_set(&event, "eventPhase", Value::Number(2.0));
        for (k, nid, ty, cb, _capture) in handlers {
            if *k != doc_key || *nid != target || ty != event_type {
                continue;
            }
            let _ = interp.invoke(target_val.clone(), cb.clone(), vec![event.clone()]);
            if ev_flag(&event, "__immediate") {
                break;
            }
        }
        if ev_flag(&event, "__stopped") {
            stopped = true;
        }
    }
    // 3. Bubble: the target's parent up to the root.
    if bubbles && !stopped {
        for &node in path.iter().skip(1) {
            let node_val = wrap_node(dom, node);
            ev_set(&event, "currentTarget", node_val.clone());
            ev_set(&event, "eventPhase", Value::Number(3.0));
            for (k, nid, ty, cb, capture) in handlers {
                if *capture || *k != doc_key || *nid != node || ty != event_type {
                    continue;
                }
                let _ = interp.invoke(node_val.clone(), cb.clone(), vec![event.clone()]);
                if ev_flag(&event, "__immediate") {
                    break;
                }
            }
            if ev_flag(&event, "__stopped") {
                break;
            }
        }
    }
    // Dispatch is over: neither phase nor current target survive it.
    ev_set(&event, "eventPhase", Value::Number(0.0));
    ev_set(&event, "currentTarget", Value::Null);
}

/// Helper trait to invoke a callback value with a `this`.
pub trait DispatchExt {
    fn call_method_dispatch(
        &mut self,
        this: Value,
        f: Value,
        args: Vec<Value>,
    ) -> swiftforge_js::Result<Value>;
}

impl<'a> DispatchExt for Interpreter<'a> {
    fn call_method_dispatch(
        &mut self,
        this: Value,
        f: Value,
        args: Vec<Value>,
    ) -> swiftforge_js::Result<Value> {
        self.invoke(this, f, args)
    }
}

/// Silence unused import warning for Context in this module.
#[allow(unused_imports)]
use Context as _Context;
