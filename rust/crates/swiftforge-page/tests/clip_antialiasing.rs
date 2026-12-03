#![cfg(target_os = "macos")]
//! The rounded clip's edge is antialiased: a big radius paints a smooth disc whose
//! painted area is the analytic one, not a steppy approximation.

use swiftforge_page::{InteractivePage, Viewport};

/// Painted red coverage per pixel: red over white leaves `r` at 255 and drops `g`
/// by the coverage, so `(255 - g) / 255` is exactly how much of the pixel is red.
struct Paint {
    width: usize,
    coverage: Vec<f32>,
}

impl Paint {
    fn of(html: &str) -> Paint {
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

    /// Total painted area in pixels.
    fn mass(&self) -> f32 {
        self.coverage.iter().sum()
    }

    /// Pixels the edge cuts through: neither empty nor solid.
    fn blended(&self) -> usize {
        self.coverage
            .iter()
            .filter(|c| **c > 0.05 && **c < 0.95)
            .count()
    }

    /// Bounding box of the pixels at least half covered.
    fn bbox(&self) -> (usize, usize, usize, usize) {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for (i, c) in self.coverage.iter().enumerate() {
            if *c >= 0.5 {
                let (x, y) = (i % self.width, i / self.width);
                x0 = x0.min(x);
                y0 = y0.min(y);
                x1 = x1.max(x);
                y1 = y1.max(y);
            }
        }
        (x0, y0, x1, y1)
    }
}

const CHILD: &str = "<div style='width: 200px; height: 200px; background: #ff0000'></div>";

#[test]
fn a_big_radius_paints_a_smooth_disc() {
    // 100 x 100 with a 50px radius is a circle: π · 50² ≈ 7854 pixels of paint.
    let paint = Paint::of(&format!(
        "<div style='overflow: hidden; border-radius: 50px; width: 100px; height: 100px'>{CHILD}</div>"
    ));
    let expected = std::f32::consts::PI * 50.0 * 50.0;
    let mass = paint.mass();
    assert!(
        (mass - expected).abs() < expected * 0.01,
        "the painted area is the circle's: {mass} vs {expected}"
    );
    assert!(
        paint.blended() > 150,
        "the edge is antialiased, not stepped: {} blended pixels",
        paint.blended()
    );
    let (x0, y0, x1, y1) = paint.bbox();
    assert_eq!(x1 + 1 - x0, 100, "still 100 columns wide");
    assert_eq!(y1 + 1 - y0, 100, "and 100 rows tall");
}

#[test]
fn an_oversized_radius_is_clamped_and_still_antialiased() {
    // `border-radius: 200px` on a 100px box is the same circle as 50px.
    let paint = Paint::of(&format!(
        "<div style='overflow: hidden; border-radius: 200px; width: 100px; height: 100px'>{CHILD}</div>"
    ));
    let expected = std::f32::consts::PI * 50.0 * 50.0;
    let mass = paint.mass();
    assert!(
        (mass - expected).abs() < expected * 0.01,
        "clamped to a circle: {mass} vs {expected}"
    );
    assert!(paint.blended() > 150, "and antialiased");
}

#[test]
fn the_corner_is_a_gradient_not_a_step() {
    // A hard clip only ever writes 0 or 1. A smooth arc passes through mid
    // coverages, which is the observable difference.
    let paint = Paint::of(&format!(
        "<div style='overflow: hidden; border-radius: 50px; width: 100px; height: 100px'>{CHILD}</div>"
    ));
    let mid = paint
        .coverage
        .iter()
        .filter(|c| **c > 0.25 && **c < 0.75)
        .count();
    assert!(
        mid > 30,
        "the arc cuts through pixels: {mid} half-covered pixels"
    );
    // And the area is the circle's, not the area of a staircase inside it, which
    // a hard clip would leave short by about half the perimeter.
    let expected = std::f32::consts::PI * 50.0 * 50.0;
    let perimeter = 2.0 * std::f32::consts::PI * 50.0;
    assert!(
        (paint.mass() - expected).abs() < perimeter / 4.0,
        "{} vs {expected}, within a quarter of the perimeter ({})",
        paint.mass(),
        perimeter
    );
}

#[test]
fn a_square_clip_stays_hard_edged() {
    let paint = Paint::of(&format!(
        "<div style='overflow: hidden; width: 100px; height: 100px'>{CHILD}</div>"
    ));
    assert_eq!(paint.mass(), 10_000.0, "a square keeps every pixel solid");
    assert_eq!(paint.blended(), 0, "and blends nothing");
}
