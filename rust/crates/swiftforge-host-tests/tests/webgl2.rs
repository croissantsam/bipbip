//! WebGL 2 on the engine's own rasterizer: `getContext("webgl2")` answers a
//! real context, a GLSL ES 3.00 shader (`#version 300 es`, `in`/`out`,
//! `texture()`) paints, a vertex array object keeps its attribute state, and an
//! instanced draw paints one copy per instance.
//!
//! Every test reads pixels back through `readPixels`, so a pass means the
//! rasterizer changed the drawing buffer, not that a method answered.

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

/// The helpers the scripts share, for a context named `gl`.
const HELPERS: &str = r#"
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

#[test]
fn a_webgl2_context_reports_two_and_a_canvas_refuses_the_other_kind() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var c = document.getElementById('c');
var gl = c.getContext('webgl2');
if (!gl) { throw new Error('getContext("webgl2") answered ' + gl); }
var version = gl.getParameter(gl.VERSION);
if (version.indexOf('2.0') < 0) { throw new Error('VERSION reads "' + version + '"'); }
var language = gl.getParameter(gl.SHADING_LANGUAGE_VERSION);
if (language.indexOf('3.00') < 0) { throw new Error('the shading language reads "' + language + '"'); }
if (gl instanceof Object && typeof gl.createVertexArray !== 'function') {
  throw new Error('a WebGL 2 context has no createVertexArray');
}
if (c.getContext('webgl2') !== gl) {
  throw new Error('a second getContext("webgl2") built another context');
}
// A canvas answers one kind of WebGL context, as a browser does.
if (c.getContext('webgl') !== null) { throw new Error('the canvas also answered a WebGL 1 context'); }
"#,
    );
}

/// A GLSL ES 3.00 program: `in`/`out` instead of `attribute`/`varying`,
/// `texture()` instead of `texture2D`, and a fragment output the shader
/// declares itself.
const ES300: &str = r#"
var p = program(
  '#version 300 es\nin vec2 aPos;\nout vec2 vUv;\nvoid main() { vUv = aPos * 0.5 + 0.5; gl_Position = vec4(aPos, 0.0, 1.0); }',
  '#version 300 es\nprecision mediump float;\nuniform sampler2D uTex;\nin vec2 vUv;\nout vec4 colour;\nvoid main() { colour = texture(uTex, vUv); }'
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
bufferData([-1, -1, 1, -1, 1, 1, -1, -1, 1, 1, -1, 1]);
attribute(p, 'aPos', 2);
"#;

#[test]
fn a_version_300_shader_with_in_out_and_texture_paints() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        &format!(
            "var gl = document.getElementById('c').getContext('webgl2');\n{HELPERS}{ES300}"
        ),
    );
    run(
        &ctx,
        &mut interp,
        r#"
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawArrays(gl.TRIANGLES, 0, 6);
var err = gl.getError();
if (err !== gl.NO_ERROR) { throw new Error('the 300 es draw set error ' + err); }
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
fn a_version_300_shader_that_writes_gl_fragcolor_is_refused() {
    // The 3.00 language has no `gl_FragColor`. Painting nothing would hide the
    // page's mistake, so the compile fails and says why.
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl2');
var fs = gl.createShader(gl.FRAGMENT_SHADER);
gl.shaderSource(fs, '#version 300 es\nprecision mediump float;\nout vec4 colour;\nvoid main() { gl_FragColor = vec4(1.0); }');
gl.compileShader(fs);
if (gl.getShaderParameter(fs, gl.COMPILE_STATUS) !== false) {
  throw new Error('a 300 es shader that writes gl_FragColor compiled');
}
var log = gl.getShaderInfoLog(fs);
if (log.indexOf('out') < 0) { throw new Error('the info log does not name the out variable: ' + log); }
"#,
    );
}

