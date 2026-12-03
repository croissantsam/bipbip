#![cfg(target_os = "macos")]
//! `min-height` and `max-height` in the window: how many rows a box's background
//! actually covers.

use swiftforge_page::{InteractivePage, Viewport};

fn rows_of(html: &str, rgb: [u8; 3]) -> Vec<usize> {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 300.0,
            height: 300.0,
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
fn min_height_paints_a_taller_box() {
    let rows = rows_of(
        "<div style='min-height: 80px; background: #ff0000'></div>",
        [255, 0, 0],
    );
    assert_eq!(rows.len(), 80, "an empty box with a floor paints 80 rows");
}

#[test]
fn max_height_paints_a_shorter_box() {
    let rows = rows_of(
        "<div style='height: 100px; max-height: 30px; background: #ff0000'></div>",
        [255, 0, 0],
    );
    assert_eq!(rows.len(), 30, "the ceiling wins over the authored 100px");
}

#[test]
fn a_capped_flex_item_paints_up_to_its_ceiling() {
    // The container's line is 80px; the second item is stretched but capped at 30.
    let rows = rows_of(
        "<div style='display: flex; width: 200px'>\
         <div style='width: 60px; height: 80px; background: #ff0000'></div>\
         <div style='width: 60px; max-height: 30px; background: #00ff00'></div>\
         </div>",
        [0, 255, 0],
    );
    assert_eq!(
        rows.len(),
        30,
        "the stretch stops at max-height, so the item paints 30 rows"
    );
}
