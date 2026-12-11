//! WebGL 1 beyond one flat colour: a varying interpolated across the triangle,
//! a texture the fragment shader samples, and the depth buffer.
//!
//! Each test reads pixels back, so a pass means the rasterizer put the value on
//! the drawing buffer, not that a struct field was set.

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

fn run(ctx: &WebContext, interp: &mut Interpreter<'static>, src: &str) {
    let prog = swiftforge_js::parse(src).expect("script parses");
    EventLoop::run(interp, ctx, &prog).expect("script runs");
}

/// A program that fills an 8x8 canvas with one triangle: `(2,6)`, `(6,6)` and
/// `(4,2)` in surface pixels.
const TRIANGLE_SETUP: &str = r#"
var gl = document.getElementById('c').getContext('webgl');
function shader(kind, source) {
  var s = gl.createShader(kind);
  gl.shaderSource(s, source);
  gl.compileShader(s);
  if (!gl.getShaderParameter(s, gl.COMPILE_STATUS)) {
    throw new Error('shader: ' + gl.getShaderInfoLog(s));
  }
  return s;
}
function program(vs, fs) {
  var p = gl.createProgram();
  gl.attachShader(p, shader(gl.VERTEX_SHADER, vs));
  gl.attachShader(p, shader(gl.FRAGMENT_SHADER, fs));
  gl.linkProgram(p);
  if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
    throw new Error('link: ' + gl.getProgramInfoLog(p));
  }
  gl.useProgram(p);
  return p;
}
function buffer(data) {
  var b = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, b);
  gl.bufferData(gl.ARRAY_BUFFER, data, gl.STATIC_DRAW);
  return b;
}
function attribute(p, name, size) {
  var at = gl.getAttribLocation(p, name);
  if (at < 0) { throw new Error(name + ' is not an attribute'); }
  gl.enableVertexAttribArray(at);
  gl.vertexAttribPointer(at, size, gl.FLOAT, false, 0, 0);
  return at;
}
"#;

#[test]
fn a_varying_is_interpolated_between_the_vertices() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(&ctx, &mut interp, TRIANGLE_SETUP);
    run(
        &ctx,
        &mut interp,
        r#"
var p = program(
  'attribute vec2 aPos; varying float vT; void main() { vT = aPos.x * 0.5 + 0.5; gl_Position = vec4(aPos, 0.0, 1.0); }',
  'precision mediump float; varying float vT; void main() { gl_FragColor = vec4(vT, 0.0, 0.0, 1.0); }'
);
buffer([-0.5, -0.5, 0.5, -0.5, 0.0, 0.5]);
attribute(p, 'aPos', 2);
gl.drawArrays(gl.TRIANGLES, 0, 3);
var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('the draw set error ' + err); }
var left = gl.readPixels(3, 3, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
var right = gl.readPixels(4, 3, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (!(left[0] > 0 && right[0] > left[0])) {
  throw new Error('the varying did not interpolate: ' + left[0] + ' then ' + right[0]);
}
"#,
    );
}

#[test]
fn a_texture_reaches_the_fragment_shader() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(&ctx, &mut interp, TRIANGLE_SETUP);
    run(
        &ctx,
        &mut interp,
        r#"
var p = program(
  'attribute vec2 aPos; varying vec2 vUv; void main() { vUv = aPos * 0.5 + 0.5; gl_Position = vec4(aPos, 0.0, 1.0); }',
  'precision mediump float; uniform sampler2D uTex; varying vec2 vUv; void main() { gl_FragColor = texture2D(uTex, vUv); }'
);
var tex = gl.createTexture();
gl.bindTexture(gl.TEXTURE_2D, tex);
// Two texels: red on the left, green on the right.
gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 2, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE,
              [255, 0, 0, 255, 0, 255, 0, 255]);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
gl.uniform1i(gl.getUniformLocation(p, 'uTex'), 0);
buffer([-1, -1, 1, -1, 1, 1, -1, -1, 1, 1, -1, 1]);
attribute(p, 'aPos', 2);
gl.drawArrays(gl.TRIANGLES, 0, 6);
var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('the textured draw set error ' + err); }
var left = gl.readPixels(1, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
var right = gl.readPixels(6, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (left[0] !== 255 || left[1] !== 0) {
  throw new Error('the left texel reads ' + left[0] + ',' + left[1]);
}
if (right[1] !== 255 || right[0] !== 0) {
  throw new Error('the right texel reads ' + right[0] + ',' + right[1]);
}
"#,
    );
}

