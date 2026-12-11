//! WebGPU on the engine's own rasterizer: `navigator.gpu` answers an adapter
//! and a device, `getContext("webgpu")` answers a canvas context, a pipeline is
//! recorded and submitted, and the pixels reach the canvas.
//!
//! The promise chain is settled by the microtask queue, and the test reads the
//! result through a second script, so the engine decides whether the page
//! passed, not a Rust mirror of it.

use std::cell::RefCell;
use std::rc::Rc;

use swiftforge_html::parse;
use swiftforge_js::Interpreter;
use swiftforge_webapi::{EventLoop, WebContext};

fn setup(html: &str) -> (WebContext, Interpreter<'static>) {
    let parsed = parse(html);
    let dom = Rc::new(RefCell::new(parsed));
    let ctx = WebContext::new_with_dom(dom);
    let ctx = Box::leak(Box::new(ctx));
    let mut interp = Interpreter::new(ctx);
    ctx.install_globals(&mut interp);
    (WebContext::from_state(ctx.state.clone()), interp)
}

/// Run a script, then settle every promise it started.
fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
    interp.drain_microtasks().expect("the promise chain settles");
}

/// The WGSL the tests use: one triangle, one constant colour.
const WGSL: &str = r#"
@vertex
fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
    return vec4f(p, 1.0);
}

@fragment
fn fs() -> @location(0) vec4f {
    return vec4f(0.0, 0.0, 1.0, 1.0);
}
"#;

#[test]
fn a_navigator_gpu_triangle_reaches_the_canvas_pixels() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    let script = format!(
        r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {{
  if (!(adapter.features instanceof Set)) {{ throw new Error('features is not a Set'); }}
  if (adapter.features.size !== 0) {{ throw new Error('features is not empty'); }}
  return adapter.requestDevice();
}}).then(function (device) {{
  var canvas = document.getElementById('c');
  var gpu = canvas.getContext('webgpu');
  gpu.configure({{ device: device, format: 'bgra8unorm' }});
  var module = device.createShaderModule({{ code: {code} }});
  var pipeline = device.createRenderPipeline({{
    vertex: {{ module: module, entryPoint: 'vs', buffers: [{{ arrayStride: 12, attributes: [{{ shaderLocation: 0, offset: 0, format: 'float32x3' }}] }}] }},
    fragment: {{ module: module, entryPoint: 'fs', targets: [{{ format: 'bgra8unorm' }}] }}
  }});
  var vertices = new Float32Array([-1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0]);
  var buffer = device.createBuffer({{ size: vertices.byteLength, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST }});
  device.queue.writeBuffer(buffer, 0, vertices);
  var encoder = device.createCommandEncoder();
  var pass = encoder.beginRenderPass({{ colorAttachments: [{{
    view: gpu.getCurrentTexture().createView(),
    clearValue: {{ r: 0.0, g: 0.0, b: 0.0, a: 1.0 }},
    loadOp: 'clear',
    storeOp: 'store'
  }}] }});
  pass.setPipeline(pipeline);
  pass.setVertexBuffer(0, buffer);
  pass.draw(3);
  pass.end();
  device.queue.submit([encoder.finish()]);
  outcome = 'painted';
}}).catch(function (e) {{ outcome = 'failed: ' + (e && e.message ? e.message : e); }});
"#,
        code = format!("{WGSL:?}"),
    );
    run(&ctx, &mut interp, &script);
    // A script that throws fails the test with the page's own message.
    run(
        &ctx,
        &mut interp,
        "if (outcome !== 'painted') { throw new Error(String(outcome)); }",
    );

    let snapshots = ctx.canvas_snapshots();
    assert_eq!(snapshots.len(), 1, "one canvas has pixels");
    let (_, width, height, _, pixels) = &snapshots[0];
    assert_eq!((*width, *height), (8, 8));
    let at = |x: usize, y: usize| {
        let i = (y * 8 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    assert_eq!(at(4, 4), [0, 0, 255, 255], "the middle of the triangle is blue");
    assert_eq!(at(4, 0), [0, 0, 0, 255], "the top middle keeps the clear colour");
}

#[test]
fn a_wgsl_shader_outside_the_subset_is_a_validation_error() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    let script = r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {
  return adapter.requestDevice();
}).then(function (device) {
  var module = device.createShaderModule({ code: 'const SCALE: f32 = 2.0; @vertex fn vs() -> @builtin(position) vec4f { return vec4f(0.0, 0.0, 0.0, 1.0); }' });
  try {
    device.createRenderPipeline({
      vertex: { module: module, entryPoint: 'vs', buffers: [] },
      fragment: { module: module, entryPoint: 'vs' }
    });
    outcome = 'compiled';
  } catch (e) {
    outcome = String(e && e.message ? e.message : e);
  }
}).catch(function (e) { outcome = 'failed: ' + (e && e.message ? e.message : e); });
"#;
    run(&ctx, &mut interp, script);
    run(
        &ctx,
        &mut interp,
        "if (outcome.indexOf('const SCALE') < 0) { throw new Error('the error does not name the construct: ' + outcome); }",
    );
}

