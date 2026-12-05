//! A software rasterizer producing an RGBA8 buffer.

use swiftforge_display::{Clip, DisplayList, Paint, Rect};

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
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Canvas {
            width,
            height,
            pixels: vec![255; width * height * 4],
            clip: None,
        }
    }

    /// How much of a pixel is inside the clip, 0..1.
    fn clip_coverage(&self, x: usize, y: usize) -> f32 {
        match self.clip {
            Some(c) if c.radius > 0.0 => rounded_coverage(&c.rect, c.radius, x, y),
            _ => 1.0,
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
        let mut y1 = ((rect.y + rect.height).max(0.0) as usize).min(self.height);
        if let Some(c) = self.clip {
            x0 = x0.max(c.rect.x.max(0.0) as usize);
            y0 = y0.max(c.rect.y.max(0.0) as usize);
            x1 = x1.min(((c.rect.x + c.rect.width).max(0.0) as usize).min(self.width));
            y1 = y1.min(((c.rect.y + c.rect.height).max(0.0) as usize).min(self.height));
        }
        (x0, y0, x1, y1)
    }

    fn fill_rect(&mut self, rect: &Rect, color: Color, alpha: f32) {
        let (x0, y0, x1, y1) = self.bounds(rect);
        let clipped = matches!(self.clip, Some(c) if c.radius > 0.0);
        for y in y0..y1 {
            for x in x0..x1 {
                let cov = if clipped { self.clip_coverage(x, y) } else { 1.0 };
                if cov <= 0.0 {
                    continue;
                }
                let idx = (y * self.width + x) * 4;
                self.blend(idx, color, alpha * cov);
            }
        }
    }

    fn fill_rect_rounded(&mut self, rect: &Rect, color: Color, radius: f32, alpha: f32) {
        if radius <= 0.0 {
            self.fill_rect(rect, color, alpha);
            return;
        }
        let r = radius.max(0.0);
        let (x0, y0, x1, y1) = self.bounds(rect);
        for y in y0..y1 {
            for x in x0..x1 {
                let cov = rounded_coverage(rect, r, x, y) * self.clip_coverage(x, y);
                if cov <= 0.0 {
                    continue;
                }
                let idx = (y * self.width + x) * 4;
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
    fn fill_shadow(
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
                    let d = rounded_distance(&silhouette, rad, x, y);
                    (0.5 - d / blur).clamp(0.0, 1.0)
                } * self.clip_coverage(x, y);
                if cov <= 0.0 {
                    continue;
                }
                let idx = (y * self.width + x) * 4;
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
    fn fill_inset_shadow(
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
                    (0.5 + d / blur).clamp(0.0, 1.0)
                };
                let cov = cast * inside * self.clip_coverage(x, y);
                if cov <= 0.0 {
                    continue;
                }
                let idx = (y * self.width + x) * 4;
                self.blend(idx, color, a * cov);
            }
        }
    }

    /// Paint a border ring: inside the (rounded) border rect but outside the
    /// rect inset by the per-side border widths.
    fn draw_border(
        &mut self,
        rect: &Rect,
        colors: &[(u8, u8, u8, f32); 4],
        radius: f32,
        widths: (f32, f32, f32, f32),
        alpha: f32,
        styles: &[u8; 4],
    ) {
        let (top, right, bottom, left) = widths;
        if top <= 0.0 && right <= 0.0 && bottom <= 0.0 && left <= 0.0 {
            return;
        }
        let a = alpha.clamp(0.0, 1.0);
        if a <= 0.0 {
            return;
        }
        let rad = radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0);
        let inner = Rect {
            x: rect.x + left,
            y: rect.y + top,
            width: (rect.width - left - right).max(0.0),
            height: (rect.height - top - bottom).max(0.0),
        };
        let inner_rad = (rad - top.max(right).max(bottom).max(left)).max(0.0);
        let (x0, y0, x1, y1) = self.bounds(rect);
        for y in y0..y1 {
            for x in x0..x1 {
                // The ring is what the outer rounded rect covers and the inner one
                // does not, so both arcs are antialiased by the same measure.
                let ring = (rounded_coverage(rect, rad, x, y)
                    - rounded_coverage(&inner, inner_rad, x, y))
                .clamp(0.0, 1.0);
                if ring <= 0.0 {
                    continue;
                }
                // The side owns both this pixel's color and its dash phase, so it is
                // resolved once: a color can never land on a dash that side would not
                // have painted.
                let Some(side) = border_side_at(rect, widths, x as f32 + 0.5, y as f32 + 0.5)
                else {
                    continue;
                };
                // A dashed or dotted border is the same ring, cut into lengths — with
                // the side's own style and its own dash length.
                if !ring_stroke_on(
                    rect,
                    widths,
                    rad,
                    side,
                    styles,
                    x as f32 + 0.5,
                    y as f32 + 0.5,
                ) {
                    continue;
                }
                let (r, g, b, side_alpha) = colors[side];
                if side_alpha <= 0.0 {
                    continue;
                }
                let cov = ring * self.clip_coverage(x, y);
                if cov <= 0.0 {
                    continue;
                }
                let idx = (y * self.width + x) * 4;
                self.blend(idx, Color { r, g, b }, a * side_alpha * cov);
            }
        }
    }

    /// Paint a gradient layer: sample every pixel inside the (rounded) rect
    /// and composite the result over what is already there.
    fn fill_gradient(
        &mut self,
        rect: &Rect,
        gradient: &swiftforge_css::Gradient,
        radius: f32,
        alpha: f32,
    ) {
        let a_layer = alpha.clamp(0.0, 1.0);
        if a_layer <= 0.0 || rect.width <= 0.0 || rect.height <= 0.0 {
            return;
        }
        let (x0, y0, x1, y1) = self.bounds(rect);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let rad = radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0);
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
                if rad > 0.0 && !inside_rounded(x as f32 + half, y as f32 + half, rect, rad) {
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
                        if rad > 0.0 && !inside_rounded(xx as f32 + 0.5, yy as f32 + 0.5, rect, rad) {
                            continue;
                        }
                        let a = match self.clip {
                            Some(c) if c.radius > 0.0 => a * rounded_coverage(&c.rect, c.radius, xx, yy),
                            _ => a,
                        };
                        if a <= 0.001 {
                            continue;
                        }
                        let idx = (yy * self.width + xx) * 4;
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

    fn draw_image(&mut self, rect: &Rect, pixels: &[u8], img_width: u32, img_height: u32) {
        if img_width == 0 || img_height == 0 || pixels.is_empty() { return; }
        let dst_x0 = rect.x.max(0.0) as usize;
        let dst_y0 = rect.y.max(0.0) as usize;
        let dst_w = rect.width.max(0.0) as usize;
        let dst_h = rect.height.max(0.0) as usize;
        let (mut x0, mut y0) = (dst_x0, dst_y0);
        let mut x1 = (dst_x0 + dst_w).min(self.width);
        let mut y1 = (dst_y0 + dst_h).min(self.height);
        if let Some(c) = self.clip {
            x0 = x0.max(c.rect.x.max(0.0) as usize);
            y0 = y0.max(c.rect.y.max(0.0) as usize);
            x1 = x1.min(((c.rect.x + c.rect.width).max(0.0) as usize).min(self.width));
            y1 = y1.min(((c.rect.y + c.rect.height).max(0.0) as usize).min(self.height));
        }
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for dy in y0..y1 {
            for dx in x0..x1 {
                let cov = self.clip_coverage(dx, dy);
                if cov <= 0.0 {
                    continue;
                }
                let sx = ((dx - dst_x0) * img_width as usize / dst_w.max(1)).min(img_width as usize - 1);
                let sy = ((dy - dst_y0) * img_height as usize / dst_h.max(1)).min(img_height as usize - 1);
                let src_idx = (sy * img_width as usize + sx) * 4;
                if src_idx + 3 >= pixels.len() { continue; }
                let idx = (dy * self.width + dx) * 4;
                let a = (pixels[src_idx + 3] as f32 / 255.0) * cov;
                self.blend(
                    idx,
                    Color {
                        r: pixels[src_idx],
                        g: pixels[src_idx + 1],
                        b: pixels[src_idx + 2],
                    },
                    a,
                );
            }
        }
    }
}

