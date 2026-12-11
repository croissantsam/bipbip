//! The state a page sets on a WebGL context and the queries it reads back: the
//! clear colour and the clear, the viewport, the colour mask, the capability
//! switches, the stencil test, `getError`, `getParameter`, the extension
//! answers and `getContextAttributes`.

use std::cell::RefCell;
use std::rc::Rc;

use crate::shading::{ALWAYS, LESS};
use crate::*;

use super::super::state::*;

/// Install the state and query methods, in the order the context exposes them.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    set_clear_colour(o, state.clone());
    set_clear(o, state.clone());
    set_viewport(o, state.clone());
    set_colour_mask(o, state.clone());
    set_depth_state(o, state.clone());
    set_stencil_state(o, state.clone());
    set_capabilities(o, state.clone());
    set_no_ops(o);
    set_error_query(o, state.clone());
    set_parameter_query(o, state.clone());
    set_extensions(o);
    set_context_attributes(o, state);
}

fn set_clear_colour(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "clearColor",
        native(move |_i, _t, a| {
            let mut s = state.borrow_mut();
            for (i, slot) in s.clear_colour.iter_mut().enumerate() {
                *slot = a.get(i).map(|v| v.to_number() as f32).unwrap_or(0.0).clamp(0.0, 1.0);
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_clear(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "clear",
        native(move |_i, _t, a| {
            let mask = a.first().map(|v| v.to_number() as u32).unwrap_or(COLOR_BUFFER_BIT);
            let s = state.borrow_mut();
            // Every clear paints into the bound framebuffer, or into the canvas
            // when none is bound. An incomplete framebuffer takes no clear.
            let Some(target) = s.target() else {
                return Ok(Value::Undefined);
            };
            if mask & COLOR_BUFFER_BIT != 0 {
                let colour = s.clear_colour;
                target.borrow_mut().clear(colour);
            }
            if mask & DEPTH_BUFFER_BIT != 0 {
                let depth = s.clear_depth;
                target.borrow_mut().clear_depth(depth);
            }
            // The stencil buffer is real, so `STENCIL_BUFFER_BIT` clears it to
            // the value `clearStencil` set.
            if mask & STENCIL_BUFFER_BIT != 0 {
                let value = s.clear_stencil;
                target.borrow_mut().clear_stencil(value);
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_viewport(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "viewport",
        native(move |_i, _t, a| {
            let v: Vec<i32> = (0..4)
                .map(|i| a.get(i).map(|x| x.to_number() as i32).unwrap_or(0))
                .collect();
            let mut s = state.borrow_mut();
            if v[2] < 0 || v[3] < 0 {
                s.set_error(INVALID_VALUE);
            } else {
                s.viewport = [v[0], v[1], v[2], v[3]];
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_colour_mask(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "colorMask",
        native(move |_i, _t, a| {
            let mut s = state.borrow_mut();
            for (i, slot) in s.color_mask.iter_mut().enumerate() {
                *slot = matches!(a.get(i), Some(Value::Bool(true)));
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_capabilities(o: &mut Object, state: Rc<RefCell<GlState>>) {
    for name in ["enable", "disable"] {
        let st = state.clone();
        let on = name == "enable";
        o.set(
            name,
            native(move |_i, _t, a| {
                let cap = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
                let mut s = st.borrow_mut();
                match cap {
                    BLEND => s.blend = on,
                    DEPTH_TEST => s.depth_test = on,
                    STENCIL_TEST => s.stencil_test = on,
                    // A capability this context does not have is an enum
                    // error, not a silent success.
                    _ => s.set_error(INVALID_ENUM),
                }
                Ok(Value::Undefined)
            }),
        );
    }
}

/// `depthMask`, `clearDepth` and `depthFunc`: the depth test's own state.
fn set_depth_state(o: &mut Object, state: Rc<RefCell<GlState>>) {
    let mask_state = state.clone();
    o.set(
        "depthMask",
        native(move |_i, _t, a| {
            let write = matches!(a.first(), Some(Value::Bool(true)));
            mask_state.borrow_mut().depth_write = write;
            Ok(Value::Undefined)
        }),
    );
    let clear_state = state.clone();
    o.set(
        "clearDepth",
        native(move |_i, _t, a| {
            let value = a.first().map(|v| v.to_number() as f32).unwrap_or(1.0);
            let mut s = clear_state.borrow_mut();
            if !(0.0..=1.0).contains(&value) {
                s.set_error(INVALID_VALUE);
            } else {
                s.clear_depth = value;
            }
            Ok(Value::Undefined)
        }),
    );
    o.set(
        "depthFunc",
        native(move |_i, _t, a| {
            let func = a.first().map(|v| v.to_number() as u32).unwrap_or(LESS);
            let mut s = state.borrow_mut();
            if is_compare(func) {
                s.depth_func = func;
            } else {
                s.set_error(INVALID_ENUM);
            }
            Ok(Value::Undefined)
        }),
    );
}

/// Whether `func` is one of the eight comparisons the specification fixes.
fn is_compare(func: u32) -> bool {
    use crate::shading::{ALWAYS, EQUAL, GEQUAL, GREATER, LEQUAL, LESS, NEVER, NOTEQUAL};
    matches!(
        func,
        NEVER | LESS | EQUAL | LEQUAL | GREATER | NOTEQUAL | GEQUAL | ALWAYS
    )
}

/// Whether `op` is one of the eight stencil operations.
fn is_stencil_op(op: u32) -> bool {
    matches!(
        op,
        KEEP | ZERO | REPLACE | INCR | DECR | INVERT | INCR_WRAP | DECR_WRAP
    )
}

/// `stencilFunc`, `stencilMask`, `stencilOp` and `clearStencil`: the stencil
/// test's own state. The buffer it tests is real, so a page can mask a shape
/// and let a later draw paint only inside it.
fn set_stencil_state(o: &mut Object, state: Rc<RefCell<GlState>>) {
    let func_state = state.clone();
    o.set(
        "stencilFunc",
        native(move |_i, _t, a| {
            let func = a.first().map(|v| v.to_number() as u32).unwrap_or(ALWAYS);
            let reference = a.get(1).map(|v| v.to_number() as i32).unwrap_or(0);
            let mask = a.get(2).map(|v| v.to_number() as u32).unwrap_or(u32::MAX);
            let mut s = func_state.borrow_mut();
            if !is_compare(func) {
                s.set_error(INVALID_ENUM);
            } else {
                s.stencil.func = func;
                s.stencil.reference = reference;
                s.stencil.read_mask = mask;
            }
            Ok(Value::Undefined)
        }),
    );
    let mask_state = state.clone();
    o.set(
        "stencilMask",
        native(move |_i, _t, a| {
            let mask = a.first().map(|v| v.to_number() as u32).unwrap_or(u32::MAX);
            mask_state.borrow_mut().stencil.write_mask = mask;
            Ok(Value::Undefined)
        }),
    );
    let op_state = state.clone();
    o.set(
        "stencilOp",
        native(move |_i, _t, a| {
            let ops: Vec<u32> = (0..3)
                .map(|i| {
                    a.get(i)
                        .map(|v| v.to_number() as u32)
                        .unwrap_or(crate::shading::STENCIL_KEEP)
                })
                .collect();
            let mut s = op_state.borrow_mut();
            if ops.iter().any(|op| !is_stencil_op(*op)) {
                s.set_error(INVALID_ENUM);
            } else {
                s.stencil.fail = ops[0];
                s.stencil.depth_fail = ops[1];
                s.stencil.depth_pass = ops[2];
            }
            Ok(Value::Undefined)
        }),
    );
    o.set(
        "clearStencil",
        native(move |_i, _t, a| {
            let value = a.first().map(|v| v.to_number() as i32).unwrap_or(0);
            state.borrow_mut().clear_stencil = value;
            Ok(Value::Undefined)
        }),
    );
}

/// The calls this context accepts and does nothing with, then `isContextLost`.
fn set_no_ops(o: &mut Object) {
    for name in ["scissor", "flush", "finish"] {
        o.set(name, native(move |_i, _t, _a| Ok(Value::Undefined)));
    }
    o.set("isContextLost", native(move |_i, _t, _a| Ok(Value::Bool(false))));
}

fn set_error_query(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getError",
        native(move |_i, _t, _a| {
            let code = state.borrow_mut().take_error();
            Ok(Value::Number(f64::from(code)))
        }),
    );
}

fn set_parameter_query(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getParameter",
        native(move |_i, _t, a| {
            let name = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let s = state.borrow();
            Ok(match name {
                VERSION => Value::string(if s.webgl2 {
                    "WebGL 2.0 (SwiftForge software rasterizer)"
                } else {
                    "WebGL 1.0 (SwiftForge software rasterizer)"
                }),
                VENDOR => Value::string("SwiftForge"),
                RENDERER => Value::string("SwiftForge software rasterizer"),
                SHADING_LANGUAGE_VERSION => Value::string(if s.webgl2 {
                    "WebGL GLSL ES 3.00 (subset)"
                } else {
                    "WebGL GLSL ES 1.0 (subset)"
                }),
                MAX_TEXTURE_SIZE => Value::Number(4096.0),
                MAX_VERTEX_ATTRIBS => Value::Number(16.0),
                VERTEX_ARRAY_BINDING => match s.bound_vao {
                    Some(id) => super::super::gl_object("WebGLVertexArrayObject", id),
                    None => Value::Null,
                },
                MAX_VIEWPORT_DIMS => Value::array(vec![
                    Value::Number(f64::from(s.surface.borrow().width())),
                    Value::Number(f64::from(s.surface.borrow().height())),
                ]),
                COLOR_CLEAR_VALUE => Value::array(
                    s.clear_colour.iter().map(|c| Value::Number(f64::from(*c))).collect(),
                ),
                COLOR_WRITEMASK => Value::array(
                    s.color_mask.iter().map(|m| Value::Bool(*m)).collect(),
                ),
                VIEWPORT => Value::array(
                    s.viewport.iter().map(|v| Value::Number(f64::from(*v))).collect(),
                ),
                DEPTH_FUNC => Value::Number(f64::from(s.depth_func)),
                DEPTH_WRITEMASK => Value::Bool(s.depth_write),
                DEPTH_CLEAR_VALUE => Value::Number(f64::from(s.clear_depth)),
                STENCIL_BITS => Value::Number(8.0),
                STENCIL_CLEAR_VALUE => Value::Number(f64::from(s.clear_stencil)),
                STENCIL_FUNC => Value::Number(f64::from(s.stencil.func)),
                STENCIL_REF => Value::Number(f64::from(s.stencil.reference)),
                STENCIL_VALUE_MASK => Value::Number(f64::from(s.stencil.read_mask)),
                STENCIL_WRITEMASK => Value::Number(f64::from(s.stencil.write_mask)),
                STENCIL_FAIL => Value::Number(f64::from(s.stencil.fail)),
                STENCIL_PASS_DEPTH_FAIL => Value::Number(f64::from(s.stencil.depth_fail)),
                STENCIL_PASS_DEPTH_PASS => Value::Number(f64::from(s.stencil.depth_pass)),
                MAX_TEXTURE_IMAGE_UNITS => Value::Number(TEXTURE_UNITS as f64),
                MAX_COMBINED_TEXTURE_IMAGE_UNITS => Value::Number(TEXTURE_UNITS as f64),
                _ => Value::Null,
            })
        }),
    );
}

fn set_extensions(o: &mut Object) {
    o.set(
        "getExtension",
        native(move |_i, _t, _a| Ok(Value::Null)),
    );
    o.set(
        "getSupportedExtensions",
        native(move |_i, _t, _a| Ok(Value::array(Vec::new()))),
    );
}

/// `getContextAttributes`: the buffers and the anti-aliasing this context
/// really has, so a page can choose a path from facts rather than guesses. The
/// stencil buffer is always allocated, so it is always reported.
fn set_context_attributes(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getContextAttributes",
        native(move |_i, _t, _a| {
            let antialias = state.borrow().antialias;
            let value = Value::object();
            if let Value::Object(object) = &value {
                let mut b = object.borrow_mut();
                b.class = "WebGLContextAttributes".to_string();
                b.set("alpha", Value::Bool(true));
                b.set("depth", Value::Bool(true));
                b.set("stencil", Value::Bool(true));
                b.set("antialias", Value::Bool(antialias));
                b.set("premultipliedAlpha", Value::Bool(true));
                b.set("preserveDrawingBuffer", Value::Bool(false));
            }
            Ok(value)
        }),
    );
}
