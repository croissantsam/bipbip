//! `video.captureStream()`: the element's own picture leaves as a media stream.
//!
//! The capture family (`swiftforge-capture`) owns the stream and track objects
//! and knows nothing of a document. Its picture source is this closure: it reads
//! the element at the document's playhead through the same `frame_at` the page
//! paints, so a captured stream shows the picture the element shows.

use std::rc::Rc;

use swiftforge_dom::NodeId;
use swiftforge_js::{Function, Interpreter, Value};

/// `video.srcObject = mediaStream`: the element shows the stream's picture.
///
/// The media crate takes a closure, not a stream object, so it never depends on
/// the capture crate. `None` means the value is not a `MediaStream` or `null`,
/// and the write is not media's.
pub(crate) fn set_src_object(
    dom: &swiftforge_media::SharedDom,
    node: NodeId,
    value: &Value,
) -> Option<bool> {
    if matches!(value, Value::Null) {
        return swiftforge_media::set_src_object(dom, node, None, Value::Null);
    }
    let stream = swiftforge_capture::stream_id(value)?;
    let source: swiftforge_media::StreamSource =
        Rc::new(move || swiftforge_capture::first_track_frame(stream));
    swiftforge_media::set_src_object(dom, node, Some(source), value.clone())
}

/// The `captureStream` method on a `<video>` element.
pub(crate) fn capture_stream_method(dom: &swiftforge_media::SharedDom, node: NodeId) -> Value {
    let dom = dom.clone();
    Value::Function(Rc::new(Function::Native(Box::new(
        move |it: &mut dyn swiftforge_js::NativeHost, _this: Value, _args: Vec<Value>| {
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
            // The page wants the element's picture: the host that paints it (a
            // confined renderer's shell, ADR 0066) lends it through `frame_at`.
            swiftforge_media::request_picture(&dom, node);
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
            // The element's own sound, when its source carries PCM: the stream
            // then carries an audio track beside the video track.
            let audio: Option<swiftforge_capture::AudioSource> =
                swiftforge_media::audio_at(&dom, node).map(|_| {
                    let audio_dom = dom.clone();
                    Rc::new(move || swiftforge_media::audio_at(&audio_dom, node))
                        as swiftforge_capture::AudioSource
                });
            Ok(swiftforge_capture::capture_stream(
                it,
                source,
                (width, height),
                label,
                audio,
            ))
        },
    ))))
}
