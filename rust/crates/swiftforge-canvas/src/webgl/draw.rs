//! `drawArrays`/`drawElements`: read the attributes out of the bound buffers,
//! run the vertex shader for each vertex, assemble triangles and rasterise them
//! into the canvas surface. `readPixels` reads the surface back.
//!
//! The vertex shader runs for real: its `gl_Position` decides where a vertex
//! lands, and the varyings it writes are interpolated across the triangle, so
//! the fragment shader runs once per covered pixel with the value that pixel's
//! place in the triangle gives it. The `z` of its position is the depth the
//! test uses when `gl.DEPTH_TEST` is on, and `texture2D` samples the texture a
//! sampler uniform names.

use std::collections::HashMap;
use std::rc::Rc;

use super::shader::{as_vec4, eval, Expr, Parsed};
use super::state::{
    GlState, Texture, INVALID_OPERATION, INVALID_VALUE, TRIANGLES, TRIANGLE_FAN, TRIANGLE_STRIP,
};
use crate::{DrawState, ShadedVertex};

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
            .or_else(|| block_uniform(state, program_id, shader, name))
            .unwrap_or_else(|| vec![0.0]);
        env.insert(name.clone(), value);
    }
    env
}

/// A uniform block member's value, read out of the buffer bound at the binding
/// point the block names. A member is a `vec4`, so std140 gives it four floats
/// at its own 16-byte slot. The read happens at draw time, so a page can change
/// the buffer between two draws and see the change.
fn block_uniform(
    state: &GlState,
    program_id: u32,
    shader: &Parsed,
    name: &str,
) -> Option<Vec<f32>> {
    let block = shader
        .blocks
        .iter()
        .find(|block| block.members.iter().any(|member| member == name))?;
    let index = block.members.iter().position(|member| member == name)?;
    let binding = state
        .block_bindings
        .get(&(program_id, block.name.clone()))
        .copied()
        .unwrap_or(0);
    let buffer_id = state.uniform_buffers.get(&binding).copied()?;
    let buffer = state.buffers.get(&buffer_id)?;
    let at = index * 4;
    let mut value = Vec::with_capacity(4);
    for slot in 0..4 {
        value.push(*buffer.data.get(at + slot).unwrap_or(&0.0));
    }
    Some(value)
}

/// One vertex's inputs: the attributes the program declares, read from the
/// buffers their `vertexAttribPointer` names.
fn vertex_env(
    state: &GlState,
    program_id: u32,
    vertex: &Parsed,
    index: usize,
    instance: usize,
) -> Result<HashMap<String, Vec<f32>>, u32> {
    let mut env = uniform_env(state, program_id, vertex);
    for (slot, name) in vertex.attributes.iter().enumerate() {
        // A declared attribute with no pointer, or one disabled, is a fault the
        // page must see: GL would supply a zero, this engine reports it.
        let attr = state.attr_read().get(slot).copied().unwrap_or_default();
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
        // A divisor of `n` makes one element serve `n` instances, which is how
        // an instanced draw varies a value per instance, not per vertex.
        let element = if attr.divisor > 0 {
            instance / attr.divisor as usize
        } else {
            index
        };
        let base = attr.offset.max(0) as usize / 4 + element * stride;
        if base + size > buffer.data.len() {
            return Err(INVALID_VALUE);
        }
        env.insert(name.clone(), buffer.data[base..base + size].to_vec());
    }
    Ok(env)
}

/// Triangles from a vertex list and the primitive a page asked for, as indices
/// into that list. A count that does not fill a whole triangle is a fault, as
/// the spec says.
fn triangles(mode: u32, count: usize) -> Result<Vec<[usize; 3]>, u32> {
    let mut out = Vec::new();
    match mode {
        TRIANGLES => {
            if count % 3 != 0 {
                return Err(INVALID_OPERATION);
            }
            for i in (0..count).step_by(3) {
                out.push([i, i + 1, i + 2]);
            }
        }
        TRIANGLE_STRIP => {
            if count < 3 {
                return Err(INVALID_OPERATION);
            }
            for i in 0..count - 2 {
                // Every other triangle flips, so the strip keeps one facing.
                if i % 2 == 0 {
                    out.push([i, i + 1, i + 2]);
                } else {
                    out.push([i + 1, i, i + 2]);
                }
            }
        }
        TRIANGLE_FAN => {
            if count < 3 {
                return Err(INVALID_OPERATION);
            }
            for i in 1..count - 1 {
                out.push([0, i, i + 1]);
            }
        }
        _ => return Err(INVALID_OPERATION),
    }
    Ok(out)
}

