//! What a pass records, and the paint it causes at `submit`.
//!
//! A recorded command is plain data: an id for the pipeline and one for the
//! buffer, the draw range, the clear colour and the surface. Nothing is painted
//! while it is recorded, so a page that records and never submits changes no
//! pixel, which is what a GPU does too.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_canvas::shading::{DrawState, ShadedVertex};
use swiftforge_canvas::CanvasSurface;

use super::wgsl;
use super::{Buffer, BufferId, EncoderId, PipelineId};
use crate::wgsl::{Kind, Output, Position};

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
    pub(crate) fn create(
        code: &str,
        vertex_entry: &str,
        fragment_entry: &str,
        stride: u32,
        attributes: Vec<Attribute>,
    ) -> Result<RenderPipeline, String> {
        let entries = wgsl::parse(code)?;
        let vertex = entries
            .iter()
            .find(|entry| entry.stage == wgsl::Stage::Vertex && entry.name == vertex_entry)
            .cloned()
            .ok_or_else(|| {
                format!("the shader has no `@vertex` entry point named `{vertex_entry}`")
            })?;
        let fragment = entries
            .iter()
            .find(|entry| entry.stage == wgsl::Stage::Fragment && entry.name == fragment_entry)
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
        if let Some(attribute) = attributes.iter().find(|attribute| {
            !vertex
                .inputs
                .iter()
                .any(|input| input.location == attribute.location)
        }) {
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

    /// Whether the vertex shader reads the buffer at all.
    pub(crate) fn reads_vertices(&self) -> bool {
        !self.vertex.inputs.is_empty()
    }

    /// The floats one vertex takes, which is how the buffer is indexed.
    pub(crate) fn floats_per_vertex(&self) -> usize {
        self.stride as usize / 4
    }
}

/// One render pass a page has opened and not yet ended.
pub(crate) struct OpenPass {
    pub(crate) encoder: EncoderId,
    pub(crate) surface: Rc<RefCell<CanvasSurface>>,
    pub(crate) clear: [f32; 4],
    pub(crate) pipeline: Option<PipelineId>,
    pub(crate) buffer: Option<BufferId>,
    pub(crate) draw: Option<(u32, u32)>,
}

/// One recorded pass: plain data, painted when its command buffer is submitted.
pub(crate) struct Command {
    pub(crate) surface: Rc<RefCell<CanvasSurface>>,
    pub(crate) clear: [f32; 4],
    pub(crate) pipeline: Option<PipelineId>,
    pub(crate) buffer: Option<BufferId>,
    pub(crate) draw: Option<(u32, u32)>,
}

/// Paint one recorded command into its surface.
pub(crate) fn paint(
    command: &Command,
    pipelines: &HashMap<PipelineId, RenderPipeline>,
    buffers: &HashMap<BufferId, Buffer>,
) -> Result<(), String> {
    let mut surface = command.surface.borrow_mut();
    surface.clear(command.clear);
    let Some((first, count)) = command.draw else {
        // A pass with no draw is a clear, which WebGPU allows.
        return Ok(());
    };
    let Some(pipeline_id) = command.pipeline else {
        return Err("a draw needs a pipeline; call `setPipeline` before `draw`".to_string());
    };
    let Some(pipeline) = pipelines.get(&pipeline_id) else {
        return Err(format!("there is no render pipeline {pipeline_id}"));
    };
    let stride = pipeline.floats_per_vertex();
    // A buffer can be rewritten between the draw and the submit, so the length
    // is checked again here rather than trusted from the recording.
    let values: &[f32] = match (pipeline.reads_vertices(), command.buffer) {
        (false, _) => &[],
        (true, Some(buffer)) => match buffers.get(&buffer) {
            Some(buffer) => &buffer.values,
            None => return Err(format!("there is no buffer {buffer}")),
        },
        (true, None) => {
            return Err("a draw needs a vertex buffer; call `setVertexBuffer`".to_string())
        }
    };
    let needed = (first as usize + count as usize) * stride;
    if values.len() < needed {
        return Err(format!(
            "the draw reads {needed} floats and the vertex buffer holds {}",
            values.len()
        ));
    }
    let (width, height) = (surface.width() as f32, surface.height() as f32);
    // Slice 1 carries no multisampling, so a pass samples each pixel's centre,
    // which is what `samples: 1` asks a GPU for.
    let state = DrawState {
        antialias: false,
        ..DrawState::default()
    };
    for triangle in 0..count as usize / 3 {
        let mut corners: [ShadedVertex; 3] = Default::default();
        let mut kept = true;
        for (corner, slot) in corners.iter_mut().enumerate() {
            let index = first as usize + triangle * 3 + corner;
            match vertex_at(
                &pipeline.vertex,
                &pipeline.attributes,
                values,
                index,
                stride,
                width,
                height,
            )? {
                Some(vertex) => *slot = vertex,
                // A triangle with a corner behind the eye is dropped: slice 1
                // does not clip, and half a triangle would be a guess.
                None => kept = false,
            }
        }
        if kept {
            surface.shade_triangle(&corners, &state, &mut |_| pipeline.colour);
        }
    }
    Ok(())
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
            let offset = attribute.offset as usize / 4;
            let mut value = [0.0f32; 4];
            value[3] = 1.0;
            for component in 0..attribute.format.width() as usize {
                value[component] = match vertices.get(index * stride + offset + component) {
                    Some(v) => *v,
                    None => {
                        return Err(format!(
                            "the vertex {index} ends before its `@location({location})`"
                        ))
                    }
                };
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