#[test]
fn a_canvas_that_has_webgl_answers_null_for_webgpu() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var c = document.getElementById('c');
if (!c.getContext('webgl')) { throw new Error('webgl answered nothing'); }
if (c.getContext('webgpu') !== null) { throw new Error('a canvas that has webgl also answered webgpu'); }
"#,
    );
}

#[test]
fn an_index_buffer_and_a_second_draw_paint_in_one_pass() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    let script = format!(
        r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {{
  return adapter.requestDevice();
}}).then(function (device) {{
  var gpu = document.getElementById('c').getContext('webgpu');
  gpu.configure({{ device: device, format: 'bgra8unorm' }});
  var module = device.createShaderModule({{ code: {code} }});
  var pipeline = device.createRenderPipeline({{
    vertex: {{ module: module, entryPoint: 'vs', buffers: [{{ arrayStride: 12, attributes: [{{ shaderLocation: 0, offset: 0, format: 'float32x3' }}] }}] }},
    fragment: {{ module: module, entryPoint: 'fs', targets: [{{ format: 'bgra8unorm' }}] }}
  }});
  // Three vertices on one point paint nothing; the next three form the triangle.
  var vertices = new Float32Array([0.5, 0.5, 0.0, 0.5, 0.5, 0.0, 0.5, 0.5, 0.0, -1.0, -1.0, 0.0, 1.0, -1.0, 0.0, 0.0, 1.0, 0.0]);
  var buffer = device.createBuffer({{ size: vertices.byteLength, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST }});
  device.queue.writeBuffer(buffer, 0, vertices);
  var indices = new Float32Array([3.0, 4.0, 5.0]);
  var indexBuffer = device.createBuffer({{ size: indices.byteLength, usage: GPUBufferUsage.INDEX | GPUBufferUsage.COPY_DST }});
  device.queue.writeBuffer(indexBuffer, 0, indices);
  var encoder = device.createCommandEncoder();
  var pass = encoder.beginRenderPass({{ colorAttachments: [{{
    view: gpu.getCurrentTexture().createView(),
    clearValue: {{ r: 0.0, g: 0.0, b: 0.0, a: 1.0 }},
    loadOp: 'clear',
    storeOp: 'store'
  }}] }});
  pass.setPipeline(pipeline);
  pass.setVertexBuffer(0, buffer);
  pass.setIndexBuffer(indexBuffer, 'uint32');
  pass.drawIndexed(3);
  pass.draw(3, 1, 3);
  pass.end();
  device.queue.submit([encoder.finish()]);
  outcome = 'painted';
}}).catch(function (e) {{ outcome = 'failed: ' + (e && e.message ? e.message : e); }});
"#,
        code = format!("{WGSL:?}"),
    );
    run(&ctx, &mut interp, &script);
    run(
        &ctx,
        &mut interp,
        "if (outcome !== 'painted') { throw new Error(String(outcome)); }",
    );
    let snapshots = ctx.canvas_snapshots();
    let (_, _, _, _, pixels) = &snapshots[0];
    let i = (4 * 8 + 4) * 4;
    assert_eq!(pixels[i..i + 4], [0, 0, 255, 255], "both draws painted the triangle");
}

