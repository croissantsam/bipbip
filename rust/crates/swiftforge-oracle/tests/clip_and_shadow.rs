//! Step 4 — a rounded clip and a hard shadow, then the corpus.
//!
//! Both are compositions of shapes the oracle already knows: a clip multiplies two
//! coverages once, a hard shadow paints a silhouette grown by its spread. The
//! geometry tests check that the composition keeps the area it should — a clip
//! applied twice, or a spread counted twice, shows up as an area, not as a pixel
//! someone happened to look at.

use std::f32::consts::PI;

use swiftforge_display::Clip;
use swiftforge_oracle::{
    coverage_sum, fill, one, ours, rect, reference, shadow, Budget, Diff, INK,
};

fn rounded_area(width: f32, height: f32, radius: f32) -> f32 {
    width * height - (4.0 - PI) * radius * radius
}

/// A clip narrower than the shape: what paints is the clip's own area, corners
/// included — once.
#[test]
fn a_rounded_clip_paints_the_clip_area_once() {
    let shape = one(
        fill(rect(20.0, 20.0, 120.0, 120.0), 0.0, INK),
        Some(Clip {
            rect: rect(30.0, 30.0, 80.0, 80.0),
            corners: swiftforge_display::Corners::uniform(24.0),
        }),
    );
    let expected = rounded_area(80.0, 80.0, 24.0);
    for (name, picture) in [
        ("engine", ours(&shape, 160, 160)),
        ("reference", reference(&shape, 160, 160)),
    ] {
        let measured = coverage_sum(&picture, INK);
        assert!(
            (measured - expected).abs() < 2.0,
            "{name} covers {measured} px², the clip's area is {expected}"
        );
    }
}

/// A clip larger than the shape changes nothing: the shape's own area paints.
#[test]
fn a_clip_larger_than_the_shape_paints_the_shape() {
    let shape = one(
        fill(rect(20.0, 20.0, 60.0, 60.0), 10.0, INK),
        Some(Clip {
            rect: rect(10.0, 10.0, 100.0, 100.0),
            corners: swiftforge_display::Corners::uniform(0.0),
        }),
    );
    let expected = rounded_area(60.0, 60.0, 10.0);
    let measured = coverage_sum(&ours(&shape, 120, 120), INK);
    assert!(
        (measured - expected).abs() < 2.0,
        "covers {measured} px², the shape's area is {expected}"
    );
}

/// A hard shadow is the silhouette grown by its spread, its corners growing with
/// it: a 40px box with 8px corners, 6px spread and a 4px offset paints a 52px
/// box with 14px corners, where the offset moves it.
#[test]
fn a_hard_shadow_is_the_silhouette_grown_by_its_spread() {
    let list = one(shadow(rect(30.0, 30.0, 40.0, 40.0), 8.0, 4.0, 4.0, 6.0, INK), None);
    let expected = rounded_area(52.0, 52.0, 14.0);
    for (name, picture) in [
        ("engine", ours(&list, 100, 100)),
        ("reference", reference(&list, 100, 100)),
    ] {
        let measured = coverage_sum(&picture, INK);
        assert!(
            (measured - expected).abs() < 2.0,
            "{name} covers {measured} px², the formula says {expected}"
        );
    }
}

/// A square box's shadow stays square: `border-radius: 0` never becomes a radius.
#[test]
fn a_square_box_shadow_stays_square() {
    let list = one(shadow(rect(30.0, 30.0, 40.0, 40.0), 0.0, 4.0, 4.0, 6.0, INK), None);
    let measured = coverage_sum(&ours(&list, 100, 100), INK);
    assert!((measured - 2704.0).abs() < 0.01, "{measured} px², expected 52²");
}

/// The reference refuses what it cannot reproduce, and says so — an inset shadow
/// is the same silhouette read from the inside, cast from a shrunk box.
#[test]
#[should_panic(expected = "inset shadow")]
fn the_reference_refuses_an_inset_shadow() {
    let mut paint = shadow(rect(10.0, 10.0, 40.0, 40.0), 8.0, 2.0, 2.0, 0.0, INK);
    if let swiftforge_display::Paint::BoxShadow { inset, .. } = &mut paint {
        *inset = true;
    }
    reference(&one(paint, None), 80, 80);
}

/// The pixel tests of the two compositions.
#[test]
fn a_clip_and_a_hard_shadow_match_the_reference_within_budget() {
    let clipped = one(
        fill(rect(20.0, 20.0, 120.0, 120.0), 0.0, INK),
        Some(Clip {
            rect: rect(30.0, 30.0, 80.0, 80.0),
            corners: swiftforge_display::Corners::uniform(24.0),
        }),
    );
    let shadowed = one(
        shadow(rect(30.0, 30.0, 40.0, 40.0), 8.0, 4.0, 4.0, 6.0, INK),
        None,
    );
    for (shape, list) in [
        ("a rounded clip over a square fill", &clipped),
        ("a hard shadow", &shadowed),
    ] {
        let diff = Diff::between(
            &ours(list, 160, 160),
            &reference(list, 160, 160),
            Budget::CORPUS,
        );
        println!("{shape}: {}", diff.describe());
        diff.assert_within(shape);
    }
}
