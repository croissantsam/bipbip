//! The software rasterizer WebGL draws with: one triangle at a time, sampled at
//! pixel centres, with interpolated varyings, a depth test and the blend state
//! a page asked for.
//!
//! tiny-skia's path filler can paint one colour per path. A fragment shader
//! needs a colour per pixel, so a WebGL triangle is filled here instead: the
//! edge functions give the barycentric weights, the weights interpolate the
//! varyings and the depth, and the caller's closure turns them into a colour.
//! There is no anti-aliasing: WebGL without `antialias` samples one point per
//! pixel, and a page that wants a smoother edge asks for samples.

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
}

impl Default for DrawState {
    fn default() -> Self {
        DrawState {
            blend: false,
            color_mask: [true; 4],
            depth_test: false,
            depth_write: true,
            depth_func: LESS,
        }
    }
}

// The comparison a depth test uses, with the values the WebGL specification
// fixes.
pub const NEVER: u32 = 0x0200;
pub const LESS: u32 = 0x0201;
pub const EQUAL: u32 = 0x0202;
pub const LEQUAL: u32 = 0x0203;
pub const GREATER: u32 = 0x0204;
pub const NOTEQUAL: u32 = 0x0205;
pub const GEQUAL: u32 = 0x0206;
pub const ALWAYS: u32 = 0x0207;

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

    /// Fill one triangle. `shade` receives the interpolated varying values of
    /// the covered pixel and answers its straight RGBA colour.
    ///
    /// A fragment that fails the depth test keeps the pixel it found; one that
    /// passes writes the depth its state asks for, then the colour the blend
    /// state asks for.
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

        let CanvasSurface { pixmap, depth, version } = self;
        let data = pixmap.data_mut();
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
                let w0 = edge(v1.pos, v2.pos, p) * inv;
                let w1 = edge(v2.pos, v0.pos, p) * inv;
                let w2 = edge(v0.pos, v1.pos, p) * inv;
                // The sign of the area decides the winding; both windings are
                // filled, because this context does no face culling.
                if area > 0.0 {
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                } else if w0 > 0.0 || w1 > 0.0 || w2 > 0.0 {
                    continue;
                }

                let z = w0 * v0.depth + w1 * v1.depth + w2 * v2.depth;
                let index = (y as usize) * (w as usize) + x as usize;
                if state.depth_test && !depth_passes(state.depth_func, z, depth[index]) {
                    continue;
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
                    depth[index] = z;
                }
                let src = [
                    clamp_byte(colour[0]),
                    clamp_byte(colour[1]),
                    clamp_byte(colour[2]),
                    clamp_byte(colour[3]),
                ];
                let base = index * 4;
                for channel in 0..4 {
                    if !state.color_mask[channel] {
                        continue;
                    }
                    data[base + channel] = if state.blend {
                        // Both sides are premultiplied, so source-over is
                        // `src + dst * (1 - src_alpha)`.
                        let keep = 255 - u32::from(src[3]);
                        let out = u32::from(src[channel]) * 255 + u32::from(data[base + channel]) * keep;
                        (out / 255).min(255) as u8
                    } else {
                        src[channel]
                    };
                }
                painted = true;
            }
        }

        if painted {
            *version += 1;
        }
    }
}