/// The texture the fragment shader reads through `sampler`: the unit the
/// sampler uniform names, and the texture bound to that unit.
fn sampler_texture(
    state: &GlState,
    program_id: u32,
    sampler: &str,
) -> Option<Rc<Texture>> {
    let unit = state
        .uniforms
        .get(&(program_id, sampler.to_string()))
        .and_then(|values| values.first().copied())
        .unwrap_or(0.0);
    if unit < 0.0 {
        return None;
    }
    let unit = unit as usize;
    let id = state.bound_textures.get(unit).copied().flatten()?;
    state.textures.get(&id).cloned()
}

/// One vertex after the vertex shader: its clip position, the varying values
/// it carries, and where it lands.
struct Vertex {
    shaded: ShadedVertex,
    /// The varying values in declaration order, with their lengths.
    varyings: Vec<Vec<f32>>,
}

/// Run the program over `indices` and paint the triangles it makes. A plain
/// `drawArrays` runs one instance; a WebGL 2 `drawArraysInstanced` runs one per
/// instance, and an attribute with a divisor then reads one element per group
/// of instances instead of one per vertex.
fn run(
    state: &mut GlState,
    mode: u32,
    indices: &[usize],
    instances: usize,
) -> Result<(), (u32, String)> {
    let Some(program_id) = state.current_program else {
        return Err((INVALID_OPERATION, "no program is in use".to_string()));
    };
    let (vertex, fragment, viewport) = {
        let Some(program) = state.programs.get(&program_id) else {
            return Err((INVALID_OPERATION, "no program is in use".to_string()));
        };
        if !program.linked {
            return Err((INVALID_OPERATION, "the program is not linked".to_string()));
        }
        let (Some(vertex), Some(fragment)) = (program.vertex.clone(), program.fragment.clone())
        else {
            return Err((INVALID_OPERATION, "the program has no vertex shader or no fragment shader".to_string()));
        };
        (vertex, fragment, state.viewport)
    };
    let draw_state = DrawState {
        blend: state.blend,
        color_mask: state.color_mask,
        depth_test: state.depth_test,
        depth_write: state.depth_write,
        depth_func: state.depth_func,
        stencil_test: state.stencil_test,
        stencil_func: state.stencil.func,
        stencil_reference: state.stencil.reference,
        stencil_read_mask: state.stencil.read_mask,
        stencil_write_mask: state.stencil.write_mask,
        stencil_fail: state.stencil.fail,
        stencil_depth_fail: state.stencil.depth_fail,
        stencil_depth_pass: state.stencil.depth_pass,
        antialias: state.antialias,
    };

    // One draw call's coverage is accumulated and composited once, over every
    // instance, so a pixel two triangles share is not blended twice.
    let Some(target) = state.target() else {
        // A bound framebuffer with nothing attached is incomplete: GL paints
        // nothing into it, and so does this.
        return Ok(());
    };
    if draw_state.antialias {
        target.borrow_mut().begin_draw();
    }
    let mut result = Ok(());
    for instance in 0..instances.max(1) {
        let call = DrawCall {
            program: program_id,
            vertex: &vertex,
            fragment: &fragment,
            viewport,
            mode,
            indices,
            instance,
            state: &draw_state,
        };
        result = run_instance(state, &call);
        if result.is_err() {
            break;
        }
    }
    if draw_state.antialias {
        target.borrow_mut().end_draw();
    }
    // A framebuffer copies its colour back into the attached texture when it is
    // unbound, so this is the mark that says the copy is needed.
    if let Some(id) = state.bound_framebuffer {
        if let Some(framebuffer) = state.framebuffers.get_mut(&id) {
            framebuffer.dirty = true;
        }
    }
    result
}

/// The parts of a draw call that stay the same across its instances.
struct DrawCall<'a> {
    program: u32,
    vertex: &'a Parsed,
    fragment: &'a Parsed,
    viewport: [i32; 4],
    mode: u32,
    indices: &'a [usize],
    instance: usize,
    state: &'a DrawState,
}

