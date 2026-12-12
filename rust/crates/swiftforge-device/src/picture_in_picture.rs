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
//! window on the element's layer (ADR 0068). The engine records the state, fires
//! the events and answers the document, so a player that checks
//! `document.pictureInPictureEnabled` and styles itself on
//! `:picture-in-picture` behaves the same once the window is on screen.

use std::rc::Rc;

use swiftforge_js::{Function, NativeHost, Value};

use crate::Host;

/// `document.pictureInPictureElement`: the element in picture-in-picture, or
/// `null`.
pub fn element<H: Host>(page: &Rc<H>, doc_key: usize) -> Value {
    match page.picture_in_picture_element() {
        Some(node) => page.wrap_node(doc_key, node),
        None => Value::Null,
    }
}

/// `document.exitPictureInPicture()`, as a method on the document.
pub fn exit<H: Host + 'static>(page: &Rc<H>, doc_key: usize) -> Value {
    let page = page.clone();
    Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
            if let Some(node) = page.picture_in_picture_element() {
                page.leave_picture_in_picture(doc_key, node);
            }
            let promise = it.new_promise();
            it.resolve_promise(promise.clone(), Value::Undefined)?;
            Ok(Value::Promise(promise))
        },
    ))))
}
