//! WebGPU, slice 1: an adapter-free, software device that runs one render
//! pipeline and one render pass, and paints triangles into a drawing buffer
//! through the rasterizer `swiftforge-canvas` owns.
//!
//! Slice 1 carries the shape a page writes, and no more:
//!
//! ```text
//! let pipeline = RenderPipeline::create(code, "vs", "fs", stride, attributes)?;
//! let encoder = CommandEncoder::new();
//! let mut pass = encoder.begin_render_pass(&mut surface, [0.0, 0.0, 0.0, 1.0]);
//! pass.set_pipeline(&pipeline).set_vertex_buffer(&vertices).draw(0, 3);
//! pass.end()?;
//! ```
//!
//! Clear and triangles only. A texture, a bind group, a compute pass, a depth
//! attachment and multisampling are absent, and the matrix says so. GPU
//! validation is not trimmed away with them: a pipeline that does not match the
//! pass, an attribute the buffer cannot supply, or a count that is not a whole
//! number of triangles is a named error, and the canvas keeps the pixels it had
//! (AGENTS.md rule 2).
//!
//! The JS boundary — `navigator.gpu`, the two Promises, the object wrappers —
//! is slice 2 and lives in `swiftforge-webapi`. This crate knows no `Value`.

pub mod wgsl;

use swiftforge_canvas::shading::{DrawState, ShadedVertex};
use swiftforge_canvas::CanvasSurface;

pub use wgsl::{Kind, Output, Position, Stage};

/// One attribute of the vertex buffer: a `@location`, where it sits in a
/// vertex, and the components it carries.
#[derive(Clone, Copy, Debug)]
pub struct Attribute {
    pub location: u32,
    pub offset: u32,
    pub format: Kind,
}

impl Attribute {
    pub fn new(location: u32, offset: u32, format: Kind) -> Attribute {
        Attribute {
            location,
            offset,
            format,
        }
    }
}

/// A render pipeline: the vertex entry point, the colour the fragment entry
/// point returns, and the vertex buffer layout between them.
///
/// The fragment entry point is read once, at `create`, and only its colour is
/// kept: slice 1 has no varying, no sampler and no uniform, so nothing else of
/// it reaches the pass.
#[derive(Debug)]
pub struct RenderPipeline {
    vertex: wgsl::Entry,
    colour: [f32; 4],
    stride: u32,
    attributes: Vec<Attribute>,
}

impl RenderPipeline {
    /// Build a pipeline from a WGSL source, the name of each entry point, and
    /// the vertex buffer layout. Every fault is a message a page can print.
    pub fn create(
        code: &str,
        vertex_entry: &str,
        fragment_entry: &str,
        stride: u32,
        attributes: Vec<Attribute>,
    ) -> Result<RenderPipeline, String> {
        let entries = wgsl::parse(code)?;
        let vertex = entries
            .iter()
            .find(|entry| entry.stage == Stage::Vertex && entry.name == vertex_entry)
            .cloned()
            .ok_or_else(|| format!("the shader has no `@vertex` entry point named `{vertex_entry}`"))?;
        let fragment = entries
            .iter()
            .find(|entry| entry.stage == Stage::Fragment && entry.name == fragment_entry)
            .ok_or_else(|| {
                format!("the shader has no `@fragment` entry point named `{fragment_entry}`")
            })?;
        let colour = match fragment.output {
            Output::Colour(colour) => colour,
            Output::Position(_) => {
                return Err("a fragment entry point cannot return a position".to_string())
            }
        };
        if stride == 0 {
            return Err("the vertex buffer stride is zero".to_string());
        }
        if stride % 4 != 0 {
            return Err(format!(
                "the vertex buffer stride of {stride} bytes is not a whole number of 4-byte words"
            ));
        }
        // A layout that cannot feed an input is a validation error, not a draw
        // that reads the wrong floats.
        for input in &vertex.inputs {
            let location = input.location;
            let Some(attribute) = attributes
                .iter()
                .find(|attribute| attribute.location == location)
            else {
                return Err(format!(
                    "the vertex shader reads `@location({location})`, and the vertex buffer layout has no attribute for it"
                ));
            };
            if attribute.format != input.kind {
                return Err(format!(
                    "`@location({location})` is read as `{}`, and the layout supplies `{}`",
                    input.kind.wgsl(),
                    attribute.format.wgsl()
                ));
            }
            if attribute.offset % 4 != 0 {
                return Err(format!(
                    "the attribute at `@location({location})` starts at byte {}, which is not 4-byte aligned",
                    attribute.offset
                ));
            }
            let end = attribute.offset + attribute.format.width() * 4;
            if end > stride {
                return Err(format!(
                    "the attribute at `@location({location})` ends at byte {end} of a {stride}-byte vertex"
                ));
            }
        }
        if let Some(attribute) = attributes
            .iter()
            .find(|attribute| !vertex.inputs.iter().any(|input| input.location == attribute.location))
        {
            return Err(format!(
                "the layout names `@location({})`, which the vertex shader never reads",
                attribute.location
            ));
        }
        Ok(RenderPipeline {
            vertex,
            colour,
            stride,
            attributes,
        })
    }
}

/// A command encoder: WebGPU's name for the object that records what a frame
/// does. Slice 1 carries one render pass, so this holds its shape and nothing
/// else.
#[derive(Debug)]
pub struct CommandEncoder;

impl CommandEncoder {
    pub fn new() -> CommandEncoder {
        CommandEncoder
    }

