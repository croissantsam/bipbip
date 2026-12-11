//! The software rasterizer WebGL draws with: one triangle at a time, sampled at
//! pixel centres, with interpolated varyings, the stencil test, a depth test
//! and the blend state a page asked for.
//!
//! tiny-skia's path filler can paint one colour per path. A fragment shader
//! needs a colour per pixel, so a WebGL triangle is filled here instead: the
//! edge functions give the barycentric weights, the weights interpolate the
//! varyings and the depth, and the caller's closure turns them into a colour.
//!
//! Anti-aliasing is coverage, not samples on the page: `antialias` on runs four
//! sample points per pixel and paints the fraction of them the triangle covers,
//! which is what a four-sample buffer resolves to. With `antialias` off the
//! rasterizer samples the pixel centre only, and a stepped edge is the honest
//! result.

use crate::CanvasSurface;

/// One vertex after the vertex shader: where it lands in surface pixels, how
/// far away it is, and the varying values it carries.
///
/// `inv_w` is `1 / gl_Position.w`, which is what makes the interpolation
/// perspective-correct. `depth` is the window-space `z` in `[0, 1]`.
#[derive(Clone, Debug, Default)]
pub struct ShadedVertex {
    pub pos: [f32; 2],
    pub inv_w: f32,
    pub depth: f32,
    /// The program's varyings, in declaration order, flattened.
    pub varyings: Vec<f32>,
}

/// The raster state one draw runs with.
#[derive(Clone, Copy, Debug)]
pub struct DrawState {
    pub blend: bool,
    pub color_mask: [bool; 4],
    pub depth_test: bool,
    pub depth_write: bool,
    /// One of the `DEPTH_FUNC` values below.
    pub depth_func: u32,
    pub stencil_test: bool,
    /// One of the `DEPTH_FUNC` values below: the stencil test's comparison.
    pub stencil_func: u32,
    pub stencil_reference: i32,
    pub stencil_read_mask: u32,
    pub stencil_write_mask: u32,
    /// One of the `KEEP`/`ZERO`/`REPLACE`/`INCR`/`DECR`/`INVERT` operations
    /// below, for the three outcomes of the tests.
    pub stencil_fail: u32,
    pub stencil_depth_fail: u32,
    pub stencil_depth_pass: u32,
    /// Whether a covered pixel keeps a fractional edge.
    pub antialias: bool,
}

impl Default for DrawState {
    fn default() -> Self {
        DrawState {
            blend: false,
            color_mask: [true; 4],
            depth_test: false,
            depth_write: true,
            depth_func: LESS,
            stencil_test: false,
            stencil_func: ALWAYS,
            stencil_reference: 0,
            stencil_read_mask: u32::MAX,
            stencil_write_mask: u32::MAX,
            stencil_fail: STENCIL_KEEP,
            stencil_depth_fail: STENCIL_KEEP,
            stencil_depth_pass: STENCIL_KEEP,
            antialias: true,
        }
    }
}

// The comparison a depth test uses, with the values the WebGL specification
// fixes. The stencil test compares with the same eight values.
pub const NEVER: u32 = 0x0200;
pub const LESS: u32 = 0x0201;
pub const EQUAL: u32 = 0x0202;
pub const LEQUAL: u32 = 0x0203;
pub const GREATER: u32 = 0x0204;
pub const NOTEQUAL: u32 = 0x0205;
pub const GEQUAL: u32 = 0x0206;
pub const ALWAYS: u32 = 0x0207;

// The stencil operations, with the values the specification fixes.
pub const STENCIL_KEEP: u32 = 0x1E00;
pub const STENCIL_ZERO: u32 = 0;
pub const STENCIL_REPLACE: u32 = 0x1E01;
pub const STENCIL_INCR: u32 = 0x1E02;
pub const STENCIL_DECR: u32 = 0x1E03;
pub const STENCIL_INVERT: u32 = 0x150A;
pub const STENCIL_INCR_WRAP: u32 = 0x8507;
pub const STENCIL_DECR_WRAP: u32 = 0x8508;

