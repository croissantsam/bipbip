//! The state one WebGL context holds: its drawing buffer, the GL state a page
//! sets, and the objects it creates (shaders, programs, buffers, textures).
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
pub(crate) const STENCIL_TEST: u32 = 0x0B90;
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
pub(crate) const NEAREST_MIPMAP_NEAREST: u32 = 0x2700;
pub(crate) const LINEAR_MIPMAP_NEAREST: u32 = 0x2701;
pub(crate) const NEAREST_MIPMAP_LINEAR: u32 = 0x2702;
pub(crate) const LINEAR_MIPMAP_LINEAR: u32 = 0x2703;
pub(crate) const REPEAT: u32 = 0x2901;
pub(crate) const CLAMP_TO_EDGE: u32 = 0x812F;
pub(crate) const DEPTH_FUNC: u32 = 0x0B74;
pub(crate) const DEPTH_WRITEMASK: u32 = 0x0B72;
pub(crate) const DEPTH_CLEAR_VALUE: u32 = 0x0B73;
pub(crate) const MAX_VERTEX_ATTRIBS: u32 = 0x8869;
pub(crate) const VERTEX_ARRAY_BINDING: u32 = 0x85B5;
// Framebuffers, uniform buffers and immutable storage: the WebGL 2 values.
pub(crate) const FRAMEBUFFER: u32 = 0x8D40;
pub(crate) const COLOR_ATTACHMENT0: u32 = 0x8CE0;
pub(crate) const FRAMEBUFFER_COMPLETE: u32 = 0x8CD5;
pub(crate) const FRAMEBUFFER_INCOMPLETE_ATTACHMENT: u32 = 0x8CD6;
pub(crate) const UNIFORM_BUFFER: u32 = 0x8A11;
pub(crate) const RGBA8: u32 = 0x8058;
pub(crate) const MAX_TEXTURE_IMAGE_UNITS: u32 = 0x8872;
pub(crate) const MAX_COMBINED_TEXTURE_IMAGE_UNITS: u32 = 0x8B4D;
// The stencil test: the state and the operations the specification fixes.
pub(crate) const STENCIL_CLEAR_VALUE: u32 = 0x0B91;
pub(crate) const STENCIL_FUNC: u32 = 0x0B92;
pub(crate) const STENCIL_VALUE_MASK: u32 = 0x0B93;
pub(crate) const STENCIL_FAIL: u32 = 0x0B94;
pub(crate) const STENCIL_PASS_DEPTH_FAIL: u32 = 0x0B95;
pub(crate) const STENCIL_PASS_DEPTH_PASS: u32 = 0x0B96;
pub(crate) const STENCIL_REF: u32 = 0x0B97;
pub(crate) const STENCIL_WRITEMASK: u32 = 0x0B98;
pub(crate) const STENCIL_BITS: u32 = 0x0D57;
pub(crate) const KEEP: u32 = 0x1E00;
pub(crate) const ZERO: u32 = 0;
pub(crate) const REPLACE: u32 = 0x1E01;
pub(crate) const INCR: u32 = 0x1E02;
pub(crate) const DECR: u32 = 0x1E03;
pub(crate) const INVERT: u32 = 0x150A;
pub(crate) const INCR_WRAP: u32 = 0x8507;
pub(crate) const DECR_WRAP: u32 = 0x8508;
pub(crate) const NO_ERROR: u32 = 0;
pub(crate) const INVALID_ENUM: u32 = 0x0500;
pub(crate) const INVALID_VALUE: u32 = 0x0501;
pub(crate) const INVALID_OPERATION: u32 = 0x0502;

/// The texture units this context carries. A page binds one texture per unit,
/// and a sampler uniform names the unit it reads.
pub(crate) const TEXTURE_UNITS: usize = 8;

/// The mip levels a texture may hold, level 0 included.
pub(crate) const MAX_MIP_LEVELS: usize = 14;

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
    /// How many instances share one element, from `vertexAttribDivisor`. Zero
    /// reads one element per vertex, which is what WebGL 1 always does.
    pub divisor: i32,
}

/// The attribute slots every context starts with, bound or not.
pub(crate) fn default_attrs() -> Vec<Attr> {
    vec![Attr::default(); 16]
}

/// One mip level above the base: its size and its straight RGBA pixels.
pub(crate) type Mip = Option<(u32, u32, Vec<u8>)>;

