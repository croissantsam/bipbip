//! The Fullscreen API: one element at a time, and the document knows which.
//!
//! `element.requestFullscreen()` moves the element into fullscreen and returns a
//! promise; `document.exitFullscreen()` leaves it; `document.fullscreenElement`
//! reads the element that is there, or `null`. Every change fires
//! `fullscreenchange` at the document, which is where frameworks listen.
//!
//! What this module does not do is resize anything. Fullscreen is a request the
//! *host* carries out: the shell hides its chrome and sizes the page to the
//! screen. The engine records the change, fires the event and reports the
//! element, so a page that styles itself with `:fullscreen` behaves the same
//! once the shell catches up. A page cannot make the request succeed on its own:
//! a browser that ignores it would be the honest alternative, and a fake resize
//! would not be.
//!
//! One element at a time, as the spec says: a second `requestFullscreen` while
//! one element holds it moves the state to the new element — the document fires
//! one change, not two.

use std::rc::Rc;

use swiftforge_dom::NodeId;
use swiftforge_js::{Function, NativeHost, Value};

use crate::Host;

/// `element.requestFullscreen()`, as a method on `node`.
pub fn request<H: Host + 'static>(page: &Rc<H>, doc_key: usize, node: NodeId) -> Value {
    let page = page.clone();
    Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
            // The document fires one change per transition: asking again for
            // the element that already holds fullscreen changes nothing.
            let already = matches!(
                *page.fullscreen().borrow(),
                Some((key, held)) if key == doc_key && held == node
            );
            if !already {
                *page.fullscreen().borrow_mut() = Some((doc_key, node));
                page.fire_at_document(it, doc_key, "fullscreenchange");
            }
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        },
    ))))
}

/// `document.exitFullscreen()`, as a method on the document.
pub fn exit<H: Host + 'static>(page: &Rc<H>, doc_key: usize) -> Value {
    let page = page.clone();
    Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
            let held = page.fullscreen().borrow_mut().take();
            if held.is_some() {
                page.fire_at_document(it, doc_key, "fullscreenchange");
            }
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        },
    ))))
}

/// `document.fullscreenElement`: the element in fullscreen, or `null`.
pub fn element<H: Host>(page: &Rc<H>, doc_key: usize) -> Value {
    match *page.fullscreen().borrow() {
        Some((key, node)) if key == doc_key => page.wrap_node(doc_key, node),
        _ => Value::Null,
    }
}
