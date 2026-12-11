//! A `<canvas>` is a replaced box: what its 2D context draws is painted inside
//! that box, at the canvas's own pixel size, and nothing paints outside it.
//! These drive the whole path — script → context → surface → display list →
//! pixels — through `navigate`, the same way a page does.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, InteractivePage, Viewport};
use swiftforge_render::Canvas;

fn viewport() -> Viewport {
    Viewport {
        width: 200.0,
        height: 120.0,
    }
}

fn count(canvas: &Canvas, colour: [u8; 3]) -> usize {
    canvas
        .pixels
        .chunks_exact(4)
        .filter(|p| p[0] == colour[0] && p[1] == colour[1] && p[2] == colour[2])
        .count()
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

// A 1x1 red GIF. A `data:` image decodes from its own bytes, so `drawImage`
// does not depend on a fetch having completed.
const RED_GIF: &str = "data:image/gif;base64,R0lGODlhAQABAPAAAP8AAAAAACH5BAAAAAAALAAAAAABAAEAAAICRAEAOw==";

#[test]
fn a_filled_rect_reaches_the_page_pixels() {
    // The canvas is 80x40 at the page origin and the fill is a 20x10 rectangle
    // at (10, 10). Blue must appear inside it, the rest of the canvas must stay
    // transparent (the white page shows through), and nothing may paint past
    // the canvas box.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body style='margin:0'>\
         <canvas id='c' width='80' height='40'></canvas>\
         <script>\
         var g = document.getElementById('c').getContext('2d');\
         g.fillStyle = '#0000ff';\
         g.fillRect(10, 10, 20, 10);\
         </script>\
         </body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 15, 15),
        [0, 0, 255, 255],
        "the filled rectangle must reach the page"
    );
    assert_eq!(
        pixel(canvas, 2, 2),
        [255, 255, 255, 255],
        "an unpainted canvas is transparent, so the page shows through"
    );
    assert_eq!(
        pixel(canvas, 100, 60),
        [255, 255, 255, 255],
        "nothing paints outside the canvas box"
    );
    assert!(
        count(canvas, [0, 0, 255]) >= 190 && count(canvas, [0, 0, 255]) <= 210,
        "the fill covers its 20x10 rectangle: {} blue pixels",
        count(canvas, [0, 0, 255])
    );
}

#[test]
fn draw_image_copies_the_source_pixels() {
    // A 1x1 red image scaled into a 40x20 destination: `drawImage` must sample
    // its source (the decoded `data:` image here) and fill the whole rectangle.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        &format!(
            "<html><body style='margin:0'>\
             <canvas id='dst' width='40' height='20'></canvas>\
             <img id='src' src='{RED_GIF}'>\
             <script>\
             var g = document.getElementById('dst').getContext('2d');\
             g.drawImage(document.getElementById('src'), 0, 0, 40, 20);\
             </script>\
             </body></html>"
        ),
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 20, 10),
        [255, 0, 0, 255],
        "the drawn image must reach the page"
    );
    assert_eq!(
        pixel(canvas, 1, 1),
        [255, 0, 0, 255],
        "the source fills the whole destination rectangle"
    );
    assert_eq!(
        pixel(canvas, 60, 10),
        [255, 255, 255, 255],
        "nothing paints past the destination canvas"
    );
}

#[test]
fn a_pattern_fill_reaches_the_page_pixels() {
    // A 2x2 blue tile repeated over a 40x20 canvas: the fill must reach the
    // page inside every tile, not only the first one.
    let mut f = MockFetcher::new();
    f.route(
        "http://site.test/",
        "text/html",
        "<html><body style='margin:0'>\
         <canvas id='dst' width='40' height='20'></canvas>\
         <canvas id='tile' width='2' height='2'></canvas>\
         <script>\
         var t = document.getElementById('tile').getContext('2d');\
         t.fillStyle = '#0000ff';\
         t.fillRect(0, 0, 2, 2);\
         var g = document.getElementById('dst').getContext('2d');\
         g.fillStyle = g.createPattern(document.getElementById('tile'), 'repeat');\
         g.fillRect(0, 0, 40, 20);\
         </script>\
         </body></html>",
    );
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert!(report.failed.is_empty(), "the page loaded: {:?}", report.failed);
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 21, 11),
        [0, 0, 255, 255],
        "the pattern must reach the page past its first tile"
    );
    assert_eq!(
        pixel(canvas, 60, 10),
        [255, 255, 255, 255],
        "nothing paints past the destination canvas"
    );
}

#[test]
fn a_canvas_without_a_script_stays_transparent() {
    // The box exists and is sized from its attributes, but nothing was drawn, so
    // the page shows through: a canvas is not a black rectangle.
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <canvas id='c' width='40' height='20'></canvas></body></html>",
        viewport(),
    );
    page.set_page_url("https://site.test/".to_string());
    page.render();
    let canvas = page.canvas().expect("canvas");
    assert_eq!(pixel(canvas, 20, 10), [255, 255, 255, 255]);
}