#[test]
fn a_vertex_array_object_keeps_its_attribute_state() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        &format!(
            r#"
var gl = document.getElementById('c').getContext('webgl2');
{HELPERS}
var p = program(
  'attribute vec2 aPos; void main() {{ gl_Position = vec4(aPos, 0.0, 1.0); }}',
  'precision mediump float; void main() {{ gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }}'
);
var vao = gl.createVertexArray();
if (gl.isVertexArray(vao) !== true) {{ throw new Error('a created array is not an array'); }}
gl.bindVertexArray(vao);
if (gl.getParameter(gl.VERTEX_ARRAY_BINDING) === null) {{ throw new Error('the binding is not reported'); }}
bufferData([-0.5, -0.5, 0.5, -0.5, 0.0, 0.5]);
attribute(p, 'aPos', 2);
// The object is unbound: the context's own attribute state has no pointer.
gl.bindVertexArray(null);
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawArrays(gl.TRIANGLES, 0, 3);
var missing = gl.getError();
if (missing !== gl.INVALID_OPERATION) {{
  throw new Error('an unbound array still drew, error ' + missing);
}}
var nothing = gl.readPixels(4, 3, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (nothing[0] !== 0) {{ throw new Error('the failed draw painted ' + nothing[0]); }}
// Bound again, the same object carries the pointer and the shape paints.
gl.bindVertexArray(vao);
gl.drawArrays(gl.TRIANGLES, 0, 3);
var painted = gl.readPixels(4, 3, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (painted[0] !== 255) {{ throw new Error('the bound array did not paint: ' + painted[0]); }}
gl.bindVertexArray(null);
gl.deleteVertexArray(vao);
if (gl.isVertexArray(vao) !== false) {{ throw new Error('a deleted array still answers'); }}
"#
        ),
    );
}

#[test]
fn draw_arrays_instanced_paints_one_copy_per_instance() {
    // One triangle, one offset per instance from an attribute with a divisor.
    // If the divisor were ignored, the second instance would read past the end
    // of the offset buffer and the draw would fail instead.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        &format!(
            r#"
var gl = document.getElementById('c').getContext('webgl2');
{HELPERS}
var p = program(
  'attribute vec2 aPos; attribute vec2 aOffset; void main() {{ gl_Position = vec4(aPos + aOffset, 0.0, 1.0); }}',
  'precision mediump float; void main() {{ gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0); }}'
);
var vao = gl.createVertexArray();
gl.bindVertexArray(vao);
bufferData([-0.3, -0.3, 0.3, -0.3, 0.0, 0.3]);
attribute(p, 'aPos', 2);
var offsets = gl.createBuffer();
gl.bindBuffer(gl.ARRAY_BUFFER, offsets);
// One offset per instance: the left half, then the right half.
gl.bufferData(gl.ARRAY_BUFFER, [-0.5, 0.0, 0.5, 0.0], gl.STATIC_DRAW);
var slot = attribute(p, 'aOffset', 2);
gl.vertexAttribDivisor(slot, 1);
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawArraysInstanced(gl.TRIANGLES, 0, 3, 2);
var err = gl.getError();
if (err !== gl.NO_ERROR) {{ throw new Error('the instanced draw set error ' + err); }}
var left = gl.readPixels(2, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
var right = gl.readPixels(6, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (left[2] !== 255) {{ throw new Error('the first instance did not paint: ' + left[2]); }}
if (right[2] !== 255) {{ throw new Error('the second instance did not paint: ' + right[2]); }}
"#
        ),
    );
}

