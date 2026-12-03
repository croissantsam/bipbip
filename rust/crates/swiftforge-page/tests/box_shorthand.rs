#![cfg(target_os = "macos")]
//! `margin: 0 auto` centres a fixed-width block in the window, which needs both
//! the two-value shorthand and the auto-margin detection to work.

use swiftforge_page::{InteractivePage, Viewport};

fn span(page: &InteractivePage, rgb: [u8; 3]) -> Option<(usize, usize, usize)> {
    let canvas = page.canvas().expect("canvas");
    let width = canvas.width as usize;
    let mut min_x = usize::MAX;
    let mut max_x = 0;
    let mut count = 0;
    for (i, px) in canvas.pixels.chunks_exact(4).enumerate() {
        if px[0] == rgb[0] && px[1] == rgb[1] && px[2] == rgb[2] {
            let x = i % width;
            min_x = min_x.min(x);
            max_x = max_x.max(x);
            count += 1;
        }
    }
    (count > 0).then_some((min_x, max_x, count))
}

#[test]
fn auto_margins_centre_a_block() {
    let mut page = InteractivePage::new(
        "<div style='width: 100px; height: 20px; margin: 0 auto; background: #ff0000'></div>",
        Viewport {
            width: 300.0,
            height: 200.0,
        },
    );
    page.render();
    let (left, right, pixels) = span(&page, [255, 0, 0]).expect("the block's background");
    let painted_width = (right + 1 - left) as i64;
    assert!(
        (painted_width - 100).abs() <= 1,
        "the block keeps its declared width: {}..{} = {painted_width}",
        left,
        right
    );
    let centre = (left + right) as f32 / 2.0;
    assert!(
        (centre - 149.5).abs() <= 1.0,
        "and sits in the middle of the 300px viewport: centre {centre}"
    );
    assert!(pixels > 1000, "the block is filled: {pixels} px");
}