/// The four sample points of a pixel, in a rotated grid so a straight edge at
/// any angle gets a coverage close to its real area.
const SAMPLES: [(f32, f32); 4] = [
    (0.375, 0.125),
    (0.875, 0.375),
    (0.625, 0.875),
    (0.125, 0.625),
];

/// Whether an incoming fragment survives the depth test against `stored`.
pub fn depth_passes(func: u32, incoming: f32, stored: f32) -> bool {
    match func {
        NEVER => false,
        LESS => incoming < stored,
        EQUAL => incoming == stored,
        LEQUAL => incoming <= stored,
        GREATER => incoming > stored,
        NOTEQUAL => incoming != stored,
        GEQUAL => incoming >= stored,
        ALWAYS => true,
        // An unknown comparison is not a reason to paint: the draw call that
        // set it reports `INVALID_ENUM` before it gets here.
        _ => false,
    }
}

/// Whether the stencil test passes, with both sides already masked.
fn stencil_passes(func: u32, reference: i32, stored: i32) -> bool {
    match func {
        NEVER => false,
        LESS => reference < stored,
        EQUAL => reference == stored,
        LEQUAL => reference <= stored,
        GREATER => reference > stored,
        NOTEQUAL => reference != stored,
        GEQUAL => reference >= stored,
        ALWAYS => true,
        _ => false,
    }
}

/// The stencil value an operation writes, before the write mask is applied.
fn stencil_next(op: u32, current: u8, reference: u8) -> u8 {
    match op {
        STENCIL_ZERO => 0,
        STENCIL_REPLACE => reference,
        STENCIL_INCR => current.saturating_add(1),
        STENCIL_DECR => current.saturating_sub(1),
        STENCIL_INVERT => !current,
        STENCIL_INCR_WRAP => current.wrapping_add(1),
        STENCIL_DECR_WRAP => current.wrapping_sub(1),
        // `STENCIL_KEEP`, and an operation the page never set.
        _ => current,
    }
}

/// Apply one stencil operation, honouring the write mask: the bits the mask
/// clears keep what the buffer already held.
fn stencil_apply(op: u32, current: u8, reference: u8, mask: u8) -> u8 {
    (stencil_next(op, current, reference) & mask) | (current & !mask)
}

/// The signed area of `a b p`, which is also twice the area of the triangle
/// `a b c` when `p` is `c`.
fn edge(a: [f32; 2], b: [f32; 2], p: [f32; 2]) -> f32 {
    (b[0] - a[0]) * (p[1] - a[1]) - (b[1] - a[1]) * (p[0] - a[0])
}

fn clamp_byte(v: f32) -> u8 {
    (v.clamp(0.0, 1.0) * 255.0).round() as u8
}

impl CanvasSurface {
    /// Clear the depth buffer, which is what `gl.clear(DEPTH_BUFFER_BIT)`
    /// does. The colour pixels stay as they were.
    pub fn clear_depth(&mut self, value: f32) {
        let value = if value.is_finite() { value.clamp(0.0, 1.0) } else { 1.0 };
        self.depth.fill(value);
    }

    /// Clear the stencil buffer, which is what `gl.clear(STENCIL_BUFFER_BIT)`
    /// does.
    pub fn clear_stencil(&mut self, value: i32) {
        let value = value.clamp(0, 255) as u8;
        self.stencil.fill(value);
    }

