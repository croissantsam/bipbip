//! A software rasterizer producing an RGBA8 buffer.
//!
//! Split by responsibility: this file holds the canvas and the pixels it
//! starts from, `fill` paints areas, `border` paints rings, `geom` decides what
//! a rounded shape covers, `paint` walks the display list, `text` extracts the
//! runs the host shapes, and `cache` holds decoded images.

mod backdrop;
mod border;
mod cache;
mod fill;
mod geom;
mod paint;
mod parallel;
mod text;

pub use border::border_stroke_on;
pub use cache::*;
pub use paint::{paint_without_text, render, render_without_text, render_without_text_scaled};
pub use parallel::{
    paint_tiles, paint_without_text_parallel, render_without_text_parallel,
    render_without_text_scaled_parallel, tiled_worker_count, TILED_MIN_AREA,
};
pub use text::{collect_text_runs, collect_text_runs_in_viewport, TextRun};

use swiftforge_display::{Clip, Rect};

use crate::RectSet;

use geom::corners_coverage;

/// An 8-bit-per-channel RGB color.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Color {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

/// A pixel canvas. Pixels are RGBA, row-major, 8 bits per channel.
pub struct Canvas {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<u8>,
    /// The area paint is confined to while this op is drawn (`overflow: hidden`);
    /// `None` = the whole canvas.
    pub clip: Option<Clip>,
    /// Device pixels per CSS pixel. Display-list coordinates are CSS pixels;
    /// every primitive is mapped through this factor when it paints, so the
    /// shape is rasterized at the backing resolution rather than upscaled later.
    pub scale: f32,
    /// When set, only pixels inside these rects (device pixels) are painted.
    ///
    /// A mutation frame repaints where the page changed, and a scroll reveals a
    /// strip and moves everything else — both only work if every paint op
    /// respects the rects, or unchanged pixels get redrawn over the copy.
    /// `None` = the whole canvas. The set is a list because two changes far
    /// apart must not repaint the band between them (ADR 0055 D2/D4).
    pub damage: Option<RectSet>,
    /// The colour of everything no paint op covers: white by default, and the
    /// root element's background when the document propagates one to the
    /// canvas. A damaged region is reset to this colour before it is repainted.
    pub background: [u8; 4],
    /// The first device row this canvas holds.
    ///
    /// A band canvas holds rows `origin_y .. origin_y + height` of the frame but
    /// stores them from row 0. Painting stays in frame coordinates — geometry,
    /// gradients and clips are untouched — and only [`index`](Self::index)
    /// shifts the row. That is what lets parallel tiles write into disjoint
    /// buffers and produce the serial frame, pixel for pixel.
    pub origin_y: usize,
    /// How many rows the whole frame has. A band's `height` is only its own
    /// slice, so anything that must reach outside the slice — the tile a turned
    /// op is sampled from — clips to this instead.
    pub frame_height: usize,
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Canvas {
            width,
            height,
            pixels: vec![255; width * height * 4],
            clip: None,
            scale: 1.0,
            damage: None,
            background: [255, 255, 255, 255],
            origin_y: 0,
            frame_height: height,
        }
    }

    /// A canvas holding rows `origin_y .. origin_y + height` of a frame that is
    /// `height` rows tall. Used by the parallel tiles; the serial path leaves
    /// `origin_y` at 0.
    pub fn band(width: usize, height: usize, scale: f32, background: [u8; 4], origin_y: usize) -> Self {
        let total = origin_y + height;
        let mut canvas = Canvas::new_scaled_with_background(width, height, scale, background);
        canvas.origin_y = origin_y;
        canvas.frame_height = total;
        canvas
    }

    /// Byte index of pixel `(x, y)`, where `y` is in frame coordinates.
    ///
    /// The caller has already confined `y` to this canvas's rows (through
    /// [`bounds`](Self::bounds) or an equivalent clamp); an out-of-band row
    /// would index another row of the band, so none exists.
    fn index(&self, x: usize, y: usize) -> usize {
        ((y - self.origin_y) * self.width + x) * 4
    }

    /// Make `rgba` the colour of every pixel no paint op covers, and fill the
    /// canvas with it. The colour is kept, so a later [`Self::clear_rect`]
    /// resets a damaged region to it rather than to white.
    pub fn set_background(&mut self, rgba: [u8; 4]) {
        self.background = rgba;
        for pixel in self.pixels.chunks_exact_mut(4) {
            pixel.copy_from_slice(&rgba);
        }
    }

    /// Copy the previous frame into this canvas, moved by `step` device pixels.
    ///
    /// A negative step means the content moves up (the page scrolled down), so
    /// row `y` comes from row `y + |step|`. The rows left untouched stay the
    /// canvas's background and are what the damage band repaints.
    pub fn copy_scrolled(&mut self, previous: &Canvas, step: i32) {
        if previous.width != self.width || previous.height != self.height {
            return;
        }
        let shift = step.unsigned_abs() as usize;
        if shift == 0 || shift >= self.height {
            return;
        }
        // The kept rows are contiguous on both sides, so this is one memcpy.
        let kept = (self.height - shift) * self.width * 4;
        if step < 0 {
            self.pixels[..kept].copy_from_slice(&previous.pixels[shift * self.width * 4..]);
        } else {
            self.pixels[shift * self.width * 4..].copy_from_slice(&previous.pixels[..kept]);
        }
    }

    /// Reset a device-pixel rect to the canvas's background.
    ///
    /// Narrow every later paint op to `rects` (device pixels). The whole-frame
    /// path leaves `damage` at `None`.
    pub fn set_damage(&mut self, rects: &[Rect]) {
        self.damage = if rects.is_empty() {
            None
        } else {
            Some(RectSet::from_slice(rects).0)
        };
    }

    /// A damaged frame starts from the previous pixels and repaints only the
    /// region that changed, so that region goes back to the background first —
    /// otherwise a box that moved away keeps showing through. Unlike a paint op
    /// this ignores `clip` and `damage`: it is the reset the ops then paint on.
    pub fn clear_rect(&mut self, rect: Rect) {
        let x0 = (rect.x.max(0.0) as usize).min(self.width);
        let y0 = (rect.y.max(0.0) as usize).min(self.height);
        let x1 = ((rect.x + rect.width).max(0.0) as usize).min(self.width);
        let y1 = ((rect.y + rect.height).max(0.0) as usize).min(self.height);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let background = self.background;
        for y in y0..y1 {
            let start = (y * self.width + x0) * 4;
            for pixel in self.pixels[start..start + (x1 - x0) * 4].chunks_exact_mut(4) {
                pixel.copy_from_slice(&background);
            }
        }
    }

    /// A canvas of `width` × `height` device pixels drawing CSS-pixel input at
    /// `scale` device pixels per CSS pixel.
    pub fn new_scaled(width: usize, height: usize, scale: f32) -> Self {
        Canvas::new_scaled_with_background(width, height, scale, [255, 255, 255, 255])
    }

    /// A scaled canvas whose uncovered pixels are `rgba`. One fill, not two:
    /// a dark page repaints this often while scrolling.
    pub fn new_scaled_with_background(
        width: usize,
        height: usize,
        scale: f32,
        rgba: [u8; 4],
    ) -> Self {
        let mut canvas = Canvas::new(width, height);
        canvas.scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        if rgba != [255, 255, 255, 255] {
            canvas.set_background(rgba);
        }
        canvas
    }

    /// A display-list rect in this canvas's pixels.
    fn scale_rect(&self, rect: &Rect) -> Rect {
        if self.scale == 1.0 {
            return *rect;
        }
        Rect {
            x: rect.x * self.scale,
            y: rect.y * self.scale,
            width: rect.width * self.scale,
            height: rect.height * self.scale,
        }
    }

    /// A display-list length (radius, blur, border width, font size) in pixels.
    fn scale_px(&self, value: f32) -> f32 {
        value * self.scale
    }

    /// Corner radii scale with the canvas, both axes: the device pixels are a
    /// uniform scale of CSS pixels.
    fn scale_corners(&self, corners: &swiftforge_display::Corners) -> swiftforge_display::Corners {
        if self.scale == 1.0 {
            return *corners;
        }
        let scale = |c: swiftforge_display::Corner| swiftforge_display::Corner {
            x: c.x * self.scale,
            y: c.y * self.scale,
        };
        swiftforge_display::Corners {
            tl: scale(corners.tl),
            tr: scale(corners.tr),
            br: scale(corners.br),
            bl: scale(corners.bl),
        }
    }

    fn scale_clip(&self, clip: Clip) -> Clip {
        Clip {
            rect: self.scale_rect(&clip.rect),
            corners: self.scale_corners(&clip.corners),
        }
    }

    /// How much of a pixel may be painted: 0 when it is outside the damage, or
    /// the clip's coverage when it is inside, 0..1.
    ///
    /// Damage is a question about one pixel, not about a window: two changes far
    /// apart must not repaint the band between them (ADR 0055 D4). Every paint
    /// path goes through here before it writes a pixel, so this is the one place
    /// the rule lives.
    fn clip_coverage(&self, x: usize, y: usize) -> f32 {
        if !self.in_damage(x, y) {
            return 0.0;
        }
        match self.clip {
            Some(c) if !c.corners.is_zero() => corners_coverage(&c.rect, &c.corners, x, y),
            _ => 1.0,
        }
    }

    /// Whether a paint op may read this pixel at all: the damage set, when the
    /// frame has one.
    ///
    /// A path that writes without blending (a copy of an opaque block) tests
    /// this directly, because it never asks for a coverage.
    pub(super) fn in_damage(&self, x: usize, y: usize) -> bool {
        match &self.damage {
            Some(set) => set.contains(x as f32 + 0.5, y as f32 + 0.5),
            None => true,
        }
    }

    /// Composite `color` over the pixel at byte index `idx`.
    fn blend(&mut self, idx: usize, color: Color, a: f32) {
        let a = a.clamp(0.0, 1.0);
        if a >= 1.0 {
            self.pixels[idx] = color.r;
            self.pixels[idx + 1] = color.g;
            self.pixels[idx + 2] = color.b;
            self.pixels[idx + 3] = 255;
            return;
        }
        self.pixels[idx] = (color.r as f32 * a + self.pixels[idx] as f32 * (1.0 - a)) as u8;
        self.pixels[idx + 1] = (color.g as f32 * a + self.pixels[idx + 1] as f32 * (1.0 - a)) as u8;
        self.pixels[idx + 2] = (color.b as f32 * a + self.pixels[idx + 2] as f32 * (1.0 - a)) as u8;
        self.pixels[idx + 3] = 255;
    }

    /// The pixel range a rect may paint, inside both the canvas and the clip.
    fn bounds(&self, rect: &Rect) -> (usize, usize, usize, usize) {
        let mut x0 = rect.x.max(0.0) as usize;
        let mut y0 = rect.y.max(0.0) as usize;
        let mut x1 = ((rect.x + rect.width).max(0.0) as usize).min(self.width);
        let mut y1 = ((rect.y + rect.height).max(0.0) as usize).min(self.origin_y + self.height);
        if let Some(c) = self.clip {
            x0 = x0.max(c.rect.x.max(0.0) as usize);
            y0 = y0.max(c.rect.y.max(0.0) as usize);
            x1 = x1.min(((c.rect.x + c.rect.width).max(0.0) as usize).min(self.width));
            y1 = y1.min(((c.rect.y + c.rect.height).max(0.0) as usize).min(self.origin_y + self.height));
        }
        // The damage narrows the *window* to its union, so a small band keeps a
        // small loop; it never decides what is painted. `clip_coverage` answers
        // that per pixel, which is what keeps the gap between two rects intact
        // (ADR 0055 D4).
        if let Some(d) = self.damage.as_ref().and_then(RectSet::bounds) {
            x0 = x0.max(d.x.max(0.0) as usize);
            y0 = y0.max(d.y.max(0.0) as usize);
            x1 = x1.min(((d.x + d.width).max(0.0) as usize).min(self.width));
            y1 = y1.min(((d.y + d.height).max(0.0) as usize).min(self.origin_y + self.height));
        }
        // A band holds one slice of the frame's rows.
        let top = self.origin_y;
        y0 = y0.max(top);
        y1 = y1.min(top + self.height);
        if x1 < x0 {
            x1 = x0;
        }
        if y1 < y0 {
            y1 = y0;
        }
        (x0, y0, x1, y1)
    }
}