#[test]
fn a_depth_attachment_keeps_the_nearer_triangle() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    let red = format!(
        "{}",
        r#"
@vertex
fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
    return vec4f(p, 1.0);
}

@fragment
fn fs() -> @location(0) vec4f {
    return vec4f(1.0, 0.0, 0.0, 1.0);
}
"#
    );
    let blue = format!(
        "{}",
        r#"
@vertex
fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f {
    return vec4f(p, 1.0);
}

@fragment
fn fs() -> @location(0) vec4f {
    return vec4f(0.0, 0.0, 1.0, 1.0);
}
"#
    );
    let script = format!(
        r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {{
  return adapter.requestDevice();
}}).then(function (device) {{
  var gpu = document.getElementById('c').getContext('webgpu');
  gpu.configure({{ device: device, format: 'bgra8unorm' }});
  function build(code) {{
    var module = device.createShaderModule({{ code: code }});
    return device.createRenderPipeline({{
      vertex: {{ module: module, entryPoint: 'vs', buffers: [{{ arrayStride: 12, attributes: [{{ shaderLocation: 0, offset: 0, format: 'float32x3' }}] }}] }},
      fragment: {{ module: module, entryPoint: 'fs', targets: [{{ format: 'bgra8unorm' }}] }},
      depthStencil: {{ format: 'depth24plus', depthWriteEnabled: true, depthCompare: 'less' }}
    }});
  }}
  function bufferAt(z) {{
    var data = new Float32Array([-1.0, -1.0, z, 1.0, -1.0, z, 0.0, 1.0, z]);
    var buffer = device.createBuffer({{ size: data.byteLength, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST }});
    device.queue.writeBuffer(buffer, 0, data);
    return buffer;
  }}
  var near = build({near});
  var far = build({far});
  var nearBuffer = bufferAt(0.2);
  var farBuffer = bufferAt(0.9);
  var view = gpu.getCurrentTexture().createView();
  var encoder = device.createCommandEncoder();
  var pass = encoder.beginRenderPass({{
    colorAttachments: [{{ view: view, clearValue: {{ r: 0.0, g: 0.0, b: 0.0, a: 1.0 }}, loadOp: 'clear', storeOp: 'store' }}],
    depthStencilAttachment: {{ view: view, depthClearValue: 1.0, depthLoadOp: 'clear', depthStoreOp: 'store' }}
  }});
  pass.setPipeline(near);
  pass.setVertexBuffer(0, nearBuffer);
  pass.draw(3);
  pass.setPipeline(far);
  pass.setVertexBuffer(0, farBuffer);
  pass.draw(3);
  pass.end();
  device.queue.submit([encoder.finish()]);
  outcome = 'painted';
}}).catch(function (e) {{ outcome = 'failed: ' + (e && e.message ? e.message : e); }});
"#,
        near = format!("{red:?}"),
        far = format!("{blue:?}"),
    );
    run(&ctx, &mut interp, &script);
    run(
        &ctx,
        &mut interp,
        "if (outcome !== 'painted') { throw new Error(String(outcome)); }",
    );
    let snapshots = ctx.canvas_snapshots();
    let (_, _, _, _, pixels) = &snapshots[0];
    let i = (4 * 8 + 4) * 4;
    assert_eq!(
        pixels[i..i + 4],
        [255, 0, 0, 255],
        "the far blue triangle loses the depth test"
    );
}

