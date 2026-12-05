//! A `width: fit-content` box paints only as wide as its content, not as wide
//! as the line it sits in (google_home.html uses one for its result badge).

use swiftforge_page::{InteractivePage, Viewport};
use swiftforge_render::Canvas;

fn pixel(canvas: &Canvas, x: usize, y: usize) -> [u8; 4] {
    let i = (y * canvas.width + x) * 4;
    [
        canvas.pixels[i],
        canvas.pixels[i + 1],
        canvas.pixels[i + 2],
        canvas.pixels[i + 3],
    ]
}

fn page() -> InteractivePage {
    // A green fit-content box holding a 40x20 child, inside a 200px line: the
    // content is 40px wide, so the green box must stop there.
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <div style='width:200px'>\
         <div style='width:fit-content;background:#00ff00'>\
         <div style='width:40px;height:20px'></div>\
         </div></div></body></html>",
        Viewport {
            width: 200.0,
            height: 60.0,
        },
    );
    page.render();
    page
}

#[test]
fn a_fit_content_box_paints_only_its_content_width() {
    let page = page();
    let canvas = page.canvas().expect("canvas");
    assert_eq!(
        pixel(canvas, 20, 10),
        [0, 255, 0, 255],
        "the box covers its 40px child"
    );
    assert_eq!(
        pixel(canvas, 60, 10),
        [255, 255, 255, 255],
        "and stops at its content instead of filling the 200px line"
    );
}