/// Build one instance's vertices, then shade the triangles they make.
fn run_instance(state: &mut GlState, call: &DrawCall<'_>) -> Result<(), (u32, String)> {
    let vertex = call.vertex;
    let program_id = call.program;
    let mut verts: Vec<Vertex> = Vec::with_capacity(call.indices.len());
    for index in call.indices {
        let env = match vertex_env(state, program_id, vertex, *index, call.instance) {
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
        let value = {
            let lookup = |name: &str| env.get(name).cloned();
            let no_sample = |_: &str, _: f32, _: f32| [0.0, 0.0, 0.0, 1.0];
            match eval(expr, &lookup, &no_sample) {
                Ok(v) => as_vec4(&v),
                Err(message) => return Err((INVALID_OPERATION, message)),
            }
        };
        // A vertex at or behind the eye clips the primitive out of the frame.
        // The instance is dropped rather than wrapped, which is what a page
        // drawing off-screen geometry expects.
        let Some(pos) = project(value, call.viewport) else {
            return Ok(());
        };
        let w = value[3];
        let mut varyings = Vec::with_capacity(vertex.varyings.len());
        for name in &vertex.varyings {
            let Some(expr) = vertex.assignment(name) else {
                return Err((
                    INVALID_OPERATION,
                    format!("the varying `{name}` is never written"),
                ));
            };
            let value = {
                let lookup = |name: &str| env.get(name).cloned();
                let no_sample = |_: &str, _: f32, _: f32| [0.0, 0.0, 0.0, 1.0];
                eval(expr, &lookup, &no_sample)
            };
            match value {
                Ok(v) => varyings.push(v),
                Err(message) => return Err((INVALID_OPERATION, message)),
            }
        }
        let mut flat = Vec::with_capacity(varyings.iter().map(Vec::len).sum());
        for v in &varyings {
            flat.extend_from_slice(v);
        }
        verts.push(Vertex {
            shaded: ShadedVertex {
                pos,
                inv_w: 1.0 / w,
                depth: ((value[2] / w) * 0.5 + 0.5).clamp(0.0, 1.0),
                varyings: flat,
            },
            varyings,
        });
    }

    let tris = match triangles(call.mode, verts.len()) {
        Ok(t) => t,
        Err(code) => return Err((code, "the vertex count does not fill the primitive".to_string())),
    };
    if tris.is_empty() {
        return Ok(());
    }

    // The varying layout is the vertex shader's declaration order. A program
    // whose vertices disagree on a length cannot be interpolated.
    let layout: Vec<(String, usize, usize)> = vertex
        .varyings
        .iter()
        .zip(
            verts
                .first()
                .map(|v| v.varyings.iter().map(Vec::len).collect::<Vec<_>>())
                .unwrap_or_default(),
        )
        .scan(0usize, |offset, (name, len)| {
            let at = *offset;
            *offset += len;
            Some((name.clone(), at, len))
        })
        .collect();

    let uniforms = uniform_env(state, program_id, call.fragment);
    let samplers: HashMap<String, Option<Rc<Texture>>> = call
        .fragment
        .uniforms
        .iter()
        .filter(|name| uniform_is_sampler(state, program_id, name))
        .map(|name| (name.clone(), sampler_texture(state, program_id, name)))
        .collect();
    let probe = Probe {
        fragment: call.fragment,
        layout: &layout,
        uniforms: &uniforms,
        samplers: &samplers,
    };

    let mut shade_error: Option<String> = None;
    for tri in &tris {
        let a = &verts[tri[0]].shaded;
        let b = &verts[tri[1]].shaded;
        let c = &verts[tri[2]].shaded;
        // One mip level per triangle and sampler, from the uv the shader asks
        // for at each corner. A draw with no sampler skips the probe.
        let lods = if samplers.is_empty() {
            HashMap::new()
        } else {
            probe.lods(&[a, b, c])
        };
        let mut shade = |weights: &[f32]| -> [f32; 4] {
            let lookup = |name: &str| -> Option<Vec<f32>> {
                if let Some((_, offset, len)) = layout.iter().find(|(n, _, _)| n == name) {
                    let end = (*offset + *len).min(weights.len());
                    return Some(weights[*offset..end].to_vec());
                }
                uniforms.get(name).cloned()
            };
            let sample = |name: &str, u: f32, v: f32| -> [f32; 4] {
                match samplers.get(name) {
                    Some(Some(texture)) => {
                        texture.sample_lod(u, v, lods.get(name).copied().unwrap_or(0.0))
                    }
                    _ => [0.0, 0.0, 0.0, 1.0],
                }
            };
            let Some(expr) = call.fragment.assignment("gl_FragColor") else {
                // The spec leaves the colour undefined here; black is what a
                // GPU usually leaves, and it is visible rather than invisible.
                return [0.0, 0.0, 0.0, 1.0];
            };
            match eval(expr, &lookup, &sample) {
                Ok(v) => {
                    let c = as_vec4(&v);
                    [
                        c[0].clamp(0.0, 1.0),
                        c[1].clamp(0.0, 1.0),
                        c[2].clamp(0.0, 1.0),
                        c[3].clamp(0.0, 1.0),
                    ]
                }
                Err(message) => {
                    shade_error.get_or_insert(message);
                    [0.0, 0.0, 0.0, 1.0]
                }
            }
        };
        let Some(target) = state.target() else {
            return Ok(());
        };
        target
            .borrow_mut()
            .shade_triangle(&[a.clone(), b.clone(), c.clone()], call.state, &mut shade);
    }
    if let Some(message) = shade_error {
        return Err((INVALID_OPERATION, message));
    }
    Ok(())
}

/// What the mip-level probe needs: the fragment shader, where each varying
/// sits in the interpolated weights, the uniforms, and the texture behind each
/// sampler.
struct Probe<'a> {
    fragment: &'a Parsed,
    layout: &'a [(String, usize, usize)],
    uniforms: &'a HashMap<String, Vec<f32>>,
    samplers: &'a HashMap<String, Option<Rc<Texture>>>,
}

