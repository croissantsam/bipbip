//! `<canvas>`: the 2D context a page asks for with `getContext("2d")`.
//!
//! The engine has no rasteriser, so the context records nothing and draws
//! nothing. It still has to exist: a page reads the backing-store pixel ratio
//! from it (`ctx.backingStorePixelRatio`) before it renders, and a chart
//! library that gets `undefined` from `getContext` stops at that call.

use super::*;

/// A no-op method on the 2D context.
fn noop() -> Value {
    Value::Function(Rc::new(Function::Native(Box::new(|_i, _t, _a| {
        Ok(Value::Undefined)
    }))))
}

/// A 2D context whose drawing calls do nothing. `canvas` is the element it
/// belongs to, as `CanvasRenderingContext2D.canvas` reports.
pub(crate) fn context_2d(canvas: Value) -> Value {
    let ctx = Value::object();
    {
        let mut o = ctx.as_object().borrow_mut();
        o.set("canvas", canvas);
        // State a page reads before it draws. The backing-store ratio is
        // absent in modern browsers (the property was removed), so a page's
        // `|| 1` fallback is what it gets here too.
        o.set("fillStyle", Value::string("#000000"));
        o.set("strokeStyle", Value::string("#000000"));
        o.set("lineWidth", Value::Number(1.0));
        o.set("lineCap", Value::string("butt"));
        o.set("lineJoin", Value::string("miter"));
        o.set("miterLimit", Value::Number(10.0));
        o.set("font", Value::string("10px sans-serif"));
        o.set("textAlign", Value::string("start"));
        o.set("textBaseline", Value::string("alphabetic"));
        o.set("globalAlpha", Value::Number(1.0));
        o.set("globalCompositeOperation", Value::string("source-over"));
        o.set("shadowBlur", Value::Number(0.0));
        o.set("shadowColor", Value::string("rgba(0, 0, 0, 0)"));
        o.set("shadowOffsetX", Value::Number(0.0));
        o.set("shadowOffsetY", Value::Number(0.0));
        o.set("imageSmoothingEnabled", Value::Bool(true));
        for name in [
            "save",
            "restore",
            "scale",
            "rotate",
            "translate",
            "transform",
            "setTransform",
            "resetTransform",
            "clearRect",
            "fillRect",
            "strokeRect",
            "beginPath",
            "closePath",
            "moveTo",
            "lineTo",
            "bezierCurveTo",
            "quadraticCurveTo",
            "arc",
            "arcTo",
            "ellipse",
            "rect",
            "fill",
            "stroke",
            "clip",
            "fillText",
            "strokeText",
            "drawImage",
            "putImageData",
            "setLineDash",
            "drawFocusIfNeeded",
        ] {
            o.set(name, noop());
        }
        o.set("getLineDash", Value::Function(Rc::new(Function::Native(Box::new(
            |_i, _t, _a| Ok(Value::array(Vec::new())),
        )))));
        // Text metrics: a page measures a label to size a box. Zero width is
        // the honest answer when nothing is laid out.
        o.set("measureText", Value::Function(Rc::new(Function::Native(Box::new(
            |_i, _t, _a| {
                let m = Value::object();
                m.as_object().borrow_mut().set("width", Value::Number(0.0));
                Ok(m)
            },
        )))));
        // Pixel buffers: an empty buffer of the requested size.
        let image_data = |args: &[Value]| {
            let w = args.first().map(|v| v.to_number()).unwrap_or(0.0);
            let h = args.get(1).map(|v| v.to_number()).unwrap_or(0.0);
            let d = Value::object();
            {
                let mut o = d.as_object().borrow_mut();
                o.set("width", Value::Number(w));
                o.set("height", Value::Number(h));
                o.set("data", Value::array(Vec::new()));
            }
            d
        };
        o.set("createImageData", Value::Function(Rc::new(Function::Native(Box::new(
            move |_i, _t, a| Ok(image_data(&a)),
        )))));
        o.set("getImageData", Value::Function(Rc::new(Function::Native(Box::new(
            move |_i, _t, a| Ok(image_data(&a)),
        )))));
        // Gradients and patterns: an object a page can add stops to.
        let gradient = || {
            let g = Value::object();
            g.as_object()
                .borrow_mut()
                .set("addColorStop", noop());
            g
        };
        o.set("createLinearGradient", Value::Function(Rc::new(Function::Native(Box::new(
            move |_i, _t, _a| Ok(gradient()),
        )))));
        o.set("createRadialGradient", Value::Function(Rc::new(Function::Native(Box::new(
            move |_i, _t, _a| Ok(gradient()),
        )))));
        o.set("createPattern", Value::Function(Rc::new(Function::Native(Box::new(
            move |_i, _t, _a| Ok(gradient()),
        )))));
    }
    ctx
}