/// Render a display list onto a fresh canvas of the given size.
pub fn render(list: &DisplayList, width: usize, height: usize) -> Canvas {
    let mut canvas = Canvas::new(width, height);
    for item in &list.items {
        canvas.clip = item.clip;
        match &item.paint {
            Paint::FillRect { rect, color, border_radius, opacity } => {
                canvas.fill_rect_rounded(rect, Color { r: color.0, g: color.1, b: color.2 }, *border_radius, *opacity);
            }
            Paint::Gradient { rect, gradient, border_radius, opacity } => {
                canvas.fill_gradient(rect, gradient, *border_radius, *opacity);
            }
            Paint::BorderRect { rect, colors, border_radius, top, right, bottom, left, opacity, styles } => {
                canvas.draw_border(
                    rect,
                    colors,
                    *border_radius,
                    (*top, *right, *bottom, *left),
                    *opacity,
                    styles,
                );
            }
            Paint::BoxShadow { rect, border_radius, dx, dy, blur, spread, color, opacity, inset } => {
                if *inset {
                    canvas.fill_inset_shadow(
                        rect,
                        *border_radius,
                        (*dx, *dy),
                        *blur,
                        *spread,
                        Color { r: color.0, g: color.1, b: color.2 },
                        *opacity,
                    );
                } else {
                    canvas.fill_shadow(
                        rect,
                        *border_radius,
                        (*dx, *dy),
                        *blur,
                        *spread,
                        Color { r: color.0, g: color.1, b: color.2 },
                        *opacity,
                    );
                }
            }
            Paint::Image { rect, pixels, img_width, img_height } => {
                canvas.draw_image(rect, pixels, *img_width, *img_height);
            }
            Paint::TextRun {
                x,
                baseline_y,
                font_size,
                color,
                text,
                ..
            } => {
                draw_text(&mut canvas, *x, *baseline_y, *font_size, *color, text);
            }
        }
    }
    canvas
}