impl Probe<'_> {
    /// The mip level each sampler reads for this triangle: the base-2
    /// logarithm of one pixel's footprint in texels. GL takes it from the
    /// fragment's screen-space derivatives; this rasterizer evaluates the
    /// shader once per corner instead and keeps one level for the triangle,
    /// which is exact for an affine draw and close for a perspective one.
    fn lods(&self, tri: &[&ShadedVertex; 3]) -> HashMap<String, f32> {
        let Some(expr) = self.fragment.assignment("gl_FragColor") else {
            return HashMap::new();
        };
        let areas = weight_gradients(tri);
        let corners: Vec<HashMap<String, (f32, f32)>> = tri
            .iter()
            .map(|vertex| self.uv_at(expr, &vertex.varyings))
            .collect();
        let mut lods = HashMap::new();
        for (name, texture) in self.samplers.iter() {
            let Some(texture) = texture else {
                continue;
            };
            let (Some(uv0), Some(uv1), Some(uv2)) = (
                corners[0].get(name),
                corners[1].get(name),
                corners[2].get(name),
            ) else {
                continue;
            };
            let gradient = |axis: usize, dx: bool| -> f32 {
                let g = |i: usize| if dx { areas.0[i] } else { areas.1[i] };
                let value = |uv: &(f32, f32)| if axis == 0 { uv.0 } else { uv.1 };
                value(uv0) * g(0) + value(uv1) * g(1) + value(uv2) * g(2)
            };
            let (w, h) = (texture.width.max(1) as f32, texture.height.max(1) as f32);
            let footprint = (gradient(0, true).abs() * w)
                .max(gradient(1, true).abs() * h)
                .max(gradient(0, false).abs() * w)
                .max(gradient(1, false).abs() * h)
                .max(1e-6);
            lods.insert(name.clone(), footprint.log2().max(0.0));
        }
        lods
    }

    /// The `(u, v)` the shader hands `texture2D` when the pixel carries
    /// `varyings`. The sample itself is not read: only the coordinate is.
    fn uv_at(&self, expr: &Expr, varyings: &[f32]) -> HashMap<String, (f32, f32)> {
        let recorded = HashMap::new();
        let recorded = std::cell::RefCell::new(recorded);
        let lookup = |name: &str| -> Option<Vec<f32>> {
            if let Some((_, offset, len)) = self.layout.iter().find(|(n, _, _)| n == name) {
                let end = (*offset + *len).min(varyings.len());
                return Some(varyings[*offset..end].to_vec());
            }
            self.uniforms.get(name).cloned()
        };
        let sample = |name: &str, u: f32, v: f32| -> [f32; 4] {
            recorded.borrow_mut().insert(name.to_string(), (u, v));
            [0.0, 0.0, 0.0, 1.0]
        };
        if eval(expr, &lookup, &sample).is_err() {
            return HashMap::new();
        }
        recorded.into_inner()
    }
}

