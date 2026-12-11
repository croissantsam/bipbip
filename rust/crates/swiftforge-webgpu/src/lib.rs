//! WebGPU, slice 2: a software device that records render commands and paints
//! them into a drawing buffer when the queue is submitted.
//!
//! A page does not hold Rust borrows: `beginRenderPass`, `setPipeline`,
//! `setVertexBuffer`, `draw` and `end` arrive as separate calls, and the paint
//! happens later still, at `queue.submit`. So every object here is an id into
//! the device's registry, the drawing buffer sits behind an `Rc<RefCell<…>>`,
//! and nothing is painted until a command buffer is submitted — the same order
//! a GPU follows.
//!
//! ```text
//! let mut device = Device::new();
//! let pipeline = device.create_pipeline(code, "vs", "fs", 12, attributes)?;
//! let buffer = device.create_buffer(&vertices);
//! let encoder = device.create_encoder();
//! let desc = PassDesc::default();
//! let pass = device.begin_render_pass(encoder, surface, desc)?;
//! device.set_pipeline(pass, pipeline)?;
//! device.set_vertex_buffer(pass, buffer)?;
//! device.draw(pass, 0, 3)?;
//! device.end_pass(pass)?;
//! let commands = device.finish(encoder)?;
//! device.submit(&[commands])?;      // the pixels change here, not before
//! ```
//!
//! Clear, triangles, indexed draws, several draws in one pass, a depth test,
//! `samples: 4` coverage anti-aliasing, instancing, error scopes that capture a
//! fault instead of throwing, and sampled `rgba8unorm` textures read through a
//! bind group with a nearest sampler, and compute: a `@compute` body writes a
//! storage buffer, and `dispatchWorkgroups` runs it at `submit`. Validation
//! is not trimmed away with them: a draw with no pipeline, a buffer that cannot
//! feed it, or a count that is not whole triangles is an error that names the
//! fault, and the surface keeps the pixels it had (AGENTS.md rule 2).
//!
//! The JS boundary — `navigator.gpu`, the two Promises, the wrappers — is slice
//! 2 and lives in `swiftforge-webapi`. This crate knows no `Value`.

pub mod render;
pub mod wgsl;

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use swiftforge_canvas::CanvasSurface;

pub use render::{Attribute, Compare, DepthState, PassDesc, RenderPipeline};
pub use wgsl::{Index, Kind, Output, Position, Stage, Write};

/// A vertex buffer, as `createBuffer` numbered it.
pub type BufferId = u32;
/// A render pipeline, as `createRenderPipeline` numbered it.
pub type PipelineId = u32;
/// A texture, as `getCurrentTexture` or `createTexture` numbered it.
pub type TextureId = u32;
/// A view of a texture, which is what a render pass paints into.
pub type ViewId = u32;
/// A command encoder, as `createCommandEncoder` numbered it.
pub type EncoderId = u32;
/// One open render pass, as `beginRenderPass` numbered it.
pub type PassId = u32;
/// A finished list of commands, as `finish` numbered it.
pub type CommandBufferId = u32;
/// A bind group, as `createBindGroup` numbered it.
pub type BindGroupId = u32;

/// The floats of a vertex or uniform buffer.
#[derive(Default)]
pub(crate) struct Buffer {
    pub(crate) values: Vec<f32>,
}

/// The commands an encoder has recorded, in the order a page recorded them.
#[derive(Default)]
pub(crate) struct CommandList {
    pub(crate) commands: Vec<Step>,
}

/// A texture: the drawing buffer a page paints and presents, or an image a
/// page writes and samples.
pub(crate) enum Texture {
    Present(Rc<RefCell<CanvasSurface>>),
    Image(Image),
}

/// An image a page writes with `queue.writeTexture` and samples with
/// `textureSample`. The pixels are rgba8, row by row.
pub(crate) struct Image {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<u8>,
}

