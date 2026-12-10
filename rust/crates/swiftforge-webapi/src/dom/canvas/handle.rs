//! What `DOMHandle` answers about canvases: the surface for an element, the
//! snapshots the page paints, and the host's image decoder.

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
    ) -> Rc<RefCell<CanvasSurface>> {
        self.canvases.borrow_mut().surface(doc_key, node, width, height)
    }

    /// Straight-RGBA snapshots of the main document's canvases, in node order.
    /// Entries whose node is no longer a `<canvas>` are dropped first, so a
    /// page that removes and re-adds canvases does not grow the registry.
    pub fn canvas_snapshots(&self) -> Vec<(NodeId, u32, u32, u64, Vec<u8>)> {
        let mut out = Vec::new();
        {
            let d = self.dom.borrow();
            let mut reg = self.canvases.borrow_mut();
            reg.entries.retain(|(key, node), _| {
                *key != 0 || d.node(*node).tag() == Some("canvas")
            });
            for ((key, node), surface) in reg.entries.iter() {
                if *key != 0 {
                    continue;
                }
                let (w, h, version, px) = surface.borrow().snapshot();
                out.push((*node, w, h, version, px));
            }
        }
        out
    }

    /// Install the host's image decoder, so `drawImage` can read an `<img>`
    /// source the host decoded (a `data:` URL or a cached response).
    pub fn set_image_decoder(&self, decoder: ImageDecoder) {
        self.canvases.borrow_mut().set_decoder(decoder);
    }
}
