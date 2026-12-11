//! `<canvas>`: the 2D context a page draws into, the WebGL 1 context, and the
//! pixels the page paints.
//!
//! The context rasterises into a [`CanvasSurface`] — a tiny-skia pixmap, read
//! back as straight RGBA — and the host paints that surface inside the element's
//! box. Nothing here knows about layout, and nothing here fakes a drawing call:
//! a method either changes pixels or is absent from this table.
//!
//! The crate owns the whole canvas family, so `swiftforge-webapi` holds the DOM
//! bindings and not the rasteriser (a crate owns one family, ADR 0047; ADR 0044
//! set that shape for product features). It needs two things from that layer and
//! takes them through [`NodeAccess`]: which document a wrapped node belongs to, and the
//! document itself for a `drawImage` source. The JS wrapper layout stays in the
//! bindings; this crate never reads `__nodeId` itself.
//!
//! Text goes through `text.rs`, which shapes with `swiftforge-text` — the same
//! shaper layout uses. Gradients are in `gradient.rs`, patterns in
//! `pattern.rs`, the drawing state in `state.rs`. Deliberately absent
//! (documented in `docs/standards/compat.md`): `Path2D`, `OffscreenCanvas` and
//! `ImageBitmap`. WebGL has its own subset in `webgl/`; it paints through the
//! same surface, so a WebGL draw reaches the page like a 2D one.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_dom::{Document, NodeId};
use swiftforge_js::{Function, Object, Value};
use tiny_skia::Pixmap;

mod context;
mod gradient;
mod image;
mod pattern;
mod registry;
mod shading;
mod state;
mod text;
mod webgl;

pub use context::context_2d;
pub use image::data_url;
pub use registry::CanvasRegistry;
pub use shading::{DrawState, ShadedVertex};
pub use pattern::create as create_pattern;
pub use pattern::is_pattern;
pub use pattern::repetition as pattern_repetition;
pub use webgl::context_webgl;

/// A shared, mutable DOM document.
pub type SharedDom = Rc<RefCell<Document>>;
/// The surfaces of one document set, and the host's image decoder.
pub type SharedCanvases = Rc<RefCell<CanvasRegistry>>;
/// Decoded pixels a `drawImage` may copy: `(width, height, straight RGBA)`.
pub type Decoded = (u32, u32, Vec<u8>);
/// Decodes a `data:` URL, or finds pixels the host already decoded for a source.
pub type ImageDecoder = Rc<dyn Fn(&str) -> Option<Decoded>>;

/// The largest canvas side the engine allocates, so a `width='1000000'`
/// attribute cannot ask for 4 TB. A canvas over this size is clamped, not
/// refused: the page keeps working with the pixels it can get.
pub const MAX_CANVAS_SIDE: u32 = 4096;

/// What this crate needs from the DOM bindings without owning their JS wrapper
/// layout: the bindings decide what `__nodeId`/`__docKey` mean.
pub trait NodeAccess {
    /// `(docKey, node)` for a value that wraps a DOM node.
    fn wrapped(&self, v: &Value) -> Option<(usize, NodeId)>;
    /// The document a docKey names, when it exists.
    fn document(&self, doc_key: usize) -> Option<SharedDom>;
}

pub(crate) fn canvas_size(w: u32, h: u32) -> (u32, u32) {
    (w.clamp(1, MAX_CANVAS_SIDE), h.clamp(1, MAX_CANVAS_SIDE))
}

/// One element's backing store.
pub struct CanvasSurface {
    pub(crate) pixmap: Pixmap,
    /// WebGL's depth buffer, one value per pixel in `[0, 1]`. The 2D context
    /// never reads it; a WebGL draw tests and writes it, and a draw that does
    /// not enable `DEPTH_TEST` leaves it alone.
    pub(crate) depth: Vec<f32>,
    /// Bumped by every drawing call. The page keys its display-list diff on it,
    /// so two frames of an unchanged canvas compare equal without reading the
    /// pixels.
    version: u64,
}

impl CanvasSurface {
    pub(crate) fn new(width: u32, height: u32) -> CanvasSurface {
        let (w, h) = canvas_size(width, height);
        let pixmap = Pixmap::new(w, h).unwrap_or_else(|| {
            // A 1x1 surface keeps the context usable when the allocator refuses
            // the requested size; the page shows an empty box, not a crash.
            Pixmap::new(1, 1).expect("a 1x1 pixmap allocates")
        });
        let depth = vec![1.0; (w as usize) * (h as usize)];
        CanvasSurface { pixmap, depth, version: 1 }
    }

    pub fn width(&self) -> u32 {
        self.pixmap.width()
    }

    /// Fill the whole surface with one colour, which is what a WebGL `clear`
    /// does to its drawing buffer. `tiny-skia` premultiplies, so a half-alpha
    /// clear reads back as the page would paint it.
    pub fn clear(&mut self, colour: [f32; 4]) {
        let c = tiny_skia::Color::from_rgba(
            colour[0].clamp(0.0, 1.0),
            colour[1].clamp(0.0, 1.0),
            colour[2].clamp(0.0, 1.0),
            colour[3].clamp(0.0, 1.0),
        );
        if let Some(c) = c {
            self.pixmap.fill(c);
            self.version += 1;
        }
    }

    pub fn height(&self) -> u32 {
        self.pixmap.height()
    }

    /// `(width, height, version, straight RGBA)`. The display list paints
    /// straight alpha, so every pixel is demultiplied on the way out.
    pub fn snapshot(&self) -> (u32, u32, u64, Vec<u8>) {
        let mut out = Vec::with_capacity(self.pixmap.data().len());
        for px in self.pixmap.pixels() {
            let c = px.demultiply();
            out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        (self.pixmap.width(), self.pixmap.height(), self.version, out)
    }
}

/// Straight-RGBA snapshots of the main document's canvases, in node order.
/// Entries whose node is no longer a `<canvas>` are dropped first, so a page
/// that removes and re-adds canvases does not grow the registry.
pub fn snapshots(dom: &SharedDom, canvases: &SharedCanvases) -> Vec<(NodeId, u32, u32, u64, Vec<u8>)> {
    let mut out = Vec::new();
    let d = dom.borrow();
    let mut reg = canvases.borrow_mut();
    reg.entries
        .retain(|(key, node), _| *key != 0 || d.node(*node).tag() == Some("canvas"));
    for ((key, node), surface) in reg.entries.iter() {
        if *key != 0 {
            continue;
        }
        let (w, h, version, px) = surface.borrow().snapshot();
        out.push((*node, w, h, version, px));
    }
    out
}

pub(crate) fn native<F>(f: F) -> Value
where
    F: Fn(&mut swiftforge_js::Interpreter, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(f))))
}
