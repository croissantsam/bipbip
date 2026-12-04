#![cfg(target_os = "macos")]
//! A `border-radius` border ring follows the same coverage as the background, so a
//! large radius draws a smooth ring instead of a stepped one.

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
fn a_big_radius_border_is_a_smooth_ring() {
    // 100px box, 10px border, 50px radius: a 120px border box with 50px corners
    // minus its 100px content box with 40px corners, ≈ 3628 painted pixels.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; border: 10px solid #ff0000; \
         border-radius: 50px'></div>",
    );
    let square = |side: f32| side * side;
    let corners = |r: f32| 4.0 * (r * r - std::f32::consts::PI * r * r / 4.0);
    let expected = (square(120.0) - corners(50.0)) - (square(100.0) - corners(40.0));
    let mass = paint.mass();
    assert!(
        (mass - expected).abs() < expected * 0.02,
        "the ring's area, both arcs antialiased: {mass} vs {expected}"
    );
    assert!(
        paint.blended() > 60,
        "the arcs are smooth: {} blended pixels",
        paint.blended()
    );

    let (x0, y0, x1, y1) = paint.bbox();
    let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
    assert_eq!(paint.at(x0, cy), 1.0, "the left edge is a solid ring");
    assert_eq!(paint.at(x1, cy), 1.0, "and so is the right one");
    assert!(
        paint.at(x0, y0) < 0.5,
        "the corner is cropped: {}",
        paint.at(x0, y0)
    );
    assert_eq!(paint.at(cx, cy), 0.0, "the middle of the box stays empty");
}

#[test]
fn the_inner_arc_is_antialiased_too() {
    // The inside of the ring meets the (empty) content box on a circle: walking
    // inwards from the ring's middle must pass through partial coverage.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; border: 10px solid #ff0000; \
         border-radius: 50px'></div>",
    );
    let (x0, y0, x1, y1) = paint.bbox();
    // The middle row crosses the straight parts of the ring, which stay crisp.
    let cy = (y0 + y1) / 2;
    let row: Vec<f32> = (0..x1 + 1 - x0).map(|i| paint.at(x0 + i, cy)).collect();
    assert!(
        row.iter().all(|c| *c == 0.0 || *c == 1.0),
        "the straight edges are not softened: {row:?}"
    );
    // The diagonal crosses the outer arc and then the inner one: both are cut.
    let diagonal: Vec<f32> = (0..40).map(|i| paint.at(x0 + i, y0 + i)).collect();
    let partial = diagonal.iter().filter(|c| **c > 0.02 && **c < 0.98).count();
    assert!(
        partial >= 2,
        "both arcs cut a pixel: {diagonal:?}"
    );
    assert!(
        diagonal.iter().all(|c| *c <= 1.0),
        "coverage never exceeds one"
    );
}

#[test]
fn a_square_border_is_untouched() {
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; border: 10px solid #ff0000'></div>",
    );
    assert_eq!(
        paint.mass(),
        120.0 * 120.0 - 100.0 * 100.0,
        "a square ring is 4400 solid pixels"
    );
    assert_eq!(paint.blended(), 0, "and blends nothing");
}
