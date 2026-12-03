#![cfg(target_os = "macos")]
//! A wrapping flex container is as tall as its lines in the window too: its
//! background covers them, and what follows starts below the last one.

use swiftforge_page::{InteractivePage, Viewport};

fn rows(page: &InteractivePage, rgb: [u8; 3]) -> (usize, usize) {
    let canvas = page.canvas().expect("canvas");
    let width = canvas.width as usize;
    let mut first = usize::MAX;
    let mut last = 0;
    for (i, px) in canvas.pixels.chunks_exact(4).enumerate() {
        if px[0] == rgb[0] && px[1] == rgb[1] && px[2] == rgb[2] {
            let y = i / width;
            first = first.min(y);
            last = last.max(y);
        }
    }
    assert!(first != usize::MAX, "no pixels of {rgb:?}");
    (first, last)
}

#[test]
fn a_wrapped_flex_container_covers_its_lines() {
    let mut page = InteractivePage::new(
        "<div style='display: flex; flex-wrap: wrap; width: 200px; background: #ff0000'>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 40px'></div>\
         <div style='width: 60px; height: 40px'></div>\
         </div>\
         <div style='height: 20px; background: #00ff00'></div>",
        Viewport {
            width: 300.0,
            height: 300.0,
        },
    );
    page.render();
    let (red_top, red_bottom) = rows(&page, [255, 0, 0]);
    let (green_top, _) = rows(&page, [0, 255, 0]);
    assert!(
        red_bottom + 1 - red_top >= 80,
        "the background covers both 40px lines: rows {red_top}..{red_bottom}"
    );
    assert!(
        green_top > red_bottom,
        "and the block after it starts below: green at {green_top}, red ends at {red_bottom}"
    );
}
