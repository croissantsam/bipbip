//! `video.captureStream()`: the element's own picture leaves as a media stream.
//!
//! The capture family (`swiftforge-capture`) owns the stream and track objects
//! and knows nothing of a document. Its picture source is this closure: it reads
//! the element at the document's playhead through the same `frame_at` the page
//! paints, so a captured stream shows the picture the element shows.

use std::rc::Rc;

use swiftforge_dom::NodeId;
use swiftforge_js::{Function, Interpreter, Value};

/// The `captureStream` method on a `<video>` element.
pub(crate) fn capture_stream_method(dom: &swiftforge_media::SharedDom, node: NodeId) -> Value {
    let dom = dom.clone();
    Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut Interpreter, _this: Value, _args: Vec<Value>| {
            // Reading the size loads the source, exactly as a page's own read
            // would, so the settings it answers are the element's real ones.
            let size = |key: &str| match swiftforge_media::element_property(&dom, node, key) {
                Some(Value::Number(n)) if n.is_finite() && n > 0.0 => n as u32,
                _ => 0,
            };
            let width = size("videoWidth");
            let height = size("videoHeight");
            let label = dom
                .borrow()
                .node(node)
                .attributes()
                .get("id")
                .map(|id| id.to_string())
                .unwrap_or_else(|| "video".to_string());
            let source_dom = dom.clone();
            let source: swiftforge_capture::Source = Rc::new(move || {
                let now = swiftforge_media::now_ms();
                let frame = swiftforge_media::frame_at(&source_dom, node, now)?;
                // The frame's timestamp is the element's playhead, not the
                // page clock: a paused element at 0.3 s hands 300000 µs.
                let seconds = match swiftforge_media::element_property(
                    &source_dom,
                    node,
                    "currentTime",
                ) {
                    Some(Value::Number(t)) if t.is_finite() => t.max(0.0),
                    _ => 0.0,
                };
                Some((frame.width, frame.height, frame.rgba, seconds))
            });
            Ok(swiftforge_capture::capture_stream(
                it,
                source,
                (width, height),
                label,
            ))
        },
    ))))
}
