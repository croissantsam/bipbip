#![cfg(target_os = "macos")]
//! `backdrop-filter: blur()` softens the pixels already painted under a box.
//!
//! Why: a translucent toolbar over a picture is written with `backdrop-filter`,
//! and without it the box shows the picture sharp. These read the pixels of the
//! real paint path on both sides of the box's edge: the backdrop under the box
//! must be a ramp, and the page beside the box must stay sharp.

use swiftforge_page::{InteractivePage, Viewport};

/// A 100 px red column, and a transparent box over its right half with a
/// backdrop blur. The red/white edge of the column is at x = 100: the box covers
/// it for the first 80 rows only, so the same edge is softened at y = 40 and
/// sharp at y = 150.
const PAGE: &str = "<body style='margin:0'>\
<div style='position:absolute;left:0;top:0;width:100px;height:200px;background:#ff0000'></div>\
<div style='position:absolute;left:60px;top:0;width:100px;height:80px;backdrop-filter:blur(10px)'></div>\
</body>";

struct Page {
    width: usize,
    pixels: Vec<u8>,
}

impl Page {
    fn render(html: &str) -> Page {
        let mut page = InteractivePage::new(
            html,
            Viewport {
                width: 400.0,
                height: 300.0,
            },
        );
        page.render();
        let canvas = page.canvas().expect("canvas");
        Page {
            width: canvas.width as usize,
            pixels: canvas.pixels.clone(),
        }
    }

    fn rgb(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let i = (y * self.width + x) * 4;
        (self.pixels[i], self.pixels[i + 1], self.pixels[i + 2])
    }

    fn is_red(&self, x: usize, y: usize) -> bool {
        let (r, g, b) = self.rgb(x, y);
        r == 255 && g == 0 && b == 0
    }

    fn is_white(&self, x: usize, y: usize) -> bool {
        let (r, g, b) = self.rgb(x, y);
        r > 245 && g > 245 && b > 245
    }

    /// Pixels of one row that are neither the red nor the white of the page: the
    /// blend band a blur leaves across an edge.
    fn blended_on_row(&self, y: usize, from: usize, to: usize) -> usize {
        (from..to)
            .filter(|&x| !self.is_red(x, y) && !self.is_white(x, y))
            .count()
    }
}

#[test]
fn a_backdrop_blur_softens_the_edge_under_the_box() {
    let page = Page::render(PAGE);

    // Below the box the red column still meets white in one step.
    assert!(page.is_red(95, 150), "red up to the column's edge: {:?}", page.rgb(95, 150));
    assert!(
        page.is_white(105, 150),
        "white right of it: {:?}",
        page.rgb(105, 150)
    );
    assert_eq!(
        page.blended_on_row(150, 60, 160),
        0,
        "the page under the box keeps a sharp edge"
    );

    // Under the box, that same edge is a ramp.
    assert!(
        page.blended_on_row(40, 60, 160) >= 6,
        "the backdrop under the box is softened: {} blended pixels",
        page.blended_on_row(40, 60, 160)
    );
    let (r, g, b) = page.rgb(95, 40);
    assert!(
        r > 200 && g > 5 && g < 200,
        "just inside the red side the backdrop fades towards white: {:?}",
        (r, g, b)
    );
    let (_, g, b) = page.rgb(105, 40);
    assert!(
        g < 240 && b < 240,
        "and on the white side it picks up some red, so green and blue drop: {:?}",
        page.rgb(105, 40)
    );
}

#[test]
fn the_blur_leaves_the_middle_of_a_flat_backdrop_alone() {
    // Far from both the box's edge and the column's edge the samples are all
    // red, so the blurred colour is the same red.
    let page = Page::render(PAGE);
    assert!(
        page.is_red(75, 40),
        "a flat backdrop stays its own colour: {:?}",
        page.rgb(75, 40)
    );
    assert!(
        page.is_red(50, 150),
        "and the column below the box is untouched"
    );
}

#[test]
fn a_box_without_a_backdrop_filter_leaves_the_page_sharp() {
    let plain = PAGE.replace("backdrop-filter:blur(10px)", "");
    let page = Page::render(&plain);
    assert_eq!(
        page.blended_on_row(40, 60, 160),
        0,
        "no filter, no softened pixels"
    );
}
