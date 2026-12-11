//! WebGL 1 answers a context whose shaders run: a vertex shader decides where a
//! vertex lands, a fragment shader decides its colour, and `readPixels` reads
//! the drawing buffer back. The page-level pixels are proven by
//! `swiftforge-page/tests/webgl.rs`.
//!
//! Every failure mode here is loud on purpose: a shader outside the supported
//! subset does not compile, and an attribute with no buffer is an error rather
//! than a silently black triangle.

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

/// A program that paints one flat colour over a triangle covering the middle of
/// the canvas. `uColor` is the colour; `aPos` is the clip-space position.
const DRAW_SCRIPT: &str = r#"
var c = document.getElementById('c');
var gl = c.getContext('webgl');
if (!gl) { throw new Error('webgl answered ' + gl); }

var vs = gl.createShader(gl.VERTEX_SHADER);
gl.shaderSource(vs, 'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }');
gl.compileShader(vs);
if (!gl.getShaderParameter(vs, gl.COMPILE_STATUS)) {
  throw new Error('vertex shader: ' + gl.getShaderInfoLog(vs));
}

var fs = gl.createShader(gl.FRAGMENT_SHADER);
gl.shaderSource(fs, 'precision mediump float; uniform vec4 uColor; void main() { gl_FragColor = uColor; }');
gl.compileShader(fs);
if (!gl.getShaderParameter(fs, gl.COMPILE_STATUS)) {
  throw new Error('fragment shader: ' + gl.getShaderInfoLog(fs));
}

var p = gl.createProgram();
gl.attachShader(p, vs);
gl.attachShader(p, fs);
gl.linkProgram(p);
if (!gl.getProgramParameter(p, gl.LINK_STATUS)) {
  throw new Error('link: ' + gl.getProgramInfoLog(p));
}
gl.useProgram(p);

var buf = gl.createBuffer();
gl.bindBuffer(gl.ARRAY_BUFFER, buf);
gl.bufferData(gl.ARRAY_BUFFER, [-0.5, -0.5, 0.5, -0.5, 0.0, 0.5], gl.STATIC_DRAW);
var pos = gl.getAttribLocation(p, 'aPos');
if (pos < 0) { throw new Error('aPos is not an attribute of the program'); }
gl.enableVertexAttribArray(pos);
gl.vertexAttribPointer(pos, 2, gl.FLOAT, false, 0, 0);

gl.uniform4f(gl.getUniformLocation(p, 'uColor'), 1.0, 0.0, 0.0, 1.0);
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawArrays(gl.TRIANGLES, 0, 3);

var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('the draw set error ' + err); }
"#;

#[test]
fn a_shader_program_compiles_and_links() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl');
var vs = gl.createShader(gl.VERTEX_SHADER);
gl.shaderSource(vs, 'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }');
gl.compileShader(vs);
if (gl.getShaderParameter(vs, gl.COMPILE_STATUS) !== true) { throw new Error('the vertex shader did not compile'); }
if (gl.getShaderParameter(vs, gl.SHADER_TYPE) !== gl.VERTEX_SHADER) { throw new Error('the shader reports another type'); }
if (gl.getShaderInfoLog(vs) !== '') { throw new Error('a compiled shader carries a log: ' + gl.getShaderInfoLog(vs)); }
var fs = gl.createShader(gl.FRAGMENT_SHADER);
gl.shaderSource(fs, 'precision mediump float; void main() { gl_FragColor = vec4(0.0, 1.0, 0.0, 1.0); }');
gl.compileShader(fs);
var p = gl.createProgram();
gl.attachShader(p, vs);
gl.attachShader(p, fs);
gl.linkProgram(p);
if (gl.getProgramParameter(p, gl.LINK_STATUS) !== true) { throw new Error('the program did not link: ' + gl.getProgramInfoLog(p)); }
if (gl.getProgramParameter(p, gl.ACTIVE_ATTRIBUTES) !== 1) { throw new Error('the program counts ' + gl.getProgramParameter(p, gl.ACTIVE_ATTRIBUTES) + ' attributes'); }
"#,
    );
}

