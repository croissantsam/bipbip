//! Canvas gradients: `createLinearGradient`, `createRadialGradient` and the
//! colour stops `addColorStop` records.
//!
//! A gradient is a plain object of class `CanvasGradient` whose geometry and
//! stops live as properties. `fillStyle = g` therefore keeps a reference, not a
//! copy: a stop added after the assignment is part of the next fill, which is
//! the order most pages write (create the gradient, assign it, then add stops).
//!
//! Limits, stated rather than hidden: a gradient with no usable stop paints
//! nothing rather than falling back to black, which is the specification's rule;
//! a radial gradient's inner radius is ignored, because the rasterizer builds a
//! two-point conical shape with one radius; and `createPattern` does not exist
//! yet.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_js::{Error, Object, Value};
use tiny_skia::{
    Color, GradientStop, LinearGradient, Point, RadialGradient, Shader, SpreadMode, Transform,
};

use super::canvas::native;

/// The class tag a gradient object carries.
pub(crate) const CLASS: &str = "CanvasGradient";

/// Whether `v` is a gradient, so a style write keeps it instead of reading it
/// as a colour.
pub(crate) fn is_gradient(v: &Value) -> bool {
    matches!(v, Value::Object(o) if o.borrow().class == CLASS)
}

/// A new gradient object of `kind` (`linear` or `radial`) with the coordinates
/// `x0, y0, x1, y1, r0, r1`.
pub(crate) fn create(kind: &'static str, coords: [f32; 6]) -> Value {
    let obj = Rc::new(RefCell::new(Object::new(CLASS)));
    let value = Value::Object(obj.clone());
    let weak = Rc::downgrade(&obj);
    {
        let mut o = obj.borrow_mut();
        o.set("__kind", Value::string(kind));
        for (index, name) in ["__x0", "__y0", "__x1", "__y1", "__r0", "__r1"]
            .iter()
            .enumerate()
        {
            o.set(name, Value::Number(f64::from(coords[index])));
        }
        o.set("__stops", Value::array(Vec::new()));
        o.set(
            "addColorStop",
            native(move |_i, _t, a| {
                let offset = a.first().map(|v| v.to_number() as f32).unwrap_or(f32::NAN);
                let css = a.get(1).map(|v| v.to_string()).unwrap_or_default();
                let Some(rgba) = swiftforge_css::gradient::color_rgba(&css) else {
                    return Err(Error::new(format!(
                        "SyntaxError: addColorStop needs a colour, got {css:?}"
                    )));
                };
                if !offset.is_finite() || !(0.0..=1.0).contains(&offset) {
                    return Err(Error::new(format!(
                        "IndexSizeError: addColorStop offset {offset} is outside 0..1"
                    )));
                }
                let Some(obj) = weak.upgrade() else {
                    return Ok(Value::Undefined);
                };
                // Read the list out first: the object's borrow must end before
                // the list is written.
                let list = {
                    let object = obj.borrow();
                    object.get("__stops").cloned()
                };
                if let Some(Value::Object(list)) = list {
                    let stop = Value::object();
                    {
                        let mut s = stop.as_object().borrow_mut();
                        s.set("offset", Value::Number(f64::from(offset)));
                        s.set("r", Value::Number(f64::from(rgba[0])));
                        s.set("g", Value::Number(f64::from(rgba[1])));
                        s.set("b", Value::Number(f64::from(rgba[2])));
                        s.set("a", Value::Number(f64::from(rgba[3])));
                    }
                    list.borrow_mut().elements.push(stop);
                }
                Ok(Value::Undefined)
            }),
        );
    }
    value
}

/// The shader a style write left behind, with `alpha` (the context's
/// `globalAlpha`) folded into every stop.
///
/// `None` when the gradient has no stop the rasterizer can use: a fill with it
/// then paints nothing, as a browser's does.
pub(crate) fn shader(v: &Value, alpha: f32) -> Option<Shader<'static>> {
    let Value::Object(o) = v else { return None };
    let (kind, coords, mut stops) = {
        let o = o.borrow();
        let kind = match o.get("__kind") {
            Some(Value::String(s)) => s.to_string(),
            _ => return None,
        };
        let n = |key: &str| o.get(key).map(|v| v.to_number() as f32).unwrap_or(0.0);
        let coords = [
            n("__x0"),
            n("__y0"),
            n("__x1"),
            n("__y1"),
            n("__r0"),
            n("__r1"),
        ];
        let mut stops: Vec<(f32, Color)> = Vec::new();
        if let Some(Value::Object(list)) = o.get("__stops") {
            for stop in list.borrow().elements.iter() {
                let Value::Object(s) = stop else { continue };
                let s = s.borrow();
                let at = s.get("offset").map(|v| v.to_number() as f32).unwrap_or(0.0);
                let c = |key: &str| s.get(key).map(|v| v.to_number() as f32).unwrap_or(0.0);
                let Some(colour) = Color::from_rgba(
                    (c("r") / 255.0).clamp(0.0, 1.0),
                    (c("g") / 255.0).clamp(0.0, 1.0),
                    (c("b") / 255.0).clamp(0.0, 1.0),
                    (c("a") * alpha).clamp(0.0, 1.0),
                ) else {
                    continue;
                };
                stops.push((at, colour));
            }
        }
        (kind, coords, stops)
    };
    if stops.is_empty() {
        return None;
    }
    stops.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let stops: Vec<GradientStop> = stops
        .into_iter()
        .map(|(at, colour)| GradientStop::new(at, colour))
        .collect();
    match kind.as_str() {
        "linear" => LinearGradient::new(
            Point::from_xy(coords[0], coords[1]),
            Point::from_xy(coords[2], coords[3]),
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ),
        // The start point and the end point with one radius: the inner radius
        // a page passed is not part of the shape this rasterizer builds.
        "radial" => RadialGradient::new(
            Point::from_xy(coords[0], coords[1]),
            Point::from_xy(coords[2], coords[3]),
            coords[5],
            stops,
            SpreadMode::Pad,
            Transform::identity(),
        ),
        _ => None,
    }
}
