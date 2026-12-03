#![cfg(target_os = "macos")]
//! `align-items: stretch` in the window: a short item's own background is painted
//! over the whole line, not just its content height.

use swiftforge_page::{InteractivePage, Viewport};

fn page(align: &str) -> InteractivePage {
    let html = format!(
        "<div style='display: flex; align-items: {align}; width: 200px; background: #ff0000'>\
         <div style='width: 60px; height: 40px; background: #0000ff'></div>\
         <div style='width: 60px; height: 20px; background: #00ff00'></div>\
         </div>"
    );
    let mut page = InteractivePage::new(
        &html,
        Viewport {
            width: 300.0,
            height: 200.0,
        },
    );
    page.render();
    page
}

fn rows(page: &InteractivePage, rgb: [u8; 3]) -> Vec<usize> {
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
fn a_stretched_item_is_painted_over_the_whole_line() {
    let page = page("stretch");
    let blue = rows(&page, [0, 0, 255]);
    let green = rows(&page, [0, 255, 0]);
    assert_eq!(blue.len(), 40, "the 40px item paints 40 rows");
    assert_eq!(
        green.len(),
        40,
        "the 20px item stretches to the same 40 rows"
    );
    assert_eq!(
        green.first(),
        blue.first(),
        "and starts where the tall item does: {:?} vs {:?}",
        green.first(),
        blue.first()
    );
    assert_eq!(green.last(), blue.last(), "and ends where it does");
}

#[test]
fn flex_start_paints_the_item_at_its_own_height() {
    let page = page("flex-start");
    let blue = rows(&page, [0, 0, 255]);
    let green = rows(&page, [0, 255, 0]);
    assert_eq!(blue.len(), 40);
    assert_eq!(
        green.len(),
        20,
        "with align-items: flex-start the 20px item keeps its painted height"
    );
    assert_eq!(green.first(), blue.first(), "both start at the top");
}
