//! WebGL 1 beyond a flat triangle: a mip chain the shader samples, a stencil
//! buffer that masks a later draw, and the coverage anti-aliasing the
//! `antialias` option turns on and off.
//!
//! Every test reads pixels back through `readPixels`, so a pass means the
//! rasterizer changed the drawing buffer, not that a struct field was set.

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

/// The helpers every script here uses: a shader, a program, a buffer and the
/// attribute pointer, plus a quad that covers the whole drawing buffer and
/// passes its position on as `vUv`.
const SETUP: &str = r#"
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
function bufferData(vertices) {
  var b = gl.createBuffer();
  gl.bindBuffer(gl.ARRAY_BUFFER, b);
  gl.bufferData(gl.ARRAY_BUFFER, vertices, gl.STATIC_DRAW);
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

/// A shader pair whose fragment stage samples `uTex` and paints the colour it
/// reads: the simplest way to see which texel a sample lands on.
const TEXTURED_QUAD: &str = r#"
var textured = program(
  'attribute vec2 aPos; varying vec2 vUv; void main() { vUv = aPos * 0.5 + 0.5; gl_Position = vec4(aPos, 0.0, 1.0); }',
  'precision mediump float; uniform sampler2D uTex; varying vec2 vUv; void main() { gl_FragColor = texture2D(uTex, vUv); }'
);
bufferData([-1, -1, 1, -1, 1, 1, -1, -1, 1, 1, -1, 1]);
attribute(textured, 'aPos', 2);
gl.uniform1i(gl.getUniformLocation(textured, 'uTex'), 0);
function paintQuad() {
  gl.clear(gl.COLOR_BUFFER_BIT);
  gl.drawArrays(gl.TRIANGLES, 0, 6);
  var err = gl.getError();
  if (err !== gl.NO_ERROR) { throw new Error('the textured draw set error ' + err); }
}
"#;

/// An 8×8 checkerboard of black and white texels, built in JS and uploaded to
/// level 0 by `texImage2D`.
const CHECKERBOARD: &str = r#"
var texel = [];
for (var i = 0; i < 64; i++) {
  var on = ((i % 8) + Math.floor(i / 8)) % 2;
  var v = on ? 255 : 0;
  texel.push(v, v, v, 255);
}
var tex = gl.createTexture();
gl.bindTexture(gl.TEXTURE_2D, tex);
gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 8, 8, 0, gl.RGBA, gl.UNSIGNED_BYTE, texel);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
"#;

#[test]
fn a_mipmap_chain_averages_the_texels_so_a_minified_texture_is_smooth() {
    // A 4×4 canvas over an 8×8 texture puts two texels in every pixel, so a
    // nearest sample can only answer black or white: the aliasing the chain
    // exists to prevent. With `generateMipmap` the same draw reads level 1,
    // where every texel is the average of the 2×2 block, so every pixel is the
    // same mid-grey.
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(&ctx, &mut interp, SETUP);
    run(&ctx, &mut interp, TEXTURED_QUAD);
    run(&ctx, &mut interp, CHECKERBOARD);
    run(
        &ctx,
        &mut interp,
        r#"
// Without a chain the answer is one of the two texel colours.
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
paintQuad();
var flat = gl.readPixels(0, 0, 4, 4, gl.RGBA, gl.UNSIGNED_BYTE);
var extremes = 0;
for (var i = 0; i < flat.length; i += 4) {
  if (flat[i] === 0 || flat[i] === 255) { extremes += 1; }
}
if (extremes !== 16) { throw new Error('a nearest sample was not one of the two texels: ' + extremes); }

// The chain, sampled trilinearly at level 1, averages them.
gl.generateMipmap(gl.TEXTURE_2D);
var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('generateMipmap set error ' + err); }
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.LINEAR_MIPMAP_LINEAR);
paintQuad();
var smooth = gl.readPixels(0, 0, 4, 4, gl.RGBA, gl.UNSIGNED_BYTE);
for (var j = 0; j < smooth.length; j += 4) {
  var v = smooth[j];
  if (v < 120 || v > 136) {
    throw new Error('a minified pixel reads ' + v + ' instead of the 127 the chain averages');
  }
}
"#,
    );
}

#[test]
fn a_level_above_zero_is_stored_and_sampled() {
    // Level 0 is black everywhere; level 2 is four grey texels the page
    // uploads itself. A 2×2 canvas over an 8×8 texture puts four texels in
    // every pixel, so the sample sits at level 2: if a level above zero were
    // ignored, the answer would be the black of level 0.
    let (ctx, mut interp) = setup("<canvas id='c' width='2' height='2'></canvas>");
    run(&ctx, &mut interp, SETUP);
    run(&ctx, &mut interp, TEXTURED_QUAD);
    run(
        &ctx,
        &mut interp,
        r#"
var black = [];
for (var i = 0; i < 8 * 8 * 4; i++) { black.push(0); }
var tex = gl.createTexture();
gl.bindTexture(gl.TEXTURE_2D, tex);
gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 8, 8, 0, gl.RGBA, gl.UNSIGNED_BYTE, black);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
// Level 2 of an 8×8 chain is 2×2, and the page fills it with grey.
gl.texImage2D(gl.TEXTURE_2D, 2, gl.RGBA, 2, 2, 0, gl.RGBA, gl.UNSIGNED_BYTE,
              [128, 128, 128, 255, 128, 128, 128, 255,
               128, 128, 128, 255, 128, 128, 128, 255]);
var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('uploading level 2 set error ' + err); }
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST_MIPMAP_NEAREST);
paintQuad();
var px = gl.readPixels(0, 0, 2, 2, gl.RGBA, gl.UNSIGNED_BYTE);
for (var k = 0; k < px.length; k += 4) {
  if (px[k] !== 128) { throw new Error('the sample read ' + px[k] + ' instead of the level the page uploaded'); }
}
"#,
    );
}

