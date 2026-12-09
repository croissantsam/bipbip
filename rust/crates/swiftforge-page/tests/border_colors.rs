#![cfg(target_os = "macos")]
//! Each side of a border ring paints its own color: the pixel is colored by the
//! side that owns it, the same rule that assigns its dash phase.

use swiftforge_page::{InteractivePage, Viewport};

struct Paint {
    width: usize,
    pixels: Vec<u8>,
}

impl Paint {
    fn of(html: &str) -> Paint {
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
        Paint {
            width: canvas.width as usize,
            pixels: canvas.pixels.clone(),
        }
    }

    fn at(&self, x: usize, y: usize) -> (u8, u8, u8) {
        let idx = (y * self.width + x) * 4;
        (self.pixels[idx], self.pixels[idx + 1], self.pixels[idx + 2])
    }

    /// How many pixels are exactly `color`.
    fn count(&self, color: (u8, u8, u8)) -> usize {
        self.pixels
            .chunks_exact(4)
            .filter(|px| (px[0], px[1], px[2]) == color)
            .count()
    }
}

const RED: (u8, u8, u8) = (255, 0, 0);
const GREEN: (u8, u8, u8) = (0, 255, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);
const BLACK: (u8, u8, u8) = (0, 0, 0);

#[test]
fn four_colors_paint_four_sides() {
    // A 100x100 box with a 10px border: the border box is 120x120 at (100, 100),
    // so each band is 10px thick and 120 long, 1200 pixels, and the four 10x10
    // corner blocks are shared with the neighbouring side. A pixel belongs to the
    // side whose outer edge it is nearest, and a tie goes to the top, then the
    // bottom, then the left — so the top-left and top-right blocks give 55 to the
    // top and 45 to the side, and the bottom blocks 55 to the bottom.
    //   top    1000 + 55 + 55 = 1110
    //   right  1000 + 45 + 45 = 1090
    //   bottom 1000 + 55 + 55 = 1110
    //   left   1000 + 45 + 45 = 1090
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 100px; border: 10px solid; \
         border-color: #ff0000 #00ff00 #0000ff #000000'></div>",
    );
    assert_eq!(paint.count(RED), 1110, "the top side");
    assert_eq!(paint.count(GREEN), 1090, "the right side");
    assert_eq!(paint.count(BLUE), 1110, "the bottom side");
    assert_eq!(paint.count(BLACK), 1090, "the left side");
    assert_eq!(
        paint.count(RED) + paint.count(GREEN) + paint.count(BLUE) + paint.count(BLACK),
        4400,
        "and together they are the whole ring"
    );

    // The middle of each side carries its own color.
    assert_eq!(paint.at(150, 105), RED, "top");
    assert_eq!(paint.at(215, 150), GREEN, "right");
    assert_eq!(paint.at(150, 215), BLUE, "bottom");
    assert_eq!(paint.at(105, 150), BLACK, "left");
    // A corner pixel that is the same distance from two edges keeps the earlier
    // side in the picker's order, the top.
    assert_eq!(paint.at(100, 100), RED, "the top wins the tie");
    assert_eq!(paint.at(219, 219), BLUE, "and the bottom wins its own");
}

#[test]
fn a_single_side_paints_only_its_color() {
    // `border-left` alone: the border box is 110x100 — the left border widens it,
    // nothing makes it taller — so the ring is the 10x100 strip, and every pixel
    // of it is the left side's, since no other side has a width.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 100px; \
         border-left: 10px solid #00ff00'></div>",
    );
    assert_eq!(paint.count(GREEN), 1000, "the whole strip");
    assert_eq!(paint.count(RED), 0);
    assert_eq!(paint.count(BLUE), 0);
    assert_eq!(paint.at(105, 100), GREEN, "its first row");
    assert_eq!(paint.at(105, 199), GREEN, "its last row");
    assert_eq!(paint.at(105, 200), (255, 255, 255), "nothing below it");
    assert_eq!(paint.at(115, 150), (255, 255, 255), "the box itself is white");
}

#[test]
fn a_per_side_longhand_overrides_the_shorthand() {
    // A red ring with a blue bottom: the bottom band only.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 100px; border: 10px solid #ff0000; \
         border-bottom-color: #0000ff'></div>",
    );
    assert_eq!(paint.at(150, 215), BLUE, "the bottom side");
    assert_eq!(paint.at(150, 105), RED, "the top side");
    assert_eq!(paint.at(105, 150), RED, "the left side");
    assert_eq!(paint.count(BLUE), 1110, "the bottom band, with its corners");
}