#[test]
fn multisample_four_builds_and_eight_is_refused() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    let script = r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {
  return adapter.requestDevice();
}).then(function (device) {
  function pipelineFor(count) {
    var module = device.createShaderModule({ code: '@vertex fn vs(@location(0) p: vec3f) -> @builtin(position) vec4f { return vec4f(p, 1.0); } @fragment fn fs() -> @location(0) vec4f { return vec4f(0.0, 0.0, 1.0, 1.0); }' });
    return device.createRenderPipeline({
      vertex: { module: module, entryPoint: 'vs', buffers: [{ arrayStride: 12, attributes: [{ shaderLocation: 0, offset: 0, format: 'float32x3' }] }] },
      fragment: { module: module, entryPoint: 'fs', targets: [{ format: 'bgra8unorm' }] },
      multisample: { count: count }
    });
  }
  pipelineFor(4);
  try {
    pipelineFor(8);
    outcome = 'accepted-eight';
  } catch (e) {
    outcome = 'refused: ' + (e && e.message ? e.message : e);
  }
}).catch(function (e) { outcome = 'failed: ' + (e && e.message ? e.message : e); });
"#;
    run(&ctx, &mut interp, script);
    run(
        &ctx,
        &mut interp,
        "if (outcome.indexOf('multisample.count: 8') < 0) { throw new Error('the refusal does not name the count: ' + outcome); }",
    );
}

#[test]
fn a_second_instance_paints_a_moved_copy() {
    let stepped = r#"
@vertex
fn vs(@location(0) p: vec3f, @builtin(instance_index) i: u32) -> @builtin(position) vec4f {
    return vec4f(p + vec3f(f32(i) * 1.0, 0.0, 0.0), 1.0);
}

@fragment
fn fs() -> @location(0) vec4f {
    return vec4f(0.0, 0.0, 1.0, 1.0);
}
"#;
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    let script = format!(
        r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {{
  return adapter.requestDevice();
}}).then(function (device) {{
  var gpu = document.getElementById('c').getContext('webgpu');
  gpu.configure({{ device: device, format: 'bgra8unorm' }});
  var module = device.createShaderModule({{ code: {code} }});
  var pipeline = device.createRenderPipeline({{
    vertex: {{ module: module, entryPoint: 'vs', buffers: [{{ arrayStride: 12, attributes: [{{ shaderLocation: 0, offset: 0, format: 'float32x3' }}] }}] }},
    fragment: {{ module: module, entryPoint: 'fs', targets: [{{ format: 'bgra8unorm' }}] }}
  }});
  var vertices = new Float32Array([-1.0, -1.0, 0.0, -0.5, -1.0, 0.0, -1.0, 0.9, 0.0]);
  var buffer = device.createBuffer({{ size: vertices.byteLength, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST }});
  device.queue.writeBuffer(buffer, 0, vertices);
  var encoder = device.createCommandEncoder();
  var pass = encoder.beginRenderPass({{ colorAttachments: [{{
    view: gpu.getCurrentTexture().createView(),
    clearValue: {{ r: 0.0, g: 0.0, b: 0.0, a: 1.0 }},
    loadOp: 'clear',
    storeOp: 'store'
  }}] }});
  pass.setPipeline(pipeline);
  pass.setVertexBuffer(0, buffer);
  pass.draw(3, 2);
  pass.end();
  device.queue.submit([encoder.finish()]);
  outcome = 'painted';
}}).catch(function (e) {{ outcome = 'failed: ' + (e && e.message ? e.message : e); }});
"#,
        code = format!("{stepped:?}"),
    );
    run(&ctx, &mut interp, &script);
    run(
        &ctx,
        &mut interp,
        "if (outcome !== 'painted') { throw new Error(String(outcome)); }",
    );
    let snapshots = ctx.canvas_snapshots();
    let (_, _, _, _, pixels) = &snapshots[0];
    let at = |x: usize, y: usize| {
        let i = (y * 8 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    assert_eq!(at(1, 6), [0, 0, 255, 255], "the first copy stays on the left");
    assert_eq!(at(5, 6), [0, 0, 255, 255], "the second copy sits on the right");
}

#[test]
fn an_error_scope_captures_a_bad_pipeline() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    let script = r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {
  return adapter.requestDevice();
}).then(function (device) {
  device.pushErrorScope('validation');
  var module = device.createShaderModule({ code: '@vertex fn vs() -> @builtin(position) vec4f { return vec4f(0.0, 0.0, 0.0, 1.0); }' });
  var made = device.createRenderPipeline({
    vertex: { module: module, entryPoint: 'nope', buffers: [] },
    fragment: { module: module, entryPoint: 'nope' }
  });
  if (made !== undefined) { throw new Error('a scope should make the call return undefined'); }
  return device.popErrorScope();
}).then(function (captured) {
  outcome = captured === null ? 'no-error' : captured.class + ': ' + captured.message;
}).catch(function (e) { outcome = 'failed: ' + (e && e.message ? e.message : e); });
"#;
    run(&ctx, &mut interp, script);
    run(
        &ctx,
        &mut interp,
        "if (outcome.indexOf('GPUValidationError') < 0) { throw new Error('no error was captured: ' + outcome); }
if (outcome.indexOf('entry point') < 0) { throw new Error('the message does not name the fault: ' + outcome); }",
    );
    // A second scope with nothing wrong in it captures nothing.
    run(
        &ctx,
        &mut interp,
        r#"
var clean = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {
  return adapter.requestDevice();
}).then(function (device) {
  device.pushErrorScope('validation');
  return device.popErrorScope();
}).then(function (captured) { clean = captured === null ? 'clean' : 'captured'; })
  .catch(function (e) { clean = 'failed: ' + (e && e.message ? e.message : e); });
