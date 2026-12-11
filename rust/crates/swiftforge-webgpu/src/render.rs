//! What a pass records, and the paint it causes at `submit`.
//!
//! A recorded command is plain data: an id for the pipeline and one for the
//! buffer, the draw range, the clear colour and the surface. Nothing is painted
//! while it is recorded, so a page that records and never submits changes no
//! pixel, which is what a GPU does too.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_canvas::shading::{DrawState, ShadedVertex, ALWAYS, EQUAL, GEQUAL, GREATER, LEQUAL, LESS};
use swiftforge_canvas::CanvasSurface;

use super::wgsl;
use super::{BindGroup, BindGroupId, Buffer, BufferId, EncoderId, Image, PipelineId, Texture, TextureView};
use crate::wgsl::{Kind, Output, Position, Varying};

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

/// How a fragment compares its depth against the depth buffer. Slice 2 knows
/// the six comparisons a page uses; `always` runs every fragment.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Compare {
    Less,
    LessEqual,
    Greater,
    GreaterEqual,
    Equal,
    Always,
}

impl Compare {
    /// Read the `depthCompare` string a page writes.
    pub fn from_name(name: &str) -> Result<Compare, String> {
        Ok(match name {
            "less" => Compare::Less,
            "less-equal" => Compare::LessEqual,
            "greater" => Compare::Greater,
            "greater-equal" => Compare::GreaterEqual,
            "equal" => Compare::Equal,
            "always" => Compare::Always,
            other => {
                return Err(format!(
                    "`depthCompare: '{other}'` is not one of `less`, `less-equal`, `greater`, `greater-equal`, `equal`, `always`"
                ))
            }
        })
    }

    /// The rasterizer's `DEPTH_FUNC` value for this comparison.
    fn func(self) -> u32 {
        match self {
            Compare::Less => LESS,
            Compare::LessEqual => LEQUAL,
            Compare::Greater => GREATER,
            Compare::GreaterEqual => GEQUAL,
            Compare::Equal => EQUAL,
            Compare::Always => ALWAYS,
        }
    }
}

/// What a pipeline asks of the depth attachment: whether the test writes, and
/// how it compares.
#[derive(Clone, Copy, Debug)]
pub struct DepthState {
    pub write: bool,
    pub compare: Compare,
}

impl DepthState {
    pub fn new(write: bool, compare: Compare) -> DepthState {
        DepthState { write, compare }
    }
}

/// What `beginRenderPass` asked for: the colour the pass clears to, the depth
/// it clears to, and the sample count the pass paints at.
#[derive(Clone, Copy, Debug)]
pub struct PassDesc {
    pub clear: [f32; 4],
    pub clear_depth: Option<f32>,
}

