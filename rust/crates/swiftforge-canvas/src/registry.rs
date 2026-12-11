//! The surface registry: one backing store per `(document, canvas node)`, the
//! pattern tiles a `fillStyle` may name, and the host's image decoder that
//! `drawImage` reads an `<img>` source from.
//!
//! A pattern's pixels live here, in Rust, not in the JS object: the object
//! carries the id, the repetition and the size. A 2048x2048 tile is 16 MiB of
//! bytes; the same pixels as JS numbers would cost several times that, and the
//! page would hold them whether or not it ever fills.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use tiny_skia::Pixmap;

use crate::*;

/// The surfaces of one document set, its pattern tiles, and the host's image
/// decoder.
pub struct CanvasRegistry {
    pub(crate) entries: HashMap<(usize, NodeId), Rc<RefCell<CanvasSurface>>>,
    decoder: Option<ImageDecoder>,
    /// Pattern tiles, keyed by the id a `CanvasPattern` object names.
    patterns: HashMap<u32, Rc<Pixmap>>,
    next_pattern: u32,
}

impl CanvasRegistry {
    pub fn new() -> CanvasRegistry {
        CanvasRegistry {
            entries: HashMap::new(),
            decoder: None,
            patterns: HashMap::new(),
            next_pattern: 1,
        }
    }

    /// Keep a pattern tile and answer the id its object names.
    pub(crate) fn store_pattern(&mut self, tile: Pixmap) -> u32 {
        let id = self.next_pattern;
        self.next_pattern = self.next_pattern.wrapping_add(1).max(1);
        self.patterns.insert(id, Rc::new(tile));
        id
    }

    /// The tile an id names, kept alive by the caller for as long as a shader
    /// borrows it.
    pub(crate) fn pattern(&self, id: u32) -> Option<Rc<Pixmap>> {
        self.patterns.get(&id).cloned()
    }

    /// The bytes the pattern tiles hold, so a test can show where they live.
    pub fn pattern_bytes(&self) -> usize {
        self.patterns
            .values()
            .map(|tile| tile.data().len())
            .sum()
    }

    pub fn set_decoder(&mut self, decoder: ImageDecoder) {
        self.decoder = Some(decoder);
    }

    pub(super) fn decode(&self, src: &str) -> Option<Decoded> {
        self.decoder.as_ref().and_then(|d| d(src))
    }

    /// The surface for `(doc_key, node)`, created at `width`x`height`. A change
    /// of size resets it, as assigning `canvas.width` does in a browser.
    pub fn surface(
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

