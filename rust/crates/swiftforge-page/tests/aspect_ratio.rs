#![cfg(target_os = "macos")]
//! `aspect-ratio` in the window: the painted box is the ratio's shape.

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

#[test]
fn a_square_box_paints_as_a_square() {
    let (_, rows, _, columns) = span_of(
        "<div style='width: 120px; aspect-ratio: 1; background: #ff0000'></div>",
        [255, 0, 0],
    );
    assert_eq!(columns, 120, "the authored width");
    assert_eq!(rows, 120, "and the ratio makes it as tall");
}

#[test]
fn a_sixteen_by_nine_box_paints_at_its_ratio() {
    // 144 × 9/16 = 81 rows.
    let (_, rows, _, columns) = span_of(
        "<div style='width: 144px; aspect-ratio: 16 / 9; background: #00ff00'></div>",
        [0, 255, 0],
    );
    assert_eq!(columns, 144);
    assert_eq!(rows, 81, "the derived height is painted");
}

#[test]
fn a_height_driven_box_paints_its_derived_width() {
    let (_, rows, _, columns) = span_of(
        "<div style='height: 60px; aspect-ratio: 3; background: #0000ff'></div>",
        [0, 0, 255],
    );
    assert_eq!(rows, 60, "the authored height");
    assert_eq!(columns, 180, "3 × 60 wide");
}