#[test]
fn a_coloured_triangle_reaches_the_drawing_buffer() {
    // The triangle covers the centre of an 8x8 canvas. `readPixels` counts rows
    // from the bottom, so the centre pixel (4 from the top) is row 3.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(&ctx, &mut interp, DRAW_SCRIPT);
    run(
        &ctx,
        &mut interp,
        r#"
var c = document.getElementById('c');
var gl = c.getContext('webgl');
var px = gl.readPixels(4, 3, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (px.length !== 4) { throw new Error('readPixels answered ' + px.length + ' bytes'); }
if (px[0] !== 255 || px[1] !== 0 || px[2] !== 0 || px[3] !== 255) {
  throw new Error('the triangle centre reads ' + px[0] + ',' + px[1] + ',' + px[2] + ',' + px[3]);
}
// A corner the triangle does not cover keeps the cleared colour, which is
// transparent here: nothing painted it.
var corner = gl.readPixels(0, 7, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (corner[0] !== 0 || corner[1] !== 0 || corner[2] !== 0) {
  throw new Error('a corner outside the triangle was painted: ' + corner[0] + ',' + corner[1] + ',' + corner[2]);
}
"#,
    );
}

#[test]
fn a_literal_fragment_colour_paints() {
    // The same triangle with the colour written into the shader: if this paints
    // and the uniform one does not, the uniform path is the fault.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl');
var vs = gl.createShader(gl.VERTEX_SHADER);
gl.shaderSource(vs, 'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }');
gl.compileShader(vs);
var fs = gl.createShader(gl.FRAGMENT_SHADER);
gl.shaderSource(fs, 'void main() { gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }');
gl.compileShader(fs);
if (!gl.getShaderParameter(fs, gl.COMPILE_STATUS)) { throw new Error('fragment: ' + gl.getShaderInfoLog(fs)); }
var p = gl.createProgram();
gl.attachShader(p, vs);
gl.attachShader(p, fs);
gl.linkProgram(p);
if (!gl.getProgramParameter(p, gl.LINK_STATUS)) { throw new Error('link: ' + gl.getProgramInfoLog(p)); }
gl.useProgram(p);
var buf = gl.createBuffer();
gl.bindBuffer(gl.ARRAY_BUFFER, buf);
gl.bufferData(gl.ARRAY_BUFFER, [-0.5, -0.5, 0.5, -0.5, 0.0, 0.5]);
var pos = gl.getAttribLocation(p, 'aPos');
gl.enableVertexAttribArray(pos);
gl.vertexAttribPointer(pos, 2, gl.FLOAT, false, 0, 0);
gl.drawArrays(gl.TRIANGLES, 0, 3);
var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('the draw set error ' + err); }
var px = gl.readPixels(4, 3, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (px[0] !== 255) { throw new Error('the centre reads ' + px[0] + ',' + px[1] + ',' + px[2] + ',' + px[3]); }
"#,
    );
}

#[test]
fn a_vertex_shader_decides_where_its_vertex_lands() {
    // The same triangle, moved by a uniform the vertex shader adds: the pixel
    // it covers moves with it, which a clear-only context could not do.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl');
var vs = gl.createShader(gl.VERTEX_SHADER);
gl.shaderSource(vs, 'attribute vec2 aPos; uniform vec2 uShift; void main() { gl_Position = vec4(aPos + uShift, 0.0, 1.0); }');
gl.compileShader(vs);
var fs = gl.createShader(gl.FRAGMENT_SHADER);
gl.shaderSource(fs, 'void main() { gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0); }');
gl.compileShader(fs);
var p = gl.createProgram();
gl.attachShader(p, vs);
gl.attachShader(p, fs);
gl.linkProgram(p);
if (!gl.getProgramParameter(p, gl.LINK_STATUS)) { throw new Error('link: ' + gl.getProgramInfoLog(p)); }
gl.useProgram(p);
var buf = gl.createBuffer();
gl.bindBuffer(gl.ARRAY_BUFFER, buf);
gl.bufferData(gl.ARRAY_BUFFER, [-0.5, -0.5, 0.5, -0.5, 0.0, 0.5]);
var pos = gl.getAttribLocation(p, 'aPos');
gl.enableVertexAttribArray(pos);
gl.vertexAttribPointer(pos, 2, gl.FLOAT, false, 0, 0);
// Half a screen to the left: the triangle now sits around x = 0.0.
gl.uniform2f(gl.getUniformLocation(p, 'uShift'), -0.5, 0.0);
gl.drawArrays(gl.TRIANGLES, 0, 3);
var moved = gl.readPixels(1, 3, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (moved[2] !== 255) {
  throw new Error('the moved triangle did not reach its new place: ' + moved[0] + ',' + moved[2] + ',' + moved[3]);
}
var old = gl.readPixels(6, 3, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (old[2] !== 0) { throw new Error('the triangle also painted where it was'); }
"#,
    );
}

#[test]
fn a_shader_outside_the_subset_fails_instead_of_painting_nothing() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl');
var vs = gl.createShader(gl.VERTEX_SHADER);
gl.shaderSource(vs, 'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }');
gl.compileShader(vs);
var fs = gl.createShader(gl.FRAGMENT_SHADER);
// A loop is not in the subset: the compile must fail and say so.
gl.shaderSource(fs, 'void main() { for (int i = 0; i < 3; i++) { } gl_FragColor = vec4(1.0); }');
gl.compileShader(fs);
if (gl.getShaderParameter(fs, gl.COMPILE_STATUS) !== false) { throw new Error('a loop compiled'); }
var log = gl.getShaderInfoLog(fs);
if (log.length === 0) { throw new Error('the failed compile has no info log'); }
if (log.indexOf('subset') < 0 && log.indexOf('unsupported') < 0) {
  throw new Error('the info log does not name the problem: ' + log);
}
var p = gl.createProgram();
gl.attachShader(p, vs);
gl.attachShader(p, fs);
gl.linkProgram(p);
if (gl.getProgramParameter(p, gl.LINK_STATUS) !== false) { throw new Error('the program linked without a fragment shader'); }
if (gl.getProgramInfoLog(p).length === 0) { throw new Error('the failed link has no log'); }
"#,
    );
}