    /// Fill one triangle. `shade` receives the interpolated varying values of
    /// the covered pixel and answers its straight RGBA colour.
    ///
    /// The stencil test runs first, then the depth test, as GL orders them. A
    /// fragment that fails either runs the operation its state names and
    /// leaves the colour alone.
    pub fn shade_triangle(
        &mut self,
        tri: &[ShadedVertex; 3],
        state: &DrawState,
        shade: &mut dyn FnMut(&[f32]) -> [f32; 4],
    ) {
        let [v0, v1, v2] = tri;
        let area = edge(v0.pos, v1.pos, v2.pos);
        if area == 0.0 || !area.is_finite() {
            return;
        }
        let (w, h) = (self.pixmap.width() as i32, self.pixmap.height() as i32);
        let min_x = v0.pos[0].min(v1.pos[0]).min(v2.pos[0]).floor().max(0.0) as i32;
        let max_x = v0.pos[0].max(v1.pos[0]).max(v2.pos[0]).ceil().min(w as f32) as i32;
        let min_y = v0.pos[1].min(v1.pos[1]).min(v2.pos[1]).floor().max(0.0) as i32;
        let max_y = v0.pos[1].max(v1.pos[1]).max(v2.pos[1]).ceil().min(h as f32) as i32;
        if min_x >= max_x || min_y >= max_y {
            return;
        }

        let inv = 1.0 / area;
        let varying_count = v0.varyings.len();
        if v1.varyings.len() != varying_count || v2.varyings.len() != varying_count {
            return;
        }
        let mut weights = vec![0.0f32; varying_count];
        let mut painted = false;

        for y in min_y..max_y {
            for x in min_x..max_x {
                let p = [x as f32 + 0.5, y as f32 + 0.5];
                // Dividing by the signed area normalises the sign, so a
                // covered pixel has three non-negative weights whichever way
                // the triangle winds. Both windings are filled: this context
                // does no face culling.
                let w0 = edge(v1.pos, v2.pos, p) * inv;
                let w1 = edge(v2.pos, v0.pos, p) * inv;
                let w2 = edge(v0.pos, v1.pos, p) * inv;
                let coverage = if state.antialias {
                    let mut hits = 0u32;
                    for (ox, oy) in SAMPLES {
                        let q = [x as f32 + ox, y as f32 + oy];
                        if edge(v1.pos, v2.pos, q) * inv >= 0.0
                            && edge(v2.pos, v0.pos, q) * inv >= 0.0
                            && edge(v0.pos, v1.pos, q) * inv >= 0.0
                        {
                            hits += 1;
                        }
                    }
                    hits as f32 / SAMPLES.len() as f32
                } else if w0 >= 0.0 && w1 >= 0.0 && w2 >= 0.0 {
                    1.0
                } else {
                    0.0
                };
                if coverage == 0.0 {
                    continue;
                }

                let index = (y as usize) * (w as usize) + x as usize;
                let z = w0 * v0.depth + w1 * v1.depth + w2 * v2.depth;

                // The stencil test runs before the depth test, as GL orders
                // them. A value outside `[0, 255]` cannot be stored, so the
                // reference and the buffer are both clamped first.
                if state.stencil_test {
                    let reference = state.stencil_reference.clamp(0, 255) as u8;
                    let current = self.stencil[index];
                    let read = state.stencil_read_mask.clamp(0, 255) as u8;
                    let passes = stencil_passes(
                        state.stencil_func,
                        i32::from(reference & read),
                        i32::from(current & read),
                    );
                    if !passes {
                        let write = state.stencil_write_mask.clamp(0, 255) as u8;
                        self.stencil[index] =
                            stencil_apply(state.stencil_fail, current, reference, write);
                        continue;
                    }
                }

                // A GPU keeps one depth per sample, so two triangles that meet
                // on a pixel's samples both pass. This context keeps one depth
                // per pixel, so a coplanar fragment from the same draw would
                // fail `LESS` against the depth it just wrote: it is let
                // through while the pixel is not yet covered whole, which is
                // what the per-sample test would have done.
                let coplanar = state.antialias
                    && self.cover.get(index).is_some_and(|cover| *cover > 0)
                    && (z - self.depth[index]).abs() < 1e-6;
                if state.depth_test
                    && !coplanar
                    && !depth_passes(state.depth_func, z, self.depth[index])
                {
                    if state.stencil_test {
                        let reference = state.stencil_reference.clamp(0, 255) as u8;
                        let write = state.stencil_write_mask.clamp(0, 255) as u8;
                        let current = self.stencil[index];
                        self.stencil[index] =
                            stencil_apply(state.stencil_depth_fail, current, reference, write);
                    }
                    continue;
                }
                if state.stencil_test {
                    let reference = state.stencil_reference.clamp(0, 255) as u8;
                    let write = state.stencil_write_mask.clamp(0, 255) as u8;
                    let current = self.stencil[index];
                    self.stencil[index] =
                        stencil_apply(state.stencil_depth_pass, current, reference, write);
                }

                // Perspective-correct interpolation: divide the sum of
                // `weight * value / w` by the sum of `weight / w`.
                let perspective = w0 * v0.inv_w + w1 * v1.inv_w + w2 * v2.inv_w;
                if perspective.abs() > f32::EPSILON {
                    for k in 0..varying_count {
                        weights[k] = (w0 * v0.inv_w * v0.varyings[k]
                            + w1 * v1.inv_w * v1.varyings[k]
                            + w2 * v2.inv_w * v2.varyings[k])
                            / perspective;
                    }
                } else {
                    for (k, slot) in weights.iter_mut().enumerate() {
                        *slot = w0 * v0.varyings[k]
                            + w1 * v1.varyings[k]
                            + w2 * v2.varyings[k];
                    }
                }

                let colour = shade(&weights);
                if state.depth_write {
                    self.depth[index] = z;
                }
                let src = [
                    clamp_byte(colour[0]),
                    clamp_byte(colour[1]),
                    clamp_byte(colour[2]),
                    clamp_byte(colour[3]),
                ];
                if state.antialias {
                    // The draw's coverage is composited once it ends, so two
                    // triangles that meet on a pixel do not blend the pixel
                    // twice: each one covers its own part of it.
                    self.accumulate(index, src, coverage, state.color_mask);
                } else {
                    // No antialiasing: the fragment replaces every channel the
                    // colour mask leaves on, as a GPU without samples does.
                    let base = index * 4;
                    let src_alpha = f32::from(src[3]) / 255.0;
                    for channel in 0..4 {
                        if !state.color_mask[channel] {
                            continue;
                        }
                        let dst = f32::from(self.pixmap.data()[base + channel]);
                        let value = if state.blend {
                            // Both sides are premultiplied, so source-over is
                            // `src + dst * (1 - src_alpha)`.
                            f32::from(src[channel]) + dst * (1.0 - src_alpha)
                        } else {
                            f32::from(src[channel])
                        };
                        self.pixmap.data_mut()[base + channel] =
                            value.round().clamp(0.0, 255.0) as u8;
                    }
                }
                painted = true;
            }
        }

        if painted && !state.antialias {
            self.version += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The stencil operations, checked on one byte: each one does what the
    /// specification says, and the write mask keeps the bits it clears.
    #[test]
    fn the_stencil_operations_follow_the_specification() {
        assert_eq!(stencil_apply(STENCIL_KEEP, 7, 3, 255), 7);
        assert_eq!(stencil_apply(STENCIL_ZERO, 7, 3, 255), 0);
        assert_eq!(stencil_apply(STENCIL_REPLACE, 7, 3, 255), 3);
        assert_eq!(stencil_apply(STENCIL_INCR, 7, 3, 255), 8);
        assert_eq!(stencil_apply(STENCIL_DECR, 7, 3, 255), 6);
        assert_eq!(stencil_apply(STENCIL_INVERT, 7, 3, 255), 248);
        assert_eq!(stencil_apply(STENCIL_INCR_WRAP, 255, 3, 255), 0);
        assert_eq!(stencil_apply(STENCIL_DECR_WRAP, 0, 3, 255), 255);
        // A saturating increment stops at 255 instead of wrapping.
        assert_eq!(stencil_apply(STENCIL_INCR, 255, 3, 255), 255);
        // The write mask keeps the bits the page masked out.
        assert_eq!(stencil_apply(STENCIL_REPLACE, 0xF0, 0x0F, 0x0F), 0xFF);
        assert_eq!(stencil_apply(STENCIL_ZERO, 0xF0, 0, 0x0F), 0xF0);
    }

    /// The eight comparisons, read as signed bytes on both sides.
    #[test]
    fn the_stencil_comparisons_are_the_eight_depth_ones() {
        assert!(stencil_passes(ALWAYS, 5, 9));
        assert!(!stencil_passes(NEVER, 5, 9));
        assert!(stencil_passes(LESS, 5, 9));
        assert!(!stencil_passes(GREATER, 5, 9));
        assert!(stencil_passes(EQUAL, 9, 9));
        assert!(stencil_passes(NOTEQUAL, 5, 9));
        assert!(stencil_passes(LEQUAL, 9, 9));
        assert!(stencil_passes(GEQUAL, 9, 9));
    }
}
