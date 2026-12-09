#![cfg(target_os = "macos")]
//! A `dashed`/`dotted` border paints its ring with one motif: the dashes are laid
//! along the whole perimeter and run through the corners.

use swiftforge_page::{InteractivePage, Viewport};

/// Red coverage per pixel; red over white lowers `g` by exactly the coverage.
struct Paint {
    width: usize,
    coverage: Vec<f32>,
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
        let width = canvas.width as usize;
        let coverage = canvas
            .pixels
            .chunks_exact(4)
            .map(|px| {
                if px[0] == 255 {
                    (255 - px[1]) as f32 / 255.0
                } else {
                    0.0
                }
            })
            .collect();
        Paint { width, coverage }
    }

    fn at(&self, x: usize, y: usize) -> f32 {
        self.coverage[y * self.width + x]
    }

    fn mass(&self) -> f32 {
        self.coverage.iter().sum()
    }
}

/// A 100x100 box whose 10px border of `style` makes a 120x120 border box at
/// (100, 100): its ring is 120² − 100² = 4400 pixels, 480px of perimeter. Every
/// side agrees, so the pattern is one motif fitted to those 480px and the dashes
/// carry on across the corners.
fn bordered(style: &str) -> Paint {
    Paint::of(&format!(
        "<div style='width: 100px; height: 100px; margin: 100px; \
         border: 10px {style} #ff0000'></div>"
    ))
}

#[test]
fn a_solid_border_fills_its_ring() {
    assert_eq!(bordered("solid").mass(), 4400.0, "the whole ring");
}

#[test]
fn a_dashed_border_paints_one_motif_round_the_ring() {
    let paint = bordered("dashed");
    // Eight 30px dashes of 10px width over the 480px ring: 2299 pixels, the 2400
    // a dash per straight stretch would give less the top-left corner square that
    // the perimeter puts on both of its sides.
    assert_eq!(paint.mass(), 2299.0, "a dash every 64.29px of the ring");
    // The margin puts the border box at (100, 100), 120px square. Eight 30px
    // dashes fit the 480px perimeter with gaps of 34.29, so along the top edge
    // (y in 100..110) the first dash runs x 100..129, the gap 130..163, the
    // second dash 164..193, and the top's far end is in the gap that wraps the
    // top-right corner.
    assert_eq!(paint.at(105, 105), 1.0, "inside the first dash");
    assert_eq!(paint.at(129, 105), 1.0, "its last pixel");
    assert_eq!(paint.at(130, 105), 0.0, "the gap starts");
    assert_eq!(paint.at(163, 105), 0.0, "and runs 34.29px");
    assert_eq!(paint.at(164, 105), 1.0, "the second dash");
    assert_eq!(paint.at(193, 105), 1.0, "its last pixel");
    assert_eq!(paint.at(194, 105), 0.0, "then the second gap");
    assert_eq!(paint.at(219, 105), 0.0, "which the top corner ends in");
    // The motif opens on the top-left corner, where the ring begins.
    assert_eq!(paint.at(100, 100), 1.0, "the top-left corner");
    // …and its last dash (450..480 of path) is the top of the left side, which the
    // ring walks upwards.
    assert_eq!(paint.at(105, 109), 1.0, "the left side's first rows");
    assert_eq!(paint.at(105, 129), 1.0, "the ring's last dash");
    assert_eq!(paint.at(105, 130), 0.0, "then the motif's first gap");
}

#[test]
fn a_dotted_border_paints_10_on_10_off() {
    let paint = bordered("dotted");
    // 24 dots of 10px at 10px wide over the 480px ring: 2222 pixels.
    assert_eq!(paint.mass(), 2222.0, "a dot every 20.43px of the ring");
    // 24 dots of 10px fit the 480px perimeter, so the gaps stretch to 10.43: on
    // the top edge the dots are at x 100..109, 120..129, 141..150, 161..170,
    // 182..191, 202..211, and the corner's far end is in a gap.
    assert_eq!(paint.at(105, 105), 1.0, "the first dot");
    assert_eq!(paint.at(115, 105), 0.0, "the gap between dots");
    assert_eq!(paint.at(125, 105), 1.0, "the second dot");
    assert_eq!(paint.at(147, 105), 1.0, "the fourth");
    assert_eq!(paint.at(205, 105), 1.0, "the sixth");
    // The corner pixel belongs to the right side, which walks the ring downwards:
    // there the motif's seventh dot (122.6..132.6 of path) covers it.
    assert_eq!(paint.at(215, 105), 1.0, "and the corner pixel, now on the right side");
    assert_eq!(paint.at(100, 100), 1.0, "the corner dot");
}

#[test]
fn a_one_pixel_dotted_border_still_alternates() {
    // The ring is 102² − 100² = 404 px; alternating pixels keep about half of the
    // straight runs.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 100px; \
         border: 1px dotted #ff0000'></div>",
    );
    let mass = paint.mass();
    assert!(
        (190.0..215.0).contains(&mass),
        "about half of the 404px ring: {mass}"
    );
    assert_eq!(paint.at(102, 100), 1.0, "an on pixel of the top edge");
    assert_eq!(paint.at(103, 100), 0.0, "and the off pixel next to it");
}

#[test]
fn a_single_sided_dashed_border_paints_its_whole_strip() {
    // `border-left: 10px dashed` only: the border box is 110x100 at (100, 100),
    // and the ring is just the left strip, 10 columns of 100 rows. A 100px side
    // fits two 30px dashes with a 40px gap, so each column keeps 60 of its rows:
    // 10 x 60 = 600. Before zero-width sides were ignored, the top-left triangle
    // of the strip (45 pixels) was attributed to the unpainted top side.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 100px; \
         border-left: 10px dashed #ff0000'></div>",
    );
    assert_eq!(paint.mass(), 600.0, "the whole strip, cut into dashes");
    assert_eq!(
        paint.at(100, 100),
        1.0,
        "the top of the strip is painted, not left to the zero-width top side"
    );
    assert_eq!(paint.at(109, 100), 1.0, "and so is its top-right corner");
    // The first dash runs y 100..129, the gap 130..169, the second dash 170..199.
    assert_eq!(paint.at(105, 129), 1.0, "the dash ends at 30");
    assert_eq!(paint.at(105, 130), 0.0, "the gap starts");
    assert_eq!(paint.at(105, 169), 0.0, "the gap ends");
    assert_eq!(paint.at(105, 170), 1.0, "the second dash");
    assert_eq!(paint.at(105, 199), 1.0, "which reaches the bottom corner");
}
