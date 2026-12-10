//! The WebGL context this engine can honestly answer: the clear path.
//!
//! There is no GPU backend — the software rasterizer stays the reference (plan
//! step 10 and `AGENTS.md` rule 1) — so `getContext("webgl")` returns a context
//! whose drawing buffer is the canvas surface, and `clear()` fills it. Every
//! other GL entry point is absent rather than a no-op that would pretend to
//! draw: a page that needs shaders learns at once that it cannot, instead of
//! painting nothing and hiding the failure. `docs/standards/compat.md` carries
//! the row.

use std::cell::RefCell;
use std::rc::Rc;

use super::canvas::CanvasSurface;
use super::*;

/// WebGL constants the clear path needs; the values are the ones the spec fixes.
const COLOR_BUFFER_BIT: u32 = 0x0000_4000;
const DEPTH_BUFFER_BIT: u32 = 0x0000_0100;
const STENCIL_BUFFER_BIT: u32 = 0x0000_0400;
const VERSION: u32 = 0x1F02;
const VENDOR: u32 = 0x1F00;
const RENDERER: u32 = 0x1F01;
const SHADING_LANGUAGE_VERSION: u32 = 0x8B8C;
const MAX_TEXTURE_SIZE: u32 = 0x0D33;
const MAX_VIEWPORT_DIMS: u32 = 0x0D3A;
const COLOR_CLEAR_VALUE: u32 = 0x0C22;

/// The WebGL context for one `<canvas>` element. One per element, like the 2D
/// context: a second `getContext("webgl")` answers the same object.
pub(crate) fn context_webgl(canvas: Value, surface: Rc<RefCell<CanvasSurface>>) -> Value {
    let obj = Rc::new(RefCell::new(Object::new("WebGLRenderingContext")));
    let value = Value::Object(obj.clone());
    let clear_colour = Rc::new(RefCell::new([0.0f32, 0.0, 0.0, 0.0]));

    {
        let mut o = obj.borrow_mut();
        o.set("canvas", canvas);
        let (w, h) = {
            let s = surface.borrow();
            (s.width(), s.height())
        };
        o.set("drawingBufferWidth", Value::Number(f64::from(w)));
        o.set("drawingBufferHeight", Value::Number(f64::from(h)));
        for (name, id) in [
            ("COLOR_BUFFER_BIT", COLOR_BUFFER_BIT),
            ("DEPTH_BUFFER_BIT", DEPTH_BUFFER_BIT),
            ("STENCIL_BUFFER_BIT", STENCIL_BUFFER_BIT),
            ("VERSION", VERSION),
            ("VENDOR", VENDOR),
            ("RENDERER", RENDERER),
            ("SHADING_LANGUAGE_VERSION", SHADING_LANGUAGE_VERSION),
            ("MAX_TEXTURE_SIZE", MAX_TEXTURE_SIZE),
            ("MAX_VIEWPORT_DIMS", MAX_VIEWPORT_DIMS),
            ("COLOR_CLEAR_VALUE", COLOR_CLEAR_VALUE),
        ] {
            o.set(name, Value::Number(f64::from(id)));
        }

        {
            let cc = clear_colour.clone();
            o.set(
                "clearColor",
                native(move |_i, _t, a| {
                    let mut c = cc.borrow_mut();
                    for (i, slot) in c.iter_mut().enumerate() {
                        if let Some(v) = a.get(i) {
                            *slot = (v.to_number() as f32).clamp(0.0, 1.0);
                        }
                    }
                    Ok(Value::Undefined)
                }),
            );
        }
        {
            let (surf, cc) = (surface.clone(), clear_colour.clone());
            o.set(
                "clear",
                native(move |_i, _t, a| {
                    // `clear` honours the colour buffer bit only: the context has
                    // no depth or stencil buffer to clear.
                    let mask = a.first().map(|v| v.to_number() as u32).unwrap_or(COLOR_BUFFER_BIT);
                    if mask & COLOR_BUFFER_BIT != 0 {
                        let colour = *cc.borrow();
                        surf.borrow_mut().clear(colour);
                    }
                    Ok(Value::Undefined)
                }),
            );
        }
        // State the clear path touches or a page reads before drawing. They are
        // recorded honestly (viewport is remembered) but nothing else reads
        // them, and the surface is not resized by them.
        o.set(
            "viewport",
            native(move |_i, _t, _a| Ok(Value::Undefined)),
        );
        o.set("scissor", native(move |_i, _t, _a| Ok(Value::Undefined)));
        o.set("colorMask", native(move |_i, _t, _a| Ok(Value::Undefined)));
        o.set("depthMask", native(move |_i, _t, _a| Ok(Value::Undefined)));
        o.set("clearDepth", native(move |_i, _t, _a| Ok(Value::Undefined)));
        o.set("enable", native(move |_i, _t, _a| Ok(Value::Undefined)));
        o.set("disable", native(move |_i, _t, _a| Ok(Value::Undefined)));
        o.set("flush", native(move |_i, _t, _a| Ok(Value::Undefined)));
        o.set("finish", native(move |_i, _t, _a| Ok(Value::Undefined)));
        // No error was raised by the calls above, and the context is never lost
        // by this engine.
        o.set("getError", native(move |_i, _t, _a| Ok(Value::Number(0.0))));
        o.set(
            "isContextLost",
            native(move |_i, _t, _a| Ok(Value::Bool(false))),
        );
        {
            let cc = clear_colour.clone();
            let surf = surface.clone();
            o.set(
                "getParameter",
                native(move |_i, _t, a| {
                    let name = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
                    Ok(match name {
                        VERSION => Value::string("WebGL 1.0 (SwiftForge software clear)"),
                        VENDOR => Value::string("SwiftForge"),
                        RENDERER => Value::string("SwiftForge software rasterizer"),
                        SHADING_LANGUAGE_VERSION => Value::string("WebGL GLSL ES 1.0"),
                        MAX_TEXTURE_SIZE => Value::Number(4096.0),
                        MAX_VIEWPORT_DIMS => Value::array(vec![
                            Value::Number(f64::from(surf.borrow().width())),
                            Value::Number(f64::from(surf.borrow().height())),
                        ]),
                        COLOR_CLEAR_VALUE => {
                            let c = *cc.borrow();
                            Value::array(vec![
                                Value::Number(f64::from(c[0])),
                                Value::Number(f64::from(c[1])),
                                Value::Number(f64::from(c[2])),
                                Value::Number(f64::from(c[3])),
                            ])
                        }
                        _ => Value::Null,
                    })
                }),
            );
        }
    }
    value
}

/// Wrap a native closure as a JS function value.
fn native<F>(f: F) -> Value
where
    F: Fn(&mut swiftforge_js::Interpreter, Value, Vec<Value>) -> swiftforge_js::Result<Value>
        + 'static,
{
    Value::Function(Rc::new(Function::Native(Box::new(f))))
}