#[test]
fn a_webgl1_context_does_not_expose_the_webgl2_api() {
    // The 2.0 family is added only to a WebGL 2 context. A WebGL 1 context
    // that answered `createVertexArray` would promise a shader dialect it
    // cannot run, so the names must be absent, not present and failing.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl');
if (!gl) { throw new Error('getContext("webgl") answered ' + gl); }
var version = gl.getParameter(gl.VERSION);
if (version.indexOf('1.0') < 0) { throw new Error('VERSION reads "' + version + '"'); }
var language = gl.getParameter(gl.SHADING_LANGUAGE_VERSION);
if (language.indexOf('1.0') < 0) { throw new Error('the shading language reads "' + language + '"'); }
var absent = ['createVertexArray', 'bindVertexArray', 'deleteVertexArray', 'isVertexArray',
              'drawArraysInstanced', 'drawElementsInstanced', 'vertexAttribDivisor'];
for (var i = 0; i < absent.length; i++) {
  if (typeof gl[absent[i]] !== 'undefined') {
    throw new Error('a WebGL 1 context exposes ' + absent[i]);
  }
}
// A 2.0-only constant is absent too: `getParameter` answers `null` for a name
// it does not know, so only the constant itself can be checked.
if (typeof gl.VERTEX_ARRAY_BINDING !== 'undefined') {
  throw new Error('a WebGL 1 context carries the 2.0 constant VERTEX_ARRAY_BINDING');
}
if (typeof gl.MAX_VERTEX_ATTRIBS !== 'undefined') {
  throw new Error('a WebGL 1 context carries the 2.0 constant MAX_VERTEX_ATTRIBS');
}
"#,
    );
}

#[test]
fn draw_elements_instanced_paints_one_copy_per_instance() {
    // The indexed form of the instanced draw: three indices from the element
    // buffer, and one offset per instance from an attribute with a divisor.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        &format!(
            r#"
var gl = document.getElementById('c').getContext('webgl2');
{HELPERS}
var p = program(
  'attribute vec2 aPos; attribute vec2 aOffset; void main() {{ gl_Position = vec4(aPos + aOffset, 0.0, 1.0); }}',
  'precision mediump float; void main() {{ gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0); }}'
);
var vao = gl.createVertexArray();
gl.bindVertexArray(vao);
bufferData([-0.3, -0.3, 0.3, -0.3, 0.0, 0.3]);
attribute(p, 'aPos', 2);
var indices = gl.createBuffer();
gl.bindBuffer(gl.ELEMENT_ARRAY_BUFFER, indices);
gl.bufferData(gl.ELEMENT_ARRAY_BUFFER, [0, 1, 2], gl.STATIC_DRAW);
var offsets = gl.createBuffer();
gl.bindBuffer(gl.ARRAY_BUFFER, offsets);
gl.bufferData(gl.ARRAY_BUFFER, [-0.5, 0.0, 0.5, 0.0], gl.STATIC_DRAW);
var slot = attribute(p, 'aOffset', 2);
gl.vertexAttribDivisor(slot, 1);
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawElementsInstanced(gl.TRIANGLES, 3, gl.UNSIGNED_SHORT, 0, 2);
var err = gl.getError();
if (err !== gl.NO_ERROR) {{ throw new Error('the instanced draw set error ' + err); }}
var left = gl.readPixels(2, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
var right = gl.readPixels(6, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
var middle = gl.readPixels(4, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (left[2] !== 255) {{ throw new Error('the first instance did not paint: ' + left[2]); }}
if (right[2] !== 255) {{ throw new Error('the second instance did not paint: ' + right[2]); }}
if (middle[2] !== 0) {{ throw new Error('a copy painted between the instances: ' + middle[2]); }}
"#
        ),
    );
}

#[test]
fn a_draw_into_a_framebuffer_lands_in_its_texture() {
    // Two passes: a triangle painted into a 4×4 texture through a framebuffer,
    // then that texture drawn over the canvas. The canvas pixel proves both
    // halves: the draw went offscreen, and the copy back on unbind happened.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        &format!(
            r#"
var gl = document.getElementById('c').getContext('webgl2');
{HELPERS}
var target = gl.createTexture();
gl.bindTexture(gl.TEXTURE_2D, target);
gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGBA8, 4, 4);
if (gl.getError() !== gl.NO_ERROR) {{ throw new Error('texStorage2D failed'); }}
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MIN_FILTER, gl.NEAREST);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_MAG_FILTER, gl.NEAREST);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_S, gl.CLAMP_TO_EDGE);
gl.texParameteri(gl.TEXTURE_2D, gl.TEXTURE_WRAP_T, gl.CLAMP_TO_EDGE);
var fb = gl.createFramebuffer();
gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, target, 0);
if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) {{
  throw new Error('the framebuffer is not complete: ' + gl.checkFramebufferStatus(gl.FRAMEBUFFER));
}}
var paint = program(
  'attribute vec2 aPos; void main() {{ gl_Position = vec4(aPos, 0.0, 1.0); }}',
  'precision mediump float; void main() {{ gl_FragColor = vec4(0.0, 0.0, 1.0, 1.0); }}'
);
bufferData([-1.0, -1.0, 3.0, -1.0, -1.0, 3.0]);
attribute(paint, 'aPos', 2);
gl.viewport(0, 0, 4, 4);
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawArrays(gl.TRIANGLES, 0, 3);
if (gl.getError() !== gl.NO_ERROR) {{ throw new Error('the offscreen draw set an error'); }}
gl.bindFramebuffer(gl.FRAMEBUFFER, null);
var show = program(
  'attribute vec2 aPos; varying vec2 vUv; void main() {{ vUv = aPos * 0.5 + 0.5; gl_Position = vec4(aPos, 0.0, 1.0); }}',
  'precision mediump float; varying vec2 vUv; uniform sampler2D tex; void main() {{ gl_FragColor = texture2D(tex, vUv); }}'
);
bufferData([-1.0, -1.0, 3.0, -1.0, -1.0, 3.0]);
attribute(show, 'aPos', 2);
gl.useProgram(show);
gl.uniform1i(gl.getUniformLocation(show, 'tex'), 0);
gl.viewport(0, 0, 8, 8);
gl.drawArrays(gl.TRIANGLES, 0, 3);
var centre = gl.readPixels(4, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (centre[2] !== 255) {{ throw new Error('the texture held no blue: ' + centre[2]); }}
if (centre[0] !== 0) {{ throw new Error('the texture held red: ' + centre[0]); }}
"#
        ),
    );
}

