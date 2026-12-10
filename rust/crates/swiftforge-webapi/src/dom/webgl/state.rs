//! The state one WebGL context holds: its drawing buffer, the GL state a page
//! sets, and the objects it creates (shaders, programs, buffers).
//!
//! The state lives in Rust, not in JS properties, so `getParameter` answers the
//! value a page set and `drawArrays` reads the same buffer `bufferData` filled.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use super::super::canvas::CanvasSurface;
use super::shader::Parsed;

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
pub(crate) const NO_ERROR: u32 = 0;
pub(crate) const INVALID_ENUM: u32 = 0x0500;
pub(crate) const INVALID_VALUE: u32 = 0x0501;
pub(crate) const INVALID_OPERATION: u32 = 0x0502;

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
    pub clear_colour: [f32; 4],
    pub viewport: [i32; 4],
    pub blend: bool,
    pub depth_test: bool,
    pub color_mask: [bool; 4],
    /// The first error since the last `getError`, as the spec's sticky flag.
    pub error: u32,
    pub next_id: u32,
    pub shaders: HashMap<u32, Shader>,
    pub programs: HashMap<u32, Program>,
    pub buffers: HashMap<u32, Buffer>,
    pub attrs: Vec<Attr>,
    pub current_program: Option<u32>,
    pub array_buffer: Option<u32>,
    pub element_buffer: Option<u32>,
    /// Uniform values set on a program, keyed by `(program id, name)`.
    pub uniforms: HashMap<(u32, String), Vec<f32>>,
}

impl GlState {
    pub fn new(surface: Rc<RefCell<CanvasSurface>>) -> GlState {
        let (w, h) = {
            let s = surface.borrow();
            (s.width() as i32, s.height() as i32)
        };
        GlState {
            surface,
            clear_colour: [0.0, 0.0, 0.0, 0.0],
            viewport: [0, 0, w, h],
            blend: false,
            depth_test: false,
            color_mask: [true; 4],
            error: NO_ERROR,
            next_id: 1,
            shaders: HashMap::new(),
            programs: HashMap::new(),
            buffers: HashMap::new(),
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
