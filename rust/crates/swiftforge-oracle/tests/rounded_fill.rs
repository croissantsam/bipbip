//! Step 2 — a rounded fill: the arc, where the engine's coverage is a 4x4
//! supersample and the reference's is exact.
//!
//! Geometry first: does the shape hold the area its formula promises? Then pixels:
//! do the two painters agree, and by how much?

use std::f32::consts::PI;

use swiftforge_oracle::{
    chords_per_quarter, clamp_radius, coverage_sum, fill, one, ours, rect, reference, Budget,
    Diff, INK,
};

/// What four corners cut out of a `width x height` box with radius `r`:
/// the square minus the quarter disc, four times, is `(4 - π)·r²`.
fn rounded_area(width: f32, height: f32, radius: f32) -> f32 {
    width * height - (4.0 - PI) * radius * radius
}

/// The shape the fields promise: neither painter may lose or gain a corner.
///
/// The engine's 4x4 supersample reads at most 1.3 px² high across the corpus
/// (0.02 % of a 6000 px² shape); a radius that is not the one asked for moves the
/// area by tens of px², which no budget here would swallow.
#[test]
fn a_rounded_fill_covers_its_analytic_area() {
    let box_rect = rect(10.0, 10.0, 60.0, 60.0);
    let list = one(fill(box_rect, 20.0, INK), None);
    let expected = rounded_area(60.0, 60.0, 20.0);
    for (name, picture) in [
        ("engine", ours(&list, 80, 80)),
        ("reference", reference(&list, 80, 80)),
    ] {
        let measured = coverage_sum(&picture, INK);
        assert!(
            (measured - expected).abs() < 2.0,
            "{name} covers {measured} px², the formula says {expected}"
        );
    }
}

/// A radius cannot exceed half a side. A 60px box asking for 50px corners is a
/// 30px one, and the picture proves it twice: the area is the 30px area, and the
/// picture is identical, pixel for pixel, to the 30px request.
#[test]
fn the_radius_is_clamped_to_half_the_shorter_side() {
    let box_rect = rect(10.0, 10.0, 60.0, 60.0);
    assert_eq!(clamp_radius(&box_rect, 50.0), 30.0);
    assert_eq!(clamp_radius(&box_rect, 20.0), 20.0);
    assert_eq!(clamp_radius(&box_rect, -5.0), 0.0);

    let claimed = one(fill(box_rect, 50.0, INK), None);
    let clamped = one(fill(box_rect, 30.0, INK), None);
    let expected = rounded_area(60.0, 60.0, 30.0);
    let measured = coverage_sum(&ours(&claimed, 80, 80), INK);
    assert!(
        (measured - expected).abs() < 2.0,
        "a claimed 50px radius covers {measured} px², the 30px formula says {expected}"
    );
    let diff = Diff::between(&ours(&claimed, 80, 80), &ours(&clamped, 80, 80), 0);
    diff.assert_within("a clamped radius", Budget::EXACT);
}

/// A radius at the clamp is a disc: the straights vanish and the box is `πr²`.
#[test]
fn a_radius_at_the_clamp_is_a_disc() {
    let box_rect = rect(20.0, 20.0, 40.0, 40.0);
    let list = one(fill(box_rect, 20.0, INK), None);
    let expected = PI * 400.0;
    let measured = coverage_sum(&ours(&list, 80, 80), INK);
    assert!(
        (measured - expected).abs() < 2.0,
        "a disc covers {measured} px², πr² says {expected}"
    );
}

/// A zero radius is a square: every pixel of the box, no antialiased rim.
#[test]
fn a_zero_radius_covers_the_box_whole() {
    let box_rect = rect(10.0, 10.0, 60.0, 60.0);
    let list = one(fill(box_rect, 0.0, INK), None);
    let measured = coverage_sum(&ours(&list, 80, 80), INK);
    assert!((measured - 3600.0).abs() < 0.01, "{measured} px²");
}

/// The reference's arcs are chords, and the count is chosen so a chord misses the
/// circle by at most 0.005 px — a hundredth of the engine's coverage step — while a
/// bigger corner never gets a coarser arc.
#[test]
fn the_chord_count_keeps_the_arc_within_five_thousandths_of_a_pixel() {
    assert_eq!(chords_per_quarter(0.0), 0, "no radius, no arc");
    let mut previous = 0;
    for radius in [1.0f32, 2.0, 4.0, 10.0, 20.0, 60.0, 100.0] {
        let chords = chords_per_quarter(radius);
        assert!(chords > previous, "r={radius}: {chords} chords, after {previous}");
        previous = chords;
        let half_step = PI / 4.0 / chords as f32 / 2.0;
        let sagitta = radius * (1.0 - half_step.cos());
        assert!(
            sagitta <= 0.005,
            "r={radius}: {chords} chords leave the arc {sagitta} px inside the circle"
        );
    }
    assert_eq!(chords_per_quarter(20.0), 36, "35.1 chords, rounded up");
}

/// One 1/16 step of the ink's 223 levels is 13.9: a tolerance of 16 is that step
/// and its rounding, and the measured worst pixel of any shape here is 15.
const TOLERANCE: u8 = 16;
const BUDGET: Budget = Budget::new(TOLERANCE, 0.005);

/// The pixel test: whole-pixel geometry, so the straights agree exactly and only
/// the arcs carry the engine's 1/16 supersample against the reference's exact
/// coverage.
#[test]
fn a_rounded_fill_matches_the_reference_within_budget() {
    for (shape, box_rect, radius) in [
        ("a 20px corner on a 60px box", rect(10.0, 10.0, 60.0, 60.0), 20.0),
        ("a 4px corner on a 30px box", rect(6.0, 6.0, 30.0, 30.0), 4.0),
        ("a radius at the clamp", rect(20.0, 20.0, 40.0, 40.0), 20.0),
        ("a 30px corner on a 100px box", rect(10.0, 10.0, 100.0, 100.0), 30.0),
    ] {
        let list = one(fill(box_rect, radius, INK), None);
        let diff = Diff::between(&ours(&list, 140, 140), &reference(&list, 140, 140), TOLERANCE);
        println!("{shape}: {}", diff.describe());
        diff.assert_within(shape, BUDGET);
    }
}
