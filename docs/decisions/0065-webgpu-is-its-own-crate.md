# 0065 — WebGPU is its own crate, and its first slice paints a mesh

Status: accepted (2026-12-11). Implemented: slice 1, engine and page. The engine half lives in
`swiftforge-webgpu` (WGSL subset and its info log, render pipeline, command
encoder, render pass, clear and triangles through the shared rasterizer;
`swiftforge-webgpu/tests/paint.rs` and `tests/wgsl.rs`). The page half lives
in `swiftforge-webapi/src/webgpu.rs`: `navigator.gpu`, the two Promises,
`getContext("webgpu")`, a real `features` `Set`, `GPUBufferUsage`, a
`Float32Array` into `writeBuffer`, and a `GPUValidationError` whose message
names the fault (`swiftforge-webapi/tests/webgpu.rs::a_navigator_gpu_triangle_reaches_the_canvas_pixels`,
`a_wgsl_shader_outside_the_subset_is_a_validation_error`,
`a_canvas_that_has_webgl_answers_null_for_webgpu`).

Slice 2 adds, in the same crate: indexed draws (`set_index_buffer`,
`draw_indexed`), several draws per pass, a depth attachment
(`DepthState`, `Compare`, `PassDesc::clear_depth`), and `samples: 4` as
the rasterizer's coverage anti-aliasing.

Slice 3 adds instancing and error scopes. `draw(count, instances)` repeats
the range once per instance index, and the WGSL subset reads
`@builtin(instance_index)` in the one form it can act on:
`vec4f(p + vec3f(a, b, c), 1.0)`, where a component is a number,
`f32(i)` or `f32(i) * k` (`Position::Stepped`). `Device` holds the error
scope stack, so a fault goes to the open scope and the call answers
`undefined` instead of throwing. What is left: textures and bind groups,
compute, `onuncapturederror`, and the capture of the faults that
`setPipeline`, `draw` and the buffer setters raise.

Slice 4 adds varyings and textures. The WGSL subset reads one `struct`
with a `@builtin(position) vec4f` and one `@location(n) vec2f`, one
`texture_2d<f32>` at `@binding(0)` and one `sampler` at `@binding(1)`, and
a fragment body of `return textureSample(t, s, in.uv)`. The vertex stage
writes the coordinate into `ShadedVertex::varyings`, the rasterizer
interpolates it, and the crate samples a nearest texel. A texture is
`rgba8unorm` and starts transparent black.

Slice 5 adds compute. `@compute @workgroup_size(n)` takes
`@builtin(global_invocation_id)`, and its body is a list of
`data[slot] = number;` writes, where the slot is a number or `id.x`. The
crate keeps the writes in a `ComputePipeline`, an encoder step, and
`dispatchWorkgroups` runs them at `submit`, in the order the page wrote
them. The buffer is a plain float buffer, so a render pass can draw from
what the dispatch wrote. `queue.writeTexture` now honours `bytesPerRow`.
What is left: the `onuncapturederror` event, other filter modes, and any
compute expression other than a slot and a number. The crate numbers
every object (`BufferId`, `PipelineId`, `TextureId`, `ViewId`, `EncoderId`,
`PassId`, `CommandBufferId`), so a pass survives the separate calls a page
makes, and it paints at `submit`, not at `end`: a recorded pass that is
never submitted changes no pixel (`tests/paint.rs::recording_a_pass_changes_no_pixel_until_the_submit`). Next: the JS boundary.

## Context

WebGL 1 and WebGL 2 now run on `swiftforge-canvas`'s software rasterizer: mip
chains, a real stencil buffer, edge coverage, vertex array objects, instanced
draws, framebuffers whose colour is a texture, `texStorage2D`, and uniform
blocks read from a buffer. The graphics gap list is down to one item: WebGPU.

AGENTS.md rule 7 says a second API surface is a second family, so it gets its
own crate, and the dependency edge points one way. Rule 2 says a placeholder is
not an answer. This ADR settles the shape before the first line is written,
because "add WebGPU to `swiftforge-canvas`" would break both rules.

## Decision

**`swiftforge-webgpu` owns WebGPU: its object model, its shading language, and
its validation. It paints through `swiftforge-canvas`'s rasterizer.**

- The crate owns adapter, device, queue, shader module, render pipeline, command
  encoder and render pass. `swiftforge-webapi` binds `navigator.gpu` and
  `getContext("webgpu")` on top of it. The edge is one way: webapi →
  webgpu → canvas.
- The shading language is WGSL. The first slice carries a written subset: a
  `@vertex` function reading `@location(k)` `vec3f`/`vec2f` inputs and returning
  `@builtin(position) vec4f`, and a `@fragment` function returning one
  `@location(0) vec4f` from constants or from one uniform buffer. A construct
  outside the subset is a compile error whose message names it — never a draw
  that paints nothing, and never a silent black frame.
- The first slice is the vertical path a page needs, and no more: the two
  Promises (`requestAdapter`, `requestDevice`), `configure`,
  `getCurrentTexture().createView()`, `createShaderModule`,
  `createRenderPipeline`, `createBuffer` with `queue.writeBuffer`,
  `createCommandEncoder`, `beginRenderPass`, `setPipeline`, `setVertexBuffer`,
  `draw`, `end`, `queue.submit`. Clear and triangles only: no textures, no bind
  groups beyond one uniform buffer, no compute, no multisampling, no depth
  attachment, no swap-chain presentation beyond the canvas drawing buffer.
- WebGPU validates more than WebGL, and the slice keeps that: a pipeline that
  does not match the pass, a buffer too short for its stride, or a module that
  does not compile produces a named validation error and leaves the canvas as
  it was.

## Why not translate WGSL to the GLSL subset

`swiftforge-canvas` already parses GLSL ES 1.00 and 3.00. Teaching it a third
dialect, or lowering WGSL to GLSL text, would put a second grammar in one file
family and would report a fault in a language the page never wrote. A separate
crate keeps each language's errors in its own words.

## Size, honestly

Roughly 2,500–3,500 lines: the WGSL parser and type checker (~800), the object
model and its validation (~700), the Promise plumbing and the JS bindings in
`swiftforge-webapi` (~800), and the tests (~400). This is several work sessions,
not one, and the stream brief says so instead of implying otherwise.

## Consequences

- Until the slice lands, `docs/standards/parity.md` and
  `docs/standards/compat.md` keep WebGPU in the missing column. No object is
  published early: a `navigator.gpu` that resolves to a device that cannot paint
  is the false result rule 2 forbids.
- The rasterizer is shared, so a page that shows WebGL and WebGPU content side
  by side looks consistent, and a fix in `shade_triangle` reaches both.
- `swiftforge-canvas` gains no WebGPU name. Its public surface stays one
  rasterizer plus one drawing buffer.

## Alternatives

- **WebGPU objects inside `swiftforge-canvas`.** Rejected by rule 7: a second
  API surface, a second language and a second resource model in the crate that
  owns the canvas rasterizer. The dependency edge would also point both ways.
- **Bind Metal and call it WebGPU.** Rejected: a different API, different
  shaders, and a page's WGSL would not run. It is also a platform service the
  slice does not need, because the software rasterizer is the reference path.
- **A `navigator.gpu` that answers `null` adapters until later.** Rejected by
  rule 2, and it teaches a page to code against a lie.
