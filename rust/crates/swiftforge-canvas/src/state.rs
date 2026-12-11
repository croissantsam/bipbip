//! The 2D context's drawing state: the style, the transform, the current path,
//! the clip, and the raster calls that apply them.
//!
//! Kept apart from `canvas.rs` (the context object and its registry) so each
//! file holds one responsibility. `save`/`restore` copy a whole `Draw`, which
//! is why every field here is `Clone` and none of it is shared.

use std::rc::Rc;

use tiny_skia::{
    BlendMode, FillRule, FilterQuality, Mask, Paint, Path, PathBuilder, Pixmap, Point, Rect as SkRect,
    Shader, SpreadMode, Stroke, Transform,
};

use crate::gradient;
use crate::pattern;
use crate::text::TextPaint;
use crate::*;

fn parse_colour(v: &Value) -> Option<[f32; 4]> {
    match v {
        Value::String(s) => swiftforge_css::gradient::color_rgba(s),
        _ => None,
    }
}

/// The style. Not `Copy`: a gradient style holds the page's own object, so the
/// stops added after the assignment are seen at the next paint.
#[derive(Clone)]
pub(crate) struct Style {
    fill: [f32; 4],
    stroke: [f32; 4],
    /// The gradient a page assigned to `fillStyle`/`strokeStyle`, kept as the
    /// page's object; `None` means the solid colour applies.
    fill_gradient: Option<Value>,
    stroke_gradient: Option<Value>,
    /// The pattern a page assigned, which takes precedence over a gradient and
    /// a colour. Kept as the page's object, like a gradient.
    fill_pattern: Option<Value>,
    stroke_pattern: Option<Value>,
    line_width: f32,
    pub(crate) alpha: f32,
}

/// Which of the two styles a call paints with.
#[derive(Clone, Copy, PartialEq, Eq)]
enum PaintKind {
    Fill,
    Stroke,
}

// `Draw` is read by `canvas.rs` for the pieces a drawing call needs (the
// transform, the current path, the alpha), so those `pub(crate)` items exist
// for that file and not for the rest of the crate.

/// One path command. Kept as commands so `save`/`restore` can copy the state
/// without building tiny-skia's path until a `fill`/`stroke` asks for it.
#[derive(Clone)]
pub(crate) enum PathOp {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// The drawing state: the transform, the current path, the clip and the style.
#[derive(Clone)]
pub(crate) struct Draw {
    /// Where a pattern's pixels live. Kept here so a fill can read the tile its
    /// style names; it is shared with the surfaces, not copied on `save`.
    pub(crate) canvases: SharedCanvases,
    pub(crate) style: Style,
    pub(crate) transform: [f32; 6],
    pub(crate) ops: Vec<PathOp>,
    pub(crate) current: Option<(f32, f32)>,
    pub(crate) start: Option<(f32, f32)>,
    clip: Option<Rc<Mask>>,
    /// The `font` property as the page wrote it; `text::parse_font`
    /// reads it at each text call, because a write can happen between calls.
    font: String,
    text_align: String,
    text_baseline: String,
}

/// Properties `save`/`restore` put back, in the order the object holds them.
pub(crate) const SAVED_PROPS: &[&str] = &[
    "fillStyle",
    "strokeStyle",
    "lineWidth",
    "globalAlpha",
    "lineCap",
    "lineJoin",
    "miterLimit",
    "font",
    "textAlign",
    "textBaseline",
    "imageSmoothingEnabled",
];

impl Draw {
    pub(crate) fn new(canvases: SharedCanvases) -> Draw {
        Draw {
            canvases,
            style: Style {
                fill: [0.0, 0.0, 0.0, 1.0],
                stroke: [0.0, 0.0, 0.0, 1.0],
                fill_gradient: None,
                stroke_gradient: None,
                fill_pattern: None,
                stroke_pattern: None,
                line_width: 1.0,
                alpha: 1.0,
            },
            transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
            ops: Vec::new(),
            current: None,
            start: None,
            clip: None,
            font: "10px sans-serif".to_string(),
            text_align: "start".to_string(),
            text_baseline: "alphabetic".to_string(),
        }
    }

