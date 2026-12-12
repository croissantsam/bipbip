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

/// A handler set through an event handler IDL attribute (`el.onclick = fn`).
///
/// It cannot live on the DOM wrapper: the engine builds a wrapper on demand and
/// drops it when JS stops holding it, so a handler written in one script is gone
/// in the next (`Speedometer` wires its Start Test button this way). The record
/// sits next to the listeners and `node_listeners` hands it to the dispatcher.
#[derive(Clone)]
pub struct HandlerProp {
    /// Identity of this registration, from the same counter as a listener.
    pub id: u64,
    pub doc_key: usize,
    pub node: NodeId,
    pub event_type: String,
    pub callback: Value,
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

/// Dispatch, with extra string fields on the event object (`key` for keys, so a
/// handler can read `event.key` the way it would in a browser).
pub fn dispatch_dom_event_with(
    interp: &mut dyn swiftforge_js::NativeHost,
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

/// Fire a document's `DOMContentLoaded` as a real event, then the handlers the
/// window registered for `load`.
///
/// `DOMContentLoaded` is dispatched *at the document* and bubbles, because that
/// is where pages listen for it: `document.addEventListener(...)` (jQuery's
/// ready, Angular's bootstrap, Vue's mount, Lit, Svelte, custom elements) relies
/// on the document listener running, and a window listener sees it through the
/// bubble path. `load` itself is fired on the window, whose listeners live in the
/// context's `window_handlers` list rather than on a DOM node.
pub fn fire_document_ready(
    interp: &mut dyn swiftforge_js::NativeHost,
    doc_val: &Value,
    window_handlers: &[(String, Value)],
    window: Option<&Value>,
) -> Vec<String> {
    // A load handler that throws must not vanish: the page's own bootstrap is
    // usually the only place an app can report that it failed to start.
    let mut errors = Vec::new();
    let set_state = |s: &str| {
        if let Value::Object(o) = doc_val {
            o.borrow_mut().set("readyState", Value::string(s));
        }
    };
    set_state("interactive");
    for ty in ["DOMContentLoaded", "load"] {
        if ty == "load" {
            set_state("complete");
        }
        if ty == "DOMContentLoaded" {
            let ev = crate::context::make_event(ty, &Value::Undefined, "Event");
            ev_set(&ev, "bubbles", Value::Bool(true));
            ev_set(&ev, "isTrusted", Value::Bool(true));
            if let Err(e) = interp.dispatch_event(doc_val.clone(), ev) {
                errors.push(format!("DOMContentLoaded listener: {e}"));
            }
        }
        let handlers: Vec<Value> = window_handlers
            .iter()
            .filter(|(t, _)| t == ty)
            .map(|(_, cb)| cb.clone())
            .collect();
        for h in handlers {
            if let Err(e) = interp.invoke(Value::Undefined, h, Vec::new()) {
                errors.push(format!("{ty} listener: {e}"));
            }
        }
        // `window.onload = …` is the other half of the same event: a handler
        // attribute fires alongside the listeners `addEventListener` added.
        if ty == "load" {
            if let Some(w) = window {
                let attr = match w {
                    Value::Object(o) => o.borrow().get("onload").cloned(),
                    _ => None,
                };
                if let Some(h) = attr {
                    if !matches!(h, Value::Undefined | Value::Null) {
                        if let Err(e) = interp.invoke(w.clone(), h, Vec::new()) {
                            errors.push(format!("onload handler: {e}"));
                        }
                    }
                }
            }
        }
        let _ = interp.drain_microtasks();
    }
    errors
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
    interp: &mut dyn swiftforge_js::NativeHost,
    dom: &Rc<std::cell::RefCell<Document>>,
    target: NodeId,
    event: Value,
) {
    let target_val = wrap_node(dom, target);
    // A listener that throws must be visible (the page's own failure to update
    // is otherwise silent), and the microtask checkpoint follows every task:
    // Svelte schedules its `flush` with `Promise.resolve().then(flush)`, so a
    // dispatched `keydown`/`click` only produces DOM changes once this runs.
    if let Err(e) = interp.dispatch_event(target_val, event) {
        interp.ctx().report_error(&format!("event listener: {e}"));
    }
    if let Err(e) = interp.drain_microtasks() {
        interp.ctx().report_error(&format!("microtask: {e}"));
    }
}
