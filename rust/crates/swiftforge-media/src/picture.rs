//! A picture the host paints, lent to the element for its own reads.
//!
//! A confined renderer never asks the codec service (ADR 0066): the shell's
//! platform player holds the picture a `<video>` shows. The page still has a
//! right to those pixels — `captureStream()`, `drawImage(video)` and
//! `requestVideoFrameCallback` — so the host hands over the frame it paints, and
//! [`crate::frame_at`] answers it when the engine's own decoder has none.
//!
//! Nothing here decodes and nothing here is invented: a picture arrives from the
//! host, and a read with no picture answers `None`. A page asks for one by using
//! the element's picture ([`request_picture`]), which the snapshot carries so
//! the host knows which elements to lend.

use std::cell::RefCell;
use std::collections::HashMap;

use swiftforge_dom::NodeId;

use crate::SharedDom;

/// One lent picture: its size, its RGBA and the version of the lend.
struct Picture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
    version: u64,
}

/// One element's lend: the picture, and whether the page asked for it.
#[derive(Default)]
struct Lend {
    picture: Option<Picture>,
    wanted: bool,
    /// The lend's version: it changes with every picture the host hands over, so
    /// a page's `requestVideoFrameCallback` fires once per new picture.
    version: u64,
}

thread_local! {
    /// Keyed like the element state, by `(document, node)`: a picture belongs to
    /// one document's element, and the engine is thread-confined (ADR 0041).
    static LENDS: RefCell<HashMap<(usize, usize), Lend>> = RefCell::new(HashMap::new());
    /// The nodes whose page read a picture since the host last asked: the host
    /// learns the demand at the moment of the read, not at the next painted
    /// frame (ADR 0077).
    static DEMANDS: RefCell<Vec<NodeId>> = const { RefCell::new(Vec::new()) };
}

/// The nodes that read a picture since the last call, in the order they did.
pub fn take_demands() -> Vec<NodeId> {
    DEMANDS.with(|demands| std::mem::take(&mut *demands.borrow_mut()))
}

fn key(dom: &SharedDom, node: NodeId) -> (usize, usize) {
    (std::rc::Rc::as_ptr(dom) as usize, node.0 as usize)
}

/// Hand the element its picture, as the host paints it.
///
/// A size that does not match the bytes is refused: a picture of the wrong shape
/// would be a made-up one. `None` comes back from a read until this is called.
pub fn set_picture(dom: &SharedDom, node: NodeId, width: u32, height: u32, rgba: Vec<u8>) {
    let expected = width as usize * height as usize * 4;
    if width == 0 || height == 0 || rgba.len() != expected {
        return;
    }
    let key = key(dom, node);
    LENDS.with(|lends| {
        let mut all = lends.borrow_mut();
        let lend = all.entry(key).or_default();
        lend.version += 1;
        lend.picture = Some(Picture {
            width,
            height,
            rgba,
            version: lend.version,
        });
    });
}

/// The lent picture, as `(version, width, height, RGBA)`.
pub(crate) fn picture_at(dom: &SharedDom, node: NodeId) -> Option<(u64, u32, u32, Vec<u8>)> {
    let key = key(dom, node);
    LENDS.with(|lends| {
        let all = lends.borrow();
        let picture = all.get(&key)?.picture.as_ref()?;
        Some((picture.version, picture.width, picture.height, picture.rgba.clone()))
    })
}

/// The page wants this element's picture: a capture, a canvas read, or a frame
/// callback. The host reads it from the snapshot and lends the picture.
pub fn request_picture(dom: &SharedDom, node: NodeId) {
    let key = key(dom, node);
    LENDS.with(|lends| lends.borrow_mut().entry(key).or_default().wanted = true);
    DEMANDS.with(|demands| {
        let mut demands = demands.borrow_mut();
        if !demands.contains(&node) {
            demands.push(node);
        }
    });
}

/// Whether the page asked for this element's picture.
pub fn picture_requested(dom: &SharedDom, node: NodeId) -> bool {
    let key = key(dom, node);
    LENDS.with(|lends| lends.borrow().get(&key).is_some_and(|lend| lend.wanted))
}