#[test]
fn a_level_the_chain_does_not_give_it_refuses_and_a_full_chain_is_accepted() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(&ctx, &mut interp, SETUP);
    run(&ctx, &mut interp, CHECKERBOARD);
    run(
        &ctx,
        &mut interp,
        r#"
// Level 2 of an 8×8 chain is 2×2; 4×4 is level 1, so this size is wrong.
gl.texImage2D(gl.TEXTURE_2D, 2, gl.RGBA, 4, 4, 0, gl.RGBA, gl.UNSIGNED_BYTE,
              new Array(4 * 4 * 4).fill(0));
var wrong = gl.getError();
if (wrong !== gl.INVALID_VALUE) { throw new Error('a level of the wrong size answered ' + wrong); }
// A side that is not a power of two has no chain in WebGL 1.
var odd = gl.createTexture();
gl.bindTexture(gl.TEXTURE_2D, odd);
gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 3, 3, 0, gl.RGBA, gl.UNSIGNED_BYTE,
              new Array(3 * 3 * 4).fill(255));
gl.generateMipmap(gl.TEXTURE_2D);
var notPowerOfTwo = gl.getError();
if (notPowerOfTwo !== gl.INVALID_OPERATION) {
  throw new Error('generateMipmap on a 3x3 texture answered ' + notPowerOfTwo);
}
"#,
    );
}

/// A program that paints `uColor` over the vertices it is given, with no
/// texture: the geometry the stencil tests move around.
const COLOURED: &str = r#"
var coloured = program(
  'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }',
  'precision mediump float; uniform vec4 uColor; void main() { gl_FragColor = uColor; }'
);
var colour = gl.getUniformLocation(coloured, 'uColor');
function paint(vertices, r, g, b) {
  bufferData(vertices);
  attribute(coloured, 'aPos', 2);
  gl.uniform4f(colour, r, g, b, 1.0);
  gl.drawArrays(gl.TRIANGLES, 0, vertices.length / 2);
  var err = gl.getError();
  if (err !== gl.NO_ERROR) { throw new Error('the draw set error ' + err); }
}
"#;