/// One `createTexture` result: the pixels `texImage2D` stored at each level and
/// the sampling state `texParameteri` set.
#[derive(Clone)]
pub(crate) struct Texture {
    pub width: u32,
    pub height: u32,
    /// Level 0: straight RGBA, `width * height * 4` bytes.
    pub pixels: Vec<u8>,
    /// Levels 1 and up, in order. `generateMipmap` fills the whole chain;
    /// `texImage2D` at a level above zero fills one of them.
    pub mips: Vec<Mip>,
    pub min_filter: u32,
    pub mag_filter: u32,
    pub wrap_s: u32,
    pub wrap_t: u32,
    /// Whether `texImage2D` ever filled level 0. An unfilled texture samples
    /// black, which is what GL leaves an incomplete texture as.
    pub defined: bool,
    /// Whether `texStorage2D` fixed the storage. An immutable texture refuses
    /// `texImage2D` at every level, as GL does.
    pub immutable: bool,
}

impl Texture {
    pub(crate) fn new() -> Texture {
        Texture {
            width: 0,
            height: 0,
            pixels: Vec::new(),
            mips: Vec::new(),
            min_filter: NEAREST,
            mag_filter: LINEAR,
            wrap_s: REPEAT,
            wrap_t: REPEAT,
            defined: false,
            immutable: false,
        }
    }

    /// `texStorage2D`: allocate the whole chain, zeroed, and refuse every later
    /// `texImage2D`. The page fills the levels it wants through a framebuffer
    /// or a sub-image upload this subset does not carry.
    pub(crate) fn storage(&mut self, levels: usize, width: u32, height: u32) {
        self.width = width;
        self.height = height;
        self.pixels = vec![0u8; (width as usize) * (height as usize) * 4];
        self.defined = true;
        self.immutable = true;
        self.mips.clear();
        for level in 1..levels {
            let (w, h) = self.dims(level);
            self.mips
                .push(Some((w, h, vec![0u8; (w as usize) * (h as usize) * 4])));
        }
    }

    /// The size of `level`: each one halves, and never goes below one texel.
    pub(crate) fn dims(&self, level: usize) -> (u32, u32) {
        let mut w = self.width;
        let mut h = self.height;
        for _ in 0..level {
            w = (w / 2).max(1);
            h = (h / 2).max(1);
        }
        (w, h)
    }

    /// The pixels of `level`, or `None` when the page never supplied it.
    pub(crate) fn level_pixels(&self, level: usize) -> Option<&[u8]> {
        if level == 0 {
            return self.defined.then_some(self.pixels.as_slice());
        }
        self.mips
            .get(level - 1)
            .and_then(|mip| mip.as_ref())
            .map(|(_, _, px)| px.as_slice())
    }

    /// Store the pixels `texImage2D` gave for `level`.
    pub(crate) fn store(&mut self, level: usize, width: u32, height: u32, pixels: Vec<u8>) {
        if level == 0 {
            self.width = width;
            self.height = height;
            self.pixels = pixels;
            self.defined = true;
            self.mips.clear();
            return;
        }
        while self.mips.len() < level {
            self.mips.push(None);
        }
        self.mips[level - 1] = Some((width, height, pixels));
    }

    /// Build levels 1 and up from level 0 by averaging each 2×2 block, which is
    /// what `generateMipmap` does. A non-power-of-two texture has no chain in
    /// WebGL 1, so it is refused and the page sees why.
    pub(crate) fn generate_mips(&mut self) -> bool {
        if !self.defined || self.width == 0 || self.height == 0 {
            return false;
        }
        if !(self.width.is_power_of_two() && self.height.is_power_of_two()) {
            return false;
        }
        let mut mips: Vec<Mip> = Vec::new();
        let (mut w, mut h) = (self.width, self.height);
        let mut src = self.pixels.clone();
        while w > 1 || h > 1 {
            let nw = (w / 2).max(1);
            let nh = (h / 2).max(1);
            let mut out = vec![0u8; (nw * nh * 4) as usize];
            for y in 0..nh {
                for x in 0..nw {
                    let mut acc = [0u32; 4];
                    for dy in 0..2 {
                        for dx in 0..2 {
                            let sx = (x * 2 + dx).min(w - 1);
                            let sy = (y * 2 + dy).min(h - 1);
                            let i = ((sy * w + sx) * 4) as usize;
                            for (k, slot) in acc.iter_mut().enumerate() {
                                *slot += u32::from(src[i + k]);
                            }
                        }
                    }
                    let o = ((y * nw + x) * 4) as usize;
                    for (k, slot) in acc.iter().enumerate() {
                        out[o + k] = (slot / 4) as u8;
                    }
                }
            }
            mips.push(Some((nw, nh, out.clone())));
            w = nw;
            h = nh;
            src = out;
        }
        self.mips = mips;
        true
    }

