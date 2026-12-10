//! `drawArrays`/`drawElements`: read the attributes out of the bound buffers,
//! run the vertex shader for each vertex, assemble triangles and fill them in
//! the canvas surface. `readPixels` reads the surface back.
//!
//! The vertex shader runs for real: its `gl_Position` decides where a vertex
//! lands. The fragment shader runs once per triangle with the program's
//! uniforms, because this subset has no varyings — a flat colour is what a
//! shader without varyings produces anyway. A page that needs an interpolated
//! colour declares a varying, and the compile step refuses it by name.

use std::collections::HashMap;

use super::shader::{as_vec4, eval, Parsed};
use super::state::{GlState, INVALID_OPERATION, INVALID_VALUE, TRIANGLES, TRIANGLE_FAN, TRIANGLE_STRIP};

/// The screen-space position of one vertex, or `None` when it is behind the eye.
fn project(clip: [f32; 4], viewport: [i32; 4]) -> Option<[f32; 2]> {
    if clip[3] <= 0.0 {
        return None;
    }
    let ndc_x = clip[0] / clip[3];
    let ndc_y = clip[1] / clip[3];
    let [vx, vy, vw, vh] = viewport;
    Some([
        vx as f32 + (ndc_x * 0.5 + 0.5) * vw as f32,
        vy as f32 + (1.0 - (ndc_y * 0.5 + 0.5)) * vh as f32,
    ])
}

/// The uniforms of `program`, with an unset one as zeros, as GLSL defines.
fn uniform_env(state: &GlState, program_id: u32, shader: &Parsed) -> HashMap<String, Vec<f32>> {
    let mut env = HashMap::new();
    for name in &shader.uniforms {
        // An unset uniform is zeros. One number broadcasts, so it is zeros
        // whatever the declared type was.
        let value = state
            .uniforms
            .get(&(program_id, name.clone()))
            .cloned()
            .unwrap_or_else(|| vec![0.0]);
        env.insert(name.clone(), value);
    }
    env
}

/// One vertex's inputs: the attributes the program declares, read from the
/// buffers their `vertexAttribPointer` names.
fn vertex_env(
    state: &GlState,
    program_id: u32,
    vertex: &Parsed,
    index: usize,
) -> Result<HashMap<String, Vec<f32>>, u32> {
    let mut env = uniform_env(state, program_id, vertex);
    for (slot, name) in vertex.attributes.iter().enumerate() {
        // A declared attribute with no pointer, or one disabled, is a fault the
        // page must see: GL would supply a zero, this engine reports it.
        let attr = state.attrs.get(slot).copied().unwrap_or_default();
        let Some(buffer_id) = attr.buffer else {
            return Err(INVALID_OPERATION);
        };
        if !attr.enabled {
            return Err(INVALID_OPERATION);
        }
        let Some(buffer) = state.buffers.get(&buffer_id) else {
            return Err(INVALID_OPERATION);
        };
        let size = attr.size.max(1) as usize;
        let stride = if attr.stride > 0 {
            attr.stride as usize / 4
        } else {
            size
        };
        let base = attr.offset.max(0) as usize / 4 + index * stride;
        if base + size > buffer.data.len() {
            return Err(INVALID_VALUE);
        }
        env.insert(name.clone(), buffer.data[base..base + size].to_vec());
    }
    Ok(env)
}

/// The colour the fragment shader produces, clamped to what a pixel can hold.
fn fragment_colour(state: &GlState, program_id: u32) -> [f32; 4] {
    let Some(program) = state.programs.get(&program_id) else {
        return [0.0, 0.0, 0.0, 1.0];
    };
    let Some(fragment) = program.fragment.as_ref() else {
        return [0.0, 0.0, 0.0, 1.0];
    };
    let env = uniform_env(state, program_id, fragment);
    let Some(expr) = fragment.assignment("gl_FragColor") else {
        // The spec leaves the colour undefined here; black is what a GPU
        // usually leaves, and it is visible rather than invisible.
        return [0.0, 0.0, 0.0, 1.0];
    };
    match eval(expr, &env) {
        Ok(v) => {
            let c = as_vec4(&v);
            [
                c[0].clamp(0.0, 1.0),
                c[1].clamp(0.0, 1.0),
                c[2].clamp(0.0, 1.0),
                c[3].clamp(0.0, 1.0),
            ]
        }
        Err(_) => [0.0, 0.0, 0.0, 1.0],
    }
}

/// Triangles from a vertex list and the primitive a page asked for. A count
/// that does not fill a whole triangle is a fault, as the spec says.
fn triangles(mode: u32, verts: &[[f32; 2]], count: usize) -> Result<Vec<[[f32; 2]; 3]>, u32> {
    let mut out = Vec::new();
    match mode {
        TRIANGLES => {
            if count % 3 != 0 {
                return Err(INVALID_OPERATION);
            }
            for i in (0..count).step_by(3) {
                out.push([verts[i], verts[i + 1], verts[i + 2]]);
            }
        }
        TRIANGLE_STRIP => {
            if count < 3 {
                return Err(INVALID_OPERATION);
            }
            for i in 0..count - 2 {
                // Every other triangle flips, so the strip keeps one facing.
                if i % 2 == 0 {
                    out.push([verts[i], verts[i + 1], verts[i + 2]]);
                } else {
                    out.push([verts[i + 1], verts[i], verts[i + 2]]);
                }
            }
        }
        TRIANGLE_FAN => {
            if count < 3 {
                return Err(INVALID_OPERATION);
            }
            for i in 1..count - 1 {
                out.push([verts[0], verts[i], verts[i + 1]]);
            }
        }
        _ => return Err(INVALID_OPERATION),
    }
    Ok(out)
}

