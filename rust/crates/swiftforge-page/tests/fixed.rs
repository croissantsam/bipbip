//! `position: fixed` is anchored to the viewport: it does not move when the
//! document scrolls, it offsets from the viewport rather than its containing
//! block, and a click still lands on it when the page is scrolled.

use swiftforge_page::{InteractivePage, Viewport};
use swiftforge_render::Canvas;

const PAGE: &str = "<div style='position:fixed;top:0;left:0;width:100px;height:20px;\
 background:#ff00ff'></div>\
<div style='height: 100px; background: #0000ff'></div>\
<div style='height: 200px; background: #00ff00'></div>\
<div style='height: 600px; background: #ff0000'></div>";

fn page() -> InteractivePage {
    let mut page = InteractivePage::new(
        PAGE,
        Viewport {
            width: 100.0,
            height: 200.0,
        },
    );
    page.render();
    page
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

#[test]
fn a_fixed_box_does_not_move_when_the_page_scrolls() {
    let mut page = page();
    let top = page.canvas().expect("canvas");
    assert_eq!(
        pixel(top, 50, 10),
        [255, 0, 255, 255],
        "the fixed bar is at the top of the viewport"
    );
    let canvas = page.scroll_to(300.0);
    assert_eq!(
        pixel(canvas, 50, 10),
        [255, 0, 255, 255],
        "scrolling leaves the fixed bar where it was"
    );
    assert_eq!(
        pixel(canvas, 50, 150),
        [255, 0, 0, 255],
        "while the document itself scrolled: y=150 shows document y=450"
    );
}

#[test]
fn scrolling_with_a_fixed_box_matches_a_full_repaint() {
    let mut page = page();
    page.scroll_to(300.0);
    let scrolled = page.canvas().expect("canvas").pixels.clone();
    // A full pipeline run at the same offset is the reference the fixed paint
    // has to match: no pixel may be left behind by a shifted copy.
    page.render();
    let full = page.canvas().expect("canvas").pixels.clone();
    assert_eq!(scrolled.len(), full.len(), "frame size");
    assert_eq!(scrolled, full, "the scrolled frame differs from a full repaint");
}

#[test]
fn a_click_on_a_fixed_box_hits_it_after_scrolling() {
    let mut page = InteractivePage::new(
        "<a href='/fixed' style='position:fixed;top:0;left:0;width:100px;height:20px;\
         display:block;background:#ff00ff'>go</a>\
         <div style='height: 800px; background: #0000ff'></div>",
        Viewport {
            width: 100.0,
            height: 200.0,
        },
    );
    page.set_page_url("https://site.test/page.html".to_string());
    page.render();
    page.scroll_to(500.0);
    assert_eq!(
        page.click_at(10.0, 10.0).as_deref(),
        Some("https://site.test/fixed"),
        "the viewport point hits the fixed link, not the scrolled document"
    );
}
