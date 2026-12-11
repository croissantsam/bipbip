//! `<canvas>` answers a real 2D context: the same object per element, `null`
//! for a context type the engine does not have, and pixels a script can read
//! back. The page-level pixels are proven by `swiftforge-page/tests/canvas.rs`.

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

#[test]
fn get_context_2d_returns_a_context_and_an_unknown_type_returns_null() {
    let (ctx, mut interp) = setup(
        "<canvas id='c' width='6' height='4'></canvas><div id='d'></div>",
    );
    run(
        &ctx,
        &mut interp,
        "\
var c = document.getElementById('c');
var g = c.getContext('2d');
if (!g) { throw new Error('getContext(\"2d\") answered ' + g); }
if (typeof g.fillRect !== 'function') { throw new Error('fillRect is ' + typeof g.fillRect); }
if (g.canvas !== c) { throw new Error('the context does not report its canvas'); }
if (c.getContext('2d') !== g) { throw new Error('a second getContext built another context'); }
// WebGL answers the software subset in `swiftforge-canvas`; its pixels are
// proven by `swiftforge-webapi/tests/webgl.rs`.
var gl = c.getContext('webgl');
if (!gl) { throw new Error('webgl answered ' + gl); }
if (c.getContext('webgl') !== gl) { throw new Error('a second getContext built another webgl context'); }
if (gl.drawingBufferWidth !== 6 || gl.drawingBufferHeight !== 4) {
  throw new Error('drawing buffer is ' + gl.drawingBufferWidth + 'x' + gl.drawingBufferHeight);
}
// A canvas answers one kind of WebGL context: this one already has WebGL 1,
// and WebGL 2 has its own tests in `webgl2.rs`.
if (c.getContext('webgl2') !== null) { throw new Error('a canvas that has webgl also answered webgl2'); }
if (document.getElementById('d').getContext('2d') !== null) {
  throw new Error('a div answered a 2d context');
}
",
    );
}

#[test]
fn a_drawn_rect_reads_back_through_get_image_data() {
    let (ctx, mut interp) = setup("<canvas id='c' width='6' height='4'></canvas>");
    run(
        &ctx,
        &mut interp,
        "\
var g = document.getElementById('c').getContext('2d');
g.fillStyle = '#ff0000';
g.fillRect(1, 1, 2, 1);
var painted = g.getImageData(1, 1, 1, 1).data;
if (painted.length !== 4) { throw new Error('data.length ' + painted.length); }
if (painted[0] !== 255 || painted[1] !== 0 || painted[2] !== 0 || painted[3] !== 255) {
  throw new Error('the filled pixel reads ' + painted[0] + ',' + painted[1] + ',' + painted[2] + ',' + painted[3]);
}
var untouched = g.getImageData(0, 0, 1, 1).data;
if (untouched[3] !== 0) { throw new Error('an unpainted pixel is opaque'); }
var outside = g.getImageData(4, 2, 1, 1).data;
if (outside[0] !== 0 || outside[3] !== 0) {
  throw new Error('fillRect painted outside its rectangle: ' + outside[0]);
}
",
    );
}

// Everything below draws through the same normal path a page uses: a script, a
// real 2D context, and pixels read back with `getImageData`. Each test names one
// group of the drawing surface `docs/standards/compat.md` claims.

/// An 8x8 canvas `c` and a 4x4 canvas `s`, and a script that throws on failure.
fn draw(script: &str) {
    let (ctx, mut interp) = setup(
        "<canvas id='c' width='8' height='8'></canvas>\
         <canvas id='s' width='4' height='4'></canvas>",
    );
    let prelude = "\
function px(g, x, y) { return g.getImageData(x, y, 1, 1).data; }
function alpha(g, x, y) { return px(g, x, y)[3]; }
function expect(cond, what) { if (!cond) { throw new Error(what); } }
";
    run(&ctx, &mut interp, &format!("{prelude}{script}"));
}

