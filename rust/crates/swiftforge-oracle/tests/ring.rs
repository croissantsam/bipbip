//! Step 3 — the border ring: outer coverage minus inner coverage, with the inner
//! radius the engine derives.
//!
//! The ring is the first shape whose geometry is a *difference*. A wrong inner
//! rect leaves a hole or paints twice, and a sampled pixel test would not notice;
//! the area test does, because it sums every painted pixel.

use std::f32::consts::PI;

use swiftforge_oracle::{
    coverage_sum, one, ours, rect, reference, ring, shadow, Budget, Diff, INK,
};

fn rounded_area(width: f32, height: f32, radius: f32) -> f32 {
    width * height - (4.0 - PI) * radius * radius
}

/// The ring is the outer rounded rect minus the rect inset by the border width,
/// whose radius the engine derives as `radius - width`.
#[test]
fn a_ring_covers_the_difference_of_its_two_rounded_rects() {
    let box_rect = rect(10.0, 10.0, 100.0, 60.0);
    let list = one(ring(box_rect, 16.0, 8.0, INK), None);
    let expected = rounded_area(100.0, 60.0, 16.0) - rounded_area(84.0, 44.0, 8.0);
    for (name, picture) in [
        ("engine", ours(&list, 120, 80)),
        ("reference", reference(&list, 120, 80)),
    ] {
        let measured = coverage_sum(&picture, INK);
        assert!(
            (measured - expected).abs() < 2.0,
            "{name} covers {measured} px², the formula says {expected}"
        );
    }
}

/// A border wider than the radius leaves no arc on the inside: the inner corners
/// are square, and the ring is thicker at the corners than the sides suggest.
#[test]
fn a_ring_wider_than_its_radius_has_square_inner_corners() {
    let box_rect = rect(10.0, 10.0, 80.0, 80.0);
    let list = one(ring(box_rect, 10.0, 14.0, INK), None);
    let expected = rounded_area(80.0, 80.0, 10.0) - rounded_area(52.0, 52.0, 0.0);
    let measured = coverage_sum(&ours(&list, 100, 100), INK);
    assert!(
        (measured - expected).abs() < 2.0,
        "covers {measured} px², the formula says {expected}"
    );
}

/// A border half the box wide has nothing left inside: the ring is the box.
#[test]
fn a_ring_that_swallows_its_box_is_the_box() {
    let box_rect = rect(10.0, 10.0, 60.0, 60.0);
    let list = one(ring(box_rect, 8.0, 30.0, INK), None);
    let expected = rounded_area(60.0, 60.0, 8.0);
    let measured = coverage_sum(&ours(&list, 80, 80), INK);
    assert!(
        (measured - expected).abs() < 2.0,
        "covers {measured} px², the formula says {expected}"
    );
}

/// One 1/16 step of the ink's 223 levels is 13.9: a tolerance of 16 is that step
/// and its rounding, and the measured worst pixel of any ring here is 15.
const TOLERANCE: u8 = 16;
const BUDGET: Budget = Budget::new(TOLERANCE, 0.005);

/// The pixel test: one width, one color, solid — the ring the reference can
/// reproduce exactly.
#[test]
fn a_ring_matches_the_reference_within_budget() {
    for (shape, box_rect, radius, width) in [
        ("a 8px ring with 16px corners", rect(10.0, 10.0, 100.0, 60.0), 16.0, 8.0),
        ("a 14px ring wider than its 10px radius", rect(10.0, 10.0, 80.0, 80.0), 10.0, 14.0),
        ("a 2px hairline ring", rect(10.0, 10.0, 40.0, 40.0), 6.0, 2.0),
        ("a ring that swallows its box", rect(10.0, 10.0, 60.0, 60.0), 8.0, 30.0),
    ] {
        let list = one(ring(box_rect, radius, width, INK), None);
        let diff = Diff::between(&ours(&list, 120, 120), &reference(&list, 120, 120), TOLERANCE);
        println!("{shape}: {}", diff.describe());
        diff.assert_within(shape, BUDGET);
    }
}

/// The reference refuses what it cannot reproduce, and says so. Each refusal is a
/// boundary of the oracle, not a tolerance: a comparison of two different shapes
/// would blame the engine for the reference's approximation.
#[test]
#[should_panic(expected = "ring whose sides differ in width")]
fn the_reference_refuses_a_ring_whose_sides_differ_in_width() {
    let mut paint = ring(rect(10.0, 10.0, 60.0, 60.0), 8.0, 4.0, INK);
    if let swiftforge_display::Paint::BorderRect { left, .. } = &mut paint {
        *left = 12.0;
    }
    reference(&one(paint, None), 80, 80);
}

#[test]
#[should_panic(expected = "dashed ring")]
fn the_reference_refuses_a_dashed_ring() {
    let mut paint = ring(rect(10.0, 10.0, 60.0, 60.0), 8.0, 4.0, INK);
    if let swiftforge_display::Paint::BorderRect { styles, .. } = &mut paint {
        *styles = [1; 4];
    }
    reference(&one(paint, None), 80, 80);
}

#[test]
#[should_panic(expected = "ring whose sides differ in color")]
fn the_reference_refuses_a_ring_whose_sides_differ_in_color() {
    let mut paint = ring(rect(10.0, 10.0, 60.0, 60.0), 8.0, 4.0, INK);
    if let swiftforge_display::Paint::BorderRect { colors, .. } = &mut paint {
        colors[0] = (200, 40, 40, 1.0);
    }
    reference(&one(paint, None), 80, 80);
}

#[test]
#[should_panic(expected = "blurred shadow")]
fn the_reference_refuses_a_blurred_shadow() {
    let mut paint = shadow(rect(10.0, 10.0, 40.0, 40.0), 8.0, 2.0, 2.0, 0.0, INK);
    if let swiftforge_display::Paint::BoxShadow { blur, .. } = &mut paint {
        *blur = 4.0;
    }
    reference(&one(paint, None), 80, 80);
}

/// An op the reference has no faithful form for — an image, sampled by nearest
/// neighbour here and by `tiny-skia` there — is refused outright, so the corpus
/// can never drift into comparing two resamplings.
#[test]
#[should_panic(expected = "cannot express this paint op")]
fn the_reference_refuses_a_paint_op_it_cannot_place() {
    use swiftforge_display::Paint;
    let paint = Paint::Image {
        rect: rect(0.0, 0.0, 10.0, 10.0),
        pixels: vec![255, 0, 0, 255],
        img_width: 1,
        img_height: 1,
    };
    reference(&one(paint, None), 20, 20);
}
