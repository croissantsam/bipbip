//! Zoom shrinks the CSS viewport, so the page lays out at the new width.

use swiftforge_product::zoom::Zoom;
use swiftforge_page::{InteractivePage, Viewport};

const GREEN: [u8; 3] = [0, 255, 0];

fn green(pixels: &[u8]) -> usize {
    pixels
        .chunks_exact(4)
        .filter(|px| px[0] == GREEN[0] && px[1] == GREEN[1] && px[2] == GREEN[2])
        .count()
}

#[test]
fn a_zoomed_page_lays_out_at_the_new_viewport_width() {
    let mut page = InteractivePage::new(
        "<html><body style='margin:0'>\
         <div style='width:100%;height:10px;background:#00ff00'></div>\
         </body></html>",
        Viewport {
            width: 800.0,
            height: 600.0,
        },
    );
    let mut zoom = Zoom::new(&page);

    page.render();
    let at_100 = green(&page.canvas().expect("canvas").pixels);
    assert_eq!(at_100, 800 * 10, "at 100 % the bar spans the 800px viewport");

    let viewport = zoom.set(&mut page, 2.0);
    page.render();
    assert_eq!(
        (viewport.width, viewport.height),
        (400.0, 300.0),
        "200 % halves the CSS viewport"
    );
    assert_eq!(page.viewport().width, 400.0);
    assert_eq!(
        green(&page.canvas().expect("canvas").pixels),
        400 * 10,
        "the bar spans the zoomed width, so the page laid out again"
    );

    // Back to 100 %: the base viewport is remembered, not compounded.
    zoom.set(&mut page, 1.0);
    page.render();
    assert_eq!(page.viewport().width, 800.0);
    assert_eq!(green(&page.canvas().expect("canvas").pixels), 800 * 10);

    // A step past the range is clamped, not accepted.
    let clamped = zoom.step(&mut page, 40);
    assert_eq!(clamped.width, (800.0f32 / 5.0).round());
    assert_eq!(zoom.factor(), 5.0);
}
