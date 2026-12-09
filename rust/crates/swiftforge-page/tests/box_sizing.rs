#![cfg(target_os = "macos")]
//! `box-sizing: border-box` in the window: a 200px box with a 10px border paints
//! 180 columns of background between two 10px bands of border.

use swiftforge_page::{InteractivePage, Viewport};

fn span(html: &str, rgb: [u8; 3]) -> (usize, usize) {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 300.0,
            height: 200.0,
        },
    );
    // The UA sheet gives `body` its 8px margin, as Chrome does; this fixture
    // measures from the viewport edge.
    page.add_author_css("body{margin:0}");
    page.render();
    let canvas = page.canvas().expect("canvas");
    let width = canvas.width as usize;
    let mut first = usize::MAX;
    let mut last = 0;
    for (i, px) in canvas.pixels.chunks_exact(4).enumerate() {
        if px[0] == rgb[0] && px[1] == rgb[1] && px[2] == rgb[2] {
            let x = i % width;
            first = first.min(x);
            last = last.max(x);
        }
    }
    assert!(first != usize::MAX, "no pixels of {rgb:?}");
    (first, last + 1 - first)
}

#[test]
fn border_box_keeps_the_authored_width() {
    // 200px border-box with a 10px border: 180px of content on each side of two
    // 10px border bands, so red spans 180 and starts at x = 10.
    let (start, width) = span(
        "<div style='box-sizing: border-box; width: 200px; height: 40px; \
         border: 10px solid #000000; background: #ff0000'></div>",
        [255, 0, 0],
    );
    assert_eq!(width, 180, "the content is 200 − 2 × 10 of border");
    assert_eq!(start, 10, "and it starts after the left border band");
}

#[test]
fn content_box_adds_the_border_on_top() {
    let (_, width) = span(
        "<div style='width: 200px; height: 40px; border: 10px solid #000000; \
         background: #ff0000'></div>",
        [255, 0, 0],
    );
    assert_eq!(width, 200, "without border-box the content stays 200px");
}

#[test]
fn border_box_paints_the_padding_area_too() {
    // Padding is part of the border box, so the whole 200px is painted: 180 of
    // content plus 10px of padding on each side.
    let (_, width) = span(
        "<div style='box-sizing: border-box; width: 200px; height: 40px; \
         padding: 10px; background: #ff0000'></div>",
        [255, 0, 0],
    );
    assert_eq!(width, 200, "the background covers padding as well");
}