/// Render only non-text paint ops (fills). Used when the host (CoreText)
/// rasterizes text itself from the display list's text runs.
pub fn render_without_text(list: &DisplayList, width: usize, height: usize) -> Canvas {
    let mut canvas = Canvas::new(width, height);
    for item in &list.items {
        canvas.clip = item.clip;
        match &item.paint {
            // The rounded form, not the square one: `border-radius` backgrounds are
            // what the shell's page image is made of.
            Paint::FillRect { rect, color, border_radius, opacity } => canvas.fill_rect_rounded(
                rect,
                Color { r: color.0, g: color.1, b: color.2 },
                *border_radius,
                *opacity,
            ),
            Paint::Gradient { rect, gradient, border_radius, opacity } => {
                canvas.fill_gradient(rect, gradient, *border_radius, *opacity);
            }
            Paint::BorderRect { rect, colors, border_radius, top, right, bottom, left, opacity, styles } => {
                canvas.draw_border(
                    rect,
                    colors,
                    *border_radius,
                    (*top, *right, *bottom, *left),
                    *opacity,
                    styles,
                );
            }
            Paint::BoxShadow { rect, border_radius, dx, dy, blur, spread, color, opacity, inset } => {
                if *inset {
                    canvas.fill_inset_shadow(
                        rect,
                        *border_radius,
                        (*dx, *dy),
                        *blur,
                        *spread,
                        Color { r: color.0, g: color.1, b: color.2 },
                        *opacity,
                    );
                } else {
                    canvas.fill_shadow(
                        rect,
                        *border_radius,
                        (*dx, *dy),
                        *blur,
                        *spread,
                        Color { r: color.0, g: color.1, b: color.2 },
                        *opacity,
                    );
                }
            }
            Paint::Image { rect, pixels, img_width, img_height } => canvas.draw_image(rect, pixels, *img_width, *img_height),
            _ => {}
        }
    }
    canvas
}

/// A text run extracted from the display list for host-side shaping.
#[derive(Debug, Clone)]
pub struct TextRun {
    pub x: f32,
    pub baseline_y: f32,
    pub font_size: f32,
    /// The face the host must draw this run with (family, weight, slope).
    pub font: swiftforge_text::FontSpec,
    pub color: (u8, u8, u8),
    pub text: String,
    /// The area the run must stay inside (`overflow: hidden` on an ancestor); the
    /// host clips CoreText to it, corners included.
    pub clip: Option<Clip>,
}

