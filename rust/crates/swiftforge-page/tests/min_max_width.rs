#![cfg(target_os = "macos")]
//! `min-width` and `max-width` in the window: how wide a box's background paints.

use swiftforge_page::{InteractivePage, Viewport};

fn columns_of(html: &str, rgb: [u8; 3]) -> usize {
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
    last + 1 - first
}

#[test]
fn min_width_paints_a_wider_box() {
    let columns = columns_of(
        "<div style='width: 20px; min-width: 120px; height: 20px; background: #ff0000'></div>",
        [255, 0, 0],
    );
    assert_eq!(columns, 120, "the floor wins over the authored 20px");
}

#[test]
fn max_width_paints_a_narrower_box() {
    let columns = columns_of(
        "<div style='width: 200px; max-width: 50px; height: 20px; background: #ff0000'></div>",
        [255, 0, 0],
    );
    assert_eq!(columns, 50, "the ceiling wins over the authored 200px");
}

#[test]
fn a_capped_flex_item_paints_up_to_its_width_ceiling() {
    let columns = columns_of(
        "<div style='display: flex; flex-direction: column; width: 200px'>\
         <div style='height: 20px; max-width: 70px; background: #00ff00'></div></div>",
        [0, 255, 0],
    );
    assert_eq!(
        columns, 70,
        "the stretched item stops at its max-width when painted"
    );
}