#[test]
fn a_texture_source_is_read_from_an_image_data() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(&ctx, &mut interp, TRIANGLE_SETUP);
    run(
        &ctx,
        &mut interp,
        r#"
var p = program(
  'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }',
  'precision mediump float; uniform sampler2D uTex; void main() { gl_FragColor = texture2D(uTex, vec2(0.5, 0.5)); }'
);
// A source the six-argument form reads: one blue texel.
var source = { width: 1, height: 1, data: [0, 0, 255, 255] };
var tex = gl.createTexture();
gl.bindTexture(gl.TEXTURE_2D, tex);
gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, gl.RGBA, gl.UNSIGNED_BYTE, source);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
gl.uniform1i(gl.getUniformLocation(p, 'uTex'), 0);
buffer([-1, -1, 1, -1, 1, 1, -1, -1, 1, 1, -1, 1]);
attribute(p, 'aPos', 2);
gl.drawArrays(gl.TRIANGLES, 0, 6);
var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('the upload set error ' + err); }
var px = gl.readPixels(2, 2, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (px[2] !== 255 || px[0] !== 0) { throw new Error('the sampled pixel reads ' + px[0] + ',' + px[2]); }
"#,
    );
}

/// Two full-screen triangles: `red` far away, `blue` near. Draw order decides
/// the result only when the depth test is off.
const DEPTH_SCRIPT: &str = r#"
var p = program(
  'attribute vec2 aPos; attribute float aZ; void main() { gl_Position = vec4(aPos, aZ, 1.0); }',
  'precision mediump float; uniform vec4 uColor; void main() { gl_FragColor = uColor; }'
);
function quad(z) {
  buffer([-1, -1, 1, -1, 1, 1, -1, -1, 1, 1, -1, 1]);
  attribute(p, 'aPos', 2);
  var zs = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, zs);
  gl.bufferData(gl.ARRAY_BUFFER, [z, z, z, z, z, z], gl.STATIC_DRAW);
  attribute(p, 'aZ', 1);
}
function paint(z, r, g, b) {
  quad(z);
  gl.uniform4f(gl.getUniformLocation(p, 'uColor'), r, g, b, 1.0);
  gl.drawArrays(gl.TRIANGLES, 0, 6);
}
"#;

#[test]
fn a_nearer_triangle_wins_the_depth_test() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(&ctx, &mut interp, TRIANGLE_SETUP);
    run(&ctx, &mut interp, DEPTH_SCRIPT);
    run(
        &ctx,
        &mut interp,
        r#"
gl.enable(gl.DEPTH_TEST);
gl.clear(gl.COLOR_BUFFER_BIT | gl.DEPTH_BUFFER_BIT);
// Red is far (z = 0.75), blue is near (z = 0.0): the far triangle is drawn
// last on purpose, so only the depth test can keep the near one in front.
paint(0.75, 1.0, 0.0, 0.0);
paint(0.0, 0.0, 0.0, 1.0);
var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('the depth draw set error ' + err); }
var px = gl.readPixels(2, 2, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (px[2] !== 255 || px[0] !== 0) {
  throw new Error('the far triangle covered the near one: ' + px[0] + ',' + px[2]);
}
// Without the test, the last draw wins, as a GPU without depth does.
gl.disable(gl.DEPTH_TEST);
paint(0.75, 1.0, 0.0, 0.0);
var last = gl.readPixels(2, 2, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (last[0] !== 255 || last[2] !== 0) { throw new Error('the later draw lost the pixel'); }
"#,
    );
}

#[test]
fn clearing_the_depth_buffer_lets_the_far_triangle_paint_again() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(&ctx, &mut interp, TRIANGLE_SETUP);
    run(&ctx, &mut interp, DEPTH_SCRIPT);
    run(
        &ctx,
        &mut interp,
        r#"
gl.enable(gl.DEPTH_TEST);
paint(0.0, 0.0, 0.0, 1.0);
// The near triangle holds the depth. A colour-only clear keeps it.
gl.clear(gl.COLOR_BUFFER_BIT);
paint(0.75, 1.0, 0.0, 0.0);
var kept = gl.readPixels(2, 2, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (kept[0] !== 0 || kept[1] !== 0) {
  throw new Error('the depth survived a colour clear, but the far triangle painted');
}
// A depth clear frees the pixel for the far triangle.
gl.clear(gl.DEPTH_BUFFER_BIT);
paint(0.75, 1.0, 0.0, 0.0);
var cleared = gl.readPixels(2, 2, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (cleared[0] !== 255) { throw new Error('the cleared depth still refused the far triangle'); }
"#,
    );
}