/// Collect text runs from a display list, in paint order.
pub fn collect_text_runs(list: &DisplayList) -> Vec<TextRun> {
    let mut out = Vec::new();
    for item in &list.items {
        if let Paint::TextRun { x, baseline_y, font_size, font, color, text } = &item.paint {
            out.push(TextRun {
                x: *x,
                baseline_y: *baseline_y,
                font_size: *font_size,
                font: font.clone(),
                color: *color,
                text: text.clone(),
                clip: item.clip,
            });
        }
    }
    out
}

/// How much of pixel `(x, y)` is inside `rect` with radius-`radius` corners, 0..1.
/// Pixels away from the corners are wholly in or out; corner pixels are supersampled
/// 4x4 so the arc is antialiased instead of stepped.
/// The width of side `side` (0 = top, 1 = right, 2 = bottom, 3 = left).
fn side_width(widths: (f32, f32, f32, f32), side: usize) -> f32 {
    let (top, right, bottom, left) = widths;
    [top, right, bottom, left][side]
}

/// Which side of a border ring a point belongs to: the one whose outer edge it is
/// nearest, among the sides that actually paint. A zero-width side is not part of
/// the ring, and letting it win the nearest-edge test would leave the rows it
/// happens to be closest to unpainted — `border-left: 2px dashed` lost the top of
/// its strip that way. `None` when no side has a width.
///
/// The same answer picks a pixel's color and its dash phase, so the two can never
/// disagree: 0 = top, 1 = right, 2 = bottom, 3 = left.
pub fn border_side_at(
    rect: &Rect,
    widths: (f32, f32, f32, f32),
    px: f32,
    py: f32,
) -> Option<usize> {
    let mut best: Option<(f32, usize)> = None;
    for (distance, side) in [
        (py - rect.y, 0usize),
        (rect.y + rect.height - py, 2),
        (px - rect.x, 3),
        (rect.x + rect.width - px, 1),
    ] {
        if side_width(widths, side) <= 0.0 {
            continue;
        }
        if best.map_or(true, |chosen| distance < chosen.0) {
            best = Some((distance, side));
        }
    }
    best.map(|(_, side)| side)
}

/// The radius the ring is drawn with: at most half a side, which is also what
/// keeps every straight stretch non-negative.
fn ring_radius(rect: &Rect, radius: f32) -> f32 {
    radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0)
}

/// The length of one dash: three border widths, or one for a dot.
fn dash_length(style: u8, width: f32) -> f32 {
    if style == 2 {
        width
    } else {
        width * 3.0
    }
}

/// Whether `offset` along a path `length` long falls in a dash. The gaps are
/// fitted so that a whole number of dashes fits the path: the first opens at 0
/// and the last ends where the path does, so the path does not end in a gap.
fn dash_covers(offset: f32, length: f32, dash: f32) -> bool {
    let count = ((length + dash) / (dash * 2.0)).floor().max(1.0);
    let (dash, gap) = if count > 1.0 {
        (dash, (length - count * dash) / (count - 1.0))
    } else {
        (length, 0.0)
    };
    offset.rem_euclid(dash + gap) < dash
}

/// Whether a `dashed`/`dotted` border paints at `(px, py)`.
///
/// The pattern is a length along the ring's path, measured from the point where
/// it opens: arc length around the rounded corners, not x or y across them, so a
/// dash wraps around a corner instead of being cut by it. A dash is three border
/// widths long and a dot one width, and the gaps are stretched so that a whole
/// number of dashes fits the path. When the four sides agree on width and style
/// that path is the whole perimeter, so one motif runs round the ring; otherwise
/// each side keeps its own share of it, cut from its own corner. `radius` is the
/// ring's outer radius (0 for a square ring). `style` 0 paints the whole ring.
pub fn border_stroke_on(
    rect: &Rect,
    widths: (f32, f32, f32, f32),
    radius: f32,
    style: u8,
    px: f32,
    py: f32,
) -> bool {
    match border_side_at(rect, widths, px, py) {
        Some(side) => ring_stroke_on(rect, widths, radius, side, &[style; 4], px, py),
        None => false,
    }
}

