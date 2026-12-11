//! The buffers, the vertex attributes and the uniforms: what a page fills
//! before it draws, and the locations it fills them through.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

use super::super::state::*;
use super::super::{floats, gl_object, location, object_id};

/// Install the attribute, uniform and buffer methods, in context order.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    set_attrib_location(o, state.clone());
    set_uniform_location(o, state.clone());
    set_uniform_values(o, state.clone());
    set_uniform_arrays(o, state.clone());
    set_create_buffer(o, state.clone());
    set_bind_buffer(o, state.clone());
    set_buffer_data(o, state.clone());
    set_vertex_attrib_pointer(o, state.clone());
    set_vertex_attrib_switches(o, state);
}

fn set_attrib_location(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getAttribLocation",
        native(move |_i, _t, a| {
            let id = a.first().and_then(object_id);
            let name = a.get(1).map(|v| v.to_string()).unwrap_or_default();
            let s = state.borrow();
            let index = id
                .and_then(|id| s.programs.get(&id))
                .and_then(|p| p.vertex.as_ref())
                .and_then(|v| v.attributes.iter().position(|n| *n == name));
            Ok(Value::Number(index.map(|i| i as f64).unwrap_or(-1.0)))
        }),
    );
}

fn set_uniform_location(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getUniformLocation",
        native(move |_i, _t, a| {
            let id = a.first().and_then(object_id);
            let name = a.get(1).map(|v| v.to_string()).unwrap_or_default();
            let s = state.borrow();
            let declared = id.and_then(|id| s.programs.get(&id)).is_some_and(|p| {
                p.vertex
                    .iter()
                    .chain(p.fragment.iter())
                    .any(|stage| stage.uniforms.contains(&name))
            });
            if !declared {
                return Ok(Value::Null);
            }
            let loc = Value::object();
            if let Value::Object(o) = &loc {
                let mut b = o.borrow_mut();
                b.set("__glprog", Value::Number(f64::from(id.unwrap_or(0))));
                b.set("__glname", Value::string(&name));
            }
            Ok(loc)
        }),
    );
}

/// `uniform1f` … `uniform1i`: the value a page sets on a location.
fn set_uniform_values(o: &mut Object, state: Rc<RefCell<GlState>>) {
    for (name, width) in [
        ("uniform1f", 1),
        ("uniform2f", 2),
        ("uniform3f", 3),
        ("uniform4f", 4),
        ("uniform1i", 1),
    ] {
        let st = state.clone();
        o.set(
            name,
            native(move |_i, _t, a| {
                let Some((program, key)) = a.first().and_then(location) else {
                    return Ok(Value::Undefined);
                };
                let values: Vec<f32> = (0..width)
                    .map(|i| a.get(i + 1).map(|v| v.to_number() as f32).unwrap_or(0.0))
                    .collect();
                st.borrow_mut().uniforms.insert((program, key), values);
                Ok(Value::Undefined)
            }),
        );
    }
}

/// `uniform1fv` … `uniform4fv`: the same values, read from an array.
fn set_uniform_arrays(o: &mut Object, state: Rc<RefCell<GlState>>) {
    for (name, _width) in [("uniform1fv", 1), ("uniform2fv", 2), ("uniform3fv", 3), ("uniform4fv", 4)] {
        let st = state.clone();
        o.set(
            name,
            native(move |_i, _t, a| {
                let Some((program, key)) = a.first().and_then(location) else {
                    return Ok(Value::Undefined);
                };
                match a.get(1).and_then(floats) {
                    Some(values) if !values.is_empty() => {
                        st.borrow_mut().uniforms.insert((program, key), values);
                    }
                    _ => st.borrow_mut().set_error(INVALID_VALUE),
                }
                Ok(Value::Undefined)
            }),
        );
    }
}

fn set_create_buffer(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "createBuffer",
        native(move |_i, _t, _a| {
            let mut s = state.borrow_mut();
            let id = s.alloc_id();
            s.buffers.insert(
                id,
                Buffer {
                    data: Vec::new(),
                    target: 0,
                },
            );
            Ok(gl_object("WebGLBuffer", id))
        }),
    );
}

fn set_bind_buffer(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "bindBuffer",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let id = a.get(1).and_then(object_id);
            let mut s = state.borrow_mut();
            if target != ARRAY_BUFFER && target != ELEMENT_ARRAY_BUFFER && target != UNIFORM_BUFFER {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            match target {
                ARRAY_BUFFER => s.array_buffer = id,
                UNIFORM_BUFFER => s.bound_uniform_buffer = id,
                _ => s.element_buffer = id,
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_buffer_data(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "bufferData",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let Some(data) = a.get(1).and_then(floats) else {
                state.borrow_mut().set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            };
            let usage = a.get(2).map(|v| v.to_number() as u32).unwrap_or(STATIC_DRAW);
            let mut s = state.borrow_mut();
            if !matches!(usage, STATIC_DRAW | DYNAMIC_DRAW | STREAM_DRAW) {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            let id = match target {
                ARRAY_BUFFER => s.array_buffer,
                ELEMENT_ARRAY_BUFFER => s.element_buffer,
                UNIFORM_BUFFER => s.bound_uniform_buffer,
                _ => {
                    s.set_error(INVALID_ENUM);
                    None
                }
            };
            let Some(id) = id else {
                s.set_error(INVALID_OPERATION);
                return Ok(Value::Undefined);
            };
            if let Some(buffer) = s.buffers.get_mut(&id) {
                buffer.data = data;
                buffer.target = target;
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_vertex_attrib_pointer(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "vertexAttribPointer",
        native(move |_i, _t, a| {
            let index = a.first().map(|v| v.to_number() as i32).unwrap_or(-1);
            let size = a.get(1).map(|v| v.to_number() as i32).unwrap_or(0);
            let kind = a.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
            let stride = a.get(4).map(|v| v.to_number() as i32).unwrap_or(0);
            let offset = a.get(5).map(|v| v.to_number() as i32).unwrap_or(0);
            let mut s = state.borrow_mut();
            if index < 0 || index as usize >= s.attr_read().len() || !(1..=4).contains(&size) {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            if kind != FLOAT {
                // Only `FLOAT` is accepted: a short or byte attribute would
                // need a conversion this subset does not carry.
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            let buffer = s.array_buffer;
            let attrs = s.attr_store();
            let old = attrs[index as usize];
            attrs[index as usize] = Attr {
                enabled: old.enabled,
                size,
                buffer,
                stride,
                offset,
                divisor: old.divisor,
            };
            Ok(Value::Undefined)
        }),
    );
}

/// `enableVertexAttribArray`/`disableVertexAttribArray`, on the bound vertex
/// array object when there is one.
fn set_vertex_attrib_switches(o: &mut Object, state: Rc<RefCell<GlState>>) {
    for (name, on) in [
        ("enableVertexAttribArray", true),
        ("disableVertexAttribArray", false),
    ] {
        let st = state.clone();
        o.set(
            name,
            native(move |_i, _t, a| {
                let index = a.first().map(|v| v.to_number() as i32).unwrap_or(-1);
                let mut s = st.borrow_mut();
                if index < 0 || index as usize >= s.attr_read().len() {
                    s.set_error(INVALID_VALUE);
                } else {
                    s.attr_store()[index as usize].enabled = on;
                }
                Ok(Value::Undefined)
            }),
        );
    }
}