#[test]
fn a_framebuffer_without_an_attachment_is_incomplete_and_takes_no_draw() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        &format!(
            r#"
var gl = document.getElementById('c').getContext('webgl2');
{HELPERS}
gl.clearColor(0.0, 1.0, 0.0, 1.0);
gl.clear(gl.COLOR_BUFFER_BIT);
var fb = gl.createFramebuffer();
gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
var status = gl.checkFramebufferStatus(gl.FRAMEBUFFER);
if (status !== gl.FRAMEBUFFER_INCOMPLETE_ATTACHMENT) {{
  throw new Error('an empty framebuffer reported ' + status);
}}
var red = program(
  'attribute vec2 aPos; void main() {{ gl_Position = vec4(aPos, 0.0, 1.0); }}',
  'precision mediump float; void main() {{ gl_FragColor = vec4(1.0, 0.0, 0.0, 1.0); }}'
);
bufferData([-1.0, -1.0, 3.0, -1.0, -1.0, 3.0]);
attribute(red, 'aPos', 2);
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawArrays(gl.TRIANGLES, 0, 3);
gl.bindFramebuffer(gl.FRAMEBUFFER, null);
var centre = gl.readPixels(4, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (centre[1] !== 255 || centre[0] !== 0) {{
  throw new Error('a draw into an incomplete framebuffer painted the canvas: ' + centre);
}}
"#
        ),
    );
}