    /// The straight RGBA colour at `(u, v)` with the base filter, reading
    /// `level`. Sampling is in GL's texture space: `v` counts from the bottom.
    fn sample_level(&self, u: f32, v: f32, level: usize, filter: u32) -> [f32; 4] {
        let Some(pixels) = self.level_pixels(level) else {
            // A level the page never supplied leaves the texture incomplete,
            // which GL samples as black rather than as its base level.
            return [0.0, 0.0, 0.0, 1.0];
        };
        let (width, height) = self.dims(level);
        if width == 0 || height == 0 || pixels.is_empty() {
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
        let (w, h) = (width as f32, height as f32);
        let px = |x: i64, y: i64| -> [f32; 4] {
            let x = x.rem_euclid(i64::from(width)) as usize;
            let y = y.rem_euclid(i64::from(height)) as usize;
            let i = (y * width as usize + x) * 4;
            [
                f32::from(pixels[i]) / 255.0,
                f32::from(pixels[i + 1]) / 255.0,
                f32::from(pixels[i + 2]) / 255.0,
                f32::from(pixels[i + 3]) / 255.0,
            ]
        };
        if filter == NEAREST {
            let x = (u * w).floor() as i64;
            let y = (v * h).floor() as i64;
            return px(
                x.min(i64::from(width) - 1),
                y.min(i64::from(height) - 1),
            );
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

    /// The colour `texture2D` reads, at mip level `lod`. `lod` is the base-2
    /// logarithm of one pixel's footprint in texels: zero or less magnifies and
    /// reads level 0 with the magnification filter, above zero minifies and
    /// follows the minification filter, including the four mipmap modes.
    pub(crate) fn sample_lod(&self, u: f32, v: f32, lod: f32) -> [f32; 4] {
        if !self.defined || self.width == 0 || self.height == 0 {
            return [0.0, 0.0, 0.0, 1.0];
        }
        let linear_within = matches!(
            self.min_filter,
            LINEAR | LINEAR_MIPMAP_NEAREST | LINEAR_MIPMAP_LINEAR
        );
        let within = if linear_within { LINEAR } else { NEAREST };
        if lod <= 0.0 {
            return self.sample_level(u, v, 0, self.mag_filter);
        }
        let lod = lod.min((MAX_MIP_LEVELS - 1) as f32);
        match self.min_filter {
            NEAREST | LINEAR => self.sample_level(u, v, 0, self.min_filter),
            NEAREST_MIPMAP_NEAREST | LINEAR_MIPMAP_NEAREST => {
                self.sample_level(u, v, lod.round() as usize, within)
            }
            NEAREST_MIPMAP_LINEAR | LINEAR_MIPMAP_LINEAR => {
                let base = lod.floor();
                let t = lod - base;
                let near = self.sample_level(u, v, base as usize, within);
                if t <= 0.0 {
                    return near;
                }
                let far = self.sample_level(u, v, base as usize + 1, within);
                let mut out = [0.0; 4];
                for k in 0..4 {
                    out[k] = near[k] * (1.0 - t) + far[k] * t;
                }
                out
            }
            // An unknown filter sampled the base level before it was refused;
            // keeping that here means a page cannot get black by accident.
            _ => self.sample_level(u, v, 0, NEAREST),
        }
    }
}

/// One `createFramebuffer` result: the offscreen surface a draw paints into,
/// the texture its colour is copied back to when it is unbound, and whether a
/// draw changed the surface since the last copy.
pub(crate) struct Framebuffer {
    /// The surface, once a colour texture is attached. GL calls a framebuffer
    /// with no attachment incomplete, and a draw into one paints nothing.
    pub surface: Option<Rc<RefCell<CanvasSurface>>>,
    pub texture: Option<u32>,
    pub level: usize,
    pub dirty: bool,
}

impl Framebuffer {
    pub(crate) fn new() -> Framebuffer {
        Framebuffer {
            surface: None,
            texture: None,
            level: 0,
            dirty: false,
        }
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

/// The stencil state a page sets through `stencilFunc`, `stencilOp` and
/// `stencilMask`.
#[derive(Clone, Copy)]
pub(crate) struct StencilState {
    pub func: u32,
    pub reference: i32,
    pub read_mask: u32,
    pub write_mask: u32,
    pub fail: u32,
    pub depth_fail: u32,
    pub depth_pass: u32,
}

impl Default for StencilState {
    fn default() -> Self {
        StencilState {
            func: crate::shading::ALWAYS,
            reference: 0,
            read_mask: u32::MAX,
            write_mask: u32::MAX,
            fail: KEEP,
            depth_fail: KEEP,
            depth_pass: KEEP,
        }
    }
}

/// The whole context state of one `<canvas>` element.
pub(crate) struct GlState {
    pub surface: Rc<RefCell<CanvasSurface>>,
    /// The surfaces and documents a texture source needs: `texImage2D` reads a
    /// canvas, an `<img>` the host decoded, or an `ImageData`.
    pub canvases: SharedCanvases,
    pub nodes: Rc<dyn NodeAccess>,
    /// Whether this context is a WebGL 2 one: it answers GLSL ES 3.00, vertex
    /// array objects and the instanced draws.
    pub webgl2: bool,
    /// The vertex array objects a WebGL 2 page created, and the one bound. A
    /// bound object holds the attribute state; unbound, it lives in `attrs`.
    pub vertex_arrays: HashMap<u32, Vec<Attr>>,
    pub bound_vao: Option<u32>,
    /// The framebuffers a page created and the one bound. Bound, a draw paints
    /// into the framebuffer's own surface; unbound, into the canvas.
    pub framebuffers: HashMap<u32, Framebuffer>,
    pub bound_framebuffer: Option<u32>,
    /// The uniform buffer bound to each binding point, as `bindBufferBase` set
    /// it. A block reads the buffer at the point its own binding names.
    pub uniform_buffers: HashMap<u32, u32>,
    /// The binding point each uniform block of each program uses, keyed by
    /// `(program id, block name)`.
    pub block_bindings: HashMap<(u32, String), u32>,
    /// The buffer `bindBuffer(UNIFORM_BUFFER, …)` made current, which is what a
    /// `bufferData(UNIFORM_BUFFER, …)` upload writes into.
    pub bound_uniform_buffer: Option<u32>,
    pub clear_colour: [f32; 4],
    pub clear_depth: f32,
    pub clear_stencil: i32,
    pub viewport: [i32; 4],
    pub blend: bool,
    pub depth_test: bool,
    pub depth_write: bool,
    pub depth_func: u32,
    pub stencil_test: bool,
    pub stencil: StencilState,
    /// Whether a drawn triangle antialiases its edge. `getContext` sets it from
    /// the page's `antialias` option; it is on unless the page turns it off.
    pub antialias: bool,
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
        antialias: bool,
        webgl2: bool,
    ) -> GlState {
        let (w, h) = {
            let s = surface.borrow();
            (s.width() as i32, s.height() as i32)
        };
        GlState {
            surface,
            canvases,
            nodes,
            webgl2,
            vertex_arrays: HashMap::new(),
            bound_vao: None,
            framebuffers: HashMap::new(),
            bound_framebuffer: None,
            uniform_buffers: HashMap::new(),
            block_bindings: HashMap::new(),
            bound_uniform_buffer: None,
            clear_colour: [0.0, 0.0, 0.0, 0.0],
            clear_depth: 1.0,
            clear_stencil: 0,
            viewport: [0, 0, w, h],
            blend: false,
            depth_test: false,
            depth_write: true,
            depth_func: crate::shading::LESS,
            stencil_test: false,
            stencil: StencilState::default(),
            antialias,
            color_mask: [true; 4],
            error: NO_ERROR,
            next_id: 1,
            shaders: HashMap::new(),
            programs: HashMap::new(),
            buffers: HashMap::new(),
            textures: HashMap::new(),
            bound_textures: [None; TEXTURE_UNITS],
            active_unit: 0,
            attrs: default_attrs(),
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

    /// The surface a draw paints into: the bound framebuffer's, or the canvas
    /// drawing buffer. `None` is a bound framebuffer with nothing attached,
    /// which GL leaves incomplete: a draw into one paints nothing.
    pub(crate) fn target(&self) -> Option<Rc<RefCell<CanvasSurface>>> {
        match self.bound_framebuffer {
            Some(id) => self
                .framebuffers
                .get(&id)
                .and_then(|framebuffer| framebuffer.surface.clone()),
            None => Some(self.surface.clone()),
        }
    }

    /// The attribute state a draw reads: the bound vertex array object's, or
    /// the context's own when none is bound.
    pub(crate) fn attr_read(&self) -> &[Attr] {
        match self.bound_vao {
            Some(id) => self
                .vertex_arrays
                .get(&id)
                .map(|attrs| attrs.as_slice())
                .unwrap_or(&[]),
            None => &self.attrs,
        }
    }

    /// The attribute state a `vertexAttribPointer`, `enableVertexAttribArray`
    /// or `vertexAttribDivisor` writes: the bound object's, or the context's.
    pub(crate) fn attr_store(&mut self) -> &mut Vec<Attr> {
        match self.bound_vao {
            Some(id) => self.vertex_arrays.entry(id).or_insert_with(default_attrs),
            None => &mut self.attrs,
        }
    }
}
