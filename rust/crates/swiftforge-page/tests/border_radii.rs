#![cfg(target_os = "macos")]
//! `border-radius` takes four corners and an optional `/` for elliptical ones.
//! The pixels show both: a corner that is not named stays square, and a corner
//! with two radii is an ellipse, not a circle.

use swiftforge_page::{InteractivePage, Viewport};

/// The rendered page, readable by pixel.
struct Page {
    width: usize,
    pixels: Vec<u8>,
}

impl Page {
    fn of(html: &str) -> Page {
        let mut page = InteractivePage::new(
            html,
            Viewport {
                width: 400.0,
                height: 400.0,
            },
        );
        // The UA sheet gives `body` its 8px margin, as Chrome does; this fixture
        // measures from the viewport edge.
        page.add_author_css("body{margin:0}");
        page.render();
        let canvas = page.canvas().expect("canvas");
        Page {
            width: canvas.width as usize,
            pixels: canvas.pixels.clone(),
        }
    }

    fn at(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let i = (y * self.width + x) * 4;
        (self.pixels[i], self.pixels[i + 1], self.pixels[i + 2])
    }

    fn is_red(&self, x: usize, y: usize) -> bool {
        let (r, g, b) = self.at(x, y);
        // Antialiased pixels blend towards white, so a red pixel is one whose
        // red stays high and whose green and blue agree.
        r > 200 && g < 120 && b < 120
    }

    fn is_white(&self, x: usize, y: usize) -> bool {
        let (r, g, b) = self.at(x, y);
        r > 230 && g > 230 && b > 230
    }

    fn is_black(&self, x: usize, y: usize) -> bool {
        let (r, g, b) = self.at(x, y);
        r < 60 && g < 60 && b < 60
    }
}

/// A 100x100 box at (100, 100) — `margin: 100px`.
fn box_with(style: &str) -> Page {
    Page::of(&format!(
        "<div style='width: 100px; height: 100px; margin: 100px; {style}'></div>"
    ))
}

#[test]
fn a_mixed_radius_rounds_only_the_corners_it_names() {
    let page = box_with("border-radius: 40px 0 0 0; background: #ff0000");
    assert!(
        page.is_white(102, 102),
        "the top-left corner is cut by its 40px arc"
    );
    assert!(
        page.is_red(198, 102),
        "the top-right corner keeps its square tip"
    );
    assert!(
        page.is_red(198, 198),
        "the bottom-right corner keeps its square tip"
    );
    assert!(
        page.is_red(102, 198),
        "the bottom-left corner keeps its square tip"
    );
    assert!(page.is_red(150, 150), "and the box still paints its middle");
    assert!(
        page.is_red(102, 150),
        "the left edge below the arc stays filled"
    );
}

#[test]
fn an_elliptical_radius_rounds_both_axes() {
    // 50px across and 20px down on a 100x40 box: the four arcs make one ellipse.
    let page = Page::of(
        "<div style='width: 100px; height: 40px; margin: 100px; \
         border-radius: 50px / 20px; background: #ff0000'></div>",
    );
    assert!(
        page.is_white(102, 102),
        "the corner falls outside the wide, flat ellipse"
    );
    assert!(
        page.is_white(102, 110),
        "the left edge only reaches the ellipse between y=113 and y=127"
    );
    assert!(
        page.is_red(104, 120),
        "the middle of the left edge is inside the ellipse"
    );
    assert!(
        page.is_red(150, 102),
        "the top edge at its middle is inside the ellipse"
    );
    assert!(
        page.is_red(198, 120),
        "the middle of the right edge is inside the ellipse"
    );
}

#[test]
fn an_overflow_clip_cuts_the_same_ellipse_as_the_box() {
    // The child fills the box, and only the clip decides where it stops: the
    // clip must cut the ellipse `50px / 20px` asks for, not its largest radius.
    let page = Page::of(
        "<div style='width: 100px; height: 40px; margin: 100px; overflow: hidden; \
         border-radius: 50px / 20px'><div style='width: 100px; height: 40px; \
         background: #ff0000'></div></div>",
    );
    assert!(
        page.is_white(102, 102),
        "the clip cuts the corner the same way the ellipse does"
    );
    assert!(
        page.is_white(102, 110),
        "and it follows the flat left edge, not a circle of 50px"
    );
    assert!(
        page.is_red(104, 120),
        "the middle of the left edge is inside the clip"
    );
    assert!(
        page.is_red(150, 102),
        "the middle of the top edge is inside the clip"
    );
}

#[test]
fn a_mixed_radius_border_rings_only_its_rounded_corner() {
    let page = box_with(
        "border: 10px solid #000000; border-radius: 30px 0 0 0; background: #ffffff",
    );
    assert!(
        page.is_white(102, 102),
        "the top-left band follows the 30px arc, so its tip is empty"
    );
    assert!(
        page.is_black(150, 102),
        "the top border paints across the straight stretch"
    );
    assert!(
        page.is_black(198, 102),
        "the top-right corner keeps its square band"
    );
    assert!(
        page.is_black(102, 150),
        "the left border paints below the arc"
    );
}