    /// Begin one render pass that clears `surface`, then paints what the pass
    /// is given.
    pub fn begin_render_pass<'a>(
        &self,
        surface: &'a mut CanvasSurface,
        clear: [f32; 4],
    ) -> RenderPass<'a> {
        RenderPass {
            surface,
            clear,
            pipeline: None,
            vertices: None,
            draw: None,
        }
    }
}

/// One render pass: a clear colour, then the triangles of one vertex buffer.
pub struct RenderPass<'a> {
    surface: &'a mut CanvasSurface,
    clear: [f32; 4],
    pipeline: Option<&'a RenderPipeline>,
    vertices: Option<&'a [f32]>,
    draw: Option<(u32, u32)>,
}

impl<'a> RenderPass<'a> {
    pub fn set_pipeline(&mut self, pipeline: &'a RenderPipeline) -> &mut Self {
        self.pipeline = Some(pipeline);
        self
    }

    /// The vertex buffer, as the floats a page wrote (`queue.writeBuffer` in
    /// slice 2 hands the same `&[f32]` here).
    pub fn set_vertex_buffer(&mut self, vertices: &'a [f32]) -> &mut Self {
        self.vertices = Some(vertices);
        self
    }

    /// `draw(first, count)`: `count` vertices from `first`, three at a time.
    pub fn draw(&mut self, first: u32, count: u32) -> &mut Self {
        self.draw = Some((first, count));
        self
    }

    /// Finish the pass: clear, then paint. An error leaves the surface as the
    /// pass found it, so a page can show the fault instead of a wrong frame.
    pub fn end(self) -> Result<(), String> {
        let Some(pipeline) = self.pipeline else {
            return Err(
                "a render pass paints nothing without a pipeline; call `setPipeline` first"
                    .to_string(),
            );
        };
        let Some((first, count)) = self.draw else {
            // A pass with no draw is a clear, which WebGPU allows.
            self.surface.clear(self.clear);
            return Ok(());
        };
        if count % 3 != 0 {
            return Err(format!(
                "`draw({first}, {count})` is not a whole number of `triangle-list` triangles"
            ));
        }
        let Some(vertices) = self.vertices else {
            return Err("a draw needs a vertex buffer; call `setVertexBuffer` first".to_string());
        };
        // The buffer arrives as floats, so the stride counts words here.
        let stride = pipeline.stride as usize / 4;
        let needed = (first as usize + count as usize) * stride;
        if vertices.len() < needed {
            return Err(format!(
                "the draw reads {} floats and the vertex buffer holds {}",
                needed,
                vertices.len()
            ));
        }
        // Everything the draw needs is there: paint. The rasterizer takes one
        // triangle at a time, as it does for WebGL.
        self.surface.clear(self.clear);
        let (width, height) = (self.surface.width() as f32, self.surface.height() as f32);
        // Slice 1 carries no multisampling, so a pass samples each pixel's
        // centre, which is what `samples: 1` asks a GPU for.
        let state = DrawState {
            antialias: false,
            ..DrawState::default()
        };
        for triangle in 0..count as usize / 3 {
            let mut corners: [ShadedVertex; 3] = Default::default();
            let mut kept = true;
            for (corner, slot) in corners.iter_mut().enumerate() {
                let index = first as usize + triangle * 3 + corner;
                match vertex_at(&pipeline.vertex, &pipeline.attributes, vertices, index, stride, width, height)? {
                    Some(vertex) => *slot = vertex,
                    // A triangle with a corner behind the eye is dropped: slice
                    // 1 does not clip, and half a triangle would be a guess.
                    None => kept = false,
                }
            }
            if kept {
                self.surface
                    .shade_triangle(&corners, &state, &mut |_| pipeline.colour);
            }
        }
        Ok(())
    }
}

/// One vertex: its clip-space position from the buffer, turned into a surface
/// pixel the rasterizer can use. `None` means the corner is behind the eye.
fn vertex_at(
    entry: &wgsl::Entry,
    attributes: &[Attribute],
    vertices: &[f32],
    index: usize,
    stride: usize,
    width: f32,
    height: f32,
) -> Result<Option<ShadedVertex>, String> {
    let clip = match entry.output {
        Output::Position(Position::FromInput(input)) => {
            let location = entry.inputs[input].location;
            let Some(attribute) = attributes
                .iter()
                .find(|attribute| attribute.location == location)
            else {
                return Err(format!(
                    "`@location({location})` has no attribute in the vertex buffer layout"
                ));
            };
            let base = index * stride + attribute.offset as usize / 4;
            let mut value = [0.0f32; 4];
            value[3] = 1.0;
            for component in 0..attribute.format.width() as usize {
                value[component] = *vertices.get(base + component).ok_or_else(|| {
                    format!("the vertex {index} ends before its `@location({location})`")
                })?;
            }
            value
        }
        Output::Position(Position::Constant(value)) => value,
        Output::Colour(_) => {
            return Err("a vertex entry point cannot return a colour".to_string())
        }
    };
    if clip[3] <= 0.0 {
        return Ok(None);
    }
    let ndc = [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]];
    Ok(Some(ShadedVertex {
        pos: [
            (ndc[0] * 0.5 + 0.5) * width,
            (1.0 - (ndc[1] * 0.5 + 0.5)) * height,
        ],
        inv_w: 1.0 / clip[3],
        // WebGPU's clip-space z is already in `[0, 1]`.
        depth: ndc[2].clamp(0.0, 1.0),
        varyings: Vec::new(),
    }))
}