    /// Mirror one property write into the drawing state. An unusable value is
    /// ignored, exactly as a browser ignores an invalid `fillStyle`.
    pub(crate) fn set_prop(&mut self, key: &str, v: &Value) {
        match key {
            "fillStyle" => {
                if gradient::is_gradient(v) {
                    self.style.fill_gradient = Some(v.clone());
                    self.style.fill_pattern = None;
                } else if pattern::is_pattern(v) {
                    self.style.fill_pattern = Some(v.clone());
                    self.style.fill_gradient = None;
                } else if let Some(c) = parse_colour(v) {
                    self.style.fill = c;
                    self.style.fill_gradient = None;
                    self.style.fill_pattern = None;
                }
            }
            "strokeStyle" => {
                if gradient::is_gradient(v) {
                    self.style.stroke_gradient = Some(v.clone());
                    self.style.stroke_pattern = None;
                } else if pattern::is_pattern(v) {
                    self.style.stroke_pattern = Some(v.clone());
                    self.style.stroke_gradient = None;
                } else if let Some(c) = parse_colour(v) {
                    self.style.stroke = c;
                    self.style.stroke_gradient = None;
                    self.style.stroke_pattern = None;
                }
            }
            "lineWidth" => {
                let n = v.to_number();
                if n.is_finite() && n > 0.0 {
                    self.style.line_width = n as f32;
                }
            }
            "globalAlpha" => {
                let n = v.to_number();
                if n.is_finite() {
                    self.style.alpha = (n as f32).clamp(0.0, 1.0);
                }
            }
            "font" => {
                if let Value::String(s) = v {
                    self.font = s.to_string();
                }
            }
            "textAlign" => {
                if let Value::String(s) = v {
                    self.text_align = s.to_ascii_lowercase();
                }
            }
            "textBaseline" => {
                if let Value::String(s) = v {
                    self.text_baseline = s.to_ascii_lowercase();
                }
            }
            _ => {}
        }
    }

    /// The colour, alpha, transform and clip one text call paints with.
    pub(crate) fn text_paint(&self, stroke: bool) -> TextPaint {
        TextPaint {
            colour: if stroke { self.style.stroke } else { self.style.fill },
            gradient: if stroke {
                self.style.stroke_gradient.clone()
            } else {
                self.style.fill_gradient.clone()
            },
            alpha: self.style.alpha,
            line_width: self.style.line_width,
            transform: self.transform,
            clip: self.clip.clone(),
        }
    }

    /// `(font, textAlign, textBaseline)` as the page last wrote them.
    pub(crate) fn text_state(&self) -> (&str, &str, &str) {
        (&self.font, &self.text_align, &self.text_baseline)
    }

    pub(crate) fn matrix(&self) -> Transform {
        let m = self.transform;
        Transform::from_row(m[0], m[1], m[2], m[3], m[4], m[5])
    }

    /// `self ∘ other`: `other` applies first, then the canvas transform.
    pub(crate) fn concat(&mut self, other: [f32; 6]) {
        let m = self.transform;
        let n = other;
        self.transform = [
            m[0] * n[0] + m[2] * n[1],
            m[1] * n[0] + m[3] * n[1],
            m[0] * n[2] + m[2] * n[3],
            m[1] * n[2] + m[3] * n[3],
            m[0] * n[4] + m[2] * n[5] + m[4],
            m[1] * n[4] + m[3] * n[5] + m[5],
        ];
    }

    fn paint(&self, gradient: Option<&Value>, colour: [f32; 4], clear: bool) -> Option<Paint<'static>> {
        let alpha = (colour[3] * self.style.alpha).clamp(0.0, 1.0);
        let a = if clear { 1.0 } else { alpha };
        let c = tiny_skia::Color::from_rgba(
            (colour[0] / 255.0).clamp(0.0, 1.0),
            (colour[1] / 255.0).clamp(0.0, 1.0),
            (colour[2] / 255.0).clamp(0.0, 1.0),
            a,
        )?;
        // A gradient replaces the colour. One with no usable stop paints
        // nothing, which is the specification's rule: falling back to the last
        // solid colour would hide the page's mistake.
        let shader = if clear {
            Shader::SolidColor(c)
        } else {
            match gradient {
                Some(g) => gradient::shader(g, self.style.alpha)?,
                None => Shader::SolidColor(c),
            }
        };
        Some(Paint {
            shader,
            blend_mode: if clear {
                BlendMode::Clear
            } else {
                BlendMode::SourceOver
            },
            anti_alias: true,
            force_hq_pipeline: false,
        })
    }