/// Whether the ring paints at `(px, py)`, which belongs to `side`.
///
/// Only `dashed` and `dotted` cut the ring, and `styles[side]` is the side's own
/// style, so one guard serves both branches. A ring whose four sides agree on
/// width and style is one closed path, so its pattern runs round the whole
/// perimeter ([`perimeter_stroke_on`]); a ring whose sides disagree keeps a
/// pattern per side, each cut from its own corner: four patterns cannot be one
/// motif.
fn ring_stroke_on(
    rect: &Rect,
    widths: (f32, f32, f32, f32),
    radius: f32,
    side: usize,
    styles: &[u8; 4],
    px: f32,
    py: f32,
) -> bool {
    let style = styles[side];
    if style != 1 && style != 2 {
        return true;
    }
    let width = side_width(widths, side);
    let uniform = [widths.0, widths.1, widths.2, widths.3]
        .iter()
        .all(|w| *w == width)
        && styles.iter().all(|s| *s == style);
    if uniform {
        perimeter_stroke_on(rect, radius, side, style, width, px, py)
    } else {
        side_stroke_on(rect, radius, side, style, width, px, py)
    }
}

/// Whether a uniform ring of `width`, drawn with `style`, paints at `(px, py)`.
///
/// The four sides are shares of one closed path, taken in path order: the top,
/// then the right downwards, then the bottom leftwards, then the left upwards.
/// The dash count and the gaps are fitted to the whole perimeter instead of to
/// each side, so the motif runs through the corners: a dash straddles a corner
/// instead of meeting a fresh pattern at it.
fn perimeter_stroke_on(
    rect: &Rect,
    radius: f32,
    side: usize,
    style: u8,
    width: f32,
    px: f32,
    py: f32,
) -> bool {
    let r = ring_radius(rect, radius);
    let quarter_arc = std::f32::consts::FRAC_PI_2 * r;
    // The share of each side: its straight stretch plus half of each corner arc.
    let horizontal = (rect.width - 2.0 * r) + quarter_arc;
    let vertical = (rect.height - 2.0 * r) + quarter_arc;
    let perimeter = 2.0 * (horizontal + vertical);
    // Where the side opens on the path (the top, then the right downwards, the
    // bottom leftwards and the left upwards) and how long its share is.
    let (start, share) = match side {
        0 => (0.0, horizontal),
        1 => (horizontal, vertical),
        2 => (horizontal + vertical, horizontal),
        _ => (2.0 * horizontal + vertical, vertical),
    };
    // The top and the right are walked the way their own offset runs; the bottom
    // and the left are their share read backwards.
    let along = side_path_offset(rect, r, side, px, py);
    let walked = if side == 2 || side == 3 {
        share - along
    } else {
        along
    };
    let path = (start + walked).rem_euclid(perimeter);
    dash_covers(path, perimeter, dash_length(style, width))
}

/// Whether side `side`, drawn with `style`, paints at `(px, py)`. The caller
/// already knows the side, so a pixel's color and its dash phase cost one
/// lookup between them.
fn side_stroke_on(
    rect: &Rect,
    radius: f32,
    side: usize,
    style: u8,
    width: f32,
    px: f32,
    py: f32,
) -> bool {
    let r = ring_radius(rect, radius);
    let span = if side == 0 || side == 2 {
        rect.width
    } else {
        rect.height
    };
    // A side owns its straight stretch plus half of each corner arc that ends it.
    let length = (span - 2.0 * r) + std::f32::consts::PI * r / 2.0;
    let along = side_path_offset(rect, r, side, px, py);
    if !(0.0..length).contains(&along) {
        return false;
    }
    dash_covers(along, length, dash_length(style, width))
}

/// Arc length along `side`'s share of the ring's path, from the middle of the
/// corner that opens it to the path point nearest the pixel.
///
/// Seen in its own frame, every side is the top of a rect: `u` runs along the side
/// and `v` into the band, and the share opens through a corner arc at `u < r` and
/// closes through one at `u > span - r`. One frame serves all four sides.
///
/// `u` is the side's distance from its low-coordinate corner, which is what the
/// pattern was measured by before it followed the path: at `r` 0 the corners vanish
/// and this returns exactly the old axis phase, which the equivalence test pins.
///
/// The corner terms are what make a dash bend: a pixel there is placed by its angle
/// round the corner's centre, so the pattern keeps its rate through the arc.
fn side_path_offset(rect: &Rect, r: f32, side: usize, px: f32, py: f32) -> f32 {
    let (x0, y0) = (rect.x, rect.y);
    let (x1, y1) = (rect.x + rect.width, rect.y + rect.height);
    let (u, v, span) = match side {
        0 => (px - x0, py - y0, rect.width),
        1 => (py - y0, x1 - px, rect.height),
        2 => (px - x0, y1 - py, rect.width),
        _ => (py - y0, px - x0, rect.height),
    };
    let eighth = std::f32::consts::FRAC_PI_4 * r;
    if u < r && v < r {
        // Opening corner: the share starts at its middle, 45° round.
        r * ((r - v).atan2(r - u) - std::f32::consts::FRAC_PI_4)
    } else if u > span - r && v < r {
        // Closing corner: the share ends at its middle, 45° round.
        eighth + (span - 2.0 * r) + r * (u - (span - r)).atan2(r - v)
    } else {
        eighth + (u - r)
    }
}

