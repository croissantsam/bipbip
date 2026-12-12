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
use swiftforge_js::{Function, Interpreter, Value};

use crate::context::WebContext;
use crate::dom::wrap_node_keyed;

/// `element.requestFullscreen()`, as a method on `node`.
pub(crate) fn request_method(ctx: &WebContext, doc_key: usize, node: NodeId) -> Value {
    let state = ctx.state.clone();
    let dom = ctx.dom_handle().doc(doc_key);
    Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, _args: Vec<Value>| {
            // The document fires one change per transition: asking again for
            // the element that already holds fullscreen changes nothing.
            let already = matches!(*state.fullscreen.borrow(), Some((key, held)) if key == doc_key && held == node);
            if !already {
                *state.fullscreen.borrow_mut() = Some((doc_key, node));
                let root = dom.borrow().root();
                crate::event::dispatch_dom_event_with(it, &dom, root, "fullscreenchange", &[]);
            }
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        },
    ))))
}

/// `document.exitFullscreen()`, as a method on the document.
pub(crate) fn exit_method(ctx: &WebContext, doc_key: usize) -> Value {
    let state = ctx.state.clone();
    let dom = ctx.dom_handle().doc(doc_key);
    Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, _args: Vec<Value>| {
            let held = state.fullscreen.borrow_mut().take();
            if held.is_some() {
                let root = dom.borrow().root();
                crate::event::dispatch_dom_event_with(it, &dom, root, "fullscreenchange", &[]);
            }
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        },
    ))))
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

/// `document.fullscreenElement`: the element in fullscreen, or `null`.
pub(crate) fn element(ctx: &WebContext, doc_key: usize) -> Value {
    match *ctx.state.fullscreen.borrow() {
        Some((key, node)) if key == doc_key => {
            wrap_node_keyed(&ctx.dom_handle().doc(doc_key), doc_key, node)
        }
        _ => Value::Null,
    }
}
