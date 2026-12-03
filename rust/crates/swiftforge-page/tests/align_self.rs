#![cfg(target_os = "macos")]
//! `align-self` in the window: it decides how many rows an item's own background
//! covers, against the container's `align-items`.

use swiftforge_page::{InteractivePage, Viewport};

fn rows_of(html: &str, rgb: [u8; 3]) -> Vec<usize> {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 300.0,
            height: 200.0,
        },
    );
    page.render();
    let canvas = page.canvas().expect("canvas");
    let width = canvas.width as usize;
    let mut rows: Vec<usize> = Vec::new();
    for (i, px) in canvas.pixels.chunks_exact(4).enumerate() {
        if px[0] == rgb[0] && px[1] == rgb[1] && px[2] == rgb[2] {
            let y = i / width;
            if rows.last() != Some(&y) {
                rows.push(y);
            }
        }
    }
    rows
}

#[test]
fn align_self_flex_start_keeps_the_painted_height() {
    let rows = rows_of(
        "<div style='display: flex; width: 200px'>\
         <div style='width: 60px; height: 40px; background: #0000ff'></div>\
         <div style='width: 60px; height: 20px; background: #00ff00; align-self: flex-start'></div>\
         </div>",
        [0, 255, 0],
    );
    assert_eq!(
        rows.len(),
        20,
        "the item opted out of stretching, so its background covers 20 rows"
    );
}

#[test]
fn align_self_stretch_fills_the_line() {
    let rows = rows_of(
        "<div style='display: flex; align-items: flex-start; width: 200px'>\
         <div style='width: 60px; height: 40px; background: #0000ff'></div>\
         <div style='width: 60px; height: 20px; background: #00ff00; align-self: stretch'></div>\
         </div>",
        [0, 255, 0],
    );
    assert_eq!(
        rows.len(),
        40,
        "this one opted in, so its background fills the 40px line"
    );
}
