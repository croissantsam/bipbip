#![cfg(target_os = "macos")]
//! `box-shadow` paints the box's silhouette behind it: offset, spread, blur and
//! corner radius all show up in the pixels.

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

/// A 100x100 box at (100, 100) — `margin: 100px`.
fn box_with(style: &str) -> Paint {
    Paint::of(&format!(
        "<div style='width: 100px; height: 100px; margin: 100px; {style}'></div>"
    ))
}

#[test]
fn spread_grows_the_silhouette_by_the_border_box() {
    let paint = box_with("box-shadow: 0 0 0 10px #ff0000");
    assert_eq!(
        paint.mass(),
        120.0 * 120.0,
        "100px grown by 10 on each side, fully opaque"
    );
    assert_eq!(paint.blended(), 0, "a spread with no blur has a hard edge");
    assert_eq!(paint.at(150, 150), 1.0, "and it covers the box itself");
    assert_eq!(paint.bbox(), (90, 90, 209, 209), "centred on the box");
}

#[test]
fn the_offsets_move_the_shadow() {
    let paint = box_with("box-shadow: 20px 10px 0 #ff0000");
    assert_eq!(paint.mass(), 100.0 * 100.0, "offset, not grown");
    assert_eq!(
        paint.bbox(),
        (120, 110, 219, 209),
        "the box at (100, 100) moved by (20, 10)"
    );
}

#[test]
fn a_blur_is_a_linear_ramp_of_half_a_blur_each_way() {
    // 100x100 box at (100, 100), blurred over 20px: coverage 1 at 10px inside the
    // edge, 0.5 on the edge, 0 at 10px outside.
    let paint = box_with("box-shadow: 0 0 20px #ff0000");
    let row = 150;
    let edge = 100.0f32;
    // `outside_px` is how far the pixel centre is outside the edge (negative
    // inside it), measured from the pixel's centre.
    for (x, outside_px) in [(95usize, 4.5f32), (99, 0.5), (104, -4.5)] {
        let expected = (0.5 - outside_px / 20.0).clamp(0.0, 1.0);
        let got = paint.at(x, row);
        assert!(
            (got - expected).abs() < 0.02,
            "at x={x} ({outside_px}px outside the edge): {got} vs {expected}"
        );
    }
    assert_eq!(paint.at(edge as usize + 12, row), 1.0, "solid well inside");
    assert_eq!(paint.at(edge as usize - 12, row), 0.0, "nothing well outside");
    assert_eq!(paint.at(150, 150), 1.0, "the middle is solid");
    assert!(paint.blended() > 2000, "a wide soft edge: {}", paint.blended());

    // The ramp is centred on the edge, so the blur moves as much paint out as in:
    // the painted mass is still the box's area.
    let mass = paint.mass();
    let area = 100.0 * 100.0;
    assert!(
        (mass - area).abs() < area * 0.02,
        "the blur keeps the area: {mass} vs {area}"
    );
}

#[test]
fn the_shadow_follows_the_border_radius() {
    // radius 50 on a 100x100 box is a circle: π · 50² ≈ 7854 painted pixels.
    let paint = box_with("border-radius: 50px; box-shadow: 0 0 0 0 #ff0000");
    let expected = std::f32::consts::PI * 50.0 * 50.0;
    let mass = paint.mass();
    assert!(
        (mass - expected).abs() < expected * 0.02,
        "a round shadow: {mass} vs {expected}"
    );
    assert!(paint.blended() > 60, "its corners are antialiased");
    assert!(paint.at(100, 100) < 0.5, "the corner is cut away");
    assert_eq!(paint.at(150, 150), 1.0, "the middle is painted");
}

#[test]
fn the_background_paints_over_the_shadow() {
    let paint = box_with("background: #0000ff; box-shadow: 0 0 0 10px #ff0000");
    assert_eq!(
        paint.mass(),
        120.0 * 120.0 - 100.0 * 100.0,
        "only the 10px ring of shadow shows around the box"
    );
    let mut page = InteractivePage::new(
        "<div style='width: 100px; height: 100px; margin: 100px; background: #0000ff; \
         box-shadow: 0 0 0 10px #ff0000'></div>",
        Viewport {
            width: 400.0,
            height: 400.0,
        },
    );
    page.render();
    let canvas = page.canvas().expect("canvas");
    let idx = (150 * canvas.width as usize + 150) * 4;
    assert_eq!(
        &canvas.pixels[idx..idx + 3],
        &[0, 0, 255],
        "the box's own background covers the shadow inside it"
    );
}

#[test]
fn an_ancestors_overflow_clip_holds_the_shadow_back() {
    // The shadow spreads 50px past the box, but the parent clips at 100x100.
    let paint = Paint::of(
        "<div style='width: 100px; height: 100px; margin: 100px; overflow: hidden'>\
         <div style='width: 100px; height: 100px; box-shadow: 0 0 0 50px #ff0000'></div></div>",
    );
    assert_eq!(
        paint.mass(),
        100.0 * 100.0,
        "only the part inside the clip paints"
    );
    assert_eq!(paint.at(50, 150), 0.0, "nothing outside the parent");
    assert_eq!(paint.at(150, 150), 1.0, "the clip is filled");
}
