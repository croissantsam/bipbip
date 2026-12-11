//! Fills: rects, rounded rects, shadows, gradients and images.
//!
//! Every primitive clips through the parent's `bounds`, `clip_coverage` and
//! `damage`, so a damaged frame and an `overflow: hidden` box cost the same
//! arithmetic wherever the paint comes from.

use swiftforge_display::{Corners, Rect};

use super::geom::{
    corners_coverage, corners_distance, reach, rounded_coverage, rounded_distance, soft_coverage,
};
use super::{Canvas, Color};

/// Bilinear sample of an RGBA image at (`tx`, `ty`) between four texels.
///
/// Works in premultiplied alpha: interpolating straight alpha would pull the
/// colour of a fully transparent texel (typically black) into the edge of a
/// logo or icon and ring it with a dark halo.
///
/// Returns a premultiplied colour in 0..255 and its alpha in 0..1.
#[allow(clippy::too_many_arguments)]
pub(super) fn sample_bilinear(
    pixels: &[u8],
    width: usize,
    sx0: usize,
    sx1: usize,
    sy0: usize,
    sy1: usize,
    tx: f32,
    ty: f32,
) -> (f32, f32, f32, f32) {
    let at = |x: usize, y: usize| -> (f32, f32, f32, f32) {
        let i = (y * width + x) * 4;
        let a = pixels[i + 3] as f32;
        (
            pixels[i] as f32 * a,
            pixels[i + 1] as f32 * a,
            pixels[i + 2] as f32 * a,
            a,
        )
    };
    let (r00, g00, b00, a00) = at(sx0, sy0);
    let (r10, g10, b10, a10) = at(sx1, sy0);
    let (r01, g01, b01, a01) = at(sx0, sy1);
    let (r11, g11, b11, a11) = at(sx1, sy1);
    let mix = |v00: f32, v10: f32, v01: f32, v11: f32| {
        let top = v00 + (v10 - v00) * tx;
        let bottom = v01 + (v11 - v01) * tx;
        top + (bottom - top) * ty
    };
    let alpha = mix(a00, a10, a01, a11) / 255.0;
    if alpha <= 0.0 {
        return (0.0, 0.0, 0.0, 0.0);
    }
    (
        mix(r00, r10, r01, r11) / 255.0,
        mix(g00, g10, g01, g11) / 255.0,
        mix(b00, b10, b01, b11) / 255.0,
        alpha,
    )
}

impl Canvas {
    pub(super) fn fill_rect(&mut self, rect: &Rect, color: Color, alpha: f32) {
        let (x0, y0, x1, y1) = self.bounds(rect);
        // A damaged frame answers per pixel, so the plain-fill fast path (no
        // rounded clip) may not skip the coverage when a damage set is present.
        let clipped = matches!(self.clip, Some(c) if !c.corners.is_zero()) || self.damage.is_some();
        for y in y0..y1 {
            for x in x0..x1 {
                let cov = if clipped { self.clip_coverage(x, y) } else { 1.0 };
                if cov <= 0.0 {
                    continue;
                }
                let idx = self.index(x, y);
                self.blend(idx, color, alpha * cov);
            }
        }
    }

    pub(super) fn fill_rect_rounded(
        &mut self,
        rect: &Rect,
        color: Color,
        corners: &Corners,
        blur: f32,
        alpha: f32,
    ) {
        if corners.is_zero() && blur <= 0.0 {
            self.fill_rect(rect, color, alpha);
            return;
        }
        // A blur spreads the ink half its radius past the box, as a shadow does.
        let area = reach(rect, blur);
        let (x0, y0, x1, y1) = self.bounds(&area);
        for y in y0..y1 {
            for x in x0..x1 {
                let cov = if blur > 0.0 {
                    soft_coverage(corners_distance(rect, corners, x, y), blur)
                } else {
                    corners_coverage(rect, corners, x, y)
                } * self.clip_coverage(x, y);
                if cov <= 0.0 {
                    continue;
                }
                let idx = self.index(x, y);
                self.blend(idx, color, alpha * cov);
            }
        }
    }

