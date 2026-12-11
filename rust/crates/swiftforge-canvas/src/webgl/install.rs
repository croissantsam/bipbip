//! The method table a WebGL context exposes, one installer per family: the
//! context state and its queries, the shader and program objects, the buffers
//! and attributes, then the calls that draw.
//!
//! `install` is also the order a page sees, so a property enumeration of the
//! context is the same after the split.

use std::cell::RefCell;
use std::rc::Rc;

use crate::*;

use super::state::GlState;

mod attributes;
mod context_state;
mod drawing;
mod framebuffers;
mod objects;
mod textures;
mod uniform_blocks;
mod webgl2;

/// Install every WebGL method on `o`, family by family, in order. The WebGL 2
/// family is added last, and only to a WebGL 2 context: a WebGL 1 context that
/// answered `createVertexArray` would promise what its dialect cannot use.
pub(super) fn install(o: &mut Object, state: Rc<RefCell<GlState>>) {
    context_state::install(o, state.clone());
    objects::install(o, state.clone());
    attributes::install(o, state.clone());
    textures::install(o, state.clone());
    drawing::install(o, state.clone());
    if state.borrow().webgl2 {
        webgl2::install(o, state);
    }
}