/// The signed distance from a pixel centre to a rounded rect's edge, negative
/// inside it. Chosen over a coverage so a shadow's edge can fall off smoothly.
fn rounded_distance(rect: &Rect, radius: f32, x: usize, y: usize) -> f32 {
    let r = radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0);
    let px = x as f32 + 0.5;
    let py = y as f32 + 0.5;
    let hx = rect.width / 2.0 - r;
    let hy = rect.height / 2.0 - r;
    let qx = (px - (rect.x + rect.width / 2.0)).abs() - hx;
    let qy = (py - (rect.y + rect.height / 2.0)).abs() - hy;
    let outside = (qx.max(0.0) * qx.max(0.0) + qy.max(0.0) * qy.max(0.0)).sqrt();
    outside + qx.max(qy).min(0.0) - r
}

fn rounded_coverage(rect: &Rect, radius: f32, x: usize, y: usize) -> f32 {
    let r = radius.max(0.0).min(rect.width / 2.0).min(rect.height / 2.0);
    let px = x as f32 + 0.5;
    let py = y as f32 + 0.5;
    let inside = px >= rect.x && px <= rect.x + rect.width
        && py >= rect.y && py <= rect.y + rect.height;
    let in_x_band = px < rect.x + r || px > rect.x + rect.width - r;
    let in_y_band = py < rect.y + r || py > rect.y + rect.height - r;
    if r <= 0.0 || !(in_x_band && in_y_band) {
        return if inside { 1.0 } else { 0.0 };
    }
    let mut hits = 0;
    for sy in 0..4 {
        for sx in 0..4 {
            let qx = x as f32 + (sx as f32 + 0.5) / 4.0;
            let qy = y as f32 + (sy as f32 + 0.5) / 4.0;
            if inside_rounded(qx, qy, rect, r) {
                hits += 1;
            }
        }
    }
    hits as f32 / 16.0
}

/// Is a point inside an axis-aligned rect with rounded corners?
fn inside_rounded(px: f32, py: f32, rect: &Rect, radius: f32) -> bool {
    if px < rect.x || py < rect.y || px > rect.x + rect.width || py > rect.y + rect.height {
        return false;
    }
    if radius <= 0.0 {
        return true;
    }
    let cx = if px < rect.x + radius {
        rect.x + radius
    } else if px > rect.x + rect.width - radius {
        rect.x + rect.width - radius
    } else {
        px
    };
    let cy = if py < rect.y + radius {
        rect.y + radius
    } else if py > rect.y + rect.height - radius {
        rect.y + rect.height - radius
    } else {
        py
    };
    let dx = px - cx;
    let dy = py - cy;
    dx * dx + dy * dy <= radius * radius
}

/// Draw text as a row of filled blocks approximating glyph coverage. This is a
/// deterministic stand-in for real glyph rasterization, sufficient for M1
/// correctness tests and PNG snapshots.
fn draw_text(
    canvas: &mut Canvas,
    x: f32,
    baseline_y: f32,
    font_size: f32,
    color: (u8, u8, u8),
    text: &str,
) {
    let advance = font_size * 0.5;
    let glyph_w = (font_size * 0.4).max(1.0);
    let top = baseline_y - font_size * 0.8;
    let c = Color {
        r: color.0,
        g: color.1,
        b: color.2,
    };
    let mut cx = x;
    for ch in text.chars() {
        if ch == ' ' {
            cx += advance * 0.5;
            continue;
        }
        let rect = Rect {
            x: cx,
            y: top,
            width: glyph_w,
            height: font_size * 0.8,
        };
        canvas.fill_rect(&rect, c, 1.0);
        cx += advance;
    }
}
/// Decode image bytes (PNG/JPEG) into RGBA8. Returns (width, height, pixels).
pub fn decode_image(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let img = image::load_from_memory(bytes).ok()?;
    let rgba = img.to_rgba8();
    Some((rgba.width(), rgba.height(), rgba.into_raw()))
}