    /// Paint one `box-shadow` layer: the box's silhouette grown by `spread`,
    /// moved by `offset` and softened over `blur` px.
    ///
    /// A blurred layer is a signed distance from the silhouette: coverage is 1
    /// half a blur inside its edge, 0.5 on it and 0 half a blur outside, which is
    /// the linear stand-in for a gaussian of sigma `blur / 2`. A hard layer falls
    /// back on `rounded_coverage`, like the background it sits behind.
    pub(super) fn fill_shadow(
        &mut self,
        rect: &Rect,
        radius: f32,
        offset: (f32, f32),
        blur: f32,
        spread: f32,
        color: Color,
        alpha: f32,
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let silhouette = Rect {
            x: rect.x + offset.0 - spread,
            y: rect.y + offset.1 - spread,
            width: rect.width + spread * 2.0,
            height: rect.height + spread * 2.0,
        };
        if silhouette.width <= 0.0 || silhouette.height <= 0.0 {
            return;
        }
        // A rounded box's shadow is the same shape, one spread bigger; a square
        // box's shadow stays square (`border-radius: 0` never becomes a radius).
        let rad = if radius > 0.0 { (radius + spread).max(0.0) } else { 0.0 };
        let blur = blur.max(0.0);
        let reach = blur / 2.0;
        let area = Rect {
            x: silhouette.x - reach,
            y: silhouette.y - reach,
            width: silhouette.width + reach * 2.0,
            height: silhouette.height + reach * 2.0,
        };
        let (x0, y0, x1, y1) = self.bounds(&area);
        for y in y0..y1 {
            for x in x0..x1 {
                let cov = if blur <= 0.0 {
                    rounded_coverage(&silhouette, rad, x, y)
                } else {
                    soft_coverage(rounded_distance(&silhouette, rad, x, y), blur)
                } * self.clip_coverage(x, y);
                if cov <= 0.0 {
                    continue;
                }
                let idx = self.index(x, y);
                self.blend(idx, color, a * cov);
            }
        }
    }

    /// Paint one `inset` `box-shadow` layer: the shadow of the box's own inner
    /// edge, cast into `rect` (the padding box).
    ///
    /// The shape that casts it is `rect` shrunk by `spread` — a positive spread
    /// reaches further in — and moved by `offset`, and what paints is everything
    /// inside `rect` that the shape does not cover. With a blur the same signed
    /// distance is used, mirrored: coverage is 1 far from the shape, 0.5 on its
    /// edge and 0 half a blur inside it, so the shadow fades out towards the
    /// middle of the box. `rect`'s own coverage bounds it, which is what makes the
    /// shadow stop at the rounded inner corners.
    pub(super) fn fill_inset_shadow(
        &mut self,
        rect: &Rect,
        radius: f32,
        offset: (f32, f32),
        blur: f32,
        spread: f32,
        color: Color,
        alpha: f32,
    ) {
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let shrunk = Rect {
            x: rect.x + spread,
            y: rect.y + spread,
            width: rect.width - spread * 2.0,
            height: rect.height - spread * 2.0,
        };
        // A spread wide enough to swallow the box leaves nothing unshadowed.
        let swallowed = shrunk.width <= 0.0 || shrunk.height <= 0.0;
        let silhouette = Rect {
            x: shrunk.x + offset.0,
            y: shrunk.y + offset.1,
            width: shrunk.width.max(0.0),
            height: shrunk.height.max(0.0),
        };
        let rad = if radius > 0.0 { (radius - spread).max(0.0) } else { 0.0 };
        let blur = blur.max(0.0);
        let (x0, y0, x1, y1) = self.bounds(rect);
        for y in y0..y1 {
            for x in x0..x1 {
                let inside = rounded_coverage(rect, radius, x, y);
                if inside <= 0.0 {
                    continue;
                }
                let cast = if swallowed {
                    1.0
                } else if blur <= 0.0 {
                    1.0 - rounded_coverage(&silhouette, rad, x, y)
                } else {
                    let d = rounded_distance(&silhouette, rad, x, y);
                    soft_coverage(-d, blur)
                };
                let cov = cast * inside * self.clip_coverage(x, y);
                if cov <= 0.0 {
                    continue;
                }
                let idx = self.index(x, y);
                self.blend(idx, color, a * cov);
            }
        }
    }

