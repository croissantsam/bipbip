//! Event dispatch for DOM nodes: the host side of an event target.
//!
//! The listener registry lives in [`super::WebContext`] and the tree walk lives
//! in `swiftforge-js` (`Interpreter::dispatch_event`), so the same phases serve
//! a host-raised event ([`dispatch_dom_event_with`], `EventLoop::dispatch`) and
//! `node.dispatchEvent(event)` from a script. This module keeps the registry's
//! records and builds the events the host raises.
//!
//! A registered listener carries the options `addEventListener` gave it:
//! `capture` (which phase it runs in), `once` (consume it before its first
//! call), and `passive` (`preventDefault()` is muted while it runs). The record
//! has a stable identity so a `once` listener can be dropped before it runs and
//! cannot be resurrected by a throw.

use std::cell::Cell;
use std::rc::Rc;
use swiftforge_dom::{Document, NodeId};
use swiftforge_js::{Interpreter, Value};

use crate::dom::wrap_node;

/// One registered DOM listener.
#[derive(Clone)]
pub struct Listener {
    /// Identity of this registration (unique per process).
    pub id: u64,
    pub doc_key: usize,
    pub node: NodeId,
    pub event_type: String,
    pub callback: Value,
    /// Runs during the capture phase rather than the bubble one.
    pub capture: bool,
    /// Removed before its first call.
    pub once: bool,
    /// `preventDefault()` is a no-op while it runs.
    pub passive: bool,
}

thread_local! {
    static NEXT_LISTENER_ID: Cell<u64> = const { Cell::new(1) };
}

/// A fresh identity for a listener registration; never reused, so a `once`
/// removal cannot match a later registration of the same callback.
pub fn next_listener_id() -> u64 {
    NEXT_LISTENER_ID.with(|c| {
        let id = c.get();
        c.set(id + 1);
        id
    })
}

/// Dispatch a host event of `event_type` to `target`, bubbling to ancestors.
pub fn dispatch_dom_event(
    interp: &mut Interpreter,
    dom: &Rc<std::cell::RefCell<Document>>,
    target: NodeId,
    event_type: &str,
) {
    dispatch_dom_event_with(interp, dom, target, event_type, &[]);
}

/// Dispatch, with extra string fields on the event object (`key` for keys, so a
/// handler can read `event.key` the way it would in a browser).
pub fn dispatch_dom_event_with(
    interp: &mut Interpreter,
    dom: &Rc<std::cell::RefCell<Document>>,
    target: NodeId,
    event_type: &str,
    fields: &[(&str, &str)],
) {
    // Build the event object through `make_event`, so it carries the methods a
    // listener expects (`stopPropagation`, `preventDefault`, `composedPath`).
    let event = crate::context::make_event(event_type, &Value::Undefined, "Event");
    for (name, value) in fields {
        ev_set(&event, name, Value::string(*value));
    }
    // Events raised by the host (click, keydown, input) are semantic UI events:
    // they bubble, as the browser's counterparts do. The page did not create
    // them, which is what `isTrusted` reports.
    ev_set(&event, "bubbles", Value::Bool(true));
    ev_set(&event, "isTrusted", Value::Bool(true));
    dispatch_event_value(interp, dom, target, event);
}

fn ev_set(e: &Value, k: &str, v: Value) {
    if let Value::Object(o) = e {
        o.borrow_mut().set(k, v);
    }
}

/// Dispatch an existing event object (e.g. a script's
/// `new CustomEvent(type, {detail})`) at `target`: the interpreter walks the
/// propagation path and runs the listeners registered on it.
pub fn dispatch_event_value(
    interp: &mut Interpreter,
    dom: &Rc<std::cell::RefCell<Document>>,
    target: NodeId,
    event: Value,
) {
    let target_val = wrap_node(dom, target);
    let _ = interp.dispatch_event(target_val, event);
}

#[allow(unused_imports)]
use swiftforge_js::Context as _Context;