    pub(crate) fn mask(&self) -> Option<&Mask> {
        self.clip.as_ref().map(|m| m.as_ref())
    }

    fn path(&self) -> Option<Path> {
        let mut pb = PathBuilder::new();
        for op in &self.ops {
            match *op {
                PathOp::Move(x, y) => pb.move_to(x, y),
                PathOp::Line(x, y) => pb.line_to(x, y),
                PathOp::Quad(x1, y1, x2, y2) => pb.quad_to(x1, y1, x2, y2),
                PathOp::Cubic(x1, y1, x2, y2, x3, y3) => pb.cubic_to(x1, y1, x2, y2, x3, y3),
                PathOp::Close => pb.close(),
            }
        }
        pb.finish()
    }

    fn rect_path(&self, x: f32, y: f32, w: f32, h: f32) -> Option<Path> {
        let (x0, x1) = if w < 0.0 { (x + w, x) } else { (x, x + w) };
        let (y0, y1) = if h < 0.0 { (y + h, y) } else { (y, y + h) };
        let rect = SkRect::from_ltrb(x0, y0, x1, y1)?;
        let mut pb = PathBuilder::new();
        pb.push_rect(rect);
        pb.finish()
    }

    pub(crate) fn fill_rect(
        &self,
        pixmap: &mut Pixmap,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        clear: bool,
    ) -> bool {
        let Some(path) = self.rect_path(x, y, w, h) else { return false };
        self.paint_path(pixmap, &path, PaintKind::Fill, clear)
    }

    pub(crate) fn stroke_rect(&self, pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32) -> bool {
        let Some(path) = self.rect_path(x, y, w, h) else { return false };
        self.paint_path(pixmap, &path, PaintKind::Stroke, false)
    }

    pub(crate) fn fill(&self, pixmap: &mut Pixmap) -> bool {
        let Some(path) = self.path() else { return false };
        self.paint_path(pixmap, &path, PaintKind::Fill, false)
    }

    pub(crate) fn stroke(&self, pixmap: &mut Pixmap) -> bool {
        let Some(path) = self.path() else { return false };
        self.paint_path(pixmap, &path, PaintKind::Stroke, false)
    }

    /// Paint one path with the style the page set: a pattern, a gradient (with
    /// a real inner radius for a concentric radial), or the solid colour.
    /// `clear` is `clearRect`, which erases instead of painting.
    fn paint_path(&self, pixmap: &mut Pixmap, path: &Path, kind: PaintKind, clear: bool) -> bool {
        if clear {
            let Some(paint) = self.paint(None, self.style.fill, true) else {
                return false;
            };
            pixmap.fill_path(path, &paint, FillRule::Winding, self.matrix(), self.mask());
            return true;
        }
        let (pattern, gradient, colour) = match kind {
            PaintKind::Fill => (
                self.style.fill_pattern.as_ref(),
                self.style.fill_gradient.as_ref(),
                self.style.fill,
            ),
            PaintKind::Stroke => (
                self.style.stroke_pattern.as_ref(),
                self.style.stroke_gradient.as_ref(),
                self.style.stroke,
            ),
        };
        if let Some(pattern) = pattern {
            return self.paint_pattern(pixmap, path, kind, pattern);
        }
        if kind == PaintKind::Fill {
            if let Some(radial) = gradient.and_then(|g| gradient::inner_radial(g, self.style.alpha))
            {
                return self.paint_inner_radial(pixmap, path, &radial);
            }
        }
        let Some(paint) = self.paint(gradient, colour, false) else {
            return false;
        };
        match kind {
            PaintKind::Fill => {
                pixmap.fill_path(path, &paint, FillRule::Winding, self.matrix(), self.mask())
            }
            PaintKind::Stroke => {
                let stroke = Stroke {
                    width: self.style.line_width,
                    ..Stroke::default()
                };
                pixmap.stroke_path(path, &paint, &stroke, self.matrix(), self.mask());
            }
        }
        true
    }

