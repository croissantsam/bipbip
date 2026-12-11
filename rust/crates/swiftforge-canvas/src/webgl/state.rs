//! The state one WebGL context holds: its drawing buffer, the GL state a page
//! sets, and the objects it creates (shaders, programs, buffers).
//!
//! The state lives in Rust, not in JS properties, so `getParameter` answers the
//! value a page set and `drawArrays` reads the same buffer `bufferData` filled.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::shader::Parsed;
use crate::{CanvasSurface, NodeAccess, SharedCanvases};

// The constants below are the values the WebGL specification fixes. A page
// reads them off the context object.
pub(crate) const COLOR_BUFFER_BIT: u32 = 0x0000_4000;
pub(crate) const DEPTH_BUFFER_BIT: u32 = 0x0000_0100;
pub(crate) const STENCIL_BUFFER_BIT: u32 = 0x0000_0400;
pub(crate) const DEPTH_TEST: u32 = 0x0B71;
pub(crate) const BLEND: u32 = 0x0BE2;
pub(crate) const VERSION: u32 = 0x1F02;
pub(crate) const VENDOR: u32 = 0x1F00;
pub(crate) const RENDERER: u32 = 0x1F01;
pub(crate) const SHADING_LANGUAGE_VERSION: u32 = 0x8B8C;
pub(crate) const MAX_TEXTURE_SIZE: u32 = 0x0D33;
pub(crate) const MAX_VIEWPORT_DIMS: u32 = 0x0D3A;
pub(crate) const COLOR_CLEAR_VALUE: u32 = 0x0C22;
pub(crate) const COLOR_WRITEMASK: u32 = 0x0C23;
pub(crate) const VIEWPORT: u32 = 0x0BA2;
pub(crate) const ARRAY_BUFFER: u32 = 0x8892;
pub(crate) const ELEMENT_ARRAY_BUFFER: u32 = 0x8893;
pub(crate) const STATIC_DRAW: u32 = 0x88E4;
pub(crate) const DYNAMIC_DRAW: u32 = 0x88E8;
pub(crate) const STREAM_DRAW: u32 = 0x88E0;
pub(crate) const FLOAT: u32 = 0x1406;
pub(crate) const UNSIGNED_BYTE: u32 = 0x1401;
pub(crate) const UNSIGNED_SHORT: u32 = 0x1403;
pub(crate) const POINTS: u32 = 0x0000;
pub(crate) const LINES: u32 = 0x0001;
pub(crate) const LINE_LOOP: u32 = 0x0002;
pub(crate) const LINE_STRIP: u32 = 0x0003;
pub(crate) const TRIANGLES: u32 = 0x0004;
pub(crate) const TRIANGLE_STRIP: u32 = 0x0005;
pub(crate) const TRIANGLE_FAN: u32 = 0x0006;
pub(crate) const VERTEX_SHADER: u32 = 0x8B31;
pub(crate) const FRAGMENT_SHADER: u32 = 0x8B30;
pub(crate) const COMPILE_STATUS: u32 = 0x8B81;
pub(crate) const LINK_STATUS: u32 = 0x8B82;
pub(crate) const DELETE_STATUS: u32 = 0x8B80;
pub(crate) const ACTIVE_UNIFORMS: u32 = 0x8B86;
pub(crate) const ACTIVE_ATTRIBUTES: u32 = 0x8B89;
pub(crate) const SHADER_TYPE: u32 = 0x8B4F;
pub(crate) const RGBA: u32 = 0x1908;
// Textures and depth: the values the WebGL specification fixes.
pub(crate) const TEXTURE_2D: u32 = 0x0DE1;
pub(crate) const TEXTURE0: u32 = 0x84C0;
pub(crate) const TEXTURE_MIN_FILTER: u32 = 0x2801;
pub(crate) const TEXTURE_MAG_FILTER: u32 = 0x2800;
pub(crate) const TEXTURE_WRAP_S: u32 = 0x2802;
pub(crate) const TEXTURE_WRAP_T: u32 = 0x2803;
pub(crate) const NEAREST: u32 = 0x2600;
pub(crate) const LINEAR: u32 = 0x2601;
pub(crate) const REPEAT: u32 = 0x2901;
pub(crate) const CLAMP_TO_EDGE: u32 = 0x812F;
pub(crate) const DEPTH_FUNC: u32 = 0x0B74;
pub(crate) const DEPTH_WRITEMASK: u32 = 0x0B72;
pub(crate) const DEPTH_CLEAR_VALUE: u32 = 0x0B73;
pub(crate) const MAX_TEXTURE_IMAGE_UNITS: u32 = 0x8872;
pub(crate) const MAX_COMBINED_TEXTURE_IMAGE_UNITS: u32 = 0x8B4D;
pub(crate) const NO_ERROR: u32 = 0;
pub(crate) const INVALID_ENUM: u32 = 0x0500;
pub(crate) const INVALID_VALUE: u32 = 0x0501;
pub(crate) const INVALID_OPERATION: u32 = 0x0502;

