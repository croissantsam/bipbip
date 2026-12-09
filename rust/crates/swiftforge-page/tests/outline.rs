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

    /// Red coverage per pixel: red painted over white lowers `g` by exactly the
    /// coverage, so an antialiased arc reads as a fraction.
    fn coverage(&self, x: usize, y: usize) -> f32 {
        let (r, g, _) = self.at(x, y);
        if r == 255 {
            (255 - g) as f32 / 255.0
        } else {
            0.0
        }
    }

    /// Total red coverage: the ring's painted area, arcs included.
    fn mass(&self) -> f32 {
        self.pixels
            .chunks_exact(4)
            .map(|px| {
                if px[0] == 255 {
                    (255 - px[1]) as f32 / 255.0
                } else {
                    0.0
                }
            })
            .sum()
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
fn an_outline_offset_leaves_a_gap_around_the_box() {
    // 100x50 at (20, 20) with a 4px outline and a 6px offset: the ring is the 4px
    // band of a 120x70 rect at (10, 10), so 120*70 - 112*62 = 1456 pixels, and the
    // 6px between the box and the ring stay white.
    let paint = Paint::of(
        "<div style='width: 100px; height: 50px; margin: 20px; \
         outline: 4px solid #00ff00; outline-offset: 6px'></div>",
    );
    assert_eq!(paint.count(GREEN), 1456, "the whole ring, moved out");
    assert_eq!(paint.at(10, 40), GREEN, "the ring's left band starts 6px out");
    assert_eq!(paint.at(13, 40), GREEN, "and is 4px wide");
    assert_eq!(paint.at(14, 40), WHITE, "the gap is unpainted");
    assert_eq!(paint.at(19, 40), WHITE, "right up to the box's edge");
    assert_eq!(paint.at(20, 40), WHITE, "the box itself is untouched");
    assert_eq!(paint.at(129, 40), GREEN, "the right band's last column");
    assert_eq!(paint.at(130, 40), WHITE, "one pixel past it");
    assert_eq!(paint.at(50, 10), GREEN, "the top band");
    assert_eq!(paint.at(50, 13), GREEN, "four rows in");
    assert_eq!(paint.at(50, 14), WHITE, "the gap below it");
    assert_eq!(paint.at(50, 69), WHITE, "the box's own last row");
    assert_eq!(paint.at(50, 76), GREEN, "the bottom band starts 6px past it");
    assert_eq!(paint.at(50, 79), GREEN, "four rows wide");
    assert_eq!(paint.at(50, 80), WHITE, "one pixel past the ring");
}

#[test]
fn a_negative_outline_offset_paints_inside_the_box() {
    // `outline-offset: -4px` on a 4px outline puts the band over the box's own
    // outer 4px: 100*50 - 92*42 = 1136 pixels, with nothing outside the box.
    let paint = Paint::of(
        "<div style='width: 100px; height: 50px; margin: 20px; \
         outline: 4px solid #00ff00; outline-offset: -4px'></div>",
    );
    assert_eq!(paint.count(GREEN), 1136, "the band, inside the box");
    assert_eq!(paint.at(20, 40), GREEN, "the box's first column");
    assert_eq!(paint.at(23, 40), GREEN, "four columns in");
    assert_eq!(paint.at(24, 40), WHITE, "the inside is untouched");
    assert_eq!(paint.at(19, 40), WHITE, "and nothing paints outside the box");
    assert_eq!(paint.at(50, 10), WHITE, "nor above it");
    assert_eq!(paint.at(50, 69), GREEN, "the bottom band's last row");

    // Past the box's own half, there is no rect left for the band: the offset is
    // clamped rather than turning the ring inside out, and nothing paints.
    let paint = Paint::of(
        "<div style='width: 100px; height: 50px; margin: 20px; \
         outline: 4px solid #00ff00; outline-offset: -200px'></div>",
    );
    assert_eq!(paint.count(GREEN), 0, "a collapsed ring paints nothing");
}

#[test]
fn a_rounded_outline_follows_the_border_radius() {
    // A 100x100 box with a 20px radius and a 10px outline: the ring is the 10px
    // band of a 120x120 rect at (10, 10) whose radius grows to 30 (20 + the 10 it
    // is laid outwards), so both of its edges are arcs instead of square corners:
    // (120² - (4-π)30²) - (100² - (4-π)20²) ≈ 3971 pixels.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 20px; \
         outline: 10px solid #ff0000; border-radius: 20px'></div>",
    );
    let corners = |r: f32| (4.0 - std::f32::consts::PI) * r * r;
    let expected = (120.0f32 * 120.0 - corners(30.0)) - (100.0 * 100.0 - corners(20.0));
    let mass = paint.mass();
    assert!(
        (mass - expected).abs() < expected * 0.02,
        "the ring's area, both arcs antialiased: {mass} vs {expected}"
    );
    // The straight stretches are the band itself, crisp and opaque.
    assert_eq!(paint.at(10, 60), (255, 0, 0), "the left band, mid-height");
    assert_eq!(paint.at(60, 10), (255, 0, 0), "the top band, mid-width");
    assert_eq!(paint.at(60, 125), (255, 0, 0), "the bottom band");
    assert_eq!(paint.at(20, 60), WHITE, "the box's inside is untouched");
    // And the corners are cut, where a square ring would paint.
    assert!(
        paint.coverage(10, 10) < 0.05,
        "the corner is cropped, not squared: {}",
        paint.coverage(10, 10)
    );
    assert!(
        paint.coverage(12, 12) < 0.5,
        "and the diagonal just inside it is still outside the arc: {}",
        paint.coverage(12, 12)
    );
}