"#,
    );
    run(
        &ctx,
        &mut interp,
        "if (clean !== 'clean') { throw new Error(String(clean)); }",
    );
}

#[test]
fn a_texture_sample_reaches_the_canvas_pixels() {
    let shader = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

struct V {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs(@location(0) p: vec3f, @location(1) uv: vec2f) -> V {
    return V(vec4f(p, 1.0), uv);
}

@fragment
fn fs(in: V) -> @location(0) vec4f {
    return textureSample(tex, samp, in.uv);
}
"#;
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    let script = format!(
        r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {{
  return adapter.requestDevice();
}}).then(function (device) {{
  var gpu = document.getElementById('c').getContext('webgpu');
  gpu.configure({{ device: device, format: 'bgra8unorm' }});
  var module = device.createShaderModule({{ code: {code} }});
  var pipeline = device.createRenderPipeline({{
    vertex: {{ module: module, entryPoint: 'vs', buffers: [{{ arrayStride: 20, attributes: [
      {{ shaderLocation: 0, offset: 0, format: 'float32x3' }},
      {{ shaderLocation: 1, offset: 12, format: 'float32x2' }}
    ] }}] }},
    fragment: {{ module: module, entryPoint: 'fs', targets: [{{ format: 'bgra8unorm' }}] }}
  }});
  // A 2x2 texture: red on the left column, blue on the right one.
  var image = device.createTexture({{ size: {{ width: 2, height: 2 }}, format: 'rgba8unorm' }});
  var texels = new Float32Array([
    255, 0, 0, 255,  0, 0, 255, 255,
    255, 0, 0, 255,  0, 0, 255, 255
  ]);
  device.queue.writeTexture(image, texels, {{ bytesPerRow: 8 }}, {{ width: 2, height: 2 }});
  var sampler = device.createSampler({{}});
  var group = device.createBindGroup({{ layout: 'auto', entries: [
    {{ binding: 0, resource: image.createView() }},
    {{ binding: 1, resource: sampler }}
  ] }});
  var vertices = new Float32Array([
    -1.0, -1.0, 0.0, 0.0, 1.0,
     1.0, -1.0, 0.0, 1.0, 1.0,
     0.0,  1.0, 0.0, 0.5, 0.0
  ]);
  var buffer = device.createBuffer({{ size: vertices.byteLength, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST }});
  device.queue.writeBuffer(buffer, 0, vertices);
  var encoder = device.createCommandEncoder();
  var pass = encoder.beginRenderPass({{ colorAttachments: [{{
    view: gpu.getCurrentTexture().createView(),
    clearValue: {{ r: 0.0, g: 0.0, b: 0.0, a: 1.0 }},
    loadOp: 'clear',
    storeOp: 'store'
  }}] }});
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, group);
  pass.setVertexBuffer(0, buffer);
  pass.draw(3);
  pass.end();
  device.queue.submit([encoder.finish()]);
  outcome = 'painted';
}}).catch(function (e) {{ outcome = 'failed: ' + (e && e.message ? e.message : e); }});
"#,
        code = format!("{shader:?}"),
    );
    run(&ctx, &mut interp, &script);
    run(
        &ctx,
        &mut interp,
        "if (outcome !== 'painted') { throw new Error(String(outcome)); }",
    );
    let snapshots = ctx.canvas_snapshots();
    let (_, _, _, _, pixels) = &snapshots[0];
    let at = |x: usize, y: usize| {
        let i = (y * 8 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    assert_eq!(at(2, 6), [255, 0, 0, 255], "the left of the triangle reads the red texel");
    assert_eq!(at(6, 6), [0, 0, 255, 255], "the right of the triangle reads the blue texel");
}

#[test]
fn a_compute_dispatch_puts_the_triangle_on_the_canvas() {
    // The buffer starts at zero, so only the dispatch can make a triangle: a
    // zero vertex is not a visible one.
    let compute = r#"
@group(0) @binding(0) var<storage, read_write> data: array<f32>;

@compute @workgroup_size(1)
fn main(@builtin(global_invocation_id) id: vec3u) {
    data[0] = -1.0;
    data[1] = -1.0;
    data[2] = 0.0;
    data[3] = 1.0;
    data[4] = -1.0;
    data[5] = 0.0;
    data[6] = 0.0;
    data[7] = 1.0;
    data[8] = 0.0;
}
"#;
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    let script = format!(
        r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {{
  return adapter.requestDevice();
}}).then(function (device) {{
  var gpu = document.getElementById('c').getContext('webgpu');
  gpu.configure({{ device: device, format: 'bgra8unorm' }});
  var module = device.createShaderModule({{ code: {compute} }});
  var pipeline = device.createComputePipeline({{ compute: {{ module: module, entryPoint: 'main' }} }});
  var buffer = device.createBuffer({{ size: 36, usage: GPUBufferUsage.STORAGE | GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST }});
  var group = device.createBindGroup({{ layout: 'auto', entries: [{{ binding: 0, resource: buffer }}] }});
  var render = device.createShaderModule({{ code: {render} }});
  var draw = device.createRenderPipeline({{
    vertex: {{ module: render, entryPoint: 'vs', buffers: [{{ arrayStride: 12, attributes: [{{ shaderLocation: 0, offset: 0, format: 'float32x3' }}] }}] }},
    fragment: {{ module: render, entryPoint: 'fs', targets: [{{ format: 'bgra8unorm' }}] }}
  }});
  var encoder = device.createCommandEncoder();
  var computePass = encoder.beginComputePass();
  computePass.setPipeline(pipeline);
  computePass.setBindGroup(0, group);
  computePass.dispatchWorkgroups(1);
  computePass.end();
  var pass = encoder.beginRenderPass({{ colorAttachments: [{{
    view: gpu.getCurrentTexture().createView(),
    clearValue: {{ r: 0.0, g: 0.0, b: 0.0, a: 1.0 }},
    loadOp: 'clear',
    storeOp: 'store'
  }}] }});
  pass.setPipeline(draw);
  pass.setVertexBuffer(0, buffer);
  pass.draw(3);
  pass.end();
  device.queue.submit([encoder.finish()]);
  outcome = 'painted';
}}).catch(function (e) {{ outcome = 'failed: ' + (e && e.message ? e.message : e); }});
"#,
        compute = format!("{compute:?}"),
        render = format!("{WGSL:?}"),
    );
    run(&ctx, &mut interp, &script);
    run(
        &ctx,
        &mut interp,
        "if (outcome !== 'painted') { throw new Error(String(outcome)); }",
    );
    let snapshots = ctx.canvas_snapshots();
    let (_, _, _, _, pixels) = &snapshots[0];
    let i = (4 * 8 + 4) * 4;
    assert_eq!(
        pixels[i..i + 4],
        [0, 0, 255, 255],
        "the dispatch wrote the vertices the pass drew"
    );
}

