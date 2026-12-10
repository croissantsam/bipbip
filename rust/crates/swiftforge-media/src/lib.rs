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
//!   network. Two containers decode (`swiftforge-media-codec`): PCM `WAVE`
//!   (audio) and MJPEG `AVI` (video), both of which the engine can decode
//!   whole. Anything else is `MEDIA_ERR_SRC_NOT_SUPPORTED` — never a silent
//!   success.
//! - A video frame is handed to the page as the JPEG of the frame it shows,
//!   which the page decodes and paints inside the element's box (see
//!   `swiftforge-page/src/interactive/images.rs`).
//!
//! Absent, and reported as absent rather than faked: Media Source Extensions,
//! EME/DRM, picture-in-picture, `captureStream`, WebCodecs, an audio output
//! device (a renderer cannot open one, ADR 0010), and any codec other than WAV
//! and MJPEG.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId};
use swiftforge_js::{Interpreter, Value};

mod element;

pub use element::{element_property, forget, frames, is_media_key, method_fn, set_property};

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
        interp: &mut Interpreter,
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

pub(crate) fn host() -> Option<HostRef> {
    CURRENT.with(|c| c.borrow().clone())
}
