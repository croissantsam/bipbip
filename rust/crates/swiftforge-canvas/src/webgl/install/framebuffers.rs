//! Framebuffer objects: an offscreen surface a draw paints into, and the copy
//! back into the texture it is attached to when it is unbound.
//!
//! The colour attachment takes its size and its starting content from the
//! texture level it names, so a page can re-attach a texture it painted before.
//! The surface keeps its own depth and stencil buffers: a page that attaches no
//! depth texture still gets the depth test it asked for, and this subset does
//! not carry a depth attachment at all.
//!
//! The copy back happens on unbind, which is the moment GL says the texture
//! stops being a render target and becomes readable again.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

use super::super::state::*;
use super::super::{gl_object, object_id};

/// Install the framebuffer objects, then the immutable storage a page usually
/// pairs with them.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    set_create(o, state.clone());
    set_bind(o, state.clone());
    set_attach(o, state.clone());
    set_status(o, state.clone());
    set_delete(o, state.clone());
    set_exists(o, state.clone());
    set_tex_storage(o, state);
}

/// Copy a framebuffer's colour back into the level of the texture it is
/// attached to, when a draw changed it since the last copy.
fn flush(s: &mut GlState, id: u32) {
    let (texture_id, level, width, height, pixels) = {
        let Some(framebuffer) = s.framebuffers.get_mut(&id) else {
            return;
        };
        if !framebuffer.dirty {
            return;
        }
        framebuffer.dirty = false;
        let Some(texture_id) = framebuffer.texture else {
            return;
        };
        let Some(surface) = framebuffer.surface.as_ref() else {
            return;
        };
        let (width, height, _, pixels) = surface.borrow().snapshot();
        (texture_id, framebuffer.level, width, height, pixels)
    };
    let Some(texture) = s.textures.get(&texture_id) else {
        return;
    };
    let mut filled = texture.as_ref().clone();
    filled.store(level, width, height, pixels);
    s.textures.insert(texture_id, Rc::new(filled));
}

fn set_create(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "createFramebuffer",
        native(move |_i, _t, _a| {
            let mut s = state.borrow_mut();
            let id = s.alloc_id();
            s.framebuffers.insert(id, Framebuffer::new());
            Ok(gl_object("WebGLFramebuffer", id))
        }),
    );
}

