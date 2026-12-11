//! WebGL 1 on the software rasterizer: the context object and its methods.
//!
//! There is no GPU backend (plan step 10, `AGENTS.md` rule 1). The drawing
//! buffer is the canvas surface, the vertex shader runs in `shader.rs`, and the
//! triangles are filled by `canvas.rs`'s `paint_triangles`, so a WebGL draw
//! reaches the page through the same path a 2D canvas does.
//!
//! What the subset carries: attributes and uniforms, varyings interpolated
//! across the triangle, RGBA textures with nearest and linear filtering, repeat
//! or clamp wrapping, the four mipmap modes with `generateMipmap`, a depth
//! buffer with the eight comparisons, a stencil buffer with the eight
//! comparisons and the eight operations, coverage anti-aliasing, and
//! `drawArrays`/`drawElements`. A **WebGL 2** context adds GLSL ES 3.00
//! (`#version 300 es`, `in`/`out`, `texture()`), vertex array objects, the
//! instanced draws and `vertexAttribDivisor`, on the same rasterizer. What
//! neither carries is stated here rather than faked: every `getExtension`, and
//! WebGPU. A call outside it sets an error or is absent, and a shader outside
//! the subset fails `compileShader` with an info log.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

mod draw;
mod install;
mod shader;
mod state;

use install::install;
use state::*;

/// Read a JS array or typed array as numbers.
fn floats(v: &Value) -> Option<Vec<f32>> {
    match v {
        Value::Object(o) => {
            let b = o.borrow();
            Some(b.elements.iter().map(|e| e.to_number() as f32).collect())
        }
        _ => None,
    }
}

/// The id a `createShader`/`createBuffer`/`createProgram` object carries.
fn object_id(v: &Value) -> Option<u32> {
    match v {
        Value::Object(o) => match o.borrow().get("__glid") {
            Some(Value::Number(n)) => Some(*n as u32),
            _ => None,
        },
        _ => None,
    }
}

fn gl_object(class: &str, id: u32) -> Value {
    let v = Value::object();
    if let Value::Object(o) = &v {
        let mut b = o.borrow_mut();
        b.class = class.to_string();
        b.set("__glid", Value::Number(f64::from(id)));
    }
    v
}

/// `(program id, uniform name)` from a `getUniformLocation` result.
fn location(v: &Value) -> Option<(u32, String)> {
    let Value::Object(o) = v else { return None };
    let b = o.borrow();
    let program = match b.get("__glprog") {
        Some(Value::Number(n)) => *n as u32,
        _ => return None,
    };
    let name = match b.get("__glname") {
        Some(Value::String(s)) => s.to_string(),
        _ => return None,
    };
    Some((program, name))
}

/// What `getContext` second argument asks for. Only `antialias` changes a
/// pixel: the drawing buffer always has colour, depth and stencil, so a page
/// that asks for them gets what it asked for, and one that does not still gets
/// the buffer (a superset, never a lie about what a draw can use).
fn wants_antialias(options: &Value) -> bool {
    let Value::Object(o) = options else {
        return true;
    };
    !matches!(o.borrow().get("antialias"), Some(Value::Bool(false)))
}

/// The WebGL 1 context for one `<canvas>` element. One per element, like the 2D
/// context: a second `getContext("webgl")` answers the same object.
pub fn context_webgl(
    canvas: Value,
    surface: Rc<RefCell<CanvasSurface>>,
    canvases: SharedCanvases,
    nodes: Rc<dyn NodeAccess>,
    options: &Value,
) -> Value {
    build_context(1, canvas, surface, canvases, nodes, options)
}

/// The WebGL 2 context for one `<canvas>` element: the same drawing buffer and
/// rasterizer with the 2.0 dialect and family added. A canvas answers one kind
/// only, which the caller enforces.
pub fn context_webgl2(
    canvas: Value,
    surface: Rc<RefCell<CanvasSurface>>,
    canvases: SharedCanvases,
    nodes: Rc<dyn NodeAccess>,
    options: &Value,
) -> Value {
    build_context(2, canvas, surface, canvases, nodes, options)
}

