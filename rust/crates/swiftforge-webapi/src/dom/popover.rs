//! Which element is an open popover in each document.
//!
//! `showPopover()`, `togglePopover()` and a click on a `popovertarget` control
//! record the element here; `hidePopover()` clears it when it names the same
//! element. The page reads it after a script runs or a click arrives: the
//! cascade matches `:popover-open` on it, and its box is lifted into the top
//! layer. A popover has no `open` attribute (unlike a `<dialog>`), so this
//! record is the only place the state lives. State is per thread, like the
//! `:focus` chain, because every page runs on the thread that made it.

use std::cell::RefCell;

use swiftforge_dom::NodeId;
use swiftforge_js::Value;

use crate::dom::SharedDom;

thread_local! {
    /// The document and element the last `showPopover()` opened.
    static OPEN: RefCell<Option<(usize, NodeId)>> = const { RefCell::new(None) };
}

/// Record `node` as `doc_key`'s open popover. Only one is open at a time: an
/// "auto" popover dismisses the one it replaces, as a browser does.
pub(crate) fn set(doc_key: usize, node: NodeId) {
    OPEN.with(|o| *o.borrow_mut() = Some((doc_key, node)));
}

/// Clear `doc_key`'s entry when `node` is the popover it names: hiding another
/// element must not close this one.
pub(crate) fn close(doc_key: usize, node: NodeId) {
    OPEN.with(|o| {
        let mut slot = o.borrow_mut();
        if *slot == Some((doc_key, node)) {
            *slot = None;
        }
    });
}

/// The open popover of `doc_key`, if it has one.
pub(crate) fn open_in(doc_key: usize) -> Option<NodeId> {
    OPEN.with(|o| match *o.borrow() {
        Some((key, node)) if key == doc_key => Some(node),
        _ => None,
    })
}

/// Forget the open popover. A fresh page calls this so one document never
/// inherits another's top layer.
pub(crate) fn clear() {
    OPEN.with(|o| *o.borrow_mut() = None);
}

/// Whether `method` (`showPopover`, `hidePopover`, `togglePopover`) asks to
/// open the element, from the state it has now.
pub(crate) fn wants_open(doc_key: usize, node: NodeId, method: &str) -> bool {
    let shown = open_in(doc_key) == Some(node);
    match method {
        "hidePopover" => false,
        "togglePopover" => !shown,
        _ => true,
    }
}

/// Write the state without its events. Only the interp-less call path uses
/// this; a script call and a `popovertarget` click go through [`call`].
pub(crate) fn apply(doc_key: usize, node: NodeId, open: bool) {
    if open {
        set(doc_key, node);
    } else {
        close(doc_key, node);
    }
}

/// Serve `showPopover()`, `hidePopover()` or `togglePopover()` on `node`: the
/// state changes and the element fires its events.
///
/// `beforetoggle` fires before the change and can cancel it; `toggle` fires
/// after it. Both carry `oldState` and `newState` (`open` or `closed`). The
/// page's `popovertarget` click calls this too, so a click and a script raise
/// the same events.
pub fn call(
    interp: &mut dyn swiftforge_js::NativeHost,
    dom: &SharedDom,
    doc_key: usize,
    node: NodeId,
    method: &str,
) -> swiftforge_js::Result<Value> {
    // Only an element with a `popover` attribute opens this way.
    if dom.borrow().node(node).attributes().get("popover").is_none() {
        return Ok(Value::Undefined);
    }
    let shown = open_in(doc_key) == Some(node);
    let open = wants_open(doc_key, node, method);
    if open == shown {
        return Ok(Value::Undefined);
    }
    let (old, new) = if shown { ("open", "closed") } else { ("closed", "open") };
    if !fire(interp, dom, node, "beforetoggle", old, new) {
        apply(doc_key, node, open);
        fire(interp, dom, node, "toggle", old, new);
    }
    Ok(Value::Undefined)
}

/// Fire `event_type` at `node` with the two states. Answers whether a handler
/// canceled it; only `beforetoggle` is cancelable, as in a browser.
fn fire(
    interp: &mut dyn swiftforge_js::NativeHost,
    dom: &SharedDom,
    node: NodeId,
    event_type: &str,
    old: &str,
    new: &str,
) -> bool {
    let event = crate::context::make_event(event_type, &Value::Undefined, "Event");
    if let Value::Object(o) = &event {
        let mut b = o.borrow_mut();
        b.set("oldState", Value::string(old));
        b.set("newState", Value::string(new));
        b.set("bubbles", Value::Bool(true));
        b.set("cancelable", Value::Bool(event_type == "beforetoggle"));
        b.set("isTrusted", Value::Bool(true));
    }
    crate::event::dispatch_event_value(interp, dom, node, event.clone());
    match &event {
        Value::Object(o) => o
            .borrow()
            .get("defaultPrevented")
            .map(|v| v.is_truthy())
            .unwrap_or(false),
        _ => false,
    }
}
