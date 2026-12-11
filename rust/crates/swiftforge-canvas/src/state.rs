//! The 2D context's drawing state: the style, the transform, the current path,
//! the clip, and the raster calls that apply them.
//!
//! Kept apart from `canvas.rs` (the context object and its registry) so each
//! file holds one responsibility. `save`/`restore` copy a whole `Draw`, which
//! is why every field here is `Clone` and none of it is shared.

use std::rc::Rc;

use tiny_skia::{
    BlendMode, FillRule, FilterQuality, Mask, Paint, Path, PathBuilder, Pattern, Pixmap,
    Rect as SkRect, Shader, SpreadMode, Stroke, Transform,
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
                if pattern::is_pattern(v) {
                    self.style.fill_pattern = Some(v.clone());
                } else if gradient::is_gradient(v) {
                    self.style.fill_gradient = Some(v.clone());
                    self.style.fill_pattern = None;
                } else if let Some(c) = parse_colour(v) {
                    self.style.fill = c;
                    self.style.fill_gradient = None;
                    self.style.fill_pattern = None;
                }
            }
            "strokeStyle" => {
                if pattern::is_pattern(v) {
                    self.style.stroke_pattern = Some(v.clone());
                } else if gradient::is_gradient(v) {
                    self.style.stroke_gradient = Some(v.clone());
                    self.style.stroke_pattern = None;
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

    /// Paint `path` with the current style: a pattern first, else a gradient,
    /// else the solid colour. `stroke` selects the stroke fields and, when it
    /// is `Some`, strokes the path with that width. `false` means nothing was
    /// painted, which is what a gradient with no stop and a pattern with no
    /// pixels do.
    fn paint_path(
        &self,
        pixmap: &mut Pixmap,
        path: &Path,
        stroke: Option<Stroke>,
        clear: bool,
    ) -> bool {
        let (pattern, gradient, colour) = match stroke {
            Some(_) => (
                self.style.stroke_pattern.as_ref(),
                self.style.stroke_gradient.as_ref(),
                self.style.stroke,
            ),
            None => (
                self.style.fill_pattern.as_ref(),
                self.style.fill_gradient.as_ref(),
                self.style.fill,
            ),
        };
        let alpha = (colour[3] * self.style.alpha).clamp(0.0, 1.0);
        let a = if clear { 1.0 } else { alpha };
        let Some(c) = tiny_skia::Color::from_rgba(
            (colour[0] / 255.0).clamp(0.0, 1.0),
            (colour[1] / 255.0).clamp(0.0, 1.0),
            (colour[2] / 255.0).clamp(0.0, 1.0),
            a,
        ) else {
            return false;
        };
        let mut paint = Paint::default();
        paint.blend_mode = if clear {
            BlendMode::Clear
        } else {
            BlendMode::SourceOver
        };
        paint.anti_alias = true;
        // A pattern's shader borrows its tile, so the tile lives until the
        // paint call ends. It comes first: a pattern replaces the colour and
        // the gradient a page set before it.
        let tile = if clear {
            None
        } else {
            pattern.and_then(|p| pattern::tile(p, &self.canvases))
        };
        if let Some((tile, spread)) = &tile {
            paint.shader = Pattern::new(
                (&**tile).as_ref(),
                *spread,
                FilterQuality::Nearest,
                self.style.alpha,
                Transform::identity(),
            );
        } else if !clear {
            match gradient {
                // A gradient with no usable stop paints nothing, which is the
                // specification's rule: falling back to the last solid colour
                // would hide the page's mistake.
                Some(g) => match gradient::shader(g, self.style.alpha) {
                    Some(shader) => paint.shader = shader,
                    None => return false,
                },
                None => paint.shader = Shader::SolidColor(c),
            }
        } else {
            paint.shader = Shader::SolidColor(c);
        }
        // `no-repeat` must leave the area past the first tile untouched; a
        // padded shader would smear the edge texel there. The mask keeps the
        // paint inside one tile, and inside any clip already in force.
        if let Some((tile, SpreadMode::Pad)) = &tile {
            if let Some(mask) = self.no_repeat_mask(pixmap, &**tile) {
                match stroke {
                    Some(stroke) => {
                        pixmap.stroke_path(path, &paint, &stroke, Transform::identity(), Some(&mask))
                    }
                    None => pixmap.fill_path(
                        path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        Some(&mask),
                    ),
                }
                return true;
            }
        }
        match stroke {
            Some(stroke) => pixmap.stroke_path(path, &paint, &stroke, self.matrix(), self.mask()),
            None => pixmap.fill_path(path, &paint, FillRule::Winding, self.matrix(), self.mask()),
        }
        true
    }

    /// The mask one `no-repeat` tile paints through: the tile's rect in device
    /// space, intersected with the clip.
    fn no_repeat_mask(&self, pixmap: &Pixmap, tile: &Pixmap) -> Option<Mask> {
        let rect = SkRect::from_xywh(
            0.0,
            0.0,
            tile.width() as f32,
            tile.height() as f32,
        )?;
        let mut pb = PathBuilder::new();
        pb.push_rect(rect);
        let path = pb.finish()?;
        let mut mask = Mask::new(pixmap.width(), pixmap.height())?;
        mask.fill_path(&path, FillRule::Winding, true, self.matrix());
        if let Some(clip) = &self.clip {
            for (a, b) in mask.data_mut().iter_mut().zip(clip.data()) {
                *a = ((u16::from(*a) * u16::from(*b)) / 255) as u8;
            }
        }
        Some(mask)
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

    pub(crate) fn fill_rect(&self, pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32, clear: bool) -> bool {
        let Some(path) = self.rect_path(x, y, w, h) else { return false };
        self.paint_path(pixmap, &path, None, clear)
    }

    pub(crate) fn stroke_rect(&self, pixmap: &mut Pixmap, x: f32, y: f32, w: f32, h: f32) -> bool {
        let Some(path) = self.rect_path(x, y, w, h) else { return false };
        let stroke = Stroke {
            width: self.style.line_width,
            ..Stroke::default()
        };
        self.paint_path(pixmap, &path, Some(stroke), false)
    }

    pub(crate) fn fill(&self, pixmap: &mut Pixmap) -> bool {
        let Some(path) = self.path() else { return false };
        self.paint_path(pixmap, &path, None, false)
    }

    pub(crate) fn stroke(&self, pixmap: &mut Pixmap) -> bool {
        let Some(path) = self.path() else { return false };
        let stroke = Stroke {
            width: self.style.line_width,
            ..Stroke::default()
        };
        self.paint_path(pixmap, &path, Some(stroke), false)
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
