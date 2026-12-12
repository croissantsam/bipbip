//! `<video>` and `<audio>`: the element, its transport and its frames.
//!
//! The family lives in its own crate (ADR 0051). It needs four things from the
//! page that owns the document — the clock, a later task, a fetch, and an event
//! dispatch — and [`Host`] is exactly those four. It never names the host state
//! object, so the bindings can hand it any page.
//!
//! What is real, and why each part is where it is:
//!
//! - The element is a plain DOM node with an attribute-free state record keyed
//!   by `(document, node)`, because a page's node handle is not a Rust struct
//!   and the same element must answer the same way through every reference.
//! - Time comes from the document's virtual clock, so a test advances media the
//!   way it advances `setTimeout`: a `play()` starts the clock, a `timeupdate`
//!   fires every 250 ms of it, and `ended` follows when the last frame is
//!   reached.
//! - The source is fetched once, through the host, from a `data:` URL or the
//!   network. Four containers are read (`swiftforge-media-codec`): PCM `WAVE`
//!   (audio), MJPEG `AVI` (video), ISO base media `.mp4` and WebM/Matroska
//!   (EBML). A coded video track goes to the platform decoder
//!   (`swiftforge-video-decode`: H.264, HEVC, VP9 and AV1 through macOS
//!   VideoToolbox). A WebM whose VP8/VP9 track carries no configuration record
//!   keeps its metadata, its duration and its samples; its picture is the
//!   shell's platform player's (VP8 has no VideoToolbox decoder at all).
//!   Anything else is `MEDIA_ERR_SRC_NOT_SUPPORTED` — never a silent success.
//! - A video decodes to its duration and the pixel size its header names
//!   (`videoWidth`/`videoHeight`), and [`frame_at`] gives the page the picture at
//!   the playhead as straight RGBA, decoded from the key frame before it.
//!
//! Picture-in-picture is the element's state: a request records which element
//! holds the mode, fires its events, and answers `document.pictureInPictureElement`.
//! The window is the host's, on the same platform player that shows the picture
//! (ADR 0068); this crate never draws it.
//!
//! Media Source Extensions feed an element too: a page appends bytes to a
//! `MediaSource`'s buffer, and the element demuxes them through the same coded
//! path ([`media_source`]). This slice reads one whole file per source, not
//! fragmented media segments.
//!
//! A `srcObject` stream is the other kind of source ([`StreamSource`]): the
//! element asks the host for the stream's current picture and paints it, with
//! `duration` Infinity. The host builds the closure, so this crate never names
//! the capture family.
//!
//! Absent, and reported as absent rather than faked: EME/DRM, `captureStream`,
//! WebCodecs, an audio output device (a renderer
//! cannot open one, ADR 0010), the audio track of an MP4 or a WebM (AAC/Opus
//! decode is not wired yet), and any codec other than H.264, HEVC, VP8, VP9
//! and AV1.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId};
use swiftforge_js::{NativeHost, Value};

mod audio;
mod data_url;
mod element;
pub mod media_source;
mod picture;
mod play_types;
mod source;

pub use audio::audio_at;
pub use element::{
    element_property, frame_at, is_media_key, method_fn, set_property, set_src_object, start_load,
    transport, VideoFrame,
};
pub use picture::{picture_requested, request_picture, set_picture, take_demands};
pub use source::StreamSource;

/// A document as the host registry keeps it.
pub type SharedDom = Rc<RefCell<Document>>;

/// What this crate needs from the page that owns a document: the four facts it
/// cannot own itself. Nothing else of the host crosses the boundary.
pub trait Host {
    /// The document's virtual clock, in milliseconds.
    fn now_ms(&self) -> f64;
    /// Run `callback` as one of the document's tasks, `delay_ms` of virtual
    /// time from now: the same queue `setTimeout` uses.
    fn schedule_task(&self, delay_ms: f64, callback: Value);
    /// The bytes a `src` names, resolved against the document URL by the host.
    /// A failure says why, so the element can report why it did not load.
    fn fetch(&self, src: &str) -> Result<Vec<u8>, String>;
    /// Dispatch `kind` at `node` of `document`, as a real event.
    fn dispatch_event(
        &self,
        interp: &mut dyn NativeHost,
        document: &SharedDom,
        node: NodeId,
        kind: &str,
    );
}

/// A page's host, shared by every element handle this crate builds for it.
pub type HostRef = Rc<dyn Host>;

thread_local! {
    /// The context whose clock, fetcher and event dispatch media uses. One
    /// context per thread is the engine's threading model; a second context
    /// replaces it, and the elements of the first keep their own state.
    static CURRENT: RefCell<Option<HostRef>> = RefCell::new(None);
}

/// Tell the media layer which document's clock, fetcher and dispatch to use.
pub fn register(host: HostRef) {
    CURRENT.with(|c| *c.borrow_mut() = Some(host));
}

/// The document's virtual clock, in milliseconds: what `frame_at` measures
/// presentation against. The host's clock when one is registered, else 0.
pub fn now_ms() -> f64 {
    host().map(|h| h.now_ms()).unwrap_or(0.0)
}

pub(crate) fn host() -> Option<HostRef> {
    CURRENT.with(|c| c.borrow().clone())
}
