//! The texture objects a page creates: bind a unit, upload pixels per mip
//! level, build the mip chain, set the filter and the wrap, and let
//! `texture2D` read them in a fragment shader.
//!
//! One rule keeps this honest: `texImage2D` either stores the pixels the page
//! gave it, from a typed array or from a source the canvas crate can read
//! (an `ImageData`, a canvas, an `<img>` the host decoded), or it reports why
//! not. `generateMipmap` builds the chain by averaging each 2×2 block, and a
//! filter that asks for a level the page never supplied samples the black of an
//! incomplete texture, as GL does.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

use super::super::state::*;
use super::super::{floats, object_id};
use crate::image::source_pixels;

/// Install the texture methods, in the order the context exposes them.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    set_create_texture(o, state.clone());
    set_bind_texture(o, state.clone());
    set_active_texture(o, state.clone());
    set_tex_image(o, state.clone());
    set_tex_parameter(o, state.clone());
    set_generate_mipmap(o, state);
}

fn set_create_texture(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "createTexture",
        native(move |_i, _t, _a| {
            let mut s = state.borrow_mut();
            let id = s.alloc_id();
            s.textures.insert(id, Rc::new(Texture::new()));
            Ok(super::super::gl_object("WebGLTexture", id))
        }),
    );
}

fn set_bind_texture(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "bindTexture",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let id = a.get(1).and_then(object_id);
            let mut s = state.borrow_mut();
            if target != TEXTURE_2D {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            if let Some(id) = id {
                if !s.textures.contains_key(&id) {
                    s.set_error(INVALID_VALUE);
                    return Ok(Value::Undefined);
                }
            }
            let unit = s.active_unit;
            s.bound_textures[unit] = id;
            Ok(Value::Undefined)
        }),
    );
}

fn set_active_texture(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "activeTexture",
        native(move |_i, _t, a| {
            let unit = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let mut s = state.borrow_mut();
            if unit < TEXTURE0 || unit as usize >= TEXTURE0 as usize + TEXTURE_UNITS {
                s.set_error(INVALID_ENUM);
            } else {
                s.active_unit = unit as usize - TEXTURE0 as usize;
            }
            Ok(Value::Undefined)
        }),
    );
}

/// The pixels a `texImage2D` source carries, or `None` when the value is not a
/// source this engine can read.
fn source(value: &Value, canvases: &SharedCanvases, nodes: &dyn NodeAccess) -> Option<(u32, u32, Vec<u8>)> {
    source_pixels(value, canvases, nodes)
}

/// The pixels one `texImage2D` call carries, from a typed array or a source
/// object. `Err` is the error code the call reports.
fn upload(
    a: &[Value],
    canvases: &SharedCanvases,
    nodes: &dyn NodeAccess,
) -> Result<(u32, u32, Vec<u8>), u32> {
    if a.len() >= 9 {
        // `texImage2D(target, level, internalformat, width, height, border,
        // format, type, pixels)`: a typed array.
        let width = a.get(3).map(|v| v.to_number() as u32).unwrap_or(0);
        let height = a.get(4).map(|v| v.to_number() as u32).unwrap_or(0);
        let border = a.get(5).map(|v| v.to_number() as i32).unwrap_or(0);
        let format = a.get(6).map(|v| v.to_number() as u32).unwrap_or(0);
        let kind = a.get(7).map(|v| v.to_number() as u32).unwrap_or(0);
        if border != 0 || format != RGBA || kind != UNSIGNED_BYTE {
            return Err(INVALID_ENUM);
        }
        let Some(bytes) = a.get(8).and_then(floats) else {
            return Err(INVALID_VALUE);
        };
        if bytes.is_empty() {
            return Err(INVALID_VALUE);
        }
        let bytes: Vec<u8> = bytes.iter().map(|b| b.clamp(0.0, 255.0) as u8).collect();
        return Ok((width, height, bytes));
    }
    if a.len() >= 6 {
        // `texImage2D(target, level, internalformat, format, type, source)`: an
        // `ImageData`, a canvas, an image or a bitmap.
        let format = a.get(3).map(|v| v.to_number() as u32).unwrap_or(0);
        let kind = a.get(4).map(|v| v.to_number() as u32).unwrap_or(0);
        if format != RGBA || kind != UNSIGNED_BYTE {
            return Err(INVALID_ENUM);
        }
        return a
            .get(5)
            .and_then(|v| source(v, canvases, nodes))
            .ok_or(INVALID_VALUE);
    }
    Err(INVALID_VALUE)
}

