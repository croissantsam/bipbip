//! The state a page sets on a WebGL context and the queries it reads back: the
//! clear colour and the clear, the viewport, the colour mask, the capability
//! switches, `getError`, `getParameter` and the extension answers.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

use super::super::state::*;

/// Install the state and query methods, in the order the context exposes them.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    set_clear_colour(o, state.clone());
    set_clear(o, state.clone());
    set_viewport(o, state.clone());
    set_colour_mask(o, state.clone());
    set_depth_state(o, state.clone());
    set_capabilities(o, state.clone());
    set_no_ops(o);
    set_error_query(o, state.clone());
    set_parameter_query(o, state);
    set_extensions(o);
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
            if mask & COLOR_BUFFER_BIT != 0 {
                let colour = s.clear_colour;
                s.surface.borrow_mut().clear(colour);
            }
            // There is no stencil buffer, so `STENCIL_BUFFER_BIT` clears
            // nothing; the depth buffer is real and is cleared here.
            if mask & DEPTH_BUFFER_BIT != 0 {
                let depth = s.clear_depth;
                s.surface.borrow_mut().clear_depth(depth);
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
            use crate::shading::{ALWAYS, EQUAL, GEQUAL, GREATER, LEQUAL, LESS, NEVER, NOTEQUAL};
            let func = a.first().map(|v| v.to_number() as u32).unwrap_or(LESS);
            let mut s = state.borrow_mut();
            if matches!(
                func,
                NEVER | LESS | EQUAL | LEQUAL | GREATER | NOTEQUAL | GEQUAL | ALWAYS
            ) {
                s.depth_func = func;
            } else {
                s.set_error(INVALID_ENUM);
            }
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
                VERSION => Value::string("WebGL 1.0 (SwiftForge software rasterizer)"),
                VENDOR => Value::string("SwiftForge"),
                RENDERER => Value::string("SwiftForge software rasterizer"),
                SHADING_LANGUAGE_VERSION => Value::string("WebGL GLSL ES 1.0 (subset)"),
                MAX_TEXTURE_SIZE => Value::Number(4096.0),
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
