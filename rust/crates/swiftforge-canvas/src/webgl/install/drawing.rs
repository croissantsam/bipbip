//! The calls that draw into the buffer and read it back: `drawArrays`,
//! `drawElements` and `readPixels`.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

use super::super::draw;
use super::super::state::*;

/// Install the drawing and read-back calls, in the order the context shows them.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    set_draw_arrays(o, state.clone());
    set_draw_elements(o, state.clone());
    set_read_pixels(o, state);
}

fn set_draw_arrays(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "drawArrays",
        native(move |_i, _t, a| {
            let mode = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let first = a.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
            let count = a.get(2).map(|v| v.to_number() as i64).unwrap_or(0);
            draw::draw_arrays(&mut state.borrow_mut(), mode, first, count);
            Ok(Value::Undefined)
        }),
    );
}

fn set_draw_elements(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "drawElements",
        native(move |_i, _t, a| {
            let mode = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let count = a.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
            let kind = a.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
            let offset = a.get(3).map(|v| v.to_number() as i64).unwrap_or(0);
            let mut s = state.borrow_mut();
            if kind != UNSIGNED_SHORT {
                s.set_error(INVALID_ENUM);
            } else {
                draw::draw_elements(&mut s, mode, count, offset);
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_read_pixels(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "readPixels",
        native(move |_i, _t, a| {
            let x = a.first().map(|v| v.to_number() as i32).unwrap_or(0);
            let y = a.get(1).map(|v| v.to_number() as i32).unwrap_or(0);
            let w = a.get(2).map(|v| v.to_number() as i32).unwrap_or(0);
            let h = a.get(3).map(|v| v.to_number() as i32).unwrap_or(0);
            let format = a.get(4).map(|v| v.to_number() as u32).unwrap_or(0);
            let kind = a.get(5).map(|v| v.to_number() as u32).unwrap_or(0);
            let Some(bytes) = draw::read_pixels(&mut state.borrow_mut(), x, y, w, h, format, kind)
            else {
                return Ok(Value::Null);
            };
            // A page passes the array it wants filled; with no array the
            // pixels come back as the return value, which a test can read.
            if let Some(Value::Object(target)) = a.get(6) {
                let mut b = target.borrow_mut();
                if b.elements.len() >= bytes.len() {
                    for (i, byte) in bytes.iter().enumerate() {
                        b.elements[i] = Value::Number(f64::from(*byte));
                    }
                    return Ok(Value::Undefined);
                }
            }
            Ok(Value::array(
                bytes.iter().map(|b| Value::Number(f64::from(*b))).collect(),
            ))
        }),
    );
}
