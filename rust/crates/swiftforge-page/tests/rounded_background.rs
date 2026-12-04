#![cfg(target_os = "macos")]
//! A `border-radius` background is antialiased even without `overflow: hidden`: the
//! box's own fill follows the same coverage as the clip.

use swiftforge_page::{InteractivePage, Viewport};

/// Red coverage per pixel; red over white leaves `r` at 255 and lowers `g` by exactly
/// the coverage, so `(255 - g) / 255` is how much of the pixel is painted.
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

    fn blended(&self) -> usize {
        self.coverage
            .iter()
            .filter(|c| **c > 0.05 && **c < 0.95)
            .count()
    }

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

#[test]
fn a_big_radius_background_is_a_smooth_disc() {
    // 100 x 100 with a 50px radius and no overflow: π · 50² ≈ 7854 painted pixels.
    let paint = Paint::of(
        "<div style='border-radius: 50px; width: 100px; height: 100px; \
         background: #ff0000'></div>",
    );
    let expected = std::f32::consts::PI * 50.0 * 50.0;
    let mass = paint.mass();
    assert!(
        (mass - expected).abs() < expected * 0.01,
        "the painted area is the circle's: {mass} vs {expected}"
    );
    assert!(
        paint.blended() > 150,
        "the edge is antialiased: {} blended pixels",
        paint.blended()
    );
    let mid = paint
        .coverage
        .iter()
        .filter(|c| **c > 0.25 && **c < 0.75)
        .count();
    assert!(mid > 30, "the arc cuts through pixels: {mid}");
    let (x0, y0, x1, y1) = paint.bbox();
    assert_eq!(x1 + 1 - x0, 100, "100 columns wide");
    assert_eq!(y1 + 1 - y0, 100, "100 rows tall");
}

#[test]
fn a_rounded_rectangle_keeps_every_non_corner_pixel_solid() {
    // 200 x 120 with 60px corners: 24000 − 4 · (3600 − π·60²/4) ≈ 20910 painted.
    let paint = Paint::of(
        "<div style='border-radius: 60px; width: 200px; height: 120px; \
         background: #ff0000'></div>",
    );
    let expected = 200.0 * 120.0 - 4.0 * (60.0 * 60.0 - std::f32::consts::PI * 60.0 * 60.0 / 4.0);
    let mass = paint.mass();
    assert!(
        (mass - expected).abs() < expected * 0.01,
        "the corners account for the difference: {mass} vs {expected}"
    );
    let (x0, y0, x1, y1) = paint.bbox();
    assert_eq!(x1 + 1 - x0, 200);
    assert_eq!(y1 + 1 - y0, 120);
    // The middle of each edge is full coverage; a corner is not.
    assert_eq!(paint.at(x0 + 100, y0), 1.0, "the top edge is solid");
    assert!(
        paint.at(x0, y0) < 0.5,
        "the corner is mostly cropped: {}",
        paint.at(x0, y0)
    );
}

#[test]
fn a_square_background_is_untouched() {
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; background: #ff0000'></div>",
    );
    assert_eq!(paint.mass(), 10_000.0);
    assert_eq!(paint.blended(), 0);
}

#[test]
fn a_rounded_background_with_overflow_hidden_is_not_double_counted() {
    // Both the box's own fill and the clip are rounded: the painted area must still
    // be the circle, not a quarter of it.
    let paint = Paint::of(
        "<div style='overflow: hidden; border-radius: 50px; width: 100px; height: 100px; \
         background: #ff0000'></div>",
    );
    let expected = std::f32::consts::PI * 50.0 * 50.0;
    let mass = paint.mass();
    assert!(
        (mass - expected).abs() < expected * 0.02,
        "the background is the box's own paint, not clipped twice: {mass} vs {expected}"
    );
}
