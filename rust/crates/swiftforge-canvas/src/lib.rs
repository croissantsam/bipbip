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
// The software rasterizer is public: a renderer that is not WebGL (the WebGPU
// crate) paints through the same triangle filler, so one page looks consistent.
pub mod shading;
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
pub use webgl::{context_webgl, context_webgl2};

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

    /// The picture a `<video>` element shows right now, as `(width, height,
    /// straight RGBA)`, decoded by the host. `None` when it shows none: the
    /// host answers, this crate does not decode video.
    fn video_pixels(&self, _doc_key: usize, _node: NodeId) -> Option<(u32, u32, Vec<u8>)> {
        None
    }

    /// The pixels of a `VideoFrame` the page holds, as `(width, height, straight
    /// RGBA)`: what a captured track handed the page. `None` when the value is
    /// not a frame — WebCodecs answers, this crate never holds a frame.
    fn frame_pixels(&self, _v: &Value) -> Option<(u32, u32, Vec<u8>)> {
        None
    }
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
    /// WebGL's stencil buffer, one 8-bit value per pixel. A page masks parts of
    /// the buffer with `stencilFunc`/`stencilOp`; a draw that does not enable
    /// `STENCIL_TEST` leaves it alone.
    pub(crate) stencil: Vec<u8>,
    /// The coverage one draw call accumulates, 0..255 per pixel, and the
    /// premultiplied colour the covered fragments contributed, scaled by 255.
    /// Two triangles that share an edge cover their own samples, so the pixel
    /// they meet on composites once instead of blending twice.
    pub(crate) cover: Vec<u8>,
    pub(crate) cover_rgb: Vec<u16>,
    /// The pixels the current draw touched, so compositing visits only those.
    pub(crate) covered: Vec<u32>,
    /// Bumped by every drawing call. The page keys its display-list diff on it,
    /// so two frames of an unchanged canvas compare equal without reading the
    /// pixels.
    version: u64,
}

impl CanvasSurface {
    /// An empty drawing buffer of `width` × `height` pixels, outside the DOM.
    /// The canvas registry builds the buffer of a `<canvas>` with it, and a
    /// renderer that paints without an element (a WebGPU render target) uses it
    /// too.
    pub fn new(width: u32, height: u32) -> CanvasSurface {
        let (w, h) = canvas_size(width, height);
        let pixmap = Pixmap::new(w, h).unwrap_or_else(|| {
            // A 1x1 surface keeps the context usable when the allocator refuses
            // the requested size; the page shows an empty box, not a crash.
            Pixmap::new(1, 1).expect("a 1x1 pixmap allocates")
        });
        let depth = vec![1.0; (w as usize) * (h as usize)];
        let stencil = vec![0u8; (w as usize) * (h as usize)];
        CanvasSurface {
            pixmap,
            depth,
            stencil,
            cover: Vec::new(),
            cover_rgb: Vec::new(),
            covered: Vec::new(),
            version: 1,
        }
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

    /// Forget the coverage the previous draw accumulated. The buffers are
    /// allocated on the first draw that antialiases, so a context that turns it
    /// off never pays for them.
    /// Start accumulating one draw call's edge coverage. A renderer outside
    /// WebGL (WebGPU with `samples: 4`) calls it, then `end_draw`.
    pub fn begin_draw(&mut self) {
        let pixels = (self.pixmap.width() * self.pixmap.height()) as usize;
        if self.cover.len() != pixels {
            self.cover = vec![0; pixels];
            self.cover_rgb = vec![0; pixels * 4];
            self.covered = Vec::new();
            return;
        }
        for index in self.covered.drain(..) {
            let i = index as usize;
            self.cover[i] = 0;
            for channel in 0..4 {
                self.cover_rgb[i * 4 + channel] = 0;
            }
        }
    }

    /// Add one fragment's colour and coverage to the pixel it covers. A pixel
    /// this draw already covers whole takes the fragment's own colour, which is
    /// how a later sample write wins over an earlier one; otherwise the
    /// fragment takes only the room that is left, so two triangles that meet on
    /// a pixel add up to one whole pixel instead of more.
    pub(crate) fn accumulate(&mut self, index: usize, src: [u8; 4], coverage: f32, mask: [bool; 4]) {
        if self.cover.len() <= index {
            return;
        }
        let coverage = coverage.clamp(0.0, 1.0);
        let already = f32::from(self.cover[index]) / 255.0;
        let room = 1.0 - already;
        let (start, add) = if room <= 0.001 {
            (0.0, coverage)
        } else {
            (already, coverage.min(room))
        };
        if self.cover[index] == 0 {
            self.covered.push(index as u32);
        }
        self.cover[index] = (((start + add) * 255.0).round() as u32).min(255) as u8;
        for channel in 0..4 {
            if !mask[channel] {
                continue;
            }
            let slot = &mut self.cover_rgb[index * 4 + channel];
            let from = if start == 0.0 { 0.0 } else { f32::from(*slot) };
            let value = from + f32::from(src[channel]) * add * 255.0;
            *slot = value.round().clamp(0.0, f32::from(u16::MAX)) as u16;
        }
    }

    /// Composite the coverage the draw accumulated over the buffer: each pixel
    /// becomes its covered colour plus the part of the buffer the draw did not
    /// cover, which is what a resolved sample buffer holds.
    /// Composite the coverage `begin_draw` accumulated, once, so a pixel two
    /// triangles share is not blended twice.
    pub fn end_draw(&mut self) {
        if self.covered.is_empty() {
            return;
        }
        let mut painted = false;
        for index in std::mem::take(&mut self.covered) {
            let i = index as usize;
            let coverage = f32::from(self.cover[i]) / 255.0;
            self.cover[i] = 0;
            let base = i * 4;
            for channel in 0..4 {
                let source = f32::from(self.cover_rgb[base + channel]) / 255.0;
                self.cover_rgb[base + channel] = 0;
                if coverage <= 0.0 {
                    continue;
                }
                let target = self.pixmap.data()[base + channel];
                let value = source + f32::from(target) * (1.0 - coverage);
                self.pixmap.data_mut()[base + channel] = value.round().clamp(0.0, 255.0) as u8;
                painted = true;
            }
        }
        if painted {
            self.version += 1;
        }
    }

    /// Fill the surface from straight RGBA pixels, the form a WebGL texture
    /// keeps them in. A framebuffer attach uses it so an attached texture keeps
    /// what it already held.
    pub(crate) fn put_rgba(&mut self, width: u32, height: u32, pixels: &[u8]) {
        let (w, h) = (
            self.pixmap.width().min(width),
            self.pixmap.height().min(height),
        );
        let stride = self.pixmap.width() as usize;
        let data = self.pixmap.data_mut();
        for row in 0..h as usize {
            for col in 0..w as usize {
                let src = (row * width as usize + col) * 4;
                if src + 3 >= pixels.len() {
                    return;
                }
                let alpha = u32::from(pixels[src + 3]);
                let dst = (row * stride + col) * 4;
                data[dst] = (u32::from(pixels[src]) * alpha / 255) as u8;
                data[dst + 1] = (u32::from(pixels[src + 1]) * alpha / 255) as u8;
                data[dst + 2] = (u32::from(pixels[src + 2]) * alpha / 255) as u8;
                data[dst + 3] = alpha as u8;
            }
        }
        self.version += 1;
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
    F: Fn(
            &mut dyn swiftforge_js::runtime::native::NativeHost,
            Value,
            Vec<Value>,
        ) -> swiftforge_js::Result<Value>
        + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(f))))
}