    /// Paint a gradient layer: sample every pixel inside the (rounded) rect
    /// and composite the result over what is already there.
    pub(super) fn fill_gradient(
        &mut self,
        rect: &Rect,
        gradient: &swiftforge_css::Gradient,
        corners: &Corners,
        blur: f32,
        alpha: f32,
    ) {
        let a_layer = alpha.clamp(0.0, 1.0);
        if a_layer <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let area = reach(rect, blur);
        let (x0, y0, x1, y1) = self.bounds(&area);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        // The shape's own edge: soft when blurred, antialiased arcs otherwise.
        let edge = |x: usize, y: usize| {
            if blur > 0.0 {
                soft_coverage(corners_distance(rect, corners, x, y), blur)
            } else {
                corners_coverage(rect, corners, x, y)
            }
        };
        let inv_w = 1.0 / rect.width;
        let inv_h = 1.0 / rect.height;
        // Large layers (page backdrops) are sampled once per 2x2 block: the
        // gradient is smooth, the difference is invisible, and it is ~4x less
        // work — a viewport of five layered radials drops from ~38 ms to ~10 ms.
        let area = rect.width * rect.height;
        let step: usize = if area > 2_000_000.0 {
            4
        } else if area > 200_000.0 {
            2
        } else {
            1
        };
        let half = step as f32 * 0.5;
        let mut y = y0;
        while y < y1 {
            let v = (y as f32 + half - rect.y) * inv_h;
            let mut x = x0;
            while x < x1 {
                // A block whose centre is outside the shape paints nothing.
                if edge(x, y) <= 0.0 {
                    x += step;
                    continue;
                }
                let u = (x as f32 + half - rect.x) * inv_w;
                let c = gradient.sample(u, v);
                let a = (c[3] * a_layer).clamp(0.0, 1.0);
                if a <= 0.001 {
                    x += step;
                    continue;
                }
                let y_end = (y + step).min(y1);
                let x_end = (x + step).min(x1);
                for yy in y..y_end {
                    for xx in x..x_end {
                        // This path blends the rounded clip itself, so it has
                        // to ask the damage set itself: two rects far apart must
                        // not repaint the band between them (ADR 0055 D4).
                        if !self.in_damage(xx, yy) {
                            continue;
                        }
                        let shape = edge(xx, yy);
                        if shape <= 0.0 {
                            continue;
                        }
                        let a = match self.clip {
                            Some(c) if !c.corners.is_zero() => {
                                a * shape * corners_coverage(&c.rect, &c.corners, xx, yy)
                            }
                            _ => a * shape,
                        };
                        if a <= 0.001 {
                            continue;
                        }
                        let idx = self.index(xx, yy);
                        let blend = |src: f32, dst: u8| -> u8 {
                            (src * a + dst as f32 * (1.0 - a)).round().clamp(0.0, 255.0) as u8
                        };
                        self.pixels[idx] = blend(c[0], self.pixels[idx]);
                        self.pixels[idx + 1] = blend(c[1], self.pixels[idx + 1]);
                        self.pixels[idx + 2] = blend(c[2], self.pixels[idx + 2]);
                        self.pixels[idx + 3] = 255;
                    }
                }
                x += step;
            }
            y += step;
        }
    }