#[test]
fn write_texture_honours_bytes_per_row() {
    let shader = r#"
@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;

struct V {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
}

@vertex
fn vs(@location(0) p: vec3f, @location(1) uv: vec2f) -> V {
    return V(vec4f(p, 1.0), uv);
}

@fragment
fn fs(in: V) -> @location(0) vec4f {
    return textureSample(tex, samp, in.uv);
}
"#;
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    let script = format!(
        r#"
var outcome = 'pending';
navigator.gpu.requestAdapter().then(function (adapter) {{
  return adapter.requestDevice();
}}).then(function (device) {{
  var gpu = document.getElementById('c').getContext('webgpu');
  gpu.configure({{ device: device, format: 'bgra8unorm' }});
  var module = device.createShaderModule({{ code: {code} }});
  var pipeline = device.createRenderPipeline({{
    vertex: {{ module: module, entryPoint: 'vs', buffers: [{{ arrayStride: 20, attributes: [
      {{ shaderLocation: 0, offset: 0, format: 'float32x3' }},
      {{ shaderLocation: 1, offset: 12, format: 'float32x2' }}
    ] }}] }},
    fragment: {{ module: module, entryPoint: 'fs', targets: [{{ format: 'bgra8unorm' }}] }}
  }});
  // Two rows of two texels, each row padded to 16 bytes: red, green, then
  // blue, white. The padding is what `bytesPerRow` describes.
  var image = device.createTexture({{ size: {{ width: 2, height: 2 }}, format: 'rgba8unorm' }});
  var texels = new Float32Array([
    255, 0, 0, 255,   0, 255, 0, 255,   9, 9, 9, 9,   9, 9, 9, 9,
    0, 0, 255, 255,   255, 255, 255, 255,   9, 9, 9, 9,   9, 9, 9, 9
  ]);
  device.queue.writeTexture(image, texels, {{ bytesPerRow: 16 }}, {{ width: 2, height: 2 }});
  var sampler = device.createSampler({{}});
  var group = device.createBindGroup({{ layout: 'auto', entries: [
    {{ binding: 0, resource: image.createView() }},
    {{ binding: 1, resource: sampler }}
  ] }});
  var vertices = new Float32Array([
    -1.0, -1.0, 0.0, 0.0, 1.0,
     1.0, -1.0, 0.0, 1.0, 1.0,
    -1.0,  1.0, 0.0, 0.0, 0.0,
    -1.0,  1.0, 0.0, 0.0, 0.0,
     1.0, -1.0, 0.0, 1.0, 1.0,
     1.0,  1.0, 0.0, 1.0, 0.0
  ]);
  var buffer = device.createBuffer({{ size: vertices.byteLength, usage: GPUBufferUsage.VERTEX | GPUBufferUsage.COPY_DST }});
  device.queue.writeBuffer(buffer, 0, vertices);
  var encoder = device.createCommandEncoder();
  var pass = encoder.beginRenderPass({{ colorAttachments: [{{
    view: gpu.getCurrentTexture().createView(),
    clearValue: {{ r: 0.0, g: 0.0, b: 0.0, a: 1.0 }},
    loadOp: 'clear',
    storeOp: 'store'
  }}] }});
  pass.setPipeline(pipeline);
  pass.setBindGroup(0, group);
  pass.setVertexBuffer(0, buffer);
  pass.draw(6);
  pass.end();
  device.queue.submit([encoder.finish()]);
  outcome = 'painted';
}}).catch(function (e) {{ outcome = 'failed: ' + (e && e.message ? e.message : e); }});
"#,
        code = format!("{shader:?}"),
    );
    run(&ctx, &mut interp, &script);
    run(
        &ctx,
        &mut interp,
        "if (outcome !== 'painted') { throw new Error(String(outcome)); }",
    );
    let snapshots = ctx.canvas_snapshots();
    let (_, _, _, _, pixels) = &snapshots[0];
    let at = |x: usize, y: usize| {
        let i = (y * 8 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
    };
    assert_eq!(at(1, 1), [255, 0, 0, 255], "the first row's left texel is red");
    assert_eq!(at(6, 1), [0, 255, 0, 255], "the first row's right texel is green");
    assert_eq!(at(1, 6), [0, 0, 255, 255], "the second row's left texel is blue");
    assert_eq!(at(6, 6), [255, 255, 255, 255], "the second row's right texel is white");
}