fn set_tex_image(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "texImage2D",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let level = a.get(1).map(|v| v.to_number() as i32).unwrap_or(0);
            let internal = a.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
            // The two handles are cloned before the state is borrowed mutably,
            // because reading a source borrows them too.
            let (canvases, nodes) = {
                let s = state.borrow();
                (s.canvases.clone(), s.nodes.clone())
            };
            let mut s = state.borrow_mut();
            if target != TEXTURE_2D {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            if level < 0 || level as usize >= MAX_MIP_LEVELS {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            if internal != RGBA {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            let Some(id) = s.bound_textures[s.active_unit] else {
                s.set_error(INVALID_OPERATION);
                return Ok(Value::Undefined);
            };
            if s.textures
                .get(&id)
                .is_some_and(|texture| texture.immutable)
            {
                // `texStorage2D` fixed the storage: the level exists and cannot
                // be replaced, which is what an immutable texture means.
                s.set_error(INVALID_OPERATION);
                return Ok(Value::Undefined);
            }
            let (width, height, pixels) = match upload(&a, &canvases, nodes.as_ref()) {
                Ok(uploaded) => uploaded,
                Err(code) => {
                    s.set_error(code);
                    return Ok(Value::Undefined);
                }
            };
            let expected = (width as usize) * (height as usize) * 4;
            if width == 0 || height == 0 || pixels.len() < expected {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            if let Some(texture) = s.textures.get(&id) {
                let mut filled = texture.as_ref().clone();
                // A level above zero must be the size the chain gives it, or
                // sampling it would read the wrong footprint.
                if level > 0 {
                    let (ew, eh) = filled.dims(level as usize);
                    if (ew, eh) != (width, height) {
                        s.set_error(INVALID_VALUE);
                        return Ok(Value::Undefined);
                    }
                }
                filled.store(level as usize, width, height, pixels[..expected].to_vec());
                s.textures.insert(id, Rc::new(filled));
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_tex_parameter(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "texParameteri",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let pname = a.get(1).map(|v| v.to_number() as u32).unwrap_or(0);
            let value = a.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
            let mut s = state.borrow_mut();
            if target != TEXTURE_2D {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            let Some(id) = s.bound_textures[s.active_unit] else {
                s.set_error(INVALID_OPERATION);
                return Ok(Value::Undefined);
            };
            let known = matches!(
                (pname, value),
                (
                    TEXTURE_MIN_FILTER,
                    NEAREST
                        | LINEAR
                        | NEAREST_MIPMAP_NEAREST
                        | LINEAR_MIPMAP_NEAREST
                        | NEAREST_MIPMAP_LINEAR
                        | LINEAR_MIPMAP_LINEAR
                ) | (TEXTURE_MAG_FILTER, NEAREST | LINEAR)
                    | (TEXTURE_WRAP_S, REPEAT | CLAMP_TO_EDGE)
                    | (TEXTURE_WRAP_T, REPEAT | CLAMP_TO_EDGE)
            );
            if !known {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            match s.textures.get(&id) {
                Some(texture) => {
                    let mut changed = texture.as_ref().clone();
                    match pname {
                        TEXTURE_MIN_FILTER => changed.min_filter = value,
                        TEXTURE_MAG_FILTER => changed.mag_filter = value,
                        TEXTURE_WRAP_S => changed.wrap_s = value,
                        _ => changed.wrap_t = value,
                    }
                    s.textures.insert(id, Rc::new(changed));
                }
                None => s.set_error(INVALID_OPERATION),
            }
            Ok(Value::Undefined)
        }),
    );
}

/// `generateMipmap`: build the whole chain from level 0. A texture whose sides
/// are not powers of two has no chain in WebGL 1, so the page gets an error
/// instead of a filter that reads black.
fn set_generate_mipmap(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "generateMipmap",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let mut s = state.borrow_mut();
            if target != TEXTURE_2D {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            let Some(id) = s.bound_textures[s.active_unit] else {
                s.set_error(INVALID_OPERATION);
                return Ok(Value::Undefined);
            };
            match s.textures.get(&id) {
                Some(texture) => {
                    let mut filled = texture.as_ref().clone();
                    if !filled.generate_mips() {
                        s.set_error(INVALID_OPERATION);
                        return Ok(Value::Undefined);
                    }
                    s.textures.insert(id, Rc::new(filled));
                }
                None => s.set_error(INVALID_OPERATION),
            }
            Ok(Value::Undefined)
        }),
    );
}