#[test]
fn a_stroked_rect_paints_its_outline_and_not_its_inside() {
    // The stroke is centred on the path, so a half-pixel offset puts its edges
    // on pixel boundaries and the outline is exactly one pixel wide.
    draw("\
var g = document.getElementById('c').getContext('2d');
g.strokeStyle = '#ff0000';
g.lineWidth = 1;
g.strokeRect(0.5, 0.5, 4, 3);
var edge = px(g, 0, 2);
expect(edge[0] === 255 && edge[3] === 255, 'the left edge is red: ' + edge);
var top = px(g, 2, 0);
expect(top[0] === 255 && top[3] === 255, 'the top edge is red: ' + top);
expect(alpha(g, 2, 2) === 0, 'the inside of a stroked rect stays empty');
");
}

#[test]
fn clear_rect_erases_what_was_drawn() {
    draw("\
var g = document.getElementById('c').getContext('2d');
g.fillStyle = '#00ff00';
g.fillRect(0, 0, 8, 8);
expect(px(g, 2, 2)[1] === 255, 'the fill landed');
g.clearRect(2, 2, 2, 2);
expect(alpha(g, 2, 2) === 0, 'clearRect left a pixel behind');
expect(alpha(g, 3, 3) === 0, 'clearRect left the far corner behind');
expect(px(g, 5, 5)[1] === 255, 'clearRect erased outside its rectangle');
");
}

#[test]
fn a_filled_path_covers_its_polygon() {
    draw("\
var g = document.getElementById('c').getContext('2d');
g.beginPath();
g.moveTo(1, 1);
g.lineTo(7, 1);
g.lineTo(1, 7);
g.closePath();
g.fillStyle = '#ff0000';
g.fill();
expect(px(g, 2, 2)[0] === 255, 'the polygon is filled: ' + px(g, 2, 2));
expect(alpha(g, 6, 6) === 0, 'nothing paints outside the polygon');
");
}

#[test]
fn a_stroked_path_paints_its_segments() {
    draw("\
var g = document.getElementById('c').getContext('2d');
g.beginPath();
g.moveTo(0.5, 4.5);
g.lineTo(7.5, 4.5);
g.strokeStyle = '#0000ff';
g.lineWidth = 2;
g.stroke();
expect(px(g, 4, 4)[2] === 255, 'the segment is painted: ' + px(g, 4, 4));
expect(alpha(g, 4, 1) === 0, 'the stroke is only as wide as lineWidth');
");
}

#[test]
fn a_closed_path_strokes_its_outline() {
    draw("\
var g = document.getElementById('c').getContext('2d');
g.beginPath();
g.rect(0.5, 0.5, 4, 4);
g.closePath();
g.strokeStyle = '#ff0000';
g.lineWidth = 1;
g.stroke();
expect(px(g, 0, 2)[0] === 255, 'the outline is painted: ' + px(g, 0, 2));
expect(alpha(g, 2, 2) === 0, 'a stroked path does not fill its inside');
");
}

#[test]
fn arc_and_ellipse_draw_curves() {
    draw("\
var g = document.getElementById('c').getContext('2d');
g.beginPath();
g.arc(4, 4, 3, 0, Math.PI * 2);
g.fillStyle = '#ff0000';
g.fill();
expect(px(g, 4, 4)[0] === 255, 'the disc is filled: ' + px(g, 4, 4));
expect(alpha(g, 0, 0) === 0, 'the arc stays inside its radius');
g.clearRect(0, 0, 8, 8);
g.beginPath();
g.ellipse(4, 4, 3, 1, 0, 0, Math.PI * 2);
g.fillStyle = '#0000ff';
g.fill();
expect(px(g, 4, 4)[2] === 255, 'the ellipse is filled: ' + px(g, 4, 4));
expect(alpha(g, 4, 1) === 0, 'the ellipse is flat on its short axis');
");
}

#[test]
fn save_and_restore_put_the_style_back() {
    draw("\
var g = document.getElementById('c').getContext('2d');
g.fillStyle = '#ff0000';
g.save();
g.fillStyle = '#0000ff';
g.fillRect(0, 0, 2, 2);
g.restore();
g.fillRect(2, 0, 2, 2);
expect(px(g, 0, 0)[2] === 255, 'the saved fill painted blue');
expect(px(g, 2, 0)[0] === 255, 'the restored fill painted red: ' + px(g, 2, 0));
expect(g.fillStyle === '#ff0000', 'restore left fillStyle at ' + g.fillStyle);
");
}

#[test]
fn translate_scale_and_rotate_move_the_drawing() {
    draw("\
var g = document.getElementById('c').getContext('2d');
g.fillStyle = '#ff0000';
g.translate(4, 0);
g.fillRect(0, 0, 2, 2);
expect(alpha(g, 4, 0) === 255, 'translate moved the fill');
expect(alpha(g, 0, 0) === 0, 'translate left the origin empty');
var s = document.getElementById('s').getContext('2d');
s.fillStyle = '#ff0000';
s.scale(2, 2);
s.fillRect(1, 1, 1, 1);
expect(alpha(s, 2, 2) === 255, 'scale doubled the rectangle');
expect(alpha(s, 1, 1) === 0, 'scale did not move the rectangle');
s.clearRect(0, 0, 4, 4);
s.setTransform(1, 0, 0, 1, 0, 0);
s.translate(3, 1);
s.rotate(Math.PI / 2);
s.fillRect(0, 0, 2, 1);
expect(alpha(s, 2, 2) === 255, 'rotate turned the rectangle');
expect(alpha(s, 0, 0) === 0, 'rotate left the origin empty');
");
}

#[test]
fn clip_keeps_the_next_fill_inside_the_path() {
    draw("\
var g = document.getElementById('c').getContext('2d');
g.beginPath();
g.rect(0, 0, 2, 2);
g.clip();
g.fillStyle = '#ff0000';
g.fillRect(0, 0, 6, 6);
expect(px(g, 1, 1)[0] === 255, 'the clip keeps what it covers');
expect(alpha(g, 3, 3) === 0, 'the clip cuts what it does not cover');
");
}

#[test]
fn put_image_data_replaces_the_pixels_and_create_image_data_is_blank() {
    draw("\
var g = document.getElementById('c').getContext('2d');
var d = g.createImageData(2, 2);
expect(d.width === 2 && d.height === 2, 'createImageData size');
expect(d.data.length === 16, 'createImageData data length ' + d.data.length);
expect(d.data[0] === 0 && d.data[3] === 0, 'createImageData is not blank');
d.data[0] = 255;
d.data[3] = 255;
g.putImageData(d, 1, 1);
var p = px(g, 1, 1);
expect(p[0] === 255 && p[3] === 255, 'putImageData wrote the pixel: ' + p);
expect(alpha(g, 2, 1) === 0, 'putImageData wrote a transparent neighbour');
");
}

#[test]
fn draw_image_three_arguments_use_the_source_size() {
    draw("\
var s = document.getElementById('s').getContext('2d');
s.fillStyle = '#ff0000';
s.fillRect(0, 0, 2, 2);
var g = document.getElementById('c').getContext('2d');
g.drawImage(document.getElementById('s'), 0, 0);
expect(px(g, 1, 1)[0] === 255, 'the source pixels landed: ' + px(g, 1, 1));
expect(alpha(g, 2, 2) === 0, 'three arguments keep the source size');
");
}

#[test]
fn draw_image_nine_arguments_crop_the_source() {
    draw("\
var s = document.getElementById('s').getContext('2d');
s.fillStyle = '#00ff00';
s.fillRect(0, 0, 2, 4);
s.fillStyle = '#ff0000';
s.fillRect(2, 0, 2, 4);
var g = document.getElementById('c').getContext('2d');
g.drawImage(document.getElementById('s'), 2, 0, 2, 4, 0, 0, 2, 4);
expect(px(g, 1, 1)[0] === 255, 'the cropped half is red: ' + px(g, 1, 1));
expect(alpha(g, 1, 1) === 255, 'the crop is opaque');
expect(alpha(g, 3, 1) === 0, 'the crop stops at its destination width');
");
}

#[test]
fn a_linear_gradient_paints_its_start_colour_and_its_end_colour() {
    // The gradient runs left to right across the surface, so the first pixel is
    // the first stop's colour and the last is the second's. A canvas that read
    // the gradient as a plain black colour, or ignored the stops, fails here.
    let (ctx, mut interp) = setup("<canvas id='c' width='20' height='4'></canvas>");
    run(
        &ctx,
        &mut interp,
        "\
var g = document.getElementById('c').getContext('2d');
var grad = g.createLinearGradient(0, 0, 20, 0);
grad.addColorStop(0, '#ff0000');
grad.addColorStop(1, '#0000ff');
g.fillStyle = grad;
g.fillRect(0, 0, 20, 4);
var left = g.getImageData(0, 0, 1, 1).data;
if (left[0] < 200 || left[2] > 60) { throw new Error('the start is ' + left[0] + ',' + left[1] + ',' + left[2]); }
var right = g.getImageData(19, 0, 1, 1).data;
if (right[2] < 190 || right[0] > 60) { throw new Error('the end is ' + right[0] + ',' + right[1] + ',' + right[2]); }
",
    );
}

#[test]
fn a_radial_gradient_is_bright_at_its_centre_and_dark_past_its_radius() {
    let (ctx, mut interp) = setup("<canvas id='c' width='21' height='21'></canvas>");
    run(
        &ctx,
        &mut interp,
        "\
var g = document.getElementById('c').getContext('2d');
var grad = g.createRadialGradient(10.5, 10.5, 0, 10.5, 10.5, 10);
grad.addColorStop(0, '#ffffff');
grad.addColorStop(1, '#000000');
g.fillStyle = grad;
g.fillRect(0, 0, 21, 21);
var centre = g.getImageData(10, 10, 1, 1).data;
if (centre[0] < 200) { throw new Error('the centre is ' + centre[0]); }
var corner = g.getImageData(0, 0, 1, 1).data;
if (corner[0] > 60) { throw new Error('past the radius the colour is ' + corner[0]); }
if (corner[3] !== 255) { throw new Error('the fill outside the radius is transparent: alpha ' + corner[3]); }
",
    );
}

#[test]
fn a_stop_added_after_the_assignment_is_part_of_the_fill() {
    // A page often assigns `fillStyle` and then adds its stops. The style holds
    // the page's gradient object, so the stops written afterwards apply; a
    // copy taken at assignment would paint nothing here.
    let (ctx, mut interp) = setup("<canvas id='c' width='10' height='2'></canvas>");
    run(
        &ctx,
        &mut interp,
        "\
var g = document.getElementById('c').getContext('2d');
var grad = g.createLinearGradient(0, 0, 10, 0);
g.fillStyle = grad;
grad.addColorStop(0, '#00ff00');
grad.addColorStop(1, '#00ff00');
g.fillRect(0, 0, 10, 2);
var px = g.getImageData(5, 0, 1, 1).data;
if (px[1] < 200 || px[0] > 60 || px[2] > 60) { throw new Error('the stop added later did not paint: ' + px[0] + ',' + px[1] + ',' + px[2]); }
",
    );
}

#[test]
fn a_gradient_with_no_stop_paints_nothing() {
    // The specification says a gradient with no stop paints nothing; falling
    // back to the last solid colour would hide a page's mistake.
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(
        &ctx,
        &mut interp,
        "\
var g = document.getElementById('c').getContext('2d');
g.fillStyle = '#ff0000';
g.fillStyle = g.createLinearGradient(0, 0, 4, 0);
g.fillRect(0, 0, 4, 4);
var px = g.getImageData(1, 1, 1, 1).data;
if (px[3] !== 0) { throw new Error('an empty gradient painted alpha ' + px[3]); }
",
    );
}

#[test]
fn a_repeated_pattern_tiles_its_source_across_the_fill() {
    // A 2x2 tile whose top row is red and bottom row blue must repeat on both
    // axes: the source lands at its own size, not stretched once over the fill.
    let (ctx, mut interp) = setup(
        "<canvas id='c' width='8' height='4'></canvas>\
         <canvas id='s' width='2' height='2'></canvas>",
    );
    run(
        &ctx,
        &mut interp,
        "\
var s = document.getElementById('s').getContext('2d');
s.fillStyle = '#ff0000';
s.fillRect(0, 0, 2, 1);
s.fillStyle = '#0000ff';
s.fillRect(0, 1, 2, 1);
var g = document.getElementById('c').getContext('2d');
var p = g.createPattern(document.getElementById('s'), 'repeat');
if (!p) { throw new Error('createPattern answered ' + p); }
g.fillStyle = p;
g.fillRect(0, 0, 8, 4);
var red = g.getImageData(0, 0, 1, 1).data;
if (red[0] !== 255 || red[2] !== 0 || red[3] !== 255) { throw new Error('the first tile row is ' + red); }
var next = g.getImageData(2, 0, 1, 1).data;
if (next[0] !== 255 || next[2] !== 0) { throw new Error('the tile did not repeat across: ' + next); }
var blue = g.getImageData(1, 1, 1, 1).data;
if (blue[2] !== 255 || blue[0] !== 0) { throw new Error('the second source row is ' + blue); }
var down = g.getImageData(0, 2, 1, 1).data;
if (down[0] !== 255 || down[2] !== 0) { throw new Error('the tile did not repeat down: ' + down); }
",
    );
}

#[test]
fn a_repeat_x_pattern_tiles_across_but_not_down() {
    let (ctx, mut interp) = setup(
        "<canvas id='c' width='6' height='4'></canvas>\
         <canvas id='s' width='2' height='2'></canvas>",
    );
    run(
        &ctx,
        &mut interp,
        "\
var s = document.getElementById('s').getContext('2d');
s.fillStyle = '#ff0000';
s.fillRect(0, 0, 2, 2);
var g = document.getElementById('c').getContext('2d');
g.fillStyle = g.createPattern(document.getElementById('s'), 'repeat-x');
g.fillRect(0, 0, 6, 4);
var near = g.getImageData(3, 0, 1, 1).data;
if (near[0] !== 255 || near[3] !== 255) { throw new Error('repeat-x did not tile across: ' + near); }
var below = g.getImageData(3, 3, 1, 1).data;
if (below[3] !== 0) { throw new Error('repeat-x painted below the tile: alpha ' + below[3]); }
",
    );
}

#[test]
fn a_no_repeat_pattern_paints_the_tile_once() {
    let (ctx, mut interp) = setup(
        "<canvas id='c' width='6' height='6'></canvas>\
         <canvas id='s' width='2' height='2'></canvas>",
    );
    run(
        &ctx,
        &mut interp,
        "\
var s = document.getElementById('s').getContext('2d');
s.fillStyle = '#ff0000';
s.fillRect(0, 0, 2, 2);
var g = document.getElementById('c').getContext('2d');
g.fillStyle = g.createPattern(document.getElementById('s'), 'no-repeat');
g.fillRect(0, 0, 6, 6);
var tile = g.getImageData(1, 1, 1, 1).data;
if (tile[0] !== 255 || tile[3] !== 255) { throw new Error('the tile did not paint: ' + tile); }
var after = g.getImageData(3, 3, 1, 1).data;
if (after[3] !== 0) { throw new Error('no-repeat painted past its tile: alpha ' + after[3]); }
",
    );
}

#[test]
fn a_radial_gradient_with_an_inner_radius_is_hollow_at_its_centre() {
    // The first stop sits on r0, so the disc inside r0 is not painted at all.
    // A gradient that ignored r0 would paint white at the centre instead.
    let (ctx, mut interp) = setup("<canvas id='c' width='21' height='21'></canvas>");
    run(
        &ctx,
        &mut interp,
        "\
var g = document.getElementById('c').getContext('2d');
var grad = g.createRadialGradient(10.5, 10.5, 4, 10.5, 10.5, 10);
grad.addColorStop(0, '#ffffff');
grad.addColorStop(1, '#000000');
g.fillStyle = grad;
g.fillRect(0, 0, 21, 21);
var centre = g.getImageData(10, 10, 1, 1).data;
if (centre[3] !== 0) { throw new Error('the inner disc is painted: alpha ' + centre[3]); }
var ring = g.getImageData(10, 3, 1, 1).data;
if (ring[3] !== 255) { throw new Error('the ring is not painted: alpha ' + ring[3]); }
if (ring[0] < 60 || ring[0] > 160) { throw new Error('the ring colour is ' + ring[0]); }
var corner = g.getImageData(0, 0, 1, 1).data;
if (corner[3] !== 255 || corner[0] > 20) { throw new Error('past r1 the colour is ' + corner); }
",
    );
}

#[test]
fn an_out_of_range_stop_offset_is_refused() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='4'></canvas>");
    run(
        &ctx,
        &mut interp,
        "\
var g = document.getElementById('c').getContext('2d');
var grad = g.createLinearGradient(0, 0, 4, 0);
var refused = false;
try { grad.addColorStop(2, '#ff0000'); } catch (e) { refused = true; }
if (!refused) { throw new Error('an offset of 2 was accepted'); }
",
    );
}

#[test]
fn a_pattern_repeats_its_source_across_the_fill() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='2'></canvas>");
    run(
        &ctx,
        &mut interp,
        "\
var g = document.getElementById('c').getContext('2d');
// Two texels, red then green, written as a source ImageData.
var source = { width: 2, height: 1, data: [255, 0, 0, 255, 0, 255, 0, 255] };
var p = g.createPattern(source, 'repeat');
if (!p) { throw new Error('createPattern answered ' + p); }
g.fillStyle = p;
g.fillRect(0, 0, 4, 2);
var px = g.getImageData(0, 0, 4, 1).data;
if (px[0] !== 255 || px[1] !== 0) { throw new Error('the first texel is ' + px[0] + ',' + px[1]); }
if (px[4] !== 0 || px[5] !== 255) { throw new Error('the second texel is ' + px[4] + ',' + px[5]); }
if (px[8] !== 255 || px[9] !== 0) { throw new Error('the pattern did not repeat: ' + px[8] + ',' + px[9]); }
if (px[12] !== 0 || px[13] !== 255) { throw new Error('the repeat lost the second texel: ' + px[12] + ',' + px[13]); }
",
    );
}

#[test]
fn a_no_repeat_pattern_paints_only_its_own_tile() {
    let (ctx, mut interp) = setup("<canvas id='c' width='4' height='2'></canvas>");
    run(
        &ctx,
        &mut interp,
        "\
var g = document.getElementById('c').getContext('2d');
var source = { width: 2, height: 1, data: [255, 0, 0, 255, 0, 255, 0, 255] };
g.fillStyle = g.createPattern(source, 'no-repeat');
g.fillRect(0, 0, 4, 2);
var inside = g.getImageData(0, 0, 1, 1).data;
if (inside[0] !== 255) { throw new Error('the tile did not paint: ' + inside[0]); }
var outside = g.getImageData(3, 0, 1, 1).data;
if (outside[3] !== 0) { throw new Error('no-repeat painted past its tile: alpha ' + outside[3]); }
",
    );
}

#[test]
fn a_pattern_reads_another_canvas_as_its_source() {
    let (ctx, mut interp) = setup(
        "<canvas id='src' width='2' height='2'></canvas><canvas id='c' width='4' height='4'></canvas>",
    );
    run(
        &ctx,
        &mut interp,
        "\
var source = document.getElementById('src');
var s = source.getContext('2d');
s.fillStyle = '#0000ff';
s.fillRect(0, 0, 2, 2);
var g = document.getElementById('c').getContext('2d');
g.fillStyle = g.createPattern(source, 'repeat');
g.fillRect(0, 0, 4, 4);
var px = g.getImageData(3, 3, 1, 1).data;
if (px[2] !== 255 || px[0] !== 0) { throw new Error('the canvas pattern reads ' + px[0] + ',' + px[2]); }
",
    );
}

#[test]
fn a_large_pattern_source_keeps_its_pixels_out_of_the_js_object() {
    // A 1024x1024 source is 4 MiB of pixels. The pattern object must not carry
    // them as JS numbers: it names the Rust tile by id instead, and the fill
    // still paints the right texel.
    let (ctx, mut interp) = setup(
        "<canvas id='src' width='1024' height='1024'></canvas><canvas id='c' width='4' height='4'></canvas>",
    );
    run(
        &ctx,
        &mut interp,
        "\
var source = document.getElementById('src');
var s = source.getContext('2d');
s.fillStyle = '#00ff00';
s.fillRect(0, 0, 1024, 1024);
var g = document.getElementById('c').getContext('2d');
var p = g.createPattern(source, 'repeat');
if (!p) { throw new Error('createPattern answered ' + p); }
if (p.__pixels !== undefined) { throw new Error('the pattern carries a JS pixel array'); }
if (p.__w !== 1024 || p.__h !== 1024) { throw new Error('the pattern reports ' + p.__w + 'x' + p.__h); }
g.fillStyle = p;
g.fillRect(0, 0, 4, 4);
var px = g.getImageData(3, 3, 1, 1).data;
if (px[1] !== 255 || px[0] !== 0 || px[2] !== 0) {
  throw new Error('the large pattern painted ' + px[0] + ',' + px[1] + ',' + px[2]);
}
",
    );
}
