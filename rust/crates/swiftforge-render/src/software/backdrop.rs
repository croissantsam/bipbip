//! `backdrop-filter: blur()`: soften the pixels already painted under a box.
//!
//! The backdrop is what the frame holds when the box starts painting, so this
//! runs on the canvas itself, before the box's own background. The samples come
//! from a margin around the box (a blur that only read inside its own rect would
//! keep a hard edge at the border), and only the pixels inside the box are
//! written back, cut to its rounded corners.
//!
//! A channel is blurred with a separable box blur: one pass across, one down,
//! each a moving sum, so the cost does not grow with the blur radius.

use swiftforge_display::{Corners, Rect};

use super::geom::corners_coverage;
use super::Canvas;

impl Canvas {
    /// Blur what is already painted under `rect`, then write it back inside the
    /// box. `blur` is the CSS blur length in CSS pixels.
    pub(super) fn backdrop_blur(&mut self, rect: &Rect, corners: &Corners, blur: f32) {
        let box_rect = self.scale_rect(rect);
        let radius = self.scale_px(blur);
        if radius < 0.5 || box_rect.width <= 0.0 || box_rect.height <= 0.0 {
            return;
        }
        let corners = self.scale_corners(corners);
        let pad = radius.ceil();
        let source = Rect {
            x: box_rect.x - pad,
            y: box_rect.y - pad,
            width: box_rect.width + 2.0 * pad,
            height: box_rect.height + 2.0 * pad,
        };
        let (x0, y0, x1, y1) = self.bounds(&source);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let (w, h) = (x1 - x0, y1 - y0);
        let mut rgb = vec![0.0f32; w * h * 3];
        for y in y0..y1 {
            for x in x0..x1 {
                let at = self.index(x, y);
                let to = ((y - y0) * w + (x - x0)) * 3;
                rgb[to] = self.pixels[at] as f32;
                rgb[to + 1] = self.pixels[at + 1] as f32;
                rgb[to + 2] = self.pixels[at + 2] as f32;
            }
        }
        let blurred = box_blur(&rgb, w, h, radius.round() as usize);
        for y in y0..y1 {
            for x in x0..x1 {
                // The box's own shape decides what it shows: a rounded corner
                // fades its softened backdrop in, and the clip and the damage
                // keep their say through `clip_coverage`.
                let shape = if corners.is_zero() {
                    1.0
                } else {
                    corners_coverage(&box_rect, &corners, x, y)
                };
                let coverage = shape * self.clip_coverage(x, y);
                if coverage <= 0.0 {
                    continue;
                }
                let at = self.index(x, y);
                let from = ((y - y0) * w + (x - x0)) * 3;
                for channel in 0..3 {
                    let was = self.pixels[at + channel] as f32;
                    let now = blurred[from + channel];
                    self.pixels[at + channel] =
                        (was + (now - was) * coverage).round().clamp(0.0, 255.0) as u8;
                }
            }
        }
    }
}

/// A separable box blur over a packed RGB buffer of `w` × `h` pixels.
fn box_blur(src: &[f32], w: usize, h: usize, radius: usize) -> Vec<f32> {
    if radius == 0 || w == 0 || h == 0 {
        return src.to_vec();
    }
    let mut across = vec![0.0f32; src.len()];
    for y in 0..h {
        for channel in 0..3 {
            let mut sum = 0.0f32;
            let mut count = 0.0f32;
            // The first window starts clamped at the left edge, so a pixel near
            // the border averages fewer samples rather than wrapping around.
            for x in 0..=radius.min(w - 1) {
                sum += src[(y * w + x) * 3 + channel];
                count += 1.0;
            }
            for x in 0..w {
                across[(y * w + x) * 3 + channel] = sum / count;
                if x + radius + 1 < w {
                    sum += src[(y * w + x + radius + 1) * 3 + channel];
                    count += 1.0;
                }
                if x >= radius {
                    sum -= src[(y * w + x - radius) * 3 + channel];
                    count -= 1.0;
                }
            }
        }
    }
    let mut down = vec![0.0f32; src.len()];
    for x in 0..w {
        for channel in 0..3 {
            let mut sum = 0.0f32;
            let mut count = 0.0f32;
            for y in 0..=radius.min(h - 1) {
                sum += across[(y * w + x) * 3 + channel];
                count += 1.0;
            }
            for y in 0..h {
                down[(y * w + x) * 3 + channel] = sum / count;
                if y + radius + 1 < h {
                    sum += across[((y + radius + 1) * w + x) * 3 + channel];
                    count += 1.0;
                }
                if y >= radius {
                    sum -= across[((y - radius) * w + x) * 3 + channel];
                    count -= 1.0;
                }
            }
        }
    }
    down
}
