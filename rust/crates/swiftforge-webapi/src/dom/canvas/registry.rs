//! The surface registry: one backing store per `(document, canvas node)`, and
//! the host's image decoder that `drawImage` reads an `<img>` source from.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::*;

/// The surfaces of one document set, and the host's image decoder.
pub(crate) struct CanvasRegistry {
    pub(super) entries: HashMap<(usize, NodeId), Rc<RefCell<CanvasSurface>>>,
    decoder: Option<ImageDecoder>,
}

impl CanvasRegistry {
    pub(crate) fn new() -> CanvasRegistry {
        CanvasRegistry {
            entries: HashMap::new(),
            decoder: None,
        }
    }

    pub(crate) fn set_decoder(&mut self, decoder: ImageDecoder) {
        self.decoder = Some(decoder);
    }

    pub(super) fn decode(&self, src: &str) -> Option<Decoded> {
        self.decoder.as_ref().and_then(|d| d(src))
    }

    /// The surface for `(doc_key, node)`, created at `width`x`height`. A change
    /// of size resets it, as assigning `canvas.width` does in a browser.
    pub(crate) fn surface(
        &mut self,
        doc_key: usize,
        node: NodeId,
        width: u32,
        height: u32,
    ) -> Rc<RefCell<CanvasSurface>> {
        let (w, h) = canvas_size(width, height);
        let entry = self
            .entries
            .entry((doc_key, node))
            .or_insert_with(|| Rc::new(RefCell::new(CanvasSurface::new(w, h))));
        {
            let mut surface = entry.borrow_mut();
            if surface.width() != w || surface.height() != h {
                *surface = CanvasSurface::new(w, h);
            }
        }
        entry.clone()
    }

    pub(super) fn get(&self, doc_key: usize, node: NodeId) -> Option<Rc<RefCell<CanvasSurface>>> {
        self.entries.get(&(doc_key, node)).cloned()
    }

    fn snapshot(&self, doc_key: usize, node: NodeId) -> Option<(u32, u32, u64, Vec<u8>)> {
        self.get(doc_key, node).map(|s| s.borrow().snapshot())
    }
}