/// The texture units this context carries. A page binds one texture per unit,
/// and a sampler uniform names the unit it reads.
pub(crate) const TEXTURE_UNITS: usize = 8;

/// One `createBuffer` result: the data `bufferData` stored.
pub(crate) struct Buffer {
    pub data: Vec<f32>,
    /// Whether the bytes came from a `Uint16Array`-shaped source, which is what
    /// `drawElements` reads an index buffer as.
    pub target: u32,
}

/// One attribute's `vertexAttribPointer` state.
#[derive(Clone, Copy, Default)]
pub(crate) struct Attr {
    pub enabled: bool,
    pub size: i32,
    pub buffer: Option<u32>,
    pub stride: i32,
    pub offset: i32,
}

/// One `createTexture` result: the pixels `texImage2D` stored and the sampling
/// state `texParameteri` set.
pub(crate) struct Texture {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA, `width * height * 4` bytes.
    pub pixels: Vec<u8>,
    pub min_filter: u32,
    pub mag_filter: u32,
    pub wrap_s: u32,
    pub wrap_t: u32,
    /// Whether `texImage2D` ever filled it. An unfilled texture samples black,
    /// which is what GL leaves an incomplete texture as.
    pub defined: bool,
}

impl Texture {
    pub(crate) fn new() -> Texture {
        Texture {
            width: 0,
            height: 0,
            pixels: Vec::new(),
            min_filter: NEAREST,
            mag_filter: LINEAR,
            wrap_s: REPEAT,
            wrap_t: REPEAT,
            defined: false,
        }
    }

    /// The straight RGBA colour at `(u, v)`, with the wrap and filter the page
    /// set. Sampling is in GL's texture space: `v` counts from the bottom.
    pub(crate) fn sample(&self, u: f32, v: f32) -> [f32; 4] {
        if !self.defined || self.pixels.is_empty() || self.width == 0 || self.height == 0 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let wrap = |value: f32, wrap: u32| -> f32 {
            if wrap == CLAMP_TO_EDGE {
                value.clamp(0.0, 1.0)
            } else {
                value - value.floor()
            }
        };
        let u = wrap(u, self.wrap_s);
        let v = wrap(v, self.wrap_t);
        let (w, h) = (self.width as f32, self.height as f32);
        let px = |x: i64, y: i64| -> [f32; 4] {
            let x = x.rem_euclid(self.width as i64) as usize;
            let y = y.rem_euclid(self.height as i64) as usize;
            let i = (y * self.width as usize + x) * 4;
            [
                f32::from(self.pixels[i]) / 255.0,
                f32::from(self.pixels[i + 1]) / 255.0,
                f32::from(self.pixels[i + 2]) / 255.0,
                f32::from(self.pixels[i + 3]) / 255.0,
            ]
        };
        if self.mag_filter == NEAREST {
            let x = (u * w).floor() as i64;
            let y = (v * h).floor() as i64;
            return px(x.min(self.width as i64 - 1), y.min(self.height as i64 - 1));
        }
        // Linear: the four texels around the sample point, weighted.
        let x = u * w - 0.5;
        let y = v * h - 0.5;
        let x0 = x.floor() as i64;
        let y0 = y.floor() as i64;
        let fx = x - x.floor();
        let fy = y - y.floor();
        let (c00, c10) = (px(x0, y0), px(x0 + 1, y0));
        let (c01, c11) = (px(x0, y0 + 1), px(x0 + 1, y0 + 1));
        let mut out = [0.0; 4];
        for k in 0..4 {
            let top = c00[k] * (1.0 - fx) + c10[k] * fx;
            let bottom = c01[k] * (1.0 - fx) + c11[k] * fx;
            out[k] = top * (1.0 - fy) + bottom * fy;
        }
        out
    }
}