    /// The coverage the path covers, intersected with the clip already in force.
    /// A pattern fill uses it as the mask every tile is drawn through.
    fn coverage(&self, pixmap: &Pixmap, path: &Path) -> Option<Mask> {
        let mut mask = Mask::new(pixmap.width(), pixmap.height())?;
        mask.fill_path(path, FillRule::Winding, true, self.matrix());
        if let Some(old) = &self.clip {
            for (a, b) in mask.data_mut().iter_mut().zip(old.data()) {
                *a = ((u16::from(*a) * u16::from(*b)) / 255) as u8;
            }
        }
        Some(mask)
    }

    /// Fill or stroke a path with a canvas pattern. `repeat` goes through the
    /// rasterizer's own shader; the axis-limited modes tile explicitly.
    fn paint_pattern(
        &self,
        pixmap: &mut Pixmap,
        path: &Path,
        kind: PaintKind,
        value: &Value,
    ) -> bool {
        let Some((pat, repetition)) = pattern::build(value, &self.canvases) else {
            return false;
        };
        if kind == PaintKind::Stroke {
            // A stroke's coverage is not a fill mask: lay the stroke down in an
            // offscreen surface, then read its alpha as the mask for the tiles.
            let Some(mut layer) = Pixmap::new(pixmap.width(), pixmap.height()) else {
                return false;
            };
            let mut paint = Paint::default();
            paint.set_color(tiny_skia::Color::WHITE);
            paint.anti_alias = true;
            let stroke = Stroke {
                width: self.style.line_width,
                ..Stroke::default()
            };
            layer.stroke_path(path, &paint, &stroke, self.matrix(), self.mask());
            let mask = Mask::from_pixmap(layer.as_ref(), tiny_skia::MaskType::Alpha);
            pattern::blit(
                pixmap,
                pat.as_ref(),
                repetition,
                self.matrix(),
                path.bounds(),
                self.style.alpha,
                &mask,
            );
            return true;
        }
        let Some(mask) = self.coverage(pixmap, path) else {
            return false;
        };
        if repetition == pattern::Repetition::Repeat {
            let shader = tiny_skia::Pattern::new(
                Pixmap::as_ref(&*pat),
                SpreadMode::Repeat,
                FilterQuality::Bilinear,
                self.style.alpha.clamp(0.0, 1.0),
                self.matrix(),
            );
            let paint = Paint {
                shader,
                blend_mode: BlendMode::SourceOver,
                anti_alias: true,
                force_hq_pipeline: false,
            };
            pixmap.fill_path(path, &paint, FillRule::Winding, self.matrix(), Some(&mask));
            return true;
        }
        pattern::blit(
            pixmap,
            pat.as_ref(),
            repetition,
            self.matrix(),
            path.bounds(),
            self.style.alpha,
            &mask,
        );
        true
    }