/// A bind group: the texture a `textureSample` reads, or the buffer a compute
/// body writes. The sampler is nearest, so it carries no state.
#[derive(Clone, Copy, Debug)]
pub(crate) struct BindGroup {
    pub(crate) view: Option<ViewId>,
    pub(crate) buffer: Option<BufferId>,
}

/// A compute pipeline: the writes its body makes, and its workgroup size.
pub(crate) struct ComputePipeline {
    pub(crate) writes: Vec<wgsl::Write>,
    pub(crate) workgroup: u32,
}

/// One compute pass a page has opened and not yet ended.
pub(crate) struct OpenComputePass {
    pub(crate) encoder: EncoderId,
    pub(crate) pipeline: Option<PipelineId>,
    pub(crate) bind: Option<BindGroupId>,
}

/// One step an encoder recorded, in the order the page wrote it.
pub(crate) enum Step {
    Render(render::Command),
    Compute {
        pipeline: PipelineId,
        bind: BindGroupId,
        workgroups: u32,
    },
}

/// A view of a texture. A pass names the view, as `colorAttachments` does.
pub(crate) struct TextureView {
    pub(crate) texture: TextureId,
}

/// A device: the registry of every object a page holds, and the queue that
/// paints.
#[derive(Default)]
pub struct Device {
    next_id: u32,
    pub(crate) buffers: HashMap<BufferId, Buffer>,
    pub(crate) pipelines: HashMap<PipelineId, RenderPipeline>,
    pub(crate) encoders: HashMap<EncoderId, CommandList>,
    pub(crate) passes: HashMap<PassId, render::OpenPass>,
    pub(crate) commands: HashMap<CommandBufferId, CommandList>,
    pub(crate) textures: HashMap<TextureId, Texture>,
    pub(crate) bind_groups: HashMap<BindGroupId, BindGroup>,
    pub(crate) compute_pipelines: HashMap<PipelineId, ComputePipeline>,
    pub(crate) compute_passes: HashMap<PassId, OpenComputePass>,
    /// The open error scopes, innermost last.
    pub(crate) scopes: Vec<Vec<String>>,
    /// The faults no scope captured, which `onuncapturederror` reports.
    pub(crate) uncaptured: Vec<String>,
    pub(crate) views: HashMap<ViewId, TextureView>,
}

impl Device {
    pub fn new() -> Device {
        Device::default()
    }

    /// `pushErrorScope`: faults the calls below it records land here.
    pub fn push_scope(&mut self) {
        self.scopes.push(Vec::new());
    }

    /// Whether a scope is open, which is when a fault is captured and the call
    /// returns nothing instead of throwing.
    pub fn scope_open(&self) -> bool {
        !self.scopes.is_empty()
    }

    /// `popErrorScope`: the first fault the innermost scope captured.
    pub fn pop_scope(&mut self) -> Option<String> {
        self.scopes.pop().and_then(|scope| scope.into_iter().next())
    }

    /// Record a fault: into the open scope, or as one no scope captured.
    pub fn capture(&mut self, message: &str) {
        match self.scopes.last_mut() {
            Some(scope) => scope.push(message.to_string()),
            None => self.uncaptured.push(message.to_string()),
        }
    }

    /// The faults no scope captured, taken once, as `onuncapturederror` wants.
    pub fn take_uncaptured(&mut self) -> Vec<String> {
        std::mem::take(&mut self.uncaptured)
    }

    /// The next id of any family. One counter keeps a mixed-up id from landing
    /// on a real object of another kind.
    fn alloc(&mut self) -> u32 {
        self.next_id += 1;
        self.next_id
    }

    /// `createBuffer` with its contents: the floats a page wrote.
    pub fn create_buffer(&mut self, values: &[f32]) -> BufferId {
        let id = self.alloc();
        self.buffers.insert(
            id,
            Buffer {
                values: values.to_vec(),
            },
        );
        id
    }