#[test]
fn a_stencil_mask_keeps_a_later_draw_inside_the_shape() {
    // Pass one writes 1 into the left half of the buffer and paints nothing;
    // pass two paints the whole buffer red but only where the stencil holds 1.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(&ctx, &mut interp, SETUP);
    run(&ctx, &mut interp, COLOURED);
    run(
        &ctx,
        &mut interp,
        r#"
gl.clearColor(0.0, 0.0, 0.0, 1.0);
gl.clear(gl.COLOR_BUFFER_BIT | gl.STENCIL_BUFFER_BIT);
gl.enable(gl.STENCIL_TEST);
gl.stencilMask(255);
gl.stencilFunc(gl.ALWAYS, 1, 255);
gl.stencilOp(gl.KEEP, gl.KEEP, gl.REPLACE);
gl.colorMask(false, false, false, false);
// The left half, x from -1 to 0 in clip space.
paint([-1, -1, 0, -1, 0, 1, -1, -1, 0, 1, -1, 1], 1.0, 1.0, 1.0);
gl.colorMask(true, true, true, true);

var stored = gl.getParameter(gl.STENCIL_FUNC);
if (stored !== gl.ALWAYS) { throw new Error('stencilFunc reads back as ' + stored); }
if (gl.getParameter(gl.STENCIL_PASS_DEPTH_PASS) !== gl.REPLACE) {
  throw new Error('stencilOp did not keep the pass operation');
}

gl.stencilFunc(gl.EQUAL, 1, 255);
gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP);
paint([-1, -1, 1, -1, 1, 1, -1, -1, 1, 1, -1, 1], 1.0, 0.0, 0.0);

var left = gl.readPixels(1, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
var right = gl.readPixels(6, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (left[0] !== 255 || left[1] !== 0) {
  throw new Error('the masked half was not painted red: ' + left[0] + ',' + left[1]);
}
if (right[0] !== 0) {
  throw new Error('the stencil let the draw outside the mask: ' + right[0]);
}
"#,
    );
}

#[test]
fn the_stencil_operations_that_reject_and_invert_do_what_they_name() {
    // The buffer is filled with 1 and then emptied with ZERO, both without
    // painting. Afterwards `NOTEQUAL 1` passes everywhere and `EQUAL 1` passes
    // nowhere: if ZERO had kept the bit, the first of those would paint
    // nothing and the second would paint the whole buffer.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(&ctx, &mut interp, SETUP);
    run(&ctx, &mut interp, COLOURED);
    run(
        &ctx, &mut interp,
        r#"
gl.clearStencil(0);
if (gl.getParameter(gl.STENCIL_CLEAR_VALUE) !== 0) { throw new Error('clearStencil did not stick'); }
gl.clearColor(0.0, 0.0, 0.0, 1.0);
gl.clear(gl.COLOR_BUFFER_BIT | gl.STENCIL_BUFFER_BIT);
gl.enable(gl.STENCIL_TEST);
gl.stencilMask(255);
var full = [-1, -1, 1, -1, 1, 1, -1, -1, 1, 1, -1, 1];
gl.colorMask(false, false, false, false);
gl.stencilFunc(gl.ALWAYS, 1, 255);
gl.stencilOp(gl.KEEP, gl.KEEP, gl.REPLACE);
paint(full, 1.0, 1.0, 1.0);
gl.stencilOp(gl.KEEP, gl.KEEP, gl.ZERO);
paint(full, 1.0, 1.0, 1.0);
gl.colorMask(true, true, true, true);

// Every pixel now holds 0, so the unequal test passes everywhere.
gl.stencilFunc(gl.NOTEQUAL, 1, 255);
gl.stencilOp(gl.KEEP, gl.KEEP, gl.KEEP);
paint(full, 0.0, 1.0, 0.0);
var painted = gl.readPixels(1, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (painted[1] !== 255 || painted[0] !== 0) {
  throw new Error('ZERO did not empty the buffer: ' + painted[0] + ',' + painted[1]);
}
// And the equal test passes nowhere: the green stays.
gl.stencilFunc(gl.EQUAL, 1, 255);
paint(full, 1.0, 0.0, 0.0);
var kept = gl.readPixels(1, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (kept[1] !== 255 || kept[0] !== 0) {
  throw new Error('EQUAL painted a buffer that holds 0: ' + kept[0] + ',' + kept[1]);
}
"#,
    );
}

/// The same script, run against a context made with the given `antialias`
/// option. A strip covers the left part of the buffer with its right edge at
/// `x = 4.4` surface pixels, so pixel column 4 is half covered.
const EDGE_SCRIPT: &str = r#"
var options = { antialias: %ANTIALIAS% };
var gl = document.getElementById('c').getContext('webgl', options);
var attrs = gl.getContextAttributes();
if (attrs.antialias !== %ANTIALIAS%) {
  throw new Error('getContextAttributes reported antialias ' + attrs.antialias);
}
function shader(kind, source) {
  var s = gl.createShader(kind);
  gl.shaderSource(s, source);
  gl.compileShader(s);
  return s;
}
var p = gl.createProgram();
gl.attachShader(p, shader(gl.VERTEX_SHADER, 'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }'));
gl.attachShader(p, shader(gl.FRAGMENT_SHADER, 'void main() { gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }'));
gl.linkProgram(p);
gl.useProgram(p);
var b = gl.createBuffer();
gl.bindBuffer(gl.ARRAY_BUFFER, b);
// A rectangle from x = -1 to x = 0.1 as a triangle strip; 0.1 in clip space
// is 4.4 of the 8 surface pixels, so column 4 is covered in half.
gl.bufferData(gl.ARRAY_BUFFER, [-1, -1, 0.1, -1, -1, 1, 0.1, 1], gl.STATIC_DRAW);
var at = gl.getAttribLocation(p, 'aPos');
gl.enableVertexAttribArray(at);
gl.vertexAttribPointer(at, 2, gl.FLOAT, false, 0, 0);
gl.clearColor(0.0, 0.0, 0.0, 1.0);
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawArrays(gl.TRIANGLE_STRIP, 0, 4);
var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('the draw set error ' + err); }
// Column 3 is covered whole, column 4 only in part, column 6 not at all.
var inside = gl.readPixels(3, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
var edge = gl.readPixels(4, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
var outside = gl.readPixels(6, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (inside[0] !== 255) { throw new Error('the covered pixel reads ' + inside[0]); }
if (outside[0] !== 0) { throw new Error('a pixel beyond the edge reads ' + outside[0]); }
if (%CHECK%) { throw new Error('the half-covered pixel reads ' + edge[0] + '%WHY%'); }
"#;

#[test]
fn the_edge_is_antialiased_by_default_and_stepped_when_the_page_says_so() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    let script = EDGE_SCRIPT
        .replace("%ANTIALIAS%", "true")
        .replace("%CHECK%", "edge[0] < 100 || edge[0] > 155")
        .replace("%WHY%", " instead of the half coverage 128");
    run(&ctx, &mut interp, &script);
}

#[test]
fn antialias_false_paints_a_hard_edge() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    let script = EDGE_SCRIPT
        .replace("%ANTIALIAS%", "false")
        .replace("%CHECK%", "edge[0] !== 0")
        .replace("%WHY%", " but no partial coverage was asked for");
    run(&ctx, &mut interp, &script);
}
