#![cfg(target_os = "macos")]
//! Sticky boxes in the window: they stay in view while their container scrolls
//! past, and leave with it once it is gone.

use swiftforge_page::{InteractivePage, Viewport};

const PAGE: &str = "<div style='height: 100px; background: #0000ff'></div>\
<div style='height: 400px'>\
<div style='position: sticky; top: 0; height: 40px; background: #ff0000'></div>\
<div style='height: 400px; background: #00ff00'></div>\
</div>\
<div style='height: 800px; background: #000000'></div>";

fn page_at(scroll: f32) -> InteractivePage {
    let mut page = InteractivePage::new(
        PAGE,
        Viewport {
            width: 400.0,
            height: 300.0,
        },
    );
    page.render();
    page.scroll_to(scroll);
    page
}

/// The rows (canvas y) containing pixels of `rgb`.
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
fn a_sticky_box_is_at_its_place_before_any_scroll() {
    let page = page_at(0.0);
    let red = rows(&page, [255, 0, 0]);
    assert!(!red.is_empty(), "the sticky box is painted");
    assert!(
        red[0] > 50,
        "and it starts below the 100px block above it: first red row {}",
        red[0]
    );
}

#[test]
fn a_sticky_box_stays_at_the_top_while_scrolling() {
    let page = page_at(120.0);
    let red = rows(&page, [255, 0, 0]);
    assert!(
        red.first() == Some(&0),
        "the sticky box has reached the top of the viewport: first red row {:?}",
        red.first()
    );
    assert!(
        red.contains(&39),
        "and its whole 40px height is there: red rows up to {:?}",
        red.last()
    );
    // Everything else scrolled as usual: the blue block that sat above it is gone.
    assert!(
        rows(&page, [0, 0, 255]).is_empty(),
        "content above the sticky box scrolled away"
    );
}

#[test]
fn a_sticky_box_leaves_with_its_container() {
    let page = page_at(600.0);
    assert!(
        rows(&page, [255, 0, 0]).is_empty(),
        "once the container has scrolled past, the sticky box goes with it"
    );
}