/// How each barycentric weight changes across one pixel step: `(d/dx, d/dy)`.
fn weight_gradients(tri: &[&ShadedVertex; 3]) -> ([f32; 3], [f32; 3]) {
    let [a, b, c] = tri;
    let area = (b.pos[0] - a.pos[0]) * (c.pos[1] - a.pos[1])
        - (b.pos[1] - a.pos[1]) * (c.pos[0] - a.pos[0]);
    if area == 0.0 || !area.is_finite() {
        return ([0.0; 3], [0.0; 3]);
    }
    let inv = 1.0 / area;
    (
        [
            -(c.pos[1] - b.pos[1]) * inv,
            -(a.pos[1] - c.pos[1]) * inv,
            -(b.pos[1] - a.pos[1]) * inv,
        ],
        [
            (c.pos[0] - b.pos[0]) * inv,
            (a.pos[0] - c.pos[0]) * inv,
            (b.pos[0] - a.pos[0]) * inv,
        ],
    )
}

/// Whether a uniform of `program` is declared `sampler2D`. The declaration
/// carries the type, and only the type tells a sampler from a float.
fn uniform_is_sampler(state: &GlState, program_id: u32, name: &str) -> bool {
    state
        .programs
        .get(&program_id)
        .map(|program| {
            program
                .vertex
                .iter()
                .chain(program.fragment.iter())
                .any(|stage| stage.samplers.iter().any(|sampler| sampler == name))
        })
        .unwrap_or(false)
}

/// `drawArrays(mode, first, count)`: vertices straight from the bound buffers.
pub(crate) fn draw_arrays(state: &mut GlState, mode: u32, first: i64, count: i64) {
    draw_arrays_n(state, mode, first, count, 1);
}

/// `drawArraysInstanced`: the same draw, once per instance.
pub(crate) fn draw_arrays_instanced(
    state: &mut GlState,
    mode: u32,
    first: i64,
    count: i64,
    instances: i64,
) {
    if instances <= 0 {
        return;
    }
    draw_arrays_n(state, mode, first, count, instances as usize);
}

fn draw_arrays_n(state: &mut GlState, mode: u32, first: i64, count: i64, instances: usize) {
    if first < 0 || count < 0 {
        state.set_error(INVALID_VALUE);
        return;
    }
    let indices: Vec<usize> = (first as usize..first as usize + count as usize).collect();
    match run(state, mode, &indices, instances) {
        Ok(()) => {}
        // The message names what the page did wrong; `getError` carries only a
        // code, so it is dropped here rather than kept in dead state.
        Err((code, _message)) => state.set_error(code),
    }
}

/// `drawElements(mode, count, type, offset)`: indices from the element buffer.
pub(crate) fn draw_elements(state: &mut GlState, mode: u32, count: i64, offset: i64) {
    draw_elements_n(state, mode, count, offset, 1);
}

/// `drawElementsInstanced`: the indexed draw, once per instance.
pub(crate) fn draw_elements_instanced(
    state: &mut GlState,
    mode: u32,
    count: i64,
    offset: i64,
    instances: i64,
) {
    if instances <= 0 {
        return;
    }
    draw_elements_n(state, mode, count, offset, instances as usize);
}

fn draw_elements_n(
    state: &mut GlState,
    mode: u32,
    count: i64,
    offset: i64,
    instances: usize,
) {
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
    match run(state, mode, &indices, instances) {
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
    let (sw, sh, _, pixels) = match state.target() {
        Some(target) => target.borrow().snapshot(),
        // Nothing is attached, so every pixel read back is zero, as from an
        // incomplete framebuffer.
        None => (0, 0, 0, Vec::new()),
    };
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