impl Default for PassDesc {
    fn default() -> PassDesc {
        PassDesc {
            clear: [0.0, 0.0, 0.0, 1.0],
            clear_depth: None,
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
    depth: Option<DepthState>,
    samples: u32,
    /// What travels from the vertex to the fragment, when the shader carries
    /// one.
    varying: Option<Varying>,
    /// Whether the fragment samples the bound texture.
    sample: bool,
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
        depth: Option<DepthState>,
        samples: u32,
    ) -> Result<RenderPipeline, String> {
        if samples != 1 && samples != 4 {
            return Err(format!(
                "`multisample.count: {samples}` is not supported; a pass paints at 1 or 4 samples"
            ));
        }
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
        let sample = matches!(fragment.output, Output::Sampled);
        if sample && vertex.varying.is_none() {
            return Err(
                "the fragment samples a texture and the vertex stage hands over no coordinate; declare a varying struct with a `vec2f`"
                    .to_string(),
            );
        }
        let colour = match fragment.output {
            Output::Colour(colour) => colour,
            // `textureSample`: the fragment reads the bound texture, so its
            // colour comes from the pass, not from a constant.
            Output::Sampled => [0.0; 4],
            Output::Writes(_) => {
                return Err("a fragment entry point cannot write a storage buffer".to_string())
            }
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
        let varying = vertex.varying;
        Ok(RenderPipeline {
            vertex,
            colour,
            stride,
            attributes,
            depth,
            samples,
            varying,
            sample,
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

/// One draw a pass recorded: the pipeline and buffers that were bound when the
/// page issued it, and the range it reads.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Draw {
    pub(crate) pipeline: PipelineId,
    pub(crate) buffer: Option<BufferId>,
    pub(crate) indices: Option<(BufferId, u32)>,
    pub(crate) range: (u32, u32),
    /// How many copies of the range the draw paints, one per instance index.
    pub(crate) instances: u32,
    /// The bind group it read, if the pass had set one.
    pub(crate) bind: Option<BindGroupId>,
}

/// One render pass a page has opened and not yet ended.
pub(crate) struct OpenPass {
    pub(crate) encoder: EncoderId,
    pub(crate) surface: Rc<RefCell<CanvasSurface>>,
    pub(crate) desc: PassDesc,
    pub(crate) pipeline: Option<PipelineId>,
    pub(crate) buffer: Option<BufferId>,
    pub(crate) indices: Option<(BufferId, u32)>,
    /// The bind group the pass reads, if it set one.
    pub(crate) bind: Option<BindGroupId>,
    pub(crate) draws: Vec<Draw>,
}

/// One recorded pass: plain data, painted when its command buffer is submitted.
pub(crate) struct Command {
    pub(crate) surface: Rc<RefCell<CanvasSurface>>,
    pub(crate) desc: PassDesc,
    pub(crate) pipeline: Option<PipelineId>,
    pub(crate) buffer: Option<BufferId>,
    pub(crate) indices: Option<(BufferId, u32)>,
    pub(crate) draws: Vec<Draw>,
}

/// Paint one recorded command into its surface.
pub(crate) fn paint(
    command: &Command,
    pipelines: &HashMap<PipelineId, RenderPipeline>,
    buffers: &HashMap<BufferId, Buffer>,
    bind_groups: &HashMap<BindGroupId, BindGroup>,
    views: &HashMap<super::ViewId, TextureView>,
    textures: &HashMap<super::TextureId, Texture>,
) -> Result<(), String> {
    let mut surface = command.surface.borrow_mut();
    surface.clear(command.desc.clear);
    if let Some(depth) = command.desc.clear_depth {
        surface.clear_depth(depth);
    }
    // A pass with no draw is a clear, which WebGPU allows.
    for draw in &command.draws {
        paint_draw(&mut surface, draw, pipelines, buffers, bind_groups, views, textures)?;
    }
    Ok(())
}

/// Paint one recorded draw: its pipeline's state, its buffers, its range.
fn paint_draw(
    surface: &mut CanvasSurface,
    draw: &Draw,
    pipelines: &HashMap<PipelineId, RenderPipeline>,
    buffers: &HashMap<BufferId, Buffer>,
    bind_groups: &HashMap<BindGroupId, BindGroup>,
    views: &HashMap<super::ViewId, TextureView>,
    textures: &HashMap<super::TextureId, Texture>,
) -> Result<(), String> {
    let (first, count) = draw.range;
    let pipeline_id = draw.pipeline;
    let Some(pipeline) = pipelines.get(&pipeline_id) else {
        return Err(format!("there is no render pipeline {pipeline_id}"));
    };
    let stride = pipeline.floats_per_vertex();
    // A buffer can be rewritten between the draw and the submit, so the length
    // is checked again here rather than trusted from the recording.
    let values: &[f32] = match (pipeline.reads_vertices(), draw.buffer) {
        (false, _) => &[],
        (true, Some(buffer)) => match buffers.get(&buffer) {
            Some(buffer) => &buffer.values,
            None => return Err(format!("there is no buffer {buffer}")),
        },
        (true, None) => {
            return Err("a draw needs a vertex buffer; call `setVertexBuffer`".to_string())
        }
    };
    // The vertices this draw visits, in order: the range itself, or the
    // indices the index buffer names.
    let order: Vec<usize> = match draw.indices {
        Some((buffer, first_index)) => {
            let Some(buffer) = buffers.get(&buffer) else {
                return Err(format!("there is no index buffer {buffer}"));
            };
            let start = first_index as usize;
            let end = start + count as usize;
            if buffer.values.len() < end {
                return Err(format!(
                    "the draw reads {end} indices and the index buffer holds {}",
                    buffer.values.len()
                ));
            }
            buffer.values[start..end]
                .iter()
                .map(|index| *index as usize)
                .collect()
        }
        None => (first as usize..first as usize + count as usize).collect(),
    };
    let needed = order.iter().copied().max().map_or(0, |last| last + 1) * stride;
    if values.len() < needed {
        return Err(format!(
            "the draw reads vertex {} and the vertex buffer holds {} floats",
            needed / stride,
            values.len()
        ));
    }
    let (width, height) = (surface.width() as f32, surface.height() as f32);
    // `samples: 4` turns the rasterizer's coverage anti-aliasing on: each pixel
    // collects the four samples its triangle edges cover, once per draw call.
    let mut state = DrawState {
        antialias: pipeline.samples > 1,
        ..DrawState::default()
    };
    if let Some(depth) = pipeline.depth {
        state.depth_test = true;
        state.depth_write = depth.write;
        state.depth_func = depth.compare.func();
    }
    // A sampling pipeline reads the image its bind group names; every other
    // pipeline paints its constant colour.
    let image = if pipeline.sample {
        let Some(bind) = draw.bind else {
            return Err(
                "a `textureSample` draw needs `setBindGroup` before it".to_string(),
            );
        };
        let Some(group) = bind_groups.get(&bind) else {
            return Err(format!("there is no bind group {bind}"));
        };
        let Some(view_id) = group.view else {
            return Err("the bind group names a buffer, not a texture".to_string());
        };
        let Some(view) = views.get(&view_id) else {
            return Err(format!("there is no texture view {view_id}"));
        };
        match textures.get(&view.texture) {
            Some(Texture::Image(image)) => Some(image),
            Some(Texture::Present(_)) => {
                return Err(
                    "the bind group names the canvas buffer, which cannot be sampled".to_string(),
                )
            }
            None => return Err("the texture of this view is gone".to_string()),
        }
    } else {
        None
    };
    if state.antialias {
        surface.begin_draw();
    }
    for instance in 0..draw.instances {
        for triangle in 0..order.len() / 3 {
            let mut corners: [ShadedVertex; 3] = Default::default();
            let mut kept = true;
            for (corner, slot) in corners.iter_mut().enumerate() {
                let index = order[triangle * 3 + corner];
                match vertex_at(
                    &pipeline.vertex,
                    &pipeline.attributes,
                    values,
                    index,
                    stride,
                    width,
                    height,
                    instance,
                )? {
                    Some(vertex) => *slot = vertex,
                    // A triangle with a corner behind the eye is dropped:
                    // slice 2 does not clip, and half a triangle is a guess.
                    None => kept = false,
                }
            }
            if kept {
                let colour = pipeline.colour;
                surface.shade_triangle(&corners, &state, &mut |varyings| match image {
                    Some(image) => sample_texture(image, varyings),
                    None => colour,
                });
            }
        }
    }
    if state.antialias {
        surface.end_draw();
    }
    Ok(())
}

/// The colour of an image at an interpolated coordinate. The sampler is
/// nearest, so each fragment reads the texel its coordinate falls in, and the
/// coordinate clamps at the edges.
pub(crate) fn sample_texture(image: &Image, varyings: &[f32]) -> [f32; 4] {
    let (u, v) = match varyings {
        [u, v, ..] => (*u, *v),
        _ => (0.0, 0.0),
    };
    let width = image.width.max(1);
    let height = image.height.max(1);
    let x = ((u.clamp(0.0, 1.0) * width as f32) as u32).min(width - 1);
    let y = ((v.clamp(0.0, 1.0) * height as f32) as u32).min(height - 1);
    let at = ((y * width + x) * 4) as usize;
    let channel = |offset: usize| image.pixels.get(at + offset).copied().unwrap_or(0) as f32 / 255.0;
    [channel(0), channel(1), channel(2), channel(3)]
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
    instance: u32,
) -> Result<Option<ShadedVertex>, String> {
    // The three components the shader reads for this vertex, whichever form
    // the position takes.
    let read = |input: usize| -> Result<[f32; 3], String> {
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
        Ok([value[0], value[1], value[2]])
    };
    let clip = match entry.output {
        Output::Position(Position::FromInput(input)) => {
            let value = read(input)?;
            [value[0], value[1], value[2], 1.0]
        }
        Output::Position(Position::Stepped(input, steps)) => {
            // The three steps are what `@builtin(instance_index)` moves.
            let value = read(input)?;
            [
                value[0] + steps[0].at(instance),
                value[1] + steps[1].at(instance),
                value[2] + steps[2].at(instance),
                1.0,
            ]
        }
        Output::Position(Position::Constant(value)) => value,
        Output::Sampled => {
            return Err("`textureSample` belongs to a fragment entry point".to_string())
        }
        Output::Writes(_) => {
            return Err("a vertex entry point cannot write a storage buffer".to_string())
        }
        Output::Colour(_) => {
            return Err("a vertex entry point cannot return a colour".to_string())
        }
    };
    if clip[3] <= 0.0 {
        return Ok(None);
    }
    let ndc = [clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]];
    // The coordinate the fragment stage reads, interpolated by the rasterizer.
    let varyings = match entry.varying {
        Some(Varying::Input(input)) => {
            let value = read(input)?;
            vec![value[0], value[1]]
        }
        Some(Varying::Constant([u, v])) => vec![u, v],
        None => Vec::new(),
    };
    Ok(Some(ShadedVertex {
        pos: [
            (ndc[0] * 0.5 + 0.5) * width,
            (1.0 - (ndc[1] * 0.5 + 0.5)) * height,
        ],
        inv_w: 1.0 / clip[3],
        // WebGPU's clip-space z is already in `[0, 1]`.
        depth: ndc[2].clamp(0.0, 1.0),
        varyings,
    }))
}
