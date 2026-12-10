//! A WebGL canvas must reach the page pixels, not just answer a context object.
//! The engine has no GPU backend (the software rasterizer is the reference), so
//! what is proven here is the clear path: `clearColor` then `clear` fills the
//! canvas surface, and the page paints that surface.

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
fn a_cleared_webgl_canvas_reaches_the_page_pixels() {
    // A 60x30 canvas cleared to 0.0, 0.5, 0.0, 1.0 must be that green on the
    // page, corner to corner, and nothing outside the box may change.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body style='margin:0'>\
         <canvas id='c' width='60' height='30'></canvas>\
         <script>\
         var c = document.getElementById('c');\
         var gl = c.getContext('webgl');\
         if (!gl) { throw new Error('no webgl context'); }\
         gl.clearColor(0.0, 0.5, 0.0, 1.0);\
         gl.clear(gl.COLOR_BUFFER_BIT);\
         </script>\
         </body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");

    let inside = pixel(canvas, 30, 15);
    assert_eq!(inside[0], 0, "the cleared red channel is 0: {:?}", inside);
    assert!(
        (127..=128).contains(&inside[1]),
        "0.5 green rounds to 127 or 128: {:?}",
        inside
    );
    assert_eq!(inside[2], 0, "the cleared blue channel is 0: {:?}", inside);
    assert_eq!(inside[3], 255, "an opaque clear stays opaque: {:?}", inside);
    assert_eq!(
        pixel(canvas, 0, 0),
        inside,
        "the clear covers the whole drawing buffer"
    );
    assert_eq!(
        pixel(canvas, 59, 29),
        inside,
        "the clear covers the last pixel too"
    );
    assert_eq!(
        pixel(canvas, 90, 50),
        [255, 255, 255, 255],
        "nothing paints outside the canvas box"
    );
}
