//! A software rasterizer producing an RGBA8 buffer.

use swiftforge_display::{DisplayList, Paint, Rect};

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
}

impl Canvas {
    pub fn new(width: usize, height: usize) -> Self {
        Canvas {
            width,
            height,
            pixels: vec![255; width * height * 4],
        }
    }

    fn fill_rect(&mut self, rect: &Rect, color: Color) {
        let x0 = rect.x.max(0.0) as usize;
        let y0 = rect.y.max(0.0) as usize;
        let x1 = (rect.x + rect.width).max(0.0) as usize;
        let y1 = (rect.y + rect.height).max(0.0) as usize;
        let x1 = x1.min(self.width);
        let y1 = y1.min(self.height);
        for y in y0..y1 {
            for x in x0..x1 {
                let idx = (y * self.width + x) * 4;
                self.pixels[idx] = color.r;
                self.pixels[idx + 1] = color.g;
                self.pixels[idx + 2] = color.b;
                self.pixels[idx + 3] = 255;
            }
        }
    }

    fn fill_rect_rounded(&mut self, rect: &Rect, color: Color, radius: f32) {
        if radius <= 0.0 {
            self.fill_rect(rect, color);
            return;
        }
        let r = radius.max(0.0);
        let x0 = rect.x.max(0.0) as usize;
        let y0 = rect.y.max(0.0) as usize;
        let x1 = (rect.x + rect.width).max(0.0) as usize;
        let y1 = (rect.y + rect.height).max(0.0) as usize;
        let x1 = x1.min(self.width);
        let y1 = y1.min(self.height);
        let rx = rect.x;
        let ry = rect.y;
        let rw = rect.width;
        let rh = rect.height;
        let rad = r.min(rw / 2.0).min(rh / 2.0);
        for y in y0..y1 {
            for x in x0..x1 {
                let px = x as f32 + 0.5;
                let py = y as f32 + 0.5;
                let cx = if px < rx + rad { rx + rad } else if px > rx + rw - rad { rx + rw - rad } else { px };
                let cy = if py < ry + rad { ry + rad } else if py > ry + rh - rad { ry + rh - rad } else { py };
                let dx = px - cx;
                let dy = py - cy;
                if dx * dx + dy * dy <= rad * rad {
                    let idx = (y * self.width + x) * 4;
                    self.pixels[idx] = color.r;
                    self.pixels[idx + 1] = color.g;
                    self.pixels[idx + 2] = color.b;
                    self.pixels[idx + 3] = 255;
                }
            }
        }
    }
}

/// Render a display list onto a fresh canvas of the given size.
pub fn render(list: &DisplayList, width: usize, height: usize) -> Canvas {
    let mut canvas = Canvas::new(width, height);
    for item in &list.items {
        match &item.paint {
            Paint::FillRect { rect, color, border_radius } => {
                canvas.fill_rect_rounded(rect, Color { r: color.0, g: color.1, b: color.2 }, *border_radius);
            }
            Paint::TextRun {
                x,
                baseline_y,
                font_size,
                color,
                text,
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
        if let Paint::FillRect { rect, color, .. } = &item.paint {
            canvas.fill_rect(rect, Color { r: color.0, g: color.1, b: color.2 });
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
    pub color: (u8, u8, u8),
    pub text: String,
}

/// Collect text runs from a display list, in paint order.
pub fn collect_text_runs(list: &DisplayList) -> Vec<TextRun> {
    let mut out = Vec::new();
    for item in &list.items {
        if let Paint::TextRun { x, baseline_y, font_size, color, text } = &item.paint {
            out.push(TextRun {
                x: *x,
                baseline_y: *baseline_y,
                font_size: *font_size,
                color: *color,
                text: text.clone(),
            });
        }
    }
    out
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
        canvas.fill_rect(&rect, c);
        cx += advance;
    }
}