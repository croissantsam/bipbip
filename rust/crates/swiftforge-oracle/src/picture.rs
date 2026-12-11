//! Two painters over one display list: the engine's software rasterizer, and
//! `tiny-skia` as the independent reference.

use swiftforge_display::{DisplayList, Paint, Rect};
use tiny_skia::{
    FillRule, Mask, Paint as SkPaint, Pixmap, PixmapPaint, Transform,
};

use crate::path::{rounded_rect, rounded_ring};

/// The canvas both painters start from: opaque white paper.
const BACKGROUND: [u8; 3] = [255, 255, 255];

/// An opaque RGBA8 image, row-major.
#[derive(Debug, Clone)]
pub struct Picture {
    width: usize,
    height: usize,
    rgba: Vec<u8>,
}

impl Picture {
    pub fn width(&self) -> usize {
        self.width
    }

    pub fn height(&self) -> usize {
        self.height
    }

    /// The colour of one pixel, alpha dropped: both painters produce an opaque
    /// image, so an alpha channel would only ever say 255.
    pub fn rgb(&self, x: usize, y: usize) -> [u8; 3] {
        let idx = (y * self.width + x) * 4;
        [self.rgba[idx], self.rgba[idx + 1], self.rgba[idx + 2]]
    }

    /// Whether the pixel is still the untouched paper.
    pub fn is_background(&self, x: usize, y: usize) -> bool {
        self.rgb(x, y) == BACKGROUND
    }
}

/// The engine's own painter. Text is skipped (`render_without_text`): the
/// software backend draws block stand-ins, which no reference can match.
pub fn ours(list: &DisplayList, width: usize, height: usize) -> Picture {
    let canvas = swiftforge_render::render_without_text(list, width, height);
    assert_eq!(
        (canvas.width, canvas.height),
        (width, height),
        "the engine painted a different canvas than asked for"
    );
    Picture {
        width,
        height,
        rgba: canvas.pixels,
    }
}

/// The reference painter: the same display list, drawn by `tiny-skia` on the same
/// white paper.
///
/// Panics on a paint op it cannot express exactly as the engine draws it, rather
/// than drawing an approximation and letting the diff blame the engine for it.
pub fn reference(list: &DisplayList, width: usize, height: usize) -> Picture {
    let mut pixmap = Pixmap::new(width as u32, height as u32).expect("a non-empty canvas");
    pixmap.fill(tiny_skia::Color::WHITE);
    for item in &list.items {
        match item.clip {
            None => paint(&mut pixmap, &item.paint),
            Some(clip) => {
                // A clip is a mask over the op's own layer, which is how the
                // engine applies it: coverage of the shape times coverage of the
                // clip, once.
                let mut layer = Pixmap::new(width as u32, height as u32).expect("a non-empty layer");
                paint(&mut layer, &item.paint);
                let mut mask = Mask::new(width as u32, height as u32).expect("a non-empty mask");
                mask.fill_path(
                    &rounded_rect(&clip.rect, clip.radius()),
                    FillRule::Winding,
                    true,
                    Transform::identity(),
                );
                pixmap.draw_pixmap(
                    0,
                    0,
                    layer.as_ref(),
                    &PixmapPaint::default(),
                    Transform::identity(),
                    Some(&mask),
                );
            }
        }
    }
    // The canvas is opaque, so every pixel is opaque, so the premultiplied store
    // holds straight RGBA: nothing to undo.
    Picture {
        width,
        height,
        rgba: pixmap.data().to_vec(),
    }
}