/// `kind` is 1 for WebGL 1 and 2 for WebGL 2; the context reports it through
/// `__glkind`, which is what lets a second `getContext` refuse the other kind.
fn build_context(
    kind: u8,
    canvas: Value,
    surface: Rc<RefCell<CanvasSurface>>,
    canvases: SharedCanvases,
    nodes: Rc<dyn NodeAccess>,
    options: &Value,
) -> Value {
    let webgl2 = kind >= 2;
    let class = if webgl2 {
        "WebGL2RenderingContext"
    } else {
        "WebGLRenderingContext"
    };
    let obj = Rc::new(RefCell::new(Object::new(class)));
    let value = Value::Object(obj.clone());
    let antialias = wants_antialias(options);
    let state = Rc::new(RefCell::new(GlState::new(
        surface, canvases, nodes, antialias, webgl2,
    )));

    {
        let mut o = obj.borrow_mut();
        o.set("canvas", canvas);
        o.set("__glkind", Value::Number(f64::from(kind)));
        let (w, h) = {
            let surface = state.borrow().surface.clone();
            let s = surface.borrow();
            (s.width(), s.height())
        };
        o.set("drawingBufferWidth", Value::Number(f64::from(w)));
        o.set("drawingBufferHeight", Value::Number(f64::from(h)));
        for (name, id) in CONSTANTS {
            o.set(name, Value::Number(f64::from(*id)));
        }
        // The 2.0 names are added only to a 2.0 context, so a WebGL 1 context
        // cannot promise a constant it does not honour.
        if webgl2 {
            for (name, id) in WEBGL2_CONSTANTS {
                o.set(name, Value::Number(f64::from(*id)));
            }
        }
        install(&mut o, state.clone());
    }
    value
}

/// The constants only a WebGL 2 context carries.
const WEBGL2_CONSTANTS: &[(&str, u32)] = &[
    ("MAX_VERTEX_ATTRIBS", MAX_VERTEX_ATTRIBS),
    ("VERTEX_ARRAY_BINDING", VERTEX_ARRAY_BINDING),
    ("FRAMEBUFFER", FRAMEBUFFER),
    ("COLOR_ATTACHMENT0", COLOR_ATTACHMENT0),
    ("FRAMEBUFFER_COMPLETE", FRAMEBUFFER_COMPLETE),
    ("FRAMEBUFFER_INCOMPLETE_ATTACHMENT", FRAMEBUFFER_INCOMPLETE_ATTACHMENT),
    ("UNIFORM_BUFFER", UNIFORM_BUFFER),
    ("RGBA8", RGBA8),
];