    /// A concentric radial gradient with an inner radius: the region inside `r0`
    /// stays unpainted and the first stop sits on `r0`. The rasterizer's radial
    /// shader takes one radius, so the colour is sampled per covered pixel.
    fn paint_inner_radial(
        &self,
        pixmap: &mut Pixmap,
        path: &Path,
        radial: &gradient::InnerRadial,
    ) -> bool {
        let Some(mask) = self.coverage(pixmap, path) else {
            return false;
        };
        let Some(inverse) = self.matrix().invert() else {
            return false;
        };
        let (w, h) = (pixmap.width(), pixmap.height());
        let data = pixmap.data_mut();
        for y in 0..h {
            for x in 0..w {
                let coverage = mask.data()[(y * w + x) as usize];
                if coverage == 0 {
                    continue;
                }
                let mut point = Point::from_xy(x as f32 + 0.5, y as f32 + 0.5);
                inverse.map_point(&mut point);
                let distance = ((point.x - radial.cx).powi(2)
                    + (point.y - radial.cy).powi(2))
                    .sqrt();
                // Inside the inner circle the gradient paints nothing: the first
                // stop sits on `r0`, it does not fill the disc.
                if distance < radial.r0 {
                    continue;
                }
                let t = ((distance - radial.r0) / (radial.r1 - radial.r0)).clamp(0.0, 1.0);
                // `tiny-skia`'s colour accessors answer 0..1, premultiplied for
                // this type. The stops already carry `globalAlpha`; the mask
                // adds the path's anti-aliased coverage.
                let colour = gradient::sample(&radial.stops, t).premultiply();
                let scale = f32::from(coverage) / 255.0;
                let src_a = colour.alpha() * scale;
                let i = ((y * w + x) * 4) as usize;
                for (channel, src) in [colour.red(), colour.green(), colour.blue()]
                    .into_iter()
                    .enumerate()
                {
                    let src = src * 255.0 * scale;
                    let dst = f32::from(data[i + channel]);
                    data[i + channel] = (src + dst * (1.0 - src_a)).round().clamp(0.0, 255.0) as u8;
                }
                let dst_a = f32::from(data[i + 3]);
                data[i + 3] = (colour.alpha() * 255.0 * scale + dst_a * (1.0 - src_a))
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
        true
    }

    /// `clip()`: the current path becomes the clip, intersected with any clip
    /// already in force (a mask is coverage, so intersecting multiplies).
    pub(crate) fn clip(&mut self, pixmap: &Pixmap) -> bool {
        let Some(path) = self.path() else { return false };
        let (w, h) = (pixmap.width(), pixmap.height());
        let Some(mut mask) = Mask::new(w, h) else { return false };
        mask.fill_path(&path, FillRule::Winding, true, self.matrix());
        if let Some(old) = &self.clip {
            for (a, b) in mask.data_mut().iter_mut().zip(old.data()) {
                *a = ((u16::from(*a) * u16::from(*b)) / 255) as u8;
            }
        }
        self.clip = Some(Rc::new(mask));
        true
    }

    pub(crate) fn line_to(&mut self, x: f32, y: f32) {
        if self.current.is_none() {
            self.ops.push(PathOp::Move(x, y));
        } else {
            self.ops.push(PathOp::Line(x, y));
        }
        self.current = Some((x, y));
        if self.start.is_none() {
            self.start = Some((x, y));
        }
    }

    /// An elliptical arc, sampled into line segments: the context keeps no
    /// analytic arc, and 32 segments per turn is below one pixel of error for
    /// the radii a canvas uses.
    pub(crate) fn arc(
        &mut self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        start: f32,
        end: f32,
        counter_clockwise: bool,
    ) {
        let rx = rx.abs();
        let ry = ry.abs();
        if rx == 0.0 || ry == 0.0 {
            self.line_to(cx, cy);
            return;
        }
        let mut sweep = end - start;
        if counter_clockwise {
            while sweep > 0.0 {
                sweep -= std::f32::consts::TAU;
            }
        } else {
            while sweep < 0.0 {
                sweep += std::f32::consts::TAU;
            }
        }
        if sweep.abs() >= std::f32::consts::TAU - f32::EPSILON {
            sweep = if counter_clockwise {
                -std::f32::consts::TAU
            } else {
                std::f32::consts::TAU
            };
        }
        let steps = ((sweep.abs() / (std::f32::consts::TAU / 32.0)).ceil() as usize).max(1);
        let first = (cx + rx * start.cos(), cy + ry * start.sin());
        if self.current.is_none() {
            self.ops.push(PathOp::Move(first.0, first.1));
        } else {
            self.ops.push(PathOp::Line(first.0, first.1));
        }
        for i in 1..=steps {
            let a = start + sweep * (i as f32 / steps as f32);
            let p = (cx + rx * a.cos(), cy + ry * a.sin());
            self.ops.push(PathOp::Line(p.0, p.1));
            self.current = Some(p);
        }
        self.start = Some(first);
    }
}
