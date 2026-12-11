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
  var module = device.createShaderModule({ code: '@compute @workgroup_size(1) fn main() {}' });
  try {
    device.createRenderPipeline({
      vertex: { module: module, entryPoint: 'nope', buffers: [] },
      fragment: { module: module, entryPoint: 'nope' }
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
        "if (outcome.indexOf('@compute') < 0) { throw new Error('the error does not name the construct: ' + outcome); }",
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