/// A shader object and what its source parsed to.
pub(crate) struct Shader {
    pub kind: u32,
    pub source: String,
    pub parsed: Option<Parsed>,
    pub log: String,
    pub ok: bool,
}

/// A linked program: both stages parsed.
pub(crate) struct Program {
    pub vertex: Option<Parsed>,
    pub fragment: Option<Parsed>,
    pub log: String,
    pub linked: bool,
}

/// The whole context state of one `<canvas>` element.
pub(crate) struct GlState {
    pub surface: Rc<RefCell<CanvasSurface>>,
    /// The surfaces and documents a texture source needs: `texImage2D` reads a
    /// canvas, an `<img>` the host decoded, or an `ImageData`.
    pub canvases: SharedCanvases,
    pub nodes: Rc<dyn NodeAccess>,
    pub clear_colour: [f32; 4],
    pub clear_depth: f32,
    pub viewport: [i32; 4],
    pub blend: bool,
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_func: u32,
    pub color_mask: [bool; 4],
    /// The first error since the last `getError`, as the spec's sticky flag.
    pub error: u32,
    pub next_id: u32,
    pub shaders: HashMap<u32, Shader>,
    pub programs: HashMap<u32, Program>,
    pub buffers: HashMap<u32, Buffer>,
    /// The textures a page created, keyed by id.
    pub textures: HashMap<u32, Rc<Texture>>,
    /// The texture bound to each unit, as `bindTexture` set it.
    pub bound_textures: [Option<u32>; TEXTURE_UNITS],
    /// The unit `activeTexture` selected; the default is `TEXTURE0`.
    pub active_unit: usize,
    pub attrs: Vec<Attr>,
    pub current_program: Option<u32>,
    pub array_buffer: Option<u32>,
    pub element_buffer: Option<u32>,
    /// Uniform values set on a program, keyed by `(program id, name)`.
    pub uniforms: HashMap<(u32, String), Vec<f32>>,
}

impl GlState {
    pub fn new(
        surface: Rc<RefCell<CanvasSurface>>,
        canvases: SharedCanvases,
        nodes: Rc<dyn NodeAccess>,
    ) -> GlState {
        let (w, h) = {
            let s = surface.borrow();
            (s.width() as i32, s.height() as i32)
        };
        GlState {
            surface,
            canvases,
            nodes,
            clear_colour: [0.0, 0.0, 0.0, 0.0],
            clear_depth: 1.0,
            viewport: [0, 0, w, h],
            blend: false,
            depth_test: false,
            depth_write: true,
            depth_func: super::shading::LESS,
            color_mask: [true; 4],
            error: NO_ERROR,
            next_id: 1,
            shaders: HashMap::new(),
            programs: HashMap::new(),
            buffers: HashMap::new(),
            textures: HashMap::new(),
            bound_textures: [None; TEXTURE_UNITS],
            active_unit: 0,
            attrs: vec![Attr::default(); 16],
            current_program: None,
            array_buffer: None,
            element_buffer: None,
            uniforms: HashMap::new(),
        }
    }

    /// Record an error. The first one wins until `getError` reads it, as the
    /// spec's sticky flag does; a later call cannot overwrite it.
    pub fn set_error(&mut self, code: u32) {
        if self.error == NO_ERROR {
            self.error = code;
        }
    }

    pub fn take_error(&mut self) -> u32 {
        std::mem::replace(&mut self.error, NO_ERROR)
    }

    pub fn alloc_id(&mut self) -> u32 {
        let id = self.next_id;
        self.next_id += 1;
        id
    }
}