/// The constants a page reads off the context. The values are the ones the
/// WebGL specification fixes.
const CONSTANTS: &[(&str, u32)] = &[
    ("COLOR_BUFFER_BIT", COLOR_BUFFER_BIT),
    ("DEPTH_BUFFER_BIT", DEPTH_BUFFER_BIT),
    ("STENCIL_BUFFER_BIT", STENCIL_BUFFER_BIT),
    ("DEPTH_TEST", DEPTH_TEST),
    ("BLEND", BLEND),
    ("VERSION", VERSION),
    ("VENDOR", VENDOR),
    ("RENDERER", RENDERER),
    ("SHADING_LANGUAGE_VERSION", SHADING_LANGUAGE_VERSION),
    ("MAX_TEXTURE_SIZE", MAX_TEXTURE_SIZE),
    ("MAX_VIEWPORT_DIMS", MAX_VIEWPORT_DIMS),

    ("COLOR_CLEAR_VALUE", COLOR_CLEAR_VALUE),
    ("COLOR_WRITEMASK", COLOR_WRITEMASK),
    ("VIEWPORT", VIEWPORT),
    ("ARRAY_BUFFER", ARRAY_BUFFER),
    ("ELEMENT_ARRAY_BUFFER", ELEMENT_ARRAY_BUFFER),
    ("STATIC_DRAW", STATIC_DRAW),
    ("DYNAMIC_DRAW", DYNAMIC_DRAW),
    ("STREAM_DRAW", STREAM_DRAW),
    ("FLOAT", FLOAT),
    ("UNSIGNED_BYTE", UNSIGNED_BYTE),
    ("UNSIGNED_SHORT", UNSIGNED_SHORT),
    ("TEXTURE_2D", TEXTURE_2D),
    ("TEXTURE0", TEXTURE0),
    ("TEXTURE_MIN_FILTER", TEXTURE_MIN_FILTER),
    ("TEXTURE_MAG_FILTER", TEXTURE_MAG_FILTER),
    ("TEXTURE_WRAP_S", TEXTURE_WRAP_S),
    ("TEXTURE_WRAP_T", TEXTURE_WRAP_T),
    ("NEAREST", NEAREST),
    ("LINEAR", LINEAR),
    ("NEAREST_MIPMAP_NEAREST", NEAREST_MIPMAP_NEAREST),
    ("LINEAR_MIPMAP_NEAREST", LINEAR_MIPMAP_NEAREST),
    ("NEAREST_MIPMAP_LINEAR", NEAREST_MIPMAP_LINEAR),
    ("LINEAR_MIPMAP_LINEAR", LINEAR_MIPMAP_LINEAR),
    ("REPEAT", REPEAT),
    ("CLAMP_TO_EDGE", CLAMP_TO_EDGE),
    ("STENCIL_TEST", STENCIL_TEST),
    ("STENCIL_CLEAR_VALUE", STENCIL_CLEAR_VALUE),
    ("STENCIL_FUNC", STENCIL_FUNC),
    ("STENCIL_VALUE_MASK", STENCIL_VALUE_MASK),
    ("STENCIL_FAIL", STENCIL_FAIL),
    ("STENCIL_PASS_DEPTH_FAIL", STENCIL_PASS_DEPTH_FAIL),
    ("STENCIL_PASS_DEPTH_PASS", STENCIL_PASS_DEPTH_PASS),
    ("STENCIL_REF", STENCIL_REF),
    ("STENCIL_WRITEMASK", STENCIL_WRITEMASK),
    ("KEEP", KEEP),
    ("ZERO", ZERO),
    ("REPLACE", REPLACE),
    ("INCR", INCR),
    ("DECR", DECR),
    ("INVERT", INVERT),
    ("INCR_WRAP", INCR_WRAP),
    ("DECR_WRAP", DECR_WRAP),
    ("DEPTH_FUNC", DEPTH_FUNC),
    ("DEPTH_WRITEMASK", DEPTH_WRITEMASK),
    ("DEPTH_CLEAR_VALUE", DEPTH_CLEAR_VALUE),
    ("NEVER", crate::shading::NEVER),
    ("LESS", crate::shading::LESS),
    ("EQUAL", crate::shading::EQUAL),
    ("LEQUAL", crate::shading::LEQUAL),
    ("GREATER", crate::shading::GREATER),
    ("NOTEQUAL", crate::shading::NOTEQUAL),
    ("GEQUAL", crate::shading::GEQUAL),
    ("ALWAYS", crate::shading::ALWAYS),
    ("POINTS", POINTS),
    ("LINES", LINES),
    ("LINE_LOOP", LINE_LOOP),
    ("LINE_STRIP", LINE_STRIP),
    ("TRIANGLES", TRIANGLES),
    ("TRIANGLE_STRIP", TRIANGLE_STRIP),
    ("TRIANGLE_FAN", TRIANGLE_FAN),
    ("VERTEX_SHADER", VERTEX_SHADER),
    ("FRAGMENT_SHADER", FRAGMENT_SHADER),
    ("COMPILE_STATUS", COMPILE_STATUS),
    ("LINK_STATUS", LINK_STATUS),
    ("DELETE_STATUS", DELETE_STATUS),
    ("ACTIVE_UNIFORMS", ACTIVE_UNIFORMS),
    ("ACTIVE_ATTRIBUTES", ACTIVE_ATTRIBUTES),
    ("SHADER_TYPE", SHADER_TYPE),
    ("RGBA", RGBA),
    ("NO_ERROR", NO_ERROR),
    ("INVALID_ENUM", INVALID_ENUM),
    ("INVALID_VALUE", INVALID_VALUE),
    ("INVALID_OPERATION", INVALID_OPERATION),
];
