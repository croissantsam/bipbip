//! `<canvas>`: the 2D context a page draws into, and the pixels the page paints.
//!
//! The context rasterises into a [`CanvasSurface`] — a tiny-skia pixmap, read
//! back as straight RGBA — and the host paints that surface inside the element's
//! box. Nothing here knows about layout, and nothing here fakes a drawing call:
//! a method either changes pixels or is absent from this table.
//!
//! Text goes through `canvas_text`, which shapes with `swiftforge-text` — the
//! same shaper layout uses. Gradients are in `canvas_gradient`. Deliberately
//! absent (documented in `docs/standards/compat.md`): `createPattern`. WebGL
//! has its own clear-only context in `webgl.rs`.

use std::rc::Rc;

use tiny_skia::{BlendMode, Pixmap, Transform};

use super::*;

mod context;
mod handle;
mod image;
mod registry;

pub(crate) use context::context_2d;
pub(crate) use image::data_url;
pub(crate) use registry::CanvasRegistry;

/// Decoded pixels a `drawImage` may copy: `(width, height, straight RGBA)`.
pub(crate) type Decoded = (u32, u32, Vec<u8>);
/// Decodes a `data:` URL, or finds pixels the host already decoded for a source.
pub(crate) type ImageDecoder = Rc<dyn Fn(&str) -> Option<Decoded>>;

/// The largest canvas side the engine allocates, so a `width='1000000'`
/// attribute cannot ask for 4 TB. A canvas over this size is clamped, not
/// refused: the page keeps working with the pixels it can get.
pub(crate) const MAX_CANVAS_SIDE: u32 = 4096;

pub(super) fn canvas_size(w: u32, h: u32) -> (u32, u32) {
    (w.clamp(1, MAX_CANVAS_SIDE), h.clamp(1, MAX_CANVAS_SIDE))
}

/// One element's backing store.
pub(crate) struct CanvasSurface {
    pixmap: Pixmap,
    /// Bumped by every drawing call. The page keys its display-list diff on it,
    /// so two frames of an unchanged canvas compare equal without reading the
    /// pixels.
    version: u64,
}

impl CanvasSurface {
    pub(super) fn new(width: u32, height: u32) -> CanvasSurface {
        let (w, h) = canvas_size(width, height);
        let pixmap = Pixmap::new(w, h).unwrap_or_else(|| {
            // A 1x1 surface keeps the context usable when the allocator refuses
            // the requested size; the page shows an empty box, not a crash.
            Pixmap::new(1, 1).expect("a 1x1 pixmap allocates")
        });
        CanvasSurface { pixmap, version: 1 }
    }

    pub(crate) fn width(&self) -> u32 {
        self.pixmap.width()
    }

    /// Fill the whole surface with one colour, which is what a WebGL `clear`
    /// does to its drawing buffer. `tiny-skia` premultiplies, so a half-alpha
    /// clear reads back as the page would paint it.
    pub(crate) fn clear(&mut self, colour: [f32; 4]) {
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

    pub(crate) fn height(&self) -> u32 {
        self.pixmap.height()
    }

    /// Fill WebGL's triangles: one colour per triangle, from the fragment
    /// shader. `blend` is `gl.BLEND` — off replaces the pixel, as a GPU does
    /// with the default blend state; `mask` is `gl.colorMask`, and a channel it
    /// disables keeps the value it had before the draw.
    pub(crate) fn paint_triangles(
        &mut self,
        tris: &[[[f32; 2]; 3]],
        colour: [f32; 4],
        blend: bool,
        mask: [bool; 4],
    ) {
        let before = if mask != [true; 4] {
            Some(self.pixmap.data().to_vec())
        } else {
            None
        };
        let Some(c) = tiny_skia::Color::from_rgba(
            colour[0].clamp(0.0, 1.0),
            colour[1].clamp(0.0, 1.0),
            colour[2].clamp(0.0, 1.0),
            colour[3].clamp(0.0, 1.0),
        ) else {
            return;
        };
        let mut paint = tiny_skia::Paint::default();
        paint.set_color(c);
        paint.blend_mode = if blend {
            BlendMode::SourceOver
        } else {
            BlendMode::Source
        };
        paint.anti_alias = true;
        for tri in tris {
            let mut pb = tiny_skia::PathBuilder::new();
            pb.move_to(tri[0][0], tri[0][1]);
            pb.line_to(tri[1][0], tri[1][1]);
            pb.line_to(tri[2][0], tri[2][1]);
            pb.close();
            if let Some(path) = pb.finish() {
                self.pixmap.fill_path(
                    &path,
                    &paint,
                    tiny_skia::FillRule::Winding,
                    Transform::identity(),
                    None,
                );
            }
        }
        if let Some(before) = before {
            let data = self.pixmap.data_mut();
            for (i, byte) in data.iter_mut().enumerate() {
                if !mask[i % 4] {
                    *byte = before[i];
                }
            }
        }
        self.version += 1;
    }

    /// `(width, height, version, straight RGBA)`. The display list paints
    /// straight alpha, so every pixel is demultiplied on the way out.
    pub(crate) fn snapshot(&self) -> (u32, u32, u64, Vec<u8>) {
        let mut out = Vec::with_capacity(self.pixmap.data().len());
        for px in self.pixmap.pixels() {
            let c = px.demultiply();
            out.extend_from_slice(&[c.red(), c.green(), c.blue(), c.alpha()]);
        }
        (self.pixmap.width(), self.pixmap.height(), self.version, out)
    }
}

pub(crate) fn native<F>(f: F) -> Value
where
    F: Fn(&mut dyn swiftforge_js::NativeHost, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(f))))
}