    /// Draw an image scaled into `rect`, sampling bilinearly.
    ///
    /// A nearest-neighbour sample is exact at 1:1 and blocky everywhere else. On
    /// a 2x frame the same image box is twice as wide in device pixels, so a
    /// nearest sample turns every source pixel into a hard 2×2 block; the host's
    /// own `CGImage` upscale used to hide that, and now that the raster is at
    /// device resolution it has to filter for itself. An exact 1:1 box still
    /// copies pixel for pixel, so nothing is softened that was not being scaled.
    pub(super) fn draw_image(&mut self, rect: &Rect, pixels: &[u8], img_width: u32, img_height: u32) {
        if img_width == 0 || img_height == 0 || pixels.is_empty() {
            return;
        }
        let iw = img_width as usize;
        let ih = img_height as usize;
        if pixels.len() < iw * ih * 4 {
            return;
        }
        // The destination may start left of or above the canvas (`object-fit:
        // cover` on a clipped box, a partly scrolled picture). Sampling uses
        // the true origin, so the visible part is the slice that belongs there;
        // only the loop bounds clamp to the canvas.
        let origin_x = rect.x;
        let origin_y = rect.y;
        let dst_w = rect.width.max(0.0);
        let dst_h = rect.height.max(0.0);
        if dst_w < 1.0 || dst_h < 1.0 {
            return;
        }
        let (mut x0, mut y0) = (origin_x.max(0.0) as usize, origin_y.max(0.0) as usize);
        let mut x1 = ((origin_x + dst_w).max(0.0) as usize).min(self.width);
        let mut y1 = ((origin_y + dst_h).max(0.0) as usize).min(self.origin_y + self.height);
        if let Some(c) = self.clip {
            x0 = x0.max(c.rect.x.max(0.0) as usize);
            y0 = y0.max(c.rect.y.max(0.0) as usize);
            x1 = x1.min(((c.rect.x + c.rect.width).max(0.0) as usize).min(self.width));
            y1 = y1.min(((c.rect.y + c.rect.height).max(0.0) as usize).min(self.origin_y + self.height));
        }
        // The union narrows the loop, never the rule: `clip_coverage` still
        // decides each pixel, so the gap between two rects is left alone
        // (ADR 0055 D4).
        if let Some(d) = self.damage.as_ref().and_then(crate::RectSet::bounds) {
            x0 = x0.max(d.x.max(0.0) as usize);
            y0 = y0.max(d.y.max(0.0) as usize);
            x1 = x1.min(((d.x + d.width).max(0.0) as usize).min(self.width));
            y1 = y1.min(((d.y + d.height).max(0.0) as usize).min(self.origin_y + self.height));
        }
        // A band holds one slice of the frame's rows.
        y0 = y0.max(self.origin_y);
        y1 = y1.min(self.origin_y + self.height);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let exact = dst_w as usize == iw && dst_h as usize == ih;
        let dst_x0 = origin_x as i32;
        let dst_y0 = origin_y as i32;
        // Source pixels per destination pixel, so the sample follows the
        // destination's own pixel grid instead of a truncated integer ratio.
        let step_x = iw as f32 / dst_w;
        let step_y = ih as f32 / dst_h;
        for dy in y0..y1 {
            for dx in x0..x1 {
                let cov = self.clip_coverage(dx, dy);
                if cov <= 0.0 {
                    continue;
                }
                let idx = self.index(dx, dy);
                if exact {
                    let sx = (dx as i32 - dst_x0).max(0) as usize;
                    let sy = (dy as i32 - dst_y0).max(0) as usize;
                    let sx = sx.min(iw - 1);
                    let sy = sy.min(ih - 1);
                    let src = (sy * iw + sx) * 4;
                    let a = (pixels[src + 3] as f32 / 255.0) * cov;
                    self.blend(
                        idx,
                        Color {
                            r: pixels[src],
                            g: pixels[src + 1],
                            b: pixels[src + 2],
                        },
                        a,
                    );
                    continue;
                }
                // The destination pixel's centre, in source-pixel space.
                let u = (dx as f32 + 0.5 - origin_x) * step_x - 0.5;
                let v = (dy as f32 + 0.5 - origin_y) * step_y - 0.5;
                let ua = u.floor().max(0.0);
                let va = v.floor().max(0.0);
                let sx0 = (ua as usize).min(iw - 1);
                let sy0 = (va as usize).min(ih - 1);
                let sx1 = (sx0 + 1).min(iw - 1);
                let sy1 = (sy0 + 1).min(ih - 1);
                let tx = (u - ua).clamp(0.0, 1.0);
                let ty = (v - va).clamp(0.0, 1.0);
                let (r, g, b, a) = sample_bilinear(pixels, iw, sx0, sx1, sy0, sy1, tx, ty);
                if a <= 0.0 {
                    continue;
                }
                self.blend_premul(idx, r, g, b, a * cov);
            }
        }
    }

    /// Composite a premultiplied colour (`r`, `g`, `b` already scaled by `a`)
    /// over the pixel at byte index `idx`.
    pub(super) fn blend_premul(&mut self, idx: usize, r: f32, g: f32, b: f32, a: f32) {
        let a = a.clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let inv = 1.0 - a;
        for (channel, value) in [r, g, b].into_iter().enumerate() {
            self.pixels[idx + channel] = (value + self.pixels[idx + channel] as f32 * inv)
                .round()
                .clamp(0.0, 255.0) as u8;
        }
        self.pixels[idx + 3] = 255;
    }
}
