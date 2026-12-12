//! The canvas answers `DOMHandle` gives the host: surfaces, snapshots and the
//! image decoder.
//!
//! The rasteriser, the 2D context object and the WebGL subset live in
//! `swiftforge-canvas`. This file is the adapter: it keeps the JS node wrapper
//! layout (`__nodeId`/`__docKey`) on this side, so the canvas crate never reads
//! a property this layer owns.

use std::cell::RefCell;
use std::rc::Rc;

use super::*;

impl DOMHandle {
    /// The surface for a canvas element, created or reset to the element's
    /// `width`/`height` attributes when it is first asked for.
    pub(crate) fn canvas_surface(
        &self,
        doc_key: usize,
        node: NodeId,
        width: u32,
        height: u32,
    ) -> Rc<RefCell<swiftforge_canvas::CanvasSurface>> {
        self.canvases.borrow_mut().surface(doc_key, node, width, height)
    }

    /// Straight-RGBA snapshots of the main document's canvases, in node order.
    pub fn canvas_snapshots(&self) -> Vec<(NodeId, u32, u32, u64, Vec<u8>)> {
        swiftforge_canvas::snapshots(&self.dom, &self.canvases)
    }

    /// Install the host's image decoder, so `drawImage` can read an `<img>`
    /// source the host decoded (a `data:` URL or a cached response).
    pub fn set_image_decoder(&self, decoder: ImageDecoder) {
        self.canvases.borrow_mut().set_decoder(decoder);
    }
}

/// [`swiftforge_canvas::NodeAccess`] over this crate's document registry: a
/// wrapped node answers its docKey and node id, and a docKey answers its
/// document.
pub(crate) struct CanvasNodes {
    docs: DocRegistry,
}

impl CanvasNodes {
    pub(crate) fn new(docs: DocRegistry) -> CanvasNodes {
        CanvasNodes { docs }
    }
}

impl swiftforge_canvas::NodeAccess for CanvasNodes {
    fn wrapped(&self, v: &Value) -> Option<(usize, NodeId)> {
        unwrap_node(v).map(|node| (unwrap_doc_key(v), node))
    }

    fn document(&self, doc_key: usize) -> Option<SharedDom> {
        self.docs.borrow().get(doc_key).cloned()
    }

    /// A `<video>` source for `drawImage`: the picture at the element's
    /// playhead, decoded by the media layer (never by this crate).
    fn video_pixels(&self, doc_key: usize, node: NodeId) -> Option<(u32, u32, Vec<u8>)> {
        let dom = self.docs.borrow().get(doc_key).cloned()?;
        // The canvas reads the picture on screen, so the host must lend it.
        swiftforge_media::request_picture(&dom, node);
        let frame = swiftforge_media::frame_at(&dom, node, swiftforge_media::now_ms())?;
        Some((frame.width, frame.height, frame.rgba))
    }

    /// A `VideoFrame` source for `drawImage`: the pixels a captured track handed
    /// the page. The frame holds them, so nothing is decoded here.
    fn frame_pixels(&self, v: &Value) -> Option<(u32, u32, Vec<u8>)> {
        swiftforge_webcodecs::frame_pixels(v)
    }
}
