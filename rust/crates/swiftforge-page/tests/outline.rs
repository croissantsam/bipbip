#![cfg(target_os = "macos")]
//! An outline paints a ring just outside the border box, is not clipped by the
//! box's own `overflow`, and takes no space from its siblings.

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

const GREEN: (u8, u8, u8) = (0, 255, 0);
const BLUE: (u8, u8, u8) = (0, 0, 255);
const WHITE: (u8, u8, u8) = (255, 255, 255);

#[test]
fn an_outline_paints_a_ring_outside_the_box() {
    // A 100x50 box at (20, 20) with a 4px outline: the ring is the band of a
    // 108x58 rect at (16, 16), so 108*58 - 100*50 = 1264 pixels, none of them
    // inside the box.
    let paint = Paint::of(
        "<div style='width: 100px; height: 50px; margin: 20px; \
         outline: 4px solid #00ff00'></div>",
    );
    assert_eq!(paint.count(GREEN), 1264, "the whole ring and nothing else");
    assert_eq!(paint.at(16, 40), GREEN, "its left band");
    assert_eq!(paint.at(19, 40), GREEN, "up to the box's edge");
    assert_eq!(paint.at(20, 40), WHITE, "the box itself is untouched");
    assert_eq!(paint.at(15, 40), WHITE, "and nothing paints outside the ring");
    assert_eq!(paint.at(50, 16), GREEN, "its top band");
    assert_eq!(paint.at(50, 73), GREEN, "its bottom band");
    assert_eq!(paint.at(123, 40), GREEN, "its right band");
    assert_eq!(paint.at(124, 40), WHITE, "one pixel past it");
}

#[test]
fn an_outline_is_not_clipped_by_its_own_overflow() {
    // `overflow: hidden` clips the box's descendants, not its own outline: the
    // child's red is cut at the padding box while the green ring stays whole.
    let paint = Paint::of(
        "<div style='width: 100px; height: 50px; margin: 20px; overflow: hidden; \
         outline: 4px solid #00ff00'>\
           <div style='width: 300px; height: 300px; background: #ff0000'></div>\
         </div>",
    );
    assert_eq!(paint.count(GREEN), 1264, "the ring is complete");
    assert_eq!(paint.at(16, 40), GREEN, "outside the box, still painted");
    assert_eq!(paint.at(50, 40), (255, 0, 0), "the child is inside it");
    assert_eq!(paint.at(119, 69), (255, 0, 0), "the child fills the box");
    assert_eq!(
        paint.at(121, 40),
        GREEN,
        "one pixel past the box the child is clipped and the outline is not"
    );
    assert_eq!(paint.at(124, 40), WHITE, "and past the ring nothing paints");
}

#[test]
fn an_outline_does_not_move_its_sibling() {
    // The second box starts at y = 70, the first one's border-box bottom, so the
    // 4px outline neither pushed it down nor painted over its first rows.
    let paint = Paint::of(
        "<div style='padding: 20px'>\
           <div style='width: 100px; height: 50px; outline: 4px solid #00ff00'></div>\
           <div style='width: 100px; height: 20px; background: #0000ff'></div>\
         </div>",
    );
    assert_eq!(paint.at(50, 16), GREEN, "the outline's top band");
    assert_eq!(paint.at(50, 65), WHITE, "the box's own bottom row");
    assert_eq!(
        paint.at(50, 70),
        BLUE,
        "the sibling starts at the border box's bottom, not after the outline"
    );
    assert_eq!(
        paint.at(50, 71),
        BLUE,
        "and it is painted above the outline's bottom band, as a later sibling is"
    );
}