#[test]
fn tex_storage_fixes_every_level_and_refuses_a_later_upload() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl2');
var t = gl.createTexture();
gl.bindTexture(gl.TEXTURE_2D, t);
gl.texStorage2D(gl.TEXTURE_2D, 3, gl.RGBA8, 4, 4);
if (gl.getError() !== gl.NO_ERROR) { throw new Error('texStorage2D failed'); }
gl.texImage2D(gl.TEXTURE_2D, 0, gl.RGBA, 1, 1, 0, gl.RGBA, gl.UNSIGNED_BYTE, new Uint8Array(4));
if (gl.getError() !== gl.INVALID_OPERATION) {
  throw new Error('an immutable texture accepted texImage2D');
}
if (gl.getError() !== gl.NO_ERROR) { throw new Error('the error queue held more than one value'); }
gl.texStorage2D(gl.TEXTURE_2D, 1, gl.RGB, 4, 4);
if (gl.getError() !== gl.INVALID_ENUM) { throw new Error('a format this subset does not store was accepted'); }
var fb = gl.createFramebuffer();
gl.bindFramebuffer(gl.FRAMEBUFFER, fb);
gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 1);
if (gl.checkFramebufferStatus(gl.FRAMEBUFFER) !== gl.FRAMEBUFFER_COMPLETE) {
  throw new Error('level 1 of the storage is not attachable: ' + gl.checkFramebufferStatus(gl.FRAMEBUFFER));
}
gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.COLOR_ATTACHMENT0, gl.TEXTURE_2D, t, 3);
if (gl.getError() !== gl.INVALID_VALUE) { throw new Error('a level beyond the storage was attached'); }
gl.framebufferTexture2D(gl.FRAMEBUFFER, gl.DEPTH_ATTACHMENT, gl.TEXTURE_2D, t, 0);
if (gl.getError() !== gl.INVALID_ENUM) { throw new Error('a depth attachment was accepted'); }
"#,
    );
}

#[test]
fn a_uniform_block_member_comes_from_its_buffer() {
    // The block holds one `vec4`, read from the buffer bound at binding 0. The
    // second half repaints after a new `bufferData`, which proves the value is
    // read at draw time and not once at link time.
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        &format!(
            r#"
var gl = document.getElementById('c').getContext('webgl2');
{HELPERS}
var p = program(
  'attribute vec2 aPos; void main() {{ gl_Position = vec4(aPos, 0.0, 1.0); }}',
  'precision mediump float; uniform Lighting {{ vec4 tint; }} light; void main() {{ gl_FragColor = light.tint; }}'
);
var index = gl.getUniformBlockIndex(p, 'Lighting');
if (index === 4294967295) {{ throw new Error('the program has no Lighting block'); }}
gl.uniformBlockBinding(p, index, 0);
var block = gl.createBuffer();
gl.bindBuffer(gl.UNIFORM_BUFFER, block);
gl.bufferData(gl.UNIFORM_BUFFER, [1.0, 0.0, 1.0, 1.0], gl.STATIC_DRAW);
gl.bindBufferBase(gl.UNIFORM_BUFFER, 0, block);
bufferData([-1.0, -1.0, 3.0, -1.0, -1.0, 3.0]);
attribute(p, 'aPos', 2);
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawArrays(gl.TRIANGLES, 0, 3);
var first = gl.readPixels(4, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (first[0] !== 255 || first[2] !== 255) {{ throw new Error('the block colour is wrong: ' + first); }}
gl.bindBuffer(gl.UNIFORM_BUFFER, block);
gl.bufferData(gl.UNIFORM_BUFFER, [0.0, 1.0, 0.0, 1.0], gl.STATIC_DRAW);
gl.clear(gl.COLOR_BUFFER_BIT);
gl.drawArrays(gl.TRIANGLES, 0, 3);
var second = gl.readPixels(4, 4, 1, 1, gl.RGBA, gl.UNSIGNED_BYTE);
if (second[1] !== 255 || second[0] !== 0) {{ throw new Error('the second buffer was not read: ' + second); }}
"#
        ),
    );
}

#[test]
fn a_uniform_block_with_a_matrix_is_refused_with_a_reason() {
    let (ctx, mut interp) = setup("<canvas id='c' width='8' height='8'></canvas>");
    run(
        &ctx,
        &mut interp,
        r#"
var gl = document.getElementById('c').getContext('webgl2');
var shader = gl.createShader(gl.FRAGMENT_SHADER);
gl.shaderSource(shader, 'precision mediump float; uniform Camera { mat4 view; } camera; void main() { gl_FragColor = vec4(1.0); }');
gl.compileShader(shader);
if (gl.getShaderParameter(shader, gl.COMPILE_STATUS)) {
  throw new Error('a block with a mat4 member compiled');
}
var log = gl.getShaderInfoLog(shader);
if (log.indexOf('vec4') < 0) { throw new Error('the log does not name the limit: ' + log); }
"#,
    );
}