    /// `queue.writeBuffer`: write `values` at `offset` words, which is the
    /// byte offset WebGPU takes divided by four. A write past the end grows the
    /// buffer with zeros, as a page that sized it too small deserves.
    pub fn write_buffer(
        &mut self,
        buffer: BufferId,
        offset: usize,
        values: &[f32],
    ) -> Result<(), String> {
        let Some(slot) = self.buffers.get_mut(&buffer) else {
            return Err(format!("there is no buffer {buffer}"));
        };
        if slot.values.len() < offset + values.len() {
            slot.values.resize(offset + values.len(), 0.0);
        }
        slot.values[offset..offset + values.len()].copy_from_slice(values);
        Ok(())
    }

    /// `createRenderPipeline`, validation included.
    pub fn create_pipeline(
        &mut self,
        code: &str,
        vertex_entry: &str,
        fragment_entry: &str,
        stride: u32,
        attributes: Vec<Attribute>,
        depth: Option<DepthState>,
        samples: u32,
    ) -> Result<PipelineId, String> {
        let pipeline = RenderPipeline::create(
            code,
            vertex_entry,
            fragment_entry,
            stride,
            attributes,
            depth,
            samples,
        )?;
        let id = self.alloc();
        self.pipelines.insert(id, pipeline);
        Ok(id)
    }

    /// `createComputePipeline`: the writes of a `@compute` entry point.
    pub fn create_compute_pipeline(
        &mut self,
        code: &str,
        entry: &str,
    ) -> Result<PipelineId, String> {
        let entries = wgsl::parse(code)?;
        let found = entries
            .iter()
            .find(|found| found.stage == Stage::Compute && found.name == entry)
            .ok_or_else(|| {
                format!("the shader has no `@compute` entry point named `{entry}`")
            })?;
        let Output::Writes(writes) = found.output.clone() else {
            return Err(format!("`{entry}` is not a compute body"));
        };
        let id = self.alloc();
        self.compute_pipelines.insert(
            id,
            ComputePipeline {
                writes,
                workgroup: found.workgroup,
            },
        );
        Ok(id)
    }

    /// `createCommandEncoder`.
    pub fn create_encoder(&mut self) -> EncoderId {
        let id = self.alloc();
        self.encoders.insert(id, CommandList::default());
        id
    }

    /// `getCurrentTexture`: the drawing buffer a page paints, wrapped as the
    /// texture WebGPU names.
    pub fn create_texture(&mut self, surface: Rc<RefCell<CanvasSurface>>) -> TextureId {
        let id = self.alloc();
        self.textures.insert(id, Texture::Present(surface));
        id
    }