/// Decoded RGBA pixels held by the process-wide image cache before it starts
/// evicting: 64 MiB, about eight 1080p images' worth of raw pixels.
pub const IMAGE_CACHE_BUDGET: usize = 64 * 1024 * 1024;

/// Entries the process-wide image cache keeps before it starts evicting, so
/// many tiny images cannot grow the map without bound.
pub const IMAGE_CACHE_ENTRIES: usize = 512;

/// The process-wide decoded-image cache, keyed by source URL or by the markup
/// hash of an inline SVG.
///
/// Decoding is expensive and every paint needs the pixels, so entries are kept
/// for the whole process, but only up to [`IMAGE_CACHE_BUDGET`] decoded bytes
/// and [`IMAGE_CACHE_ENTRIES`] entries. Past either bound the oldest insertion
/// is dropped first (FIFO). FIFO rather than LRU because reads go through
/// `Deref`, so the store cannot see them: an image left on screen but never
/// re-inserted may be evicted and decoded again on the next paint.
#[derive(Default)]
pub struct ImageStore {
    entries: std::collections::HashMap<String, (u32, u32, Vec<u8>)>,
    /// Insertion order, oldest first; a replacement moves to the back.
    order: std::collections::VecDeque<String>,
    bytes: usize,
}

impl ImageStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Insert decoded pixels under `src`, evicting the oldest entries until the
    /// store is within both bounds again. The entry just inserted always stays.
    pub fn insert_decoded(&mut self, src: String, value: (u32, u32, Vec<u8>)) {
        self.bytes += value.2.len();
        if let Some((_, _, old)) = self.entries.insert(src.clone(), value) {
            self.bytes -= old.len();
            self.order.retain(|k| *k != src);
        }
        self.order.push_back(src);
        while self.order.len() > 1
            && (self.bytes > IMAGE_CACHE_BUDGET || self.entries.len() > IMAGE_CACHE_ENTRIES)
        {
            let Some(oldest) = self.order.pop_front() else { break };
            if let Some((_, _, px)) = self.entries.remove(&oldest) {
                self.bytes -= px.len();
            }
        }
    }

    /// Total decoded bytes currently held.
    pub fn decoded_bytes(&self) -> usize {
        self.bytes
    }
}

impl std::ops::Deref for ImageStore {
    type Target = std::collections::HashMap<String, (u32, u32, Vec<u8>)>;
    fn deref(&self) -> &Self::Target {
        &self.entries
    }
}

/// Process-wide image cache.
pub static IMAGE_CACHE: std::sync::OnceLock<std::sync::Mutex<ImageStore>> = std::sync::OnceLock::new();

/// Get or create the image cache.
pub fn image_cache() -> &'static std::sync::Mutex<ImageStore> {
    IMAGE_CACHE.get_or_init(|| std::sync::Mutex::new(ImageStore::new()))
}

/// Decode image bytes and store them in the cache under `src`.
pub fn cache_image(src: &str, bytes: &[u8]) -> bool {
    let decoded = decode_image(bytes).or_else(|| decode_svg(bytes));
    if let Some((w, h, px)) = decoded {
        if let Ok(mut cache) = image_cache().lock() {
            cache.insert_decoded(src.to_string(), (w, h, px));
        }
        true
    } else {
        false
    }
}

/// Decode SVG data into RGBA8. Returns (width, height, pixels).
pub fn decode_svg(bytes: &[u8]) -> Option<(u32, u32, Vec<u8>)> {
    let opt = usvg::Options::default();
    let tree = usvg::Tree::from_data(bytes, &opt).ok()?;
    let size = tree.size().to_int_size();
    let w = size.width().max(1);
    let h = size.height().max(1);
    let mut pixmap = tiny_skia::Pixmap::new(w, h)?;
    resvg::render(&tree, tiny_skia::Transform::default(), &mut pixmap.as_mut());
    Some((w, h, pixmap.data().to_vec()))
}
