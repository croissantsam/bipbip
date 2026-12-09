#![cfg(target_os = "macos")]
//! `overflow: hidden` in the window: the overflowing content is cut at the box's
//! padding box instead of painting over the rest of the page.

use swiftforge_page::{InteractivePage, Viewport};

/// (first row, row count, first column, column count) of a colour.
fn span_of(html: &str, rgb: [u8; 3]) -> (usize, usize, usize, usize) {
    let mut page = InteractivePage::new(
        html,
        Viewport {
            width: 300.0,
            height: 300.0,
        },
    );
    // The UA sheet gives `body` its 8px margin, as Chrome does; this fixture
    // measures from the viewport edge.
    page.add_author_css("body{margin:0}");
    page.render();
    let canvas = page.canvas().expect("canvas");
    let width = canvas.width as usize;
    let (mut top, mut bottom, mut left, mut right) = (usize::MAX, 0, usize::MAX, 0);
    for (i, px) in canvas.pixels.chunks_exact(4).enumerate() {
        if px[0] == rgb[0] && px[1] == rgb[1] && px[2] == rgb[2] {
            let (x, y) = (i % width, i / width);
            top = top.min(y);
            bottom = bottom.max(y);
            left = left.min(x);
            right = right.max(x);
        }
    }
    assert!(top != usize::MAX, "no pixels of {rgb:?}");
    (top, bottom + 1 - top, left, right + 1 - left)
}

const BIG: &str = "<div style='width: 200px; height: 200px; background: #ff0000'></div>";

#[test]
fn a_hidden_box_cuts_the_overflow() {
    let html = format!(
        "<div style='overflow: hidden; width: 100px; height: 50px'>{BIG}</div>"
    );
    let (_, rows, _, columns) = span_of(&html, [255, 0, 0]);
    assert_eq!(columns, 100, "clipped to the box's width");
    assert_eq!(rows, 50, "and to its height");
}

#[test]
fn a_visible_box_lets_the_overflow_paint() {
    let html = format!("<div style='width: 100px; height: 50px'>{BIG}</div>");
    let (_, rows, _, columns) = span_of(&html, [255, 0, 0]);
    assert_eq!(columns, 200, "nothing is clipped");
    assert_eq!(rows, 200, "the whole child is painted");
}

#[test]
fn the_clip_is_the_padding_box() {
    // The clip is the padding box: 120 x 60. The child starts at the content
    // origin (10px inside it), so 110 x 50 of it stays visible — less than the
    // 200 it would paint unclipped.
    let html = format!(
        "<div style='overflow: hidden; width: 100px; height: 40px; padding: 10px'>{BIG}</div>"
    );
    let (_, rows, _, columns) = span_of(&html, [255, 0, 0]);
    assert_eq!(columns, 110, "cut at the padding box's right edge");
    assert_eq!(rows, 50, "and at its bottom edge");
}

#[test]
fn a_child_pushed_past_the_top_is_cut_there() {
    // The child starts 20px below the clip's top, so only 30 of its 200 rows show.
    let html = format!(
        "<div style='overflow: hidden; width: 100px; height: 50px'>\
         <div style='margin-top: 20px; width: 200px; height: 200px; background: #ff0000'></div></div>"
    );
    let (top, rows, _, columns) = span_of(&html, [255, 0, 0]);
    assert_eq!(rows, 30, "50 − 20 rows of the child stay visible");
    assert_eq!(columns, 100, "clipped to the box's width");
    assert_eq!(top, 20, "and it starts where the child does");
}
