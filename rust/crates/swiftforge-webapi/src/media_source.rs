//! Media Source Extensions: `MediaSource`, `SourceBuffer` and the object URL.
//!
//! A page creates a source, names a MIME type with `addSourceBuffer`, appends
//! bytes with `appendBuffer`, and hands the object URL to a `<video>`. The
//! bytes live in `swiftforge-media` (`media_source`), because the element that
//! demuxes them is there; this module is the page's surface.
//!
//! The slice is honest about its size: one complete MP4 or WebM file per
//! source, read when the element loads the URL. Fragmented media segments
//! (`moof`) and a second append are refused with the buffer's `error`, not read
//! as if they were the whole file.

use std::rc::Rc;

use swiftforge_js::{Error, Function, Interpreter, Value};

use crate::context::WebState;
use crate::messaging::{dispatch_object, install_event_target};

/// Install `MediaSource`, plus `URL.createObjectURL` and
/// `URL.revokeObjectURL`. Called from `install_globals` after `URL` exists.
pub(crate) fn install(
    interp: &mut dyn swiftforge_js::NativeHost,
    global: &swiftforge_js::runtime::Env,
    state: &Rc<WebState>,
) {
    let ctor_state = state.clone();
    let ctor = Value::Function(Rc::new(Function::Native(Box::new(move |_it, _this, _args| {
        Ok(build(&ctor_state))
    }))));
    global
        .borrow_mut()
        .define("MediaSource".to_string(), ctor);

    // `URL` belongs to the JS runtime: the media surface adds its two object-URL
    // methods rather than a second constructor a page could tell apart.
    let Some(url) = global.borrow().get("URL") else {
        return;
    };
    let create = Value::Function(Rc::new(Function::Native(Box::new(|_it, _t, args| {
        let Some(Value::Object(object)) = args.first() else {
            return Err(Error::new("TypeError: createObjectURL needs a MediaSource"));
        };
        let id = object
            .borrow()
            .get("__sfMediaSource")
            .map(|v| v.to_number() as u64);
        let Some(id) = id else {
            return Err(Error::new("TypeError: createObjectURL needs a MediaSource"));
        };
        Ok(Value::string(swiftforge_media::media_source::object_url(id)))
    }))));
    let _ = interp.set_function_property(&url, "createObjectURL", create);
    let revoke = Value::Function(Rc::new(Function::Native(Box::new(|_it, _t, args| {
        if let Some(Value::String(url)) = args.first() {
            swiftforge_media::media_source::revoke(url);
        }
        Ok(Value::Undefined)
    }))));
    let _ = interp.set_function_property(&url, "revokeObjectURL", revoke);
}

/// The MIME types a `SourceBuffer` may name: the containers the demuxer reads.
fn supported(mime: &str) -> bool {
    matches!(
        mime.split(';')
            .next()
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase()
            .as_str(),
        "video/mp4" | "video/webm" | "video/x-matroska" | "video/mkv"
    )
}

/// The `MediaSource` object a page gets from `new MediaSource()`.
fn build(state: &Rc<WebState>) -> Value {
    let id = swiftforge_media::media_source::create();
    let ms = Value::object();
    {
        let mut o = ms.as_object().borrow_mut();
        o.class = "MediaSource".to_string();
        o.set("__sfMediaSource", Value::Number(id as f64));
        o.set("readyState", Value::string("open"));
        o.set("duration", Value::Number(f64::NAN));
        o.set("sourceBuffers", Value::array(Vec::new()));
        o.set("activeSourceBuffers", Value::array(Vec::new()));
    }
    install_event_target(&ms);

    let buffers = Rc::downgrade(&ms.as_object());
    let add_state = state.clone();
    let add = Value::Function(Rc::new(Function::Native(Box::new(move |_it, _this, args| {
        let mime = args.first().map(|v| v.to_string()).unwrap_or_default();
        if !supported(&mime) {
            return Err(Error::new(
                "NotSupportedError: this engine reads video/mp4, video/webm and video/x-matroska",
            ));
        }
        swiftforge_media::media_source::set_mime(id, mime.clone());
        let buffer = build_buffer(id, mime, add_state.clone());
        if let Some(ms) = buffers.upgrade() {
            if let Some(Value::Object(list)) = ms.borrow().get("sourceBuffers") {
                list.borrow_mut().elements.push(buffer.clone());
            }
        }
        Ok(buffer)
    }))));
    ms.as_object().borrow_mut().set("addSourceBuffer", add);

    let for_end = ms.clone();
    let end = Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, _args: Vec<Value>| {
            swiftforge_media::media_source::end(id);
            for_end
                .as_object()
                .borrow_mut()
                .set("readyState", Value::string("ended"));
            let event = event_of("sourceended", &for_end);
            let _ = dispatch_object(it, &for_end, "sourceended", event);
            Ok(Value::Undefined)
        },
    ))));
    ms.as_object().borrow_mut().set("endOfStream", end);
    ms
}