fn set_bind(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "bindFramebuffer",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let next = a.get(1).and_then(object_id);
            let mut s = state.borrow_mut();
            if target != FRAMEBUFFER {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            if let Some(id) = next {
                if !s.framebuffers.contains_key(&id) {
                    s.set_error(INVALID_OPERATION);
                    return Ok(Value::Undefined);
                }
            }
            let leaving = s.bound_framebuffer;
            if leaving != next {
                if let Some(id) = leaving {
                    flush(&mut s, id);
                }
                s.bound_framebuffer = next;
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_attach(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "framebufferTexture2D",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let attachment = a.get(1).map(|v| v.to_number() as u32).unwrap_or(0);
            let textarget = a.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
            let texture_id = a.get(3).and_then(object_id);
            let level = a.get(4).map(|v| v.to_number() as i64).unwrap_or(0);
            let mut s = state.borrow_mut();
            if target != FRAMEBUFFER || textarget != TEXTURE_2D {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            if attachment != COLOR_ATTACHMENT0 {
                // A depth or stencil attachment is not carried: the surface
                // keeps its own buffers, and the page is told rather than
                // given an attachment that changes nothing.
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            let Some(framebuffer_id) = s.bound_framebuffer else {
                s.set_error(INVALID_OPERATION);
                return Ok(Value::Undefined);
            };
            if level < 0 {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            let Some(texture_id) = texture_id else {
                // `null` detaches, which leaves the framebuffer incomplete.
                if let Some(framebuffer) = s.framebuffers.get_mut(&framebuffer_id) {
                    framebuffer.surface = None;
                    framebuffer.texture = None;
                    framebuffer.dirty = false;
                }
                return Ok(Value::Undefined);
            };
            let Some(texture) = s.textures.get(&texture_id).cloned() else {
                s.set_error(INVALID_OPERATION);
                return Ok(Value::Undefined);
            };
            let level = level as usize;
            let (width, height) = texture.dims(level);
            if width == 0 || height == 0 || texture.level_pixels(level).is_none() {
                // A level the page never stored has no size to attach. A page
                // that wants one calls `texStorage2D` or `texImage2D` first.
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            let mut surface = CanvasSurface::new(width, height);
            if let Some(pixels) = texture.level_pixels(level) {
                surface.put_rgba(width, height, pixels);
            }
            if let Some(framebuffer) = s.framebuffers.get_mut(&framebuffer_id) {
                framebuffer.surface = Some(Rc::new(RefCell::new(surface)));
                framebuffer.texture = Some(texture_id);
                framebuffer.level = level;
                framebuffer.dirty = false;
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_status(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "checkFramebufferStatus",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let mut s = state.borrow_mut();
            if target != FRAMEBUFFER {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Number(0.0));
            }
            let complete = s
                .bound_framebuffer
                .and_then(|id| s.framebuffers.get(&id))
                .is_some_and(|framebuffer| framebuffer.surface.is_some());
            Ok(Value::Number(f64::from(if complete {
                FRAMEBUFFER_COMPLETE
            } else {
                FRAMEBUFFER_INCOMPLETE_ATTACHMENT
            })))
        }),
    );
}

fn set_delete(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "deleteFramebuffer",
        native(move |_i, _t, a| {
            let Some(id) = a.first().and_then(object_id) else {
                return Ok(Value::Undefined);
            };
            let mut s = state.borrow_mut();
            // A deleted framebuffer that was bound is unbound, which is what
            // GL does with the default framebuffer left in its place.
            s.framebuffers.remove(&id);
            if s.bound_framebuffer == Some(id) {
                s.bound_framebuffer = None;
            }
            Ok(Value::Undefined)
        }),
    );
}

fn set_exists(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "isFramebuffer",
        native(move |_i, _t, a| {
            let Some(id) = a.first().and_then(object_id) else {
                return Ok(Value::Bool(false));
            };
            Ok(Value::Bool(state.borrow().framebuffers.contains_key(&id)))
        }),
    );
}

/// `texStorage2D(target, levels, internalformat, width, height)`: fix the whole
/// storage at once, so every level up to `levels` exists and reads black until
/// a framebuffer writes it. `RGBA8` is the only internal format this subset
/// stores, and it says so instead of pretending.
fn set_tex_storage(o: &mut Object, state: Rc<RefCell<GlState>>) {
    o.set(
        "texStorage2D",
        native(move |_i, _t, a| {
            let target = a.first().map(|v| v.to_number() as u32).unwrap_or(0);
            let levels = a.get(1).map(|v| v.to_number() as i64).unwrap_or(0);
            let internalformat = a.get(2).map(|v| v.to_number() as u32).unwrap_or(0);
            let width = a.get(3).map(|v| v.to_number() as i64).unwrap_or(0);
            let height = a.get(4).map(|v| v.to_number() as i64).unwrap_or(0);
            let mut s = state.borrow_mut();
            if target != TEXTURE_2D || internalformat != RGBA8 {
                s.set_error(INVALID_ENUM);
                return Ok(Value::Undefined);
            }
            if levels < 1 || width < 1 || height < 1 {
                s.set_error(INVALID_VALUE);
                return Ok(Value::Undefined);
            }
            let Some(id) = s.bound_textures[s.active_unit] else {
                s.set_error(INVALID_OPERATION);
                return Ok(Value::Undefined);
            };
            let Some(texture) = s.textures.get(&id) else {
                s.set_error(INVALID_OPERATION);
                return Ok(Value::Undefined);
            };
            let mut storage = texture.as_ref().clone();
            storage.storage(levels as usize, width as u32, height as u32);
            s.textures.insert(id, Rc::new(storage));
            Ok(Value::Undefined)
        }),
    );
}
