//! `navigator.mediaDevices.getDisplayMedia`: a screen stream behind the prompt.
//!
//! A page cannot read the screen: the renderer is sandboxed (ADR 0010), and the
//! screen belongs to the browser process. So the call raises the display-capture
//! prompt through the device crate, and only a granted answer builds a stream.
//! The frames themselves come from the host ([`DisplayCapture`]), which is the
//! process that owns the capture; this binding never invents a picture.
//!
//! What this slice does, and only this: the `mediaDevices` object, the call, the
//! prompt (`display-capture`), a `NotAllowedError` on refusal, and a
//! `MediaStream` with one live video track whose reads are the host's frames.
//! The shell's own screen capture, a frame queue and an audio track are not
//! here yet; ADR 0080 records them as the next slice.

use std::rc::Rc;

use swiftforge_device::permissions::{self, PermissionKind};
use swiftforge_js::{Function, NativeHost, Value};

use crate::context::{WebContext, WebState};

/// The screen the host can capture: the frames it supplies, and their size.
#[derive(Clone)]
pub struct DisplayCapture {
    pub source: swiftforge_capture::Source,
    pub width: u32,
    pub height: u32,
}

impl WebContext {
    /// Give the page a screen the host can capture, or take it away.
    ///
    /// This is what a granted `getDisplayMedia` answers with: the browser
    /// process (or a test standing in for it) owns the screen and hands over a
    /// source. `None` makes a granted request fail with `NotAllowedError`
    /// instead of a stream that can never show a picture.
    pub fn set_display_capture(&self, capture: Option<DisplayCapture>) {
        *self.state.display_capture.borrow_mut() = capture;
    }
}

/// Install `navigator.mediaDevices`.
pub(crate) fn install(state: &Rc<WebState>, navigator: &Value) {
    let devices = Value::object();
    devices.as_object().borrow_mut().class = "MediaDevices".to_string();
    let page = state.clone();
    let get_display_media = Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn NativeHost, _this: Value, _args: Vec<Value>| {
            let promise = it.new_promise();
            let settle = promise.clone();
            let settled = page.clone();
            // The answer is a page task, like every other prompt's answer.
            permissions::ask(
                &page,
                PermissionKind::DisplayCapture,
                "",
                Box::new(move |it: &mut dyn NativeHost, decision| {
                    if !decision.granted {
                        return it.reject_promise(settle.clone(), not_allowed(&decision.message));
                    }
                    let Some(capture) = settled.display_capture.borrow().clone() else {
                        return it.reject_promise(
                            settle.clone(),
                            not_allowed("the browser has no screen to capture"),
                        );
                    };
                    let stream = swiftforge_capture::capture_stream(
                        it,
                        capture.source,
                        (capture.width, capture.height),
                        "screen".to_string(),
                        None,
                    );
                    it.resolve_promise(settle.clone(), stream)
                }),
            );
            Ok(Value::Promise(promise))
        },
    ))));
    devices
        .as_object()
        .borrow_mut()
        .set("getDisplayMedia", get_display_media);
    navigator.as_object().borrow_mut().set("mediaDevices", devices);
}

/// The error a refused capture raises: the one the spec names.
fn not_allowed(message: &str) -> Value {
    let error = Value::object();
    {
        let mut e = error.as_object().borrow_mut();
        e.class = "DOMException".to_string();
        e.set("name", Value::string("NotAllowedError"));
        e.set(
            "message",
            Value::string(if message.is_empty() {
                "the user denied screen capture".to_string()
            } else {
                message.to_string()
            }),
        );
    }
    error
}
