//! Canvas patterns: `createPattern(source, repetition)` and the tiling a
//! `fillStyle = pattern` paints with.
//!
//! The source pixels are resolved once, when the pattern is created, and kept on
//! the pattern object as straight RGBA. Tiling happens in the drawing state, so
//! the pattern follows the canvas transform exactly like a gradient does.
//!
//! `repeat` is drawn by the rasterizer's own pattern shader; `repeat-x`,
//! `repeat-y` and `no-repeat` tile explicitly, because the shader repeats on
//! both axes. A pattern that cannot read its source answers `null` from
//! `createPattern`, as a browser does.

use std::cell::RefCell;
use std::rc::Rc;

use tiny_skia::{FilterQuality, Mask, Pixmap, PixmapPaint, Rect, Transform};

use swiftforge_js::{Object, Value};

use crate::image::{premultiplied, source_pixels};
use crate::*;

/// The class tag a pattern object carries.
pub(crate) const CLASS: &str = "CanvasPattern";

/// How a pattern tile repeats, as the second `createPattern` argument names it.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Repetition {
    Repeat,
    RepeatX,
    RepeatY,
    NoRepeat,
}

impl Repetition {
    /// Read the keyword a page passed. An unknown keyword repeats in both
    /// directions, the default the specification gives the argument.
    fn parse(value: Option<&Value>) -> Repetition {
        match value {
            Some(Value::String(s)) if s.eq_ignore_ascii_case("repeat-x") => Repetition::RepeatX,
            Some(Value::String(s)) if s.eq_ignore_ascii_case("repeat-y") => Repetition::RepeatY,
            Some(Value::String(s)) if s.eq_ignore_ascii_case("no-repeat") => Repetition::NoRepeat,
            _ => Repetition::Repeat,
        }
    }
}

/// Whether `v` is a pattern, so a style write keeps it instead of reading it as
/// a colour.
pub(crate) fn is_pattern(v: &Value) -> bool {
    matches!(v, Value::Object(o) if o.borrow().class == CLASS)
}

/// A new `CanvasPattern`, or `None` when the source cannot give pixels (a
/// detached image, an empty canvas, a value that is not a source at all).
pub(crate) fn create(
    source: &Value,
    repetition: Option<&Value>,
    canvases: &SharedCanvases,
    nodes: &dyn NodeAccess,
) -> Option<Value> {
    let (w, h, pixels) = source_pixels(source, canvases, nodes)?;
    if w == 0 || h == 0 || pixels.len() < w as usize * h as usize * 4 {
        return None;
    }
    let obj = Rc::new(RefCell::new(Object::new(CLASS)));
    {
        let mut o = obj.borrow_mut();
        o.set("__w", Value::Number(f64::from(w)));
        o.set("__h", Value::Number(f64::from(h)));
        let data = Value::array(pixels.iter().map(|b| Value::Number(f64::from(*b))).collect());
        if let Value::Object(array) = &data {
            array.borrow_mut().class = "Uint8ClampedArray".to_string();
        }
        o.set("__pixels", data);
        o.set("__repetition", Value::string(match Repetition::parse(repetition) {
            Repetition::Repeat => "repeat",
            Repetition::RepeatX => "repeat-x",
            Repetition::RepeatY => "repeat-y",
            Repetition::NoRepeat => "no-repeat",
        }));
    }
    Some(Value::Object(obj))
}

/// The tile pixels and the repetition a pattern object names.
pub(crate) fn build(v: &Value) -> Option<(Pixmap, Repetition)> {
    let Value::Object(o) = v else { return None };
    let o = o.borrow();
    let w = o.get("__w")?.to_number() as u32;
    let h = o.get("__h")?.to_number() as u32;
    let Value::Object(data) = o.get("__pixels")? else {
        return None;
    };
    let bytes: Vec<u8> = data
        .borrow()
        .elements
        .iter()
        .map(|b| b.to_number().clamp(0.0, 255.0) as u8)
        .collect();
    let pixmap = premultiplied(w, h, &bytes)?;
    let repetition = Repetition::parse(o.get("__repetition"));
    Some((pixmap, repetition))
}

/// Tile `pat` over the pixels of `dest` that `mask` covers, starting at the
/// pattern's own origin in user space and stepping by the tile size.
pub(crate) fn tile(
    dest: &mut Pixmap,
    pat: &Pixmap,
    repetition: Repetition,
    canvas: Transform,
    bounds: Rect,
    alpha: f32,
    mask: &Mask,
) {
    let (tw, th) = (pat.width() as f32, pat.height() as f32);
    if tw <= 0.0 || th <= 0.0 {
        return;
    }
    let (x0, x1) = (bounds.left() / tw, bounds.right() / tw);
    let (y0, y1) = (bounds.top() / th, bounds.bottom() / th);
    let (tx0, tx1) = (x0.floor() as i64, x1.ceil() as i64);
    let (ty0, ty1) = (y0.floor() as i64, y1.ceil() as i64);
    let paint = PixmapPaint {
        opacity: alpha.clamp(0.0, 1.0),
        blend_mode: tiny_skia::BlendMode::SourceOver,
        quality: FilterQuality::Bilinear,
    };
    for ty in ty0..ty1 {
        if repetition == Repetition::RepeatX && ty != 0 {
            continue;
        }
        for tx in tx0..tx1 {
            if repetition == Repetition::RepeatY && tx != 0 {
                continue;
            }
            if repetition == Repetition::NoRepeat && (tx != 0 || ty != 0) {
                continue;
            }
            let transform = canvas.pre_translate(tx as f32 * tw, ty as f32 * th);
            dest.draw_pixmap(0, 0, pat.as_ref(), &paint, transform, Some(mask));
        }
    }
}