#[test]
fn a_declared_attribute_without_a_buffer_is_an_error_and_paints_nothing() {
    // GL would supply zeros here; this engine reports the fault, so a page does
    // not look at a triangle collapsed to a point and call it a rendering bug.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl');
var vs = gl.createShader(gl.VERTEX_SHADER);
gl.shaderSource(vs, 'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }');
gl.compileShader(vs);
var fs = gl.createShader(gl.FRAGMENT_SHADER);
gl.shaderSource(fs, 'void main() { gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }');
gl.compileShader(fs);
var p = gl.createProgram();
gl.attachShader(p, vs);
gl.attachShader(p, fs);
gl.linkProgram(p);
gl.useProgram(p);
if (gl.getError() !== gl.NO_ERROR) { throw new Error('setting up the program raised an error'); }
gl.drawArrays(gl.TRIANGLES, 0, 3);
var err = gl.getError();
if (err !== gl.INVALID_OPERATION) { throw new Error('a missing attribute answered error ' + err); }
if (gl.getError() !== gl.NO_ERROR) { throw new Error('the error is sticky past the first read'); }
var px = gl.readPixels(4, 3, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (px[0] !== 0) { throw new Error('the failed draw painted ' + px[0]); }
"#,
    );
}

#[test]
fn the_clear_colour_and_the_state_a_page_asks_for_come_back() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl');
gl.clearColor(0.0, 1.0, 0.0, 1.0);
gl.clear(gl.COLOR_BUFFER_BIT);
var clear = gl.getParameter(gl.COLOR_CLEAR_VALUE);
if (clear[1] !== 1.0) { throw new Error('clearColor reads back as ' + clear[1]); }
var px = gl.readPixels(0, 0, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (px[1] !== 255) { throw new Error('the cleared pixel is ' + px[0] + ',' + px[1] + ',' + px[2]); }
gl.viewport(0, 0, 4, 4);
var vp = gl.getParameter(gl.VIEWPORT);
if (vp[2] !== 4 || vp[3] !== 4) { throw new Error('viewport reads back as ' + vp[2] + 'x' + vp[3]); }
if (gl.isContextLost() !== false) { throw new Error('the context reports itself lost'); }
if (gl.getExtension('OES_texture_float') !== null) { throw new Error('an extension answered a value'); }
if (gl.drawingBufferWidth !== 4 || gl.drawingBufferHeight !== 4) { throw new Error('drawing buffer size is wrong'); }
"#,
    );
}
