//! The methods a WebGL 2 context carries beyond WebGL 1: vertex array objects,
//! the instanced draws, and the attribute divisor that varies a value per
//! instance instead of per vertex.
//!
//! A vertex array object holds the attribute state a page set while it was
//! bound, so a page can switch between shapes without re-issuing every
//! `vertexAttribPointer`. The element array buffer stays on the context, which
//! this subset says plainly rather than half-implementing.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

use super::super::draw;
use super::super::state::*;
use super::super::{gl_object, object_id};

/// Install the WebGL 2 family, in the order the specification lists it.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    super::framebuffers::install(o, state.clone());
    super::uniform_blocks::install(o, state.clone());
    set_vertex_array_objects(o, state.clone());
    set_vertex_attrib_divisor(o, state.clone());
    set_instanced_draws(o, state);
}

fn set_vertex_array_objects(o: &mut Object, state: Rc<RefCell<GlState>>) {
    let create_state = state.clone();
    o.set(
        "createVertexArray",
        native(move |_i, _t, _a| {
            let mut s = create_state.borrow_mut();
            let id = s.alloc_id();
            s.vertex_arrays.insert(id, default_attrs());
            Ok(gl_object("WebGLVertexArrayObject", id))
        }),
    );
    let bind_state = state.clone();
    o.set(
        "bindVertexArray",
        native(move |_i, _t, a| {
            let id = a.first().and_then(object_id);
            let mut s = bind_state.borrow_mut();
            match id {
                Some(id) if !s.vertex_arrays.contains_key(&id) => s.set_error(INVALID_OPERATION),
                other => s.bound_vao = other,
            }
            Ok(Value::Undefined)
        }),
    );
    let delete_state = state.clone();
    o.set(
        "deleteVertexArray",
        native(move |_i, _t, a| {
            let Some(id) = a.first().and_then(object_id) else {
                return Ok(Value::Undefined);
            };
            let mut s = delete_state.borrow_mut();
            s.vertex_arrays.remove(&id);
            if s.bound_vao == Some(id) {
                s.bound_vao = None;
            }
            Ok(Value::Undefined)
        }),
    );
    let exists_state = state;
    o.set(
        "isVertexArray",
        native(move |_i, _t, a| {
            let Some(id) = a.first().and_then(object_id) else {
                return Ok(Value::Bool(false));
            };
            Ok(Value::Bool(exists_state.borrow().vertex_arrays.contains_key(&id)))
        }),
    );
}

/// `vertexAttribDivisor(index, divisor)`: one element serves `divisor`
/// instances, and zero reads one element per vertex, which is WebGL 1's only
/// behaviour.
fn set_vertex_attrib_divisor(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "vertexAttribDivisor",
        native(move |_i, _t, a| {
            let index = a.first().map(|v| v.to_number() as i32).unwrap_or(-1);
            let divisor = a.get(1).map(|v| v.to_number() as i32).unwrap_or(0);
            let mut s = state.borrow_mut();
            if index < 0 || index as usize >= s.attr_read().len() || divisor < 0 {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            s.attr_store()[index as usize].divisor = divisor;
            Ok(Value::Undefined)
        }),
    );
}

fn set_instanced_draws(o: &mut Object, state: Rc<RefCell<GlState>>) {
    let arrays_state = state.clone();
    o.set(
        "drawArraysInstanced",
        native(move |_i, _t, a| {
            let mode = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let first = a.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
            let count = a.get(2).map(|v| v.to_number() as i64).unwrap_or(0);
            let instances = a.get(3).map(|v| v.to_number() as i64).unwrap_or(0);
            draw::draw_arrays_instanced(&mut arrays_state.borrow_mut(), mode, first, count, instances);
            Ok(Value::Undefined)
        }),
    );
    o.set(
        "drawElementsInstanced",
        native(move |_i, _t, a| {
            let mode = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let count = a.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
            let kind = a.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
            let offset = a.get(3).map(|v| v.to_number() as i64).unwrap_or(0);
            let instances = a.get(4).map(|v| v.to_number() as i64).unwrap_or(0);
            let mut s = state.borrow_mut();
            if kind != UNSIGNED_SHORT {
                s.set_error(INVALID_ENUM);
            } else {
                draw::draw_elements_instanced(&mut s, mode, count, offset, instances);
            }
            Ok(Value::Undefined)
        }),
    );
}