#[test]
fn rounded_outline_dashes_run_along_the_corner_arcs() {
    // The same 10px outline on the same 120x120 ring, now dashed. The pattern is
    // measured along the ring's path, which is 4 · (120 - 60 + π·30/2) = 428.5px
    // and fits seven 30px dashes with gaps of 36.42 — so a dash runs on around
    // each corner and its phase carries onto the straight edge.
    let dashed = |radius: &str| {
        Paint::of(&format!(
            "<div style='width: 100px; height: 100px; margin: 20px; \
             outline: 10px dashed #ff0000; {radius}'></div>"
        ))
    };
    let square = dashed("");
    let rounded = dashed("border-radius: 20px");

    assert_eq!(
        rounded.at(22, 22),
        (255, 0, 0),
        "the dash paints the corner arc itself"
    );
    // That dash starts at the corner's middle and ends 30px of path later, which
    // is 6.4px into the top edge — past the 30px a square ring measures in x.
    assert_eq!(
        rounded.at(45, 10),
        (255, 0, 0),
        "the dash has come round the corner"
    );
    assert_eq!(
        square.at(45, 10),
        WHITE,
        "while the square ring's pattern is already in its gap"
    );
    assert_eq!(rounded.at(47, 10), WHITE, "30px of path ends the dash");
    // The ring's last dash (398.5..428.5 of path) is the top of the left side,
    // where the motif began: by y = 45 it has run 29px and is still on, a square
    // ring having closed its own motif long before.
    assert_eq!(rounded.at(10, 45), (255, 0, 0), "the ring's last dash");
    assert_eq!(square.at(10, 45), WHITE, "which a square ring does not reach");
    assert_eq!(rounded.at(10, 70), WHITE, "and the gap before it is still a gap");
    assert_eq!(rounded.at(25, 35), WHITE, "the box's inside stays empty");
}

#[test]
fn a_uniform_dashed_outline_runs_one_motif_around_the_ring() {
    // The outline's four sides always agree, so the ring is one closed path: the
    // 120x120 ring with 30px corners is 4 · (120 − 60 + π·30/2) = 428.5px long, and
    // seven 30px dashes fit with gaps of (428.5 − 210)/6 = 36.42 instead of the two
    // dashes a side used to get on its own.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 20px; \
         outline: 10px dashed #ff0000; border-radius: 20px'></div>",
    );
    // The second dash starts 66.42px of path in, which is 42.86px along the top
    // edge from the corner arc — x = 82.86, where a per-side pattern was in a gap.
    assert_eq!(paint.at(85, 10), (255, 0, 0), "the motif's second dash");
    assert_eq!(paint.at(80, 10), WHITE, "and the gap that runs up to it");
    // The dash that starts at 199.25 of path straddles the bottom-right corner at
    // 214.25: its middle is on the corner arc.
    assert_eq!(paint.at(117, 117), (255, 0, 0), "a dash sits on the corner arc");
    // 20px of the same dash are on the bottom edge, where each side having its own
    // pattern left the bottom in a gap.
    assert_eq!(paint.at(50, 125), (255, 0, 0), "the dash continues along the bottom");
    assert_eq!(paint.at(22, 22), (255, 0, 0), "and the motif still opens on the first corner");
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