/// One `SourceBuffer`, bound to its source and its MIME type.
fn build_buffer(id: u64, mime: String, state: Rc<WebState>) -> Value {
    let buffer = Value::object();
    {
        let mut o = buffer.as_object().borrow_mut();
        o.class = "SourceBuffer".to_string();
        o.set("mime", Value::string(mime.clone()));
        o.set("mode", Value::string("segments"));
        o.set("updating", Value::Bool(false));
        o.set("timestampOffset", Value::Number(0.0));
        o.set("appendWindowStart", Value::Number(0.0));
        o.set("appendWindowEnd", Value::Number(f64::INFINITY));
        o.set("error", Value::Null);
    }
    install_event_target(&buffer);

    let for_append = buffer.clone();
    let for_state = state.clone();
    let bind = mime;
    let append = Value::Function(Rc::new(Function::Native(Box::new(move |it, _this, args| {
        let Some(bytes) = args.first().and_then(bytes_of) else {
            return Err(Error::new(
                "TypeError: appendBuffer needs an ArrayBuffer or a typed array",
            ));
        };
        // `updating` is true for the whole append, as the spec says: a page
        // that appends again before `updateend` is told the buffer is busy.
        for_append
            .as_object()
            .borrow_mut()
            .set("updating", Value::Bool(true));
        match swiftforge_media::media_source::append(id, &bind, bytes) {
            Ok(()) => {
                let done = for_append.clone();
                let task = Value::Function(Rc::new(Function::Native(Box::new(
                    move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, _args: Vec<Value>| {
                        done.as_object()
                            .borrow_mut()
                            .set("updating", Value::Bool(false));
                        let event = event_of("updateend", &done);
                        let _ = dispatch_object(it, &done, "updateend", event);
                        Ok(Value::Undefined)
                    },
                ))));
                for_state.timers.borrow_mut().schedule(0.0, None, task);
                Ok(Value::Undefined)
            }
            Err(why) => {
                // A decode error is reported on the buffer, not thrown: the
                // page hears `error` and reads `sourceBuffer.error`.
                for_append
                    .as_object()
                    .borrow_mut()
                    .set("updating", Value::Bool(false));
                for_append
                    .as_object()
                    .borrow_mut()
                    .set("error", dom_exception("NotSupportedError", &why));
                let event = event_of("error", &for_append);
                let _ = dispatch_object(it, &for_append, "error", event);
                Ok(Value::Undefined)
            }
        }
    }))));
    buffer.as_object().borrow_mut().set("appendBuffer", append);
    buffer
}

/// The bytes of an `ArrayBuffer` or a byte typed array, as a page builds one.
fn bytes_of(value: &Value) -> Option<Vec<u8>> {
    let Value::Object(object) = value else {
        return None;
    };
    let object = object.borrow();
    match object.class.as_str() {
        "Uint8Array" | "Uint8ClampedArray" | "Int8Array" | "ArrayBuffer" => {
            Some(object.elements.iter().map(|v| v.to_number() as u8).collect())
        }
        _ => None,
    }
}

fn event_of(kind: &str, target: &Value) -> Value {
    let event = Value::object();
    {
        let mut e = event.as_object().borrow_mut();
        e.class = "Event".to_string();
        e.set("type", Value::string(kind));
        e.set("target", target.clone());
        e.set("currentTarget", target.clone());
    }
    event
}

fn dom_exception(name: &str, message: &str) -> Value {
    let error = Value::object();
    {
        let mut e = error.as_object().borrow_mut();
        e.class = "DOMException".to_string();
        e.set("name", Value::string(name));
        e.set("message", Value::string(message));
    }
    error
}
