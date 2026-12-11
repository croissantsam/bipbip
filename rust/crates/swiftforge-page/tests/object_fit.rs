//! `object-fit` and `object-position`: a replaced image is drawn inside its
//! content box at the size and place the style asks for, not stretched to it.
//!
//! The image is a 2:1 SVG, so a square box can only hold it whole with two empty
//! bands. A stretch would paint red everywhere and leave no band.

use swiftforge_net::MockFetcher;
use swiftforge_page::{navigate, InteractivePage, Viewport};
use swiftforge_render::Canvas;

fn viewport() -> Viewport {
    Viewport {
        width: 200.0,
        height: 120.0,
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

fn is_red(p: [u8; 4]) -> bool {
    (p[0] as i32 - 255).abs() < 24 && p[1] < 40 && p[2] < 40
}

/// A 2:1 red image: 40 px wide, 20 px tall.
const RED_2X1: &str = "data:image/svg+xml,%3Csvg%20xmlns=%27http://www.w3.org/2000/svg%27%20width=%2740%27%20height=%2720%27%3E%3Crect%20width=%2740%27%20height=%2720%27%20fill=%27%23ff0000%27/%3E%3C/svg%3E";

/// A 2:1 image whose right quarter is blue and the rest red.
const RED_AND_BLUE_2X1: &str = "data:image/svg+xml,%3Csvg%20xmlns=%27http://www.w3.org/2000/svg%27%20width=%2740%27%20height=%2720%27%3E%3Crect%20width=%2730%27%20height=%2720%27%20fill=%27%23ff0000%27/%3E%3Crect%20x=%2730%27%20width=%2710%27%20height=%2720%27%20fill=%27%230000ff%27/%3E%3C/svg%3E";

fn page_with(image: &str, box_style: &str) -> InteractivePage {
    let html = format!(
        "<html><body style='margin:0'>\
         <img src='{image}' width='40' height='40' style='{box_style}'>\
         </body></html>"
    );
    let mut f = MockFetcher::new();
    f.route("http://site.test/", "text/html", &html);
    let (page, report) = navigate(&f, "http://site.test/", viewport()).expect("navigate");
    assert_eq!(report.images, 1, "the image should decode");
    page
}

#[test]
fn a_contain_image_keeps_its_ratio_inside_the_box() {
    let page = page_with(RED_2X1, "object-fit: contain");
    let canvas = page.canvas().expect("canvas");
    // The fitted picture is 40x20 in a 40x40 box, so it is centred: the rows
    // above and below it stay the white canvas.
    assert!(
        is_red(pixel(&canvas, 20, 20)),
        "the picture's own rows hold its pixels: {:?}",
        pixel(canvas, 20, 20)
    );
    assert!(
        !is_red(pixel(&canvas, 20, 4)),
        "the top band is empty, not stretched: {:?}",
        pixel(canvas, 20, 4)
    );
    assert!(
        !is_red(pixel(&canvas, 20, 36)),
        "the bottom band is empty, not stretched: {:?}",
        pixel(canvas, 20, 36)
    );
}

#[test]
fn object_position_right_shows_the_right_edge_of_a_covered_image() {
    // 2:1 source in a 1:2 box (20x40): `cover` scales it 2x (80x40). At
    // `right`, the window shows the source's last 10 px, which are blue.
    // Centred, the same window would land on red.
    let page = page_with(
        RED_AND_BLUE_2X1,
        "width: 20px; height: 40px; object-fit: cover; object-position: right center",
    );
    let p = pixel(page.canvas().expect("canvas"), 10, 20);
    assert!(
        p[2] > 200 && p[0] < 60,
        "the right edge of the picture is in view: {p:?}"
    );
}