    /// `createTexture({ size, format: 'rgba8unorm' })`: an image a page writes
    /// and a pass samples. The pixels start transparent black.
    pub fn create_image_texture(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<TextureId, String> {
        if width == 0 || height == 0 {
            return Err(format!(
                "a texture needs a size; `{width}x{height}` is refused"
            ));
        }
        let id = self.alloc();
        self.textures.insert(
            id,
            Texture::Image(Image {
                width,
                height,
                pixels: vec![0; (width * height * 4) as usize],
            }),
        );
        Ok(id)
    }

    /// `queue.writeTexture`: the rgba8 pixels of an image texture, row by row.
    pub fn write_texture(
        &mut self,
        texture: TextureId,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<(), String> {
        let Some(Texture::Image(image)) = self.textures.get_mut(&texture) else {
            return Err(format!(
                "there is no image texture {texture}; the canvas buffer is not one"
            ));
        };
        let needed = (width * height * 4) as usize;
        if pixels.len() < needed {
            return Err(format!(
                "the write names {width}x{height} pixels and hands {} bytes",
                pixels.len()
            ));
        }
        let (tw, th) = (image.width, image.height);
        if width > tw || height > th {
            return Err(format!(
                "the write paints {width}x{height} into a {tw}x{th} texture"
            ));
        }
        image.pixels = pixels[..needed].to_vec();
        Ok(())
    }

    /// `createBindGroup`: the texture a `textureSample` reads.
    pub fn create_bind_group(&mut self, view: ViewId) -> Result<BindGroupId, String> {
        if !self.views.contains_key(&view) {
            return Err(format!("there is no texture view {view}"));
        }
        let id = self.alloc();
        self.bind_groups.insert(
            id,
            BindGroup {
                view: Some(view),
                buffer: None,
            },
        );
        Ok(id)
    }

    /// `createBindGroup` with a buffer resource: the storage buffer a compute
    /// body writes.
    pub fn create_buffer_bind_group(&mut self, buffer: BufferId) -> Result<BindGroupId, String> {
        if !self.buffers.contains_key(&buffer) {
            return Err(format!("there is no buffer {buffer}"));
        }
        let id = self.alloc();
        self.bind_groups.insert(
            id,
            BindGroup {
                view: None,
                buffer: Some(buffer),
            },
        );
        Ok(id)
    }

    /// `createView` on a texture. Slice 1 has no mip range and no format
    /// choice, so a view is the whole texture.
    pub fn create_view(&mut self, texture: TextureId) -> Result<ViewId, String> {
        if !self.textures.contains_key(&texture) {
            return Err(format!("there is no texture {texture}"));
        }
        let id = self.alloc();
        self.views.insert(id, TextureView { texture });
        Ok(id)
    }

    /// `beginRenderPass`: one open pass on the surface of `view`, which it
    /// owns until it ends.
    pub fn begin_render_pass(
        &mut self,
        encoder: EncoderId,
        view: ViewId,
        desc: PassDesc,
    ) -> Result<PassId, String> {
        if !self.encoders.contains_key(&encoder) {
            return Err(format!("there is no encoder {encoder}"));
        }
        let Some(view) = self.views.get(&view) else {
            return Err(format!("there is no texture view {view}"));
        };
        let surface = match self.textures.get(&view.texture) {
            Some(Texture::Present(surface)) => surface.clone(),
            Some(Texture::Image(_)) => {
                return Err(
                    "a render pass paints the canvas; an image texture is a bind group resource"
                        .to_string(),
                )
            }
            None => return Err("the texture of this view is gone".to_string()),
        };
        let id = self.alloc();
        self.passes.insert(
            id,
            render::OpenPass {
                encoder,
                surface,
                desc,
                pipeline: None,
                buffer: None,
                indices: None,
                bind: None,
                draws: Vec::new(),
            },
        );
        Ok(id)
    }

    fn pass_mut(&mut self, pass: PassId) -> Result<&mut render::OpenPass, String> {
        self.passes
            .get_mut(&pass)
            .ok_or_else(|| format!("there is no open render pass {pass}"))
    }

    /// `setPipeline` on an open pass.
    pub fn set_pipeline(&mut self, pass: PassId, pipeline: PipelineId) -> Result<(), String> {
        if !self.pipelines.contains_key(&pipeline) {
            return Err(format!("there is no render pipeline {pipeline}"));
        }
        self.pass_mut(pass)?.pipeline = Some(pipeline);
        Ok(())
    }

    /// `setBindGroup` on an open pass: the texture a `textureSample` reads.
    pub fn set_bind_group(&mut self, pass: PassId, group: BindGroupId) -> Result<(), String> {
        if !self.bind_groups.contains_key(&group) {
            return Err(format!("there is no bind group {group}"));
        }
        self.pass_mut(pass)?.bind = Some(group);
        Ok(())
    }

    /// `setVertexBuffer` on an open pass.
    pub fn set_vertex_buffer(&mut self, pass: PassId, buffer: BufferId) -> Result<(), String> {
        if !self.buffers.contains_key(&buffer) {
            return Err(format!("there is no buffer {buffer}"));
        }
        self.pass_mut(pass)?.buffer = Some(buffer);
        Ok(())
    }

    /// `setIndexBuffer` on an open pass. The indices sit in a buffer of floats:
    /// a page writes them from a `Float32Array`, and `drawIndexed` reads them
    /// back as whole vertex numbers.
    pub fn set_index_buffer(&mut self, pass: PassId, buffer: BufferId) -> Result<(), String> {
        if !self.buffers.contains_key(&buffer) {
            return Err(format!("there is no buffer {buffer}"));
        }
        self.pass_mut(pass)?.indices = Some((buffer, 0));
        Ok(())
    }

    /// `drawIndexed(count, firstIndex)`: `count` indices from the index buffer,
    /// three at a time. Every index must name a vertex the buffer holds.
    pub fn draw_indexed(
        &mut self,
        pass: PassId,
        first_index: u32,
        count: u32,
    ) -> Result<(), String> {
        let Some(pipeline) = self.pass_mut(pass)?.pipeline else {
            return Err(
                "`drawIndexed` needs a pipeline; call `setPipeline` before `drawIndexed`"
                    .to_string(),
            );
        };
        if count % 3 != 0 {
            return Err(format!(
                "`drawIndexed({first_index}, {count})` is not a whole number of `triangle-list` triangles"
            ));
        }
        let Some((buffer, _)) = self.pass_mut(pass)?.indices else {
            return Err(
                "`drawIndexed` needs an index buffer; call `setIndexBuffer` before it".to_string(),
            );
        };
        let (reads_vertices, floats_per_vertex) = match self.pipelines.get(&pipeline) {
            Some(pipeline) => (pipeline.reads_vertices(), pipeline.floats_per_vertex()),
            None => return Err(format!("there is no render pipeline {pipeline}")),
        };
        let indices = self
            .buffers
            .get(&buffer)
            .ok_or_else(|| format!("there is no index buffer {buffer}"))?;
        let start = first_index as usize;
        let end = start + count as usize;
        if indices.values.len() < end {
            return Err(format!(
                "`drawIndexed` reads {end} indices and the index buffer holds {}",
                indices.values.len()
            ));
        }
        let last = indices.values[start..end]
            .iter()
            .copied()
            .fold(0.0f32, f32::max);
        if reads_vertices {
            let vertex_buffer = self.pass_mut(pass)?.buffer.ok_or_else(|| {
                "`drawIndexed` needs a vertex buffer; call `setVertexBuffer`".to_string()
            })?;
            let values = self
                .buffers
                .get(&vertex_buffer)
                .ok_or_else(|| format!("there is no buffer {vertex_buffer}"))?;
            let needed = (last as usize + 1) * floats_per_vertex;
            if values.values.len() < needed {
                return Err(format!(
                    "the index buffer names vertex {} and the vertex buffer holds {} vertices",
                    last as usize,
                    values.values.len() / floats_per_vertex
                ));
            }
        }
        let pass = self.pass_mut(pass)?;
        let draw = render::Draw {
            pipeline,
            buffer: pass.buffer,
            indices: Some((buffer, first_index)),
            bind: pass.bind,
            range: (first_index, count),
            instances: 1,
        };
        pass.draws.push(draw);
        Ok(())
    }

    /// `beginComputePass` on an encoder.
    pub fn begin_compute_pass(&mut self, encoder: EncoderId) -> Result<PassId, String> {
        if !self.encoders.contains_key(&encoder) {
            return Err(format!("there is no encoder {encoder}"));
        }
        let id = self.alloc();
        self.compute_passes.insert(
            id,
            OpenComputePass {
                encoder,
                pipeline: None,
                bind: None,
            },
        );
        Ok(id)
    }

    fn compute_pass_mut(&mut self, pass: PassId) -> Result<&mut OpenComputePass, String> {
        self.compute_passes
            .get_mut(&pass)
            .ok_or_else(|| format!("there is no open compute pass {pass}"))
    }

    /// `setPipeline` on an open compute pass.
    pub fn set_compute_pipeline(
        &mut self,
        pass: PassId,
        pipeline: PipelineId,
    ) -> Result<(), String> {
        if !self.compute_pipelines.contains_key(&pipeline) {
            return Err(format!("there is no compute pipeline {pipeline}"));
        }
        self.compute_pass_mut(pass)?.pipeline = Some(pipeline);
        Ok(())
    }

    /// `setBindGroup` on an open compute pass.
    pub fn set_compute_bind_group(
        &mut self,
        pass: PassId,
        group: BindGroupId,
    ) -> Result<(), String> {
        let Some(bind) = self.bind_groups.get(&group) else {
            return Err(format!("there is no bind group {group}"));
        };
        if bind.buffer.is_none() {
            return Err(
                "a compute pass binds a storage buffer; this bind group names a texture".to_string(),
            );
        }
        self.compute_pass_mut(pass)?.bind = Some(group);
        Ok(())
    }

    /// `dispatchWorkgroups`: record the work, which `submit` runs.
    pub fn dispatch_workgroups(&mut self, pass: PassId, workgroups: u32) -> Result<(), String> {
        if workgroups == 0 {
            return Err("`dispatchWorkgroups(0)` runs nothing".to_string());
        }
        let open = self
            .compute_passes
            .get(&pass)
            .ok_or_else(|| format!("there is no open compute pass {pass}"))?;
        let Some(pipeline) = open.pipeline else {
            return Err(
                "a dispatch needs a pipeline; call `setPipeline` before `dispatchWorkgroups`"
                    .to_string(),
            );
        };
        let Some(bind) = open.bind else {
            return Err(
                "a dispatch needs a bind group; call `setBindGroup` before `dispatchWorkgroups`"
                    .to_string(),
            );
        };
        let encoder = open.encoder;
        let Some(list) = self.encoders.get_mut(&encoder) else {
            return Err(format!("the encoder {encoder} is gone"));
        };
        list.commands.push(Step::Compute {
            pipeline,
            bind,
            workgroups,
        });
        Ok(())
    }

    /// `end()` on a compute pass.
    pub fn end_compute_pass(&mut self, pass: PassId) -> Result<(), String> {
        self.compute_passes
            .remove(&pass)
            .map(|_| ())
            .ok_or_else(|| format!("there is no open compute pass {pass}"))
    }

    /// Run one recorded dispatch: every invocation writes the slots its body
    /// names.
    fn run_compute(
        &mut self,
        pipeline: PipelineId,
        bind: BindGroupId,
        workgroups: u32,
    ) -> Result<(), String> {
        let Some(program) = self.compute_pipelines.get(&pipeline) else {
            return Err(format!("there is no compute pipeline {pipeline}"));
        };
        let writes = program.writes.clone();
        let workgroup = program.workgroup.max(1);
        let Some(group) = self.bind_groups.get(&bind) else {
            return Err(format!("there is no bind group {bind}"));
        };
        let Some(buffer) = group.buffer else {
            return Err("the bind group names no storage buffer".to_string());
        };
        let Some(slot) = self.buffers.get_mut(&buffer) else {
            return Err(format!("there is no buffer {buffer}"));
        };
        for work in 0..workgroups {
            for local in 0..workgroup {
                let invocation = (work * workgroup + local) as usize;
                for write in &writes {
                    let index = match write.index {
                        wgsl::Index::Fixed(index) => index,
                        wgsl::Index::Invocation => invocation,
                    };
                    if slot.values.len() <= index {
                        slot.values.resize(index + 1, 0.0);
                    }
                    slot.values[index] = write.value;
                }
            }
        }
        Ok(())
    }

    /// `draw(first, count, instances)`: `count` vertices from `first`, three at
    /// a time, repeated once per instance index. WebGPU validates a draw when
    /// it is issued, so this does too.
    pub fn draw(
        &mut self,
        pass: PassId,
        first: u32,
        count: u32,
        instances: u32,
    ) -> Result<(), String> {
        if instances == 0 {
            return Err("`draw` needs at least one instance".to_string());
        }
        let Some(pipeline) = self.pass_mut(pass)?.pipeline else {
            return Err(
                "a draw needs a pipeline; call `setPipeline` before `draw`".to_string(),
            );
        };
        if count % 3 != 0 {
            return Err(format!(
                "`draw({first}, {count})` is not a whole number of `triangle-list` triangles"
            ));
        }
        let (reads_vertices, floats_per_vertex) = match self.pipelines.get(&pipeline) {
            Some(pipeline) => (pipeline.reads_vertices(), pipeline.floats_per_vertex()),
            None => return Err(format!("there is no render pipeline {pipeline}")),
        };
        if reads_vertices {
            let buffer = self.pass_mut(pass)?.buffer.ok_or_else(|| {
                "a draw needs a vertex buffer; call `setVertexBuffer`".to_string()
            })?;
            let values = self
                .buffers
                .get(&buffer)
                .ok_or_else(|| format!("there is no buffer {buffer}"))?;
            let needed = (first as usize + count as usize) * floats_per_vertex;
            if values.values.len() < needed {
                return Err(format!(
                    "the draw reads {needed} floats and the vertex buffer holds {}",
                    values.values.len()
                ));
            }
        }
        let pass = self.pass_mut(pass)?;
        let draw = render::Draw {
            pipeline,
            buffer: pass.buffer,
            indices: None,
            bind: pass.bind,
            range: (first, count),
            instances,
        };
        pass.draws.push(draw);
        Ok(())
    }

    /// `end()` on a render pass: record it, paint nothing yet.
    pub fn end_pass(&mut self, pass: PassId) -> Result<(), String> {
        let open = self
            .passes
            .remove(&pass)
            .ok_or_else(|| format!("there is no open render pass {pass}"))?;
        let command = render::Command {
            surface: open.surface,
            desc: open.desc,
            pipeline: open.pipeline,
            buffer: open.buffer,
            indices: open.indices,
            draws: open.draws,
        };
        match self.encoders.get_mut(&open.encoder) {
            Some(encoder) => {
                encoder.commands.push(Step::Render(command));
                Ok(())
            }
            None => Err(format!("the encoder {} is gone", open.encoder)),
        }
    }

    /// `finish()`: the commands become a buffer a page can submit. An encoder
    /// with an open pass is refused, as WebGPU refuses it.
    pub fn finish(&mut self, encoder: EncoderId) -> Result<CommandBufferId, String> {
        if self
            .passes
            .values()
            .any(|pass| pass.encoder == encoder)
            || self
                .compute_passes
                .values()
                .any(|pass| pass.encoder == encoder)
        {
            return Err(format!(
                "the encoder {encoder} still has an open render pass; call `end` on it first"
            ));
        }
        let list = self
            .encoders
            .remove(&encoder)
            .ok_or_else(|| format!("there is no encoder {encoder}"))?;
        let id = self.alloc();
        self.commands.insert(id, list);
        Ok(id)
    }

    /// `queue.submit`: paint every command, in order. The pixels change here
    /// and nowhere earlier, which is the one rule this refactor exists for.
    pub fn submit(&mut self, commands: &[CommandBufferId]) -> Result<(), String> {
        for id in commands {
            // Taken out of the registry for the walk, so a step can borrow the
            // device mutably while it runs.
            let Some(list) = self.commands.remove(id) else {
                return Err(format!("there is no command buffer {id}"));
            };
            for step in &list.commands {
                match step {
                    Step::Render(command) => render::paint(
                        command,
                        &self.pipelines,
                        &self.buffers,
                        &self.bind_groups,
                        &self.views,
                        &self.textures,
                    )?,
                    Step::Compute {
                        pipeline,
                        bind,
                        workgroups,
                    } => self.run_compute(*pipeline, *bind, *workgroups)?,
                }
            }
            self.commands.insert(*id, list);
        }
        Ok(())
    }
}
