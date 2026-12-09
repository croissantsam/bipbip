//! A scroll re-rasterizes the cached layout instead of re-running the cascade
//! and layout, so these drive `scroll_to`/`redraw` with no `render()` in
//! between: they fail if scrolling needs a fresh render to take effect.

use swiftforge_page::{InteractivePage, Viewport};
use swiftforge_render::Canvas;

// Blue 0..100, green 100..300, red 300..900 in a 200px-tall viewport.
const PAGE: &str = "<div style='height: 100px; background: #0000ff'></div>\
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
    // The UA sheet gives `body` its 8px margin, as Chrome does; this fixture
    // measures from the viewport edge.
    page.add_author_css("body{margin:0}");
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
fn a_scroll_only_redraw_translates_the_content() {
    let mut page = page();
    assert_eq!(page.content_height(), 900.0, "100 + 200 + 600 px of content");
    {
        let canvas = page.canvas().expect("canvas");
        assert_eq!(pixel(canvas, 50, 10), [0, 0, 255, 255], "blue at the top");
        assert_eq!(pixel(canvas, 50, 150), [0, 255, 0, 255], "green below it");
    }
    let (mid, bottom) = {
        let canvas = page.scroll_to(200.0);
        (pixel(canvas, 50, 50), pixel(canvas, 50, 150))
    };
    assert_eq!(page.scroll_y(), 200.0);
    assert_eq!(
        mid,
        [0, 255, 0, 255],
        "the green block starts 100 px down the document, so 200 px of scroll puts it at y=50"
    );
    assert_eq!(
        bottom,
        [255, 0, 0, 255],
        "and the red block, which was below the fold, now reaches the viewport"
    );
}

#[test]
fn a_scroll_past_the_content_is_clamped() {
    let mut page = page();
    let (top, last_row) = {
        let canvas = page.scroll_to(10_000.0);
        (pixel(canvas, 50, 10), pixel(canvas, 50, 199))
    };
    assert_eq!(
        page.scroll_y(),
        700.0,
        "clamped to content height minus the viewport height"
    );
    assert_eq!(
        top,
        [255, 0, 0, 255],
        "the bottom of the document is in view, and the top is gone"
    );
    assert_eq!(last_row, [255, 0, 0, 255]);
}

#[test]
fn repeated_redraws_at_the_same_offset_are_identical() {
    let mut page = page();
    // A fractional offset: translating from the origin on every frame would
    // round differently each time, translating by the delta cannot.
    let first = page.scroll_to(33.5).pixels.clone();
    // The scroll did take effect: the green block starts at document y=100, so
    // at 33.5 px of scroll its top edge sits at canvas y=66.
    assert_eq!(pixel(page.canvas().expect("canvas"), 50, 80), [0, 255, 0, 255]);
    for _ in 0..20 {
        page.redraw();
    }
    assert_eq!(
        page.canvas().expect("canvas").pixels,
        first,
        "re-rasterizing at an unchanged offset must be a no-op"
    );
}
