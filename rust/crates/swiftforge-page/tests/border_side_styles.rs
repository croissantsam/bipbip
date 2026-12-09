#![cfg(target_os = "macos")]
//! A mixed ring paints each side with its own line style: the dashed side is cut
//! along its own axis while the solid sides stay whole.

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

    fn count(&self, color: (u8, u8, u8)) -> usize {
        self.pixels
            .chunks_exact(4)
            .filter(|px| (px[0], px[1], px[2]) == color)
            .count()
    }
}

const RED: (u8, u8, u8) = (255, 0, 0);
const WHITE: (u8, u8, u8) = (255, 255, 255);

#[test]
fn a_dashed_side_is_cut_while_the_others_stay_whole() {
    // A 100x100 box with a 10px border is a 120x120 border box at (100, 100), so
    // the ring is 4400 pixels and each side owns 1000 straight pixels plus its
    // share of the 10x10 corners: top and bottom 1110, right and left 1090.
    // Only the top is dashed, and its dashes run along x with a dash of 3x10 = 30
    // and the gaps sharing what is left of the 120px side, so two dashes of 30:
    // x 100..129 and x 190..219, a 60px gap between them.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 100px; border: 10px solid #ff0000; \
         border-top-style: dashed'></div>",
    );
    // The three solid sides paint all of their pixels: 1090 + 1110 + 1090.
    // The top paints its dashes: 10 rows of 30 columns twice, minus the corner
    // pixels that belong to the left and right sides (45 each in the blocks the
    // dashes cover), so 255 + 255 = 510.
    assert_eq!(paint.count(RED), 3290 + 510, "the ring minus the top's gaps");

    // The pattern along the top band, at a row inside it: red, a 60px gap, red.
    for x in 100..130 {
        assert_eq!(paint.at(x, 105), RED, "the first dash covers x={x}");
    }
    for x in 130..190 {
        assert_eq!(paint.at(x, 105), WHITE, "the gap covers x={x}");
    }
    for x in 190..220 {
        assert_eq!(paint.at(x, 105), RED, "the second dash covers x={x}");
    }
    // The solid sides are untouched: the right band and the bottom band are whole,
    // including the rows where the top is in a gap.
    for y in 100..220 {
        assert_eq!(paint.at(215, y), RED, "the right band at y={y}");
    }
    assert_eq!(paint.at(150, 215), RED, "the bottom band");
    assert_eq!(paint.at(135, 105), WHITE, "nothing paints the gap");
}

#[test]
fn a_dotted_side_is_cut_along_its_own_axis() {
    // The right side dotted: dots of 10 (its own width), the gaps sharing the
    // 120px side, so 6 dots of 10 rows with 12-row gaps, measured down y.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 100px; border: 10px solid #ff0000; \
         border-right-style: dotted'></div>",
    );
    // The dot rows are y 100..109, 122..131, 144..153, 166..175, 188..197 and
    // 210..219: 40 middle rows of 10 pixels plus the 45 the right side owns in
    // each of the two corner blocks its dots cover, so 490 of its 1090 pixels.
    // The other three sides are solid: 1110 + 1110 + 1090 = 3310.
    assert_eq!(paint.count(RED), 3310 + 490, "the ring minus the right's gaps");

    // Dot and gap, read down the right band.
    for y in 100..110 {
        assert_eq!(paint.at(215, y), RED, "dot 1 covers y={y}");
    }
    for y in 110..122 {
        assert_eq!(paint.at(215, y), WHITE, "the first gap covers y={y}");
    }
    for y in 122..132 {
        assert_eq!(paint.at(215, y), RED, "dot 2 covers y={y}");
    }
    // The top band is solid even where the right side is in a gap.
    assert_eq!(paint.at(115, 105), RED, "the top band");
    assert_eq!(paint.at(105, 115), RED, "and the left band beside the gap");
}

#[test]
fn two_cut_sides_do_not_disturb_each_other() {
    // Dashed top, dotted left: each is cut along its own axis, and the two solid
    // sides stay whole. Total = the ring minus the unpainted part of each cut side.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 100px; border: 10px solid #ff0000; \
         border-top-style: dashed; border-left-style: dotted'></div>",
    );
    // The top keeps its 510 dash pixels (as above). The left band is dotted along
    // y with the same 6 dots of 10 rows: 490 of its 1090 pixels.
    assert_eq!(paint.count(RED), 4400 - (1110 - 510) - (1090 - 490));
    assert_eq!(paint.at(105, 105), RED, "both cuts land on a dash/dot here");
    assert_eq!(paint.at(105, 115), WHITE, "the left's first gap");
    assert_eq!(paint.at(105, 122), RED, "the left's second dot");
    assert_eq!(paint.at(200, 105), RED, "the top's second dash");
    assert_eq!(paint.at(140, 105), WHITE, "the top's gap");
    assert_eq!(paint.at(215, 150), RED, "the solid right band");
}