/// Run the program over `indices` and paint the triangles it makes.
fn run(
    state: &mut GlState,
    mode: u32,
    indices: &[usize],
) -> Result<(), (u32, String)> {
    let Some(program_id) = state.current_program else {
        return Err((INVALID_OPERATION, "no program is in use".to_string()));
    };
    let (vertex, viewport) = {
        let Some(program) = state.programs.get(&program_id) else {
            return Err((INVALID_OPERATION, "no program is in use".to_string()));
        };
        if !program.linked {
            return Err((INVALID_OPERATION, "the program is not linked".to_string()));
        }
        let Some(vertex) = program.vertex.clone() else {
            return Err((INVALID_OPERATION, "the program has no vertex shader".to_string()));
        };
        (vertex, state.viewport)
    };

    let mut verts = Vec::with_capacity(indices.len());
    for index in indices {
        let env = match vertex_env(state, program_id, &vertex, *index) {
            Ok(env) => env,
            Err(code) => {
                return Err((
                    code,
                    "an attribute the vertex shader declares has no buffer, is disabled, or is too short"
                        .to_string(),
                ))
            }
        };
        let Some(expr) = vertex.assignment("gl_Position") else {
            return Err((INVALID_OPERATION, "gl_Position is never written".to_string()));
        };
        let value = match eval(expr, &env) {
            Ok(v) => as_vec4(&v),
            Err(message) => return Err((INVALID_OPERATION, message)),
        };
        match project(value, viewport) {
            Some(p) => verts.push(p),
            // A vertex behind the eye clips the triangle out of the frame. The
            // whole primitive is dropped rather than wrapped, which is what a
            // page drawing off-screen geometry expects.
            None => return Ok(()),
        }
    }

    let tris = match triangles(mode, &verts, verts.len()) {
        Ok(t) => t,
        Err(code) => return Err((code, "the vertex count does not fill the primitive".to_string())),
    };
    if tris.is_empty() {
        return Ok(());
    }
    let colour = fragment_colour(state, program_id);
    let (blend, mask) = (state.blend, state.color_mask);
    state.surface.borrow_mut().paint_triangles(&tris, colour, blend, mask);
    Ok(())
}

/// `drawArrays(mode, first, count)`: vertices straight from the bound buffers.
pub(crate) fn draw_arrays(state: &mut GlState, mode: u32, first: i64, count: i64) {
    if first < 0 || count < 0 {
        state.set_error(INVALID_VALUE);
        return;
    }
    let indices: Vec<usize> = (first as usize..first as usize + count as usize).collect();
    match run(state, mode, &indices) {
        Ok(()) => {}
        // The message names what the page did wrong; `getError` carries only a
        // code, so it is dropped here rather than kept in dead state.
        Err((code, _message)) => state.set_error(code),
    }
}

/// `drawElements(mode, count, type, offset)`: indices from the element buffer.
pub(crate) fn draw_elements(state: &mut GlState, mode: u32, count: i64, offset: i64) {
    if count < 0 || offset < 0 {
        state.set_error(INVALID_VALUE);
        return;
    }
    let Some(buffer_id) = state.element_buffer else {
        state.set_error(INVALID_OPERATION);
        return;
    };
    let Some(buffer) = state.buffers.get(&buffer_id) else {
        state.set_error(INVALID_OPERATION);
        return;
    };
    let start = offset as usize / 4;
    let end = start + count as usize;
    if end > buffer.data.len() {
        state.set_error(INVALID_OPERATION);
        return;
    }
    let indices: Vec<usize> = buffer.data[start..end]
        .iter()
        .map(|v| *v as usize)
        .collect();
    match run(state, mode, &indices) {
        Ok(()) => {}
        Err((code, _message)) => state.set_error(code),
    }
}

/// `readPixels`: straight RGBA out of the drawing buffer. GL reads bottom-up,
/// so the caller's `y` counts from the bottom of the canvas.
pub(crate) fn read_pixels(
    state: &mut GlState,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
    format: u32,
    kind: u32,
) -> Option<Vec<u8>> {
    use super::state::{RGBA, UNSIGNED_BYTE};
    if format != RGBA || kind != UNSIGNED_BYTE {
        state.set_error(super::state::INVALID_ENUM);
        return None;
    }
    if width < 0 || height < 0 {
        state.set_error(INVALID_VALUE);
        return None;
    }
    let (sw, sh, _, pixels) = state.surface.borrow().snapshot();
    let mut out = vec![0u8; (width as usize) * (height as usize) * 4];
    for row in 0..height as usize {
        // GL's row 0 is the bottom of the frame.
        let src_y = sh as i64 - 1 - (y as i64 + row as i64);
        if src_y < 0 || src_y >= sh as i64 {
            continue;
        }
        for col in 0..width as usize {
            let src_x = x as i64 + col as i64;
            if src_x < 0 || src_x >= sw as i64 {
                continue;
            }
            let src = (src_y as usize * sw as usize + src_x as usize) * 4;
            let dst = (row * width as usize + col) * 4;
            out[dst..dst + 4].copy_from_slice(&pixels[src..src + 4]);
        }
    }
    Some(out)
}
