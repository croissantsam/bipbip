//! Picture-in-picture: `document.pictureInPictureElement`, `pictureInPictureEnabled`
//! and `exitPictureInPicture`.
//!
//! `video.requestPictureInPicture()` lives in `swiftforge-media`, with the
//! element's own state, because the request is the element's: it records which
//! element holds it and fires `enterpictureinpicture`. This module is the
//! document's side, which is where a page looks to know whether the mode exists
//! and which element holds it.
//!
//! What this module does not do is show a window. The mode is a request the
//! *host* carries out: the shell's player opens a system picture-in-picture
//! window on the element's layer (ADR 0067). The engine records the state, fires
//! the events and answers the document, so a player that checks
//! `document.pictureInPictureEnabled` and styles itself on
//! `:picture-in-picture` behaves the same once the window is on screen.

use std::rc::Rc;

use swiftforge_dom::NodeId;
use swiftforge_js::{Function, Interpreter, Value};

use crate::context::WebContext;
use crate::dom::wrap_node_keyed;

/// The element that holds picture-in-picture in this document, if any.
pub(crate) fn held(ctx: &WebContext, doc_key: usize) -> Option<NodeId> {
    match *ctx.state.dom.borrow().root() {
        _ if doc_key != ctx.state.doc_key.get() => None,
        _ => ctx
            .media_elements()
            .into_iter()
            .find(|m| m.picture_in_picture)
            .map(|m| m.node),
    }
}

/// `document.pictureInPictureElement`: the element in picture-in-picture, or
/// `null`.
pub(crate) fn element(ctx: &WebContext, doc_key: usize) -> Value {
    match held(ctx, doc_key) {
        Some(node) => wrap_node_keyed(&ctx.dom_handle().doc(doc_key), doc_key, node),
        None => Value::Null,
    }
}

/// `document.exitPictureInPicture()`, as a method on the document.
pub(crate) fn exit_method(ctx: &WebContext, doc_key: usize) -> Value {
    let media = ctx.media_elements();
    let dom = ctx.dom_handle().doc(doc_key);
    Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut Interpreter, _this: Value, _args: Vec<Value>| {
            if let Some(held) = held_in(&media) {
                swiftforge_media::transport(&dom, held, "pip-exit", 0.0);
            }
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        },
    ))))
}

/// The element the caller read before the method ran: the request it answers is
/// the state at that instant, as the document reported it.
fn held_in(media: &[crate::context::MediaElement]) -> Option<NodeId> {
    media.iter().find(|m| m.picture_in_picture).map(|m| m.node)
}
