//! Uniform blocks: a `uniform Name { vec4 … }` block whose members come from a
//! buffer, the WebGL 2 way of handing a shader a set of values without one call
//! per uniform.
//!
//! The subset is narrow on purpose, and it says so. A block holds `vec4`
//! members only, laid out as std140 lays them (16 bytes each), and the shader
//! parser refuses anything else with a message that names the member. A member
//! is read when the draw happens, so a page can change the buffer between two
//! draws and see the change. `bindBufferRange` is accepted with an offset of
//! zero only: an offset would shift every member, and this subset does not
//! carry the arithmetic.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

use super::super::state::*;
use super::super::object_id;

/// The binding points this subset carries. GL guarantees at least 24.
const MAX_UNIFORM_BLOCKS: u32 = 32;

/// `getUniformBlockIndex` answers this when the program has no such block.
const INVALID_INDEX: u32 = u32::MAX;

/// Install the uniform buffer methods.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    set_bind_base(o, state.clone());
    set_bind_range(o, state.clone());
    set_block_index(o, state.clone());
    set_block_binding(o, state);
}

fn set_bind_base(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "bindBufferBase",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let index = a.get(1).map(|v| v.to_number() as u32).unwrap_or(MAX_UNIFORM_BLOCKS);
            let id = a.get(2).and_then(object_id);
            let mut s = state.borrow_mut();
            if target != UNIFORM_BUFFER {
                // Transform feedback and the other indexed targets are not
                // carried, and a page is told rather than silently ignored.
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            if index >= MAX_UNIFORM_BLOCKS {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            if let Some(id) = id {
                if !s.buffers.contains_key(&id) {
                    s.set_error(INVALID_OPERATION);
                    return Ok(Value::Undefined);
                }
                s.uniform_buffers.insert(index, id);
            } else {
                s.uniform_buffers.remove(&index);
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_bind_range(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "bindBufferRange",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let index = a.get(1).map(|v| v.to_number() as u32).unwrap_or(MAX_UNIFORM_BLOCKS);
            let id = a.get(2).and_then(object_id);
            let offset = a.get(3).map(|v| v.to_number() as i64).unwrap_or(0);
            let mut s = state.borrow_mut();
            if target != UNIFORM_BUFFER {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            if index >= MAX_UNIFORM_BLOCKS {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            if offset != 0 {
                // An offset would move every member away from the slot the
                // shader reads, so this subset refuses it instead of reading
                // the wrong values.
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            if let Some(id) = id {
                if !s.buffers.contains_key(&id) {
                    s.set_error(INVALID_OPERATION);
                    return Ok(Value::Undefined);
                }
                s.uniform_buffers.insert(index, id);
            } else {
                s.uniform_buffers.remove(&index);
            }
            Ok(Value::Undefined)
        }),
    );
}

/// `getUniformBlockIndex(program, name)`: the block's place in the program, or
/// `INVALID_INDEX`, which is the value GL uses for "no such block".
fn set_block_index(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "getUniformBlockIndex",
        native(move |_i, _t, a| {
            let program = a.first().and_then(object_id);
            let wanted = match a.get(1) {
                Some(Value::String(s)) => s.to_string(),
                _ => return Ok(Value::Number(f64::from(INVALID_INDEX))),
            };
            let s = state.borrow();
            let Some(program) = program.and_then(|id| s.programs.get(&id)) else {
                return Ok(Value::Number(f64::from(INVALID_INDEX)));
            };
            let index = program
                .vertex
                .iter()
                .chain(program.fragment.iter())
                .flat_map(|stage| stage.blocks.iter())
                .position(|block| block.name == wanted);
            Ok(Value::Number(f64::from(index.map_or(INVALID_INDEX, |i| i as u32))))
        }),
    );
}

/// `uniformBlockBinding(program, index, binding)`: which binding point the block
/// reads its buffer from.
fn set_block_binding(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "uniformBlockBinding",
        native(move |_i, _t, a| {
            let program = a.first().and_then(object_id);
            let index = a.get(1).map(|v| v.to_number() as u32).unwrap_or(INVALID_INDEX);
            let binding = a.get(2).map(|v| v.to_number() as u32).unwrap_or(MAX_UNIFORM_BLOCKS);
            let mut s = state.borrow_mut();
            if binding >= MAX_UNIFORM_BLOCKS {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            let name = program
                .and_then(|id| s.programs.get(&id).map(|program| (id, program)))
                .and_then(|(id, program)| {
                    program
                        .vertex
                        .iter()
                        .chain(program.fragment.iter())
                        .flat_map(|stage| stage.blocks.iter())
                        .nth(index as usize)
                        .map(|block| (id, block.name.clone()))
                });
            let Some((program_id, name)) = name else {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            };
            s.block_bindings.insert((program_id, name), binding);
            Ok(Value::Undefined)
        }),
    );
}
