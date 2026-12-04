#![cfg(target_os = "macos")]
//! A `dashed`/`dotted` border paints half of its ring, in dashes or dots that
//! start at every corner.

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
/// (100, 100): its ring is 120² −
/// 100² = 4400 pixels. The pattern is fitted to each 120px side, so the top and
/// bottom rows keep the 2 x 30px dashes (60 of 120) and the vertical sides keep
/// 2 x 30 of their 100px run: 2 x 10 x 60 + 2 x 10 x 40 = 2000.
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
fn a_dashed_border_paints_30_on_30_off() {
    let paint = bordered("dashed");
    assert_eq!(paint.mass(), 2000.0, "2 x 30px dashes on every side");
    // The margin puts the border box at (100, 100), 120px square. Along the top
    // edge (y in 100..110): the first dash runs x 100..129, the stretched gap
    // 130..189, the second dash 190..219.
    assert_eq!(paint.at(105, 105), 1.0, "inside the first dash");
    assert_eq!(paint.at(129, 105), 1.0, "its last pixel");
    assert_eq!(paint.at(130, 105), 0.0, "the gap starts");
    assert_eq!(paint.at(189, 105), 0.0, "and ends");
    assert_eq!(paint.at(190, 105), 1.0, "the second dash");
    assert_eq!(paint.at(219, 105), 1.0, "which ends on the corner");
    // Every corner is painted: the pattern is fitted to each side.
    assert_eq!(paint.at(100, 100), 1.0, "the top-left corner");
    assert_eq!(paint.at(219, 219), 1.0, "the bottom-right corner");
    // The left edge starts its own dash at its own corner.
    assert_eq!(paint.at(105, 105), 1.0, "left edge, first dash");
    assert_eq!(paint.at(105, 130), 0.0, "left edge, gap");
}

#[test]
fn a_dotted_border_paints_10_on_10_off() {
    let paint = bordered("dotted");
    assert_eq!(paint.mass(), 2000.0, "6 x 10px dots over 120, 4 over 100");
    // Six dots fit a 120px side, so the gaps stretch to 12px: dots at x 100..109,
    // 122..131, 144..153, 166..175, 188..197, 210..219.
    assert_eq!(paint.at(105, 105), 1.0, "the first dot");
    assert_eq!(paint.at(115, 105), 0.0, "the gap between dots");
    assert_eq!(paint.at(125, 105), 1.0, "the second dot");
    assert_eq!(paint.at(147, 105), 1.0, "the third");
    assert_eq!(paint.at(215, 105), 1.0, "the last, on the corner");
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
