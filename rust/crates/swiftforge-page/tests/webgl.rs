//! A `<canvas>` with a WebGL context is a replaced box painted from its own
//! drawing buffer: the vertex shader decides the geometry, the fragment shader
//! the colour, and what the context draws reaches the page pixels inside the
//! canvas box and nowhere else. This drives the whole path — script → GL →
//! surface → display list → pixels — through `navigate`.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, Viewport};
use swiftforge_render::Canvas;

fn viewport() -> Viewport {
    Viewport {
        width: 120.0,
        height: 80.0,
    }
}

fn pixel(canvas: &Canvas, x: usize, y: usize) -> [u8; 4] {
    let i = (y * canvas.width + x) * 4;
    [
        canvas.pixels[i],
        canvas.pixels[i + 1],
        canvas.pixels[i + 2],
        canvas.pixels[i + 3],
    ]
}

#[test]
fn a_webgl_triangle_reaches_the_page_pixels() {
    // An 40x40 canvas at the page origin. The triangle covers the middle of it,
    // so the pixel at (20, 20) must be the fragment shader's colour and a pixel
    // outside the triangle must still show the page.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body style='margin:0'>\
         <canvas id='c' width='40' height='40'></canvas>\
         <script>\
         var gl = document.getElementById('c').getContext('webgl');\
         var vs = gl.createShader(gl.VERTEX_SHADER);\
         gl.shaderSource(vs, 'attribute vec2 aPos; void main() { gl_Position = vec4(aPos, 0.0, 1.0); }');\
         gl.compileShader(vs);\
         var fs = gl.createShader(gl.FRAGMENT_SHADER);\
         gl.shaderSource(fs, 'void main() { gl_FragColor = vec4(0.0, 0.5, 1.0, 1.0); }');\
         gl.compileShader(fs);\
         var p = gl.createProgram();\
         gl.attachShader(p, vs);\
         gl.attachShader(p, fs);\
         gl.linkProgram(p);\
         gl.useProgram(p);\
         var b = gl.createBuffer();\
         gl.bindBuffer(gl.ARRAY_BUFFER, b);\
         gl.bufferData(gl.ARRAY_BUFFER, [-0.5, -0.5, 0.5, -0.5, 0.0, 0.5]);\
         var pos = gl.getAttribLocation(p, 'aPos');\
         gl.enableVertexAttribArray(pos);\
         gl.vertexAttribPointer(pos, 2, gl.FLOAT, false, 0, 0);\
         gl.drawArrays(gl.TRIANGLES, 0, 3);\
         if (gl.getError() !== 0) { throw new Error('the draw failed: ' + gl.getError()); }\
         </script>\
         </body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");
    let centre = pixel(canvas, 20, 20);
    // `vec4(0.0, 0.5, 1.0, 1.0)` is green 128 and blue 255 in RGBA order.
    assert!(
        (126..=130).contains(&centre[1]) && centre[2] == 255 && centre[3] == 255,
        "the WebGL triangle reaches the page: {:?}",
        centre
    );
    assert_eq!(
        pixel(canvas, 1, 1),
        [255, 255, 255, 255],
        "a corner outside the triangle shows the page"
    );
    assert_eq!(
        pixel(canvas, 60, 40),
        [255, 255, 255, 255],
        "nothing paints outside the canvas box"
    );
}

#[test]
fn a_webgl_clear_reaches_the_page_pixels() {
    // `clear` with the default blending replaces the pixel, so the page shows
    // the cleared colour across the whole canvas box.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body style='margin:0'>\
         <canvas id='c' width='20' height='20'></canvas>\
         <script>\
         var gl = document.getElementById('c').getContext('webgl');\
         gl.clearColor(1.0, 0.0, 0.0, 1.0);\
         gl.clear(gl.COLOR_BUFFER_BIT);\
         </script>\
         </body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 10, 10),
        [255, 0, 0, 255],
        "the cleared canvas is the clear colour"
    );
}