/// Draw one paint op, refusing anything the reference cannot reproduce.
fn paint(pixmap: &mut Pixmap, op: &Paint) {
    match op {
        Paint::FillRect {
            rect,
            color,
            corners,
            blur,
            opacity,
        } => {
            assert!(
                *blur == 0.0,
                "the oracle cannot express a blur: the engine's edge is a linear \
                 stand-in for a gaussian"
            );
            fill(pixmap, &rounded_rect(rect, corners.max()), *color, *opacity)
        }
        Paint::BorderRect {
            rect,
            colors,
            corners,
            blur,
            top,
            right,
            bottom,
            left,
            opacity,
            styles,
        } => {
            assert!(
                *blur == 0.0,
                "the oracle cannot express a blurred ring: both of its edges fade"
            );
            assert!(
                *top == *right && *right == *bottom && *bottom == *left,
                "the oracle cannot express a ring whose sides differ in width: \
                 the engine joins its corners by nearest edge, which no path reproduces"
            );
            assert!(
                styles.iter().all(|style| *style == 0),
                "the oracle cannot express a dashed ring: tiny-skia dashes a stroke, \
                 the engine cuts a length along the ring's path"
            );
            assert!(
                colors.iter().all(|color| *color == colors[0]),
                "the oracle cannot express a ring whose sides differ in color: \
                 that is four clipped fills, not one ring"
            );
            let (r, g, b, color_alpha) = colors[0];
            let path = rounded_ring(rect, corners.max(), *top);
            let sk_paint = solid((r, g, b), color_alpha * opacity);
            pixmap.fill_path(
                &path,
                &sk_paint,
                FillRule::EvenOdd,
                Transform::identity(),
                None,
            );
        }
        Paint::BoxShadow {
            rect,
            corners,
            dx,
            dy,
            blur,
            spread,
            color,
            opacity,
            inset,
        } => {
            assert!(
                *blur == 0.0,
                "the oracle cannot express a blurred shadow: the engine's edge is a \
                 linear stand-in for a gaussian"
            );
            assert!(
                !*inset,
                "the oracle cannot express an inset shadow: it is the same silhouette \
                 read from the inside, cast from a shrunk box"
            );
            let silhouette = Rect {
                x: rect.x + dx - spread,
                y: rect.y + dy - spread,
                width: rect.width + spread * 2.0,
                height: rect.height + spread * 2.0,
            };
            // A square box's shadow stays square; a rounded one grows with the
            // spread, exactly as `fill_shadow` does.
            let radius = if corners.max() > 0.0 {
                (corners.max() + spread).max(0.0)
            } else {
                0.0
            };
            fill(pixmap, &rounded_rect(&silhouette, radius), *color, *opacity);
        }
        other => panic!("the oracle cannot express this paint op: {other:?}"),
    }
}

fn fill(pixmap: &mut Pixmap, path: &tiny_skia::Path, color: (u8, u8, u8), alpha: f32) {
    let sk_paint = solid(color, alpha);
    pixmap.fill_path(
        path,
        &sk_paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
}

fn solid(color: (u8, u8, u8), alpha: f32) -> SkPaint<'static> {
    let mut paint = SkPaint::default();
    let a = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
    paint.set_color_rgba8(color.0, color.1, color.2, a);
    paint.anti_alias = true;
    paint
}

/// How many pixels' worth of `color` a picture holds, read from the one channel
/// the ink moves furthest from white.
///
/// A coverage of `c` blends `color` over paper as `color·c + 255·(1 − c)`, so
/// `(255 − pixel) / (255 − color)` reads `c` back. Read on the widest channel, an
/// 8-bit step costs at most 1/223 of a pixel: an area measured over thousands of
/// pixels is exact to a fraction.
pub fn coverage_sum(picture: &Picture, color: (u8, u8, u8)) -> f32 {
    let channels = [color.0, color.1, color.2];
    let (index, span) = channels
        .iter()
        .enumerate()
        .map(|(index, channel)| (index, 255u8.saturating_sub(*channel)))
        .max_by_key(|(_, span)| *span)
        .expect("three channels");
    assert!(span > 0, "the ink must differ from the white canvas");
    let mut sum = 0.0;
    for y in 0..picture.height {
        for x in 0..picture.width {
            let pixel = picture.rgb(x, y)[index] as f32;
            sum += ((255.0 - pixel) / span as f32).clamp(0.0, 1.0);
        }
    }
    sum
}
