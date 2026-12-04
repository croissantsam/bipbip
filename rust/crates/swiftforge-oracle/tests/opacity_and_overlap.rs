//! Step 5 — opacity and overlap: the two ways a painter is asked to *blend* rather
//! than to replace.
//!
//! A partial opacity never reaches the reference's path with an alpha of one, so
//! the `f32` opacity is what both painters actually use; and two fills that overlap
//! are composed twice, in order, which no single-shape test can see.

use std::f32::consts::PI;

use swiftforge_oracle::{
    coverage_sum, fill, one, ours, rect, reference, stack, translucent, translucent_ring,
    translucent_shadow, Budget, Diff, CLAY, INK,
};

fn rounded_area(width: f32, height: f32, radius: f32) -> f32 {
    width * height - (4.0 - PI) * radius * radius
}

/// One level of the ink moves `(255 − pixel) / 223` of coverage, so a shape of `n`
/// painted pixels can read off by `n / 223` px² before anything is wrong. Two
/// levels per pixel covers the one place the two painters differ by design — the
/// engine blends with the `f32` opacity, the reference with the 8-bit alpha it
/// rounds it to — and stays far below the error of an opacity applied twice.
fn level(area: f32) -> f32 {
    2.0 * area / 223.0
}

/// A fill at half opacity inks half the pixels it would ink whole, and both
/// painters agree. An opacity dropped on the floor reads 1600 here, one applied
/// twice 400, a wrong alpha hundreds of px² away — this is the test that fails.
#[test]
fn a_partial_opacity_fill_paints_its_share_of_the_ink() {
    for (shape, box_rect, radius, opacity) in [
        ("a 40x40 square at half opacity", rect(10.0, 10.0, 40.0, 40.0), 0.0, 0.5),
        ("a 60x60 fill with 20px corners at 0.35", rect(10.0, 10.0, 60.0, 60.0), 20.0, 0.35),
    ] {
        let area = rounded_area(box_rect.width, box_rect.height, radius);
        let expected = area * opacity;
        let list = one(translucent(box_rect, radius, INK, opacity), None);
        for (name, picture) in [
            ("engine", ours(&list, 80, 80)),
            ("reference", reference(&list, 80, 80)),
        ] {
            let measured = coverage_sum(&picture, INK);
            assert!(
                (measured - expected).abs() < level(area),
                "{shape}: {name} inks {measured} px², {opacity} of {area} is {expected}"
            );
        }
    }
}

/// Two fills that overlap are painted one after the other: the overlap holds half
/// of CLAY over INK, not INK over CLAY and not a single paint. Swapping the two ops
/// moves the overlap by tens of levels, so the corpus can see the order.
#[test]
fn two_fills_that_overlap_compose_in_order() {
    let forward = stack(vec![
        fill(rect(20.0, 20.0, 40.0, 40.0), 0.0, INK),
        translucent(rect(40.0, 40.0, 40.0, 40.0), 0.0, CLAY, 0.5),
    ]);
    let reversed = stack(vec![
        translucent(rect(40.0, 40.0, 40.0, 40.0), 0.0, CLAY, 0.5),
        fill(rect(20.0, 20.0, 40.0, 40.0), 0.0, INK),
    ]);
    // The mask is the union — 1600 + 1600 − 400 — never the sum: the overlap is
    // painted twice but measured once.
    let diff = Diff::between(
        &ours(&forward, 100, 100),
        &reference(&forward, 100, 100),
        Budget::CORPUS,
    );
    assert_eq!(diff.covered, 2800, "the union of two overlapping 40x40 fills");
    diff.assert_within("two overlapping fills");

    // Half of CLAY over INK, channel by channel: both painters must produce it.
    let expected = [104, 72, 96];
    for (name, picture) in [
        ("engine", ours(&forward, 100, 100)),
        ("reference", reference(&forward, 100, 100)),
    ] {
        let got = picture.rgb(50, 50);
        assert!(
            got.iter().zip(expected).all(|(got, want)| got.abs_diff(want) <= 2),
            "{name}: the overlap is {got:?}, half of CLAY over INK is {expected:?}"
        );
    }

    let swapped = Diff::between(
        &ours(&forward, 100, 100),
        &ours(&reversed, 100, 100),
        Budget::EXACT,
    );
    assert!(
        !swapped.passes(),
        "the order of two overlapping fills must be visible: {}",
        swapped.describe()
    );
}

/// A ring at half opacity inks half of its ring — the outer rounded rect minus the
/// inner one — where an opacity the engine forgets to pass through the border path
/// reads the whole ring.
#[test]
fn a_partial_opacity_ring_paints_its_share_of_the_ring() {
    for (shape, box_rect, radius, width, opacity) in [
        (
            "a 8px ring with 16px corners at half opacity",
            rect(10.0, 10.0, 100.0, 60.0),
            16.0,
            8.0,
            0.5,
        ),
        (
            "a 14px ring wider than its 10px radius at 0.4",
            rect(10.0, 10.0, 80.0, 80.0),
            10.0,
            14.0,
            0.4,
        ),
    ] {
        let area = rounded_area(box_rect.width, box_rect.height, radius)
            - rounded_area(
                box_rect.width - 2.0 * width,
                box_rect.height - 2.0 * width,
                (radius - width).max(0.0),
            );
        let expected = area * opacity;
        let list = one(translucent_ring(box_rect, radius, width, INK, opacity), None);
        for (name, picture) in [
            ("engine", ours(&list, 120, 120)),
            ("reference", reference(&list, 120, 120)),
        ] {
            let measured = coverage_sum(&picture, INK);
            assert!(
                (measured - expected).abs() < level(area),
                "{shape}: {name} inks {measured} px², {opacity} of {area} is {expected}"
            );
        }
    }
}

/// A hard shadow at partial opacity is the same silhouette, inked less: the spread
/// grows the area the same way, and a square box still has square corners.
#[test]
fn a_partial_opacity_shadow_paints_its_share_of_the_silhouette() {
    let spread = 6.0;
    for (shape, radius, opacity) in [
        ("a 52px shadow with 14px corners at half opacity", 8.0, 0.5),
        ("a square 52px shadow at 0.35", 0.0, 0.35),
    ] {
        let silhouette_radius = if radius > 0.0 { radius + spread } else { 0.0 };
        let area = rounded_area(40.0 + spread * 2.0, 40.0 + spread * 2.0, silhouette_radius);
        let expected = area * opacity;
        let list = one(
            translucent_shadow(rect(30.0, 30.0, 40.0, 40.0), radius, 4.0, 4.0, spread, INK, opacity),
            None,
        );
        for (name, picture) in [
            ("engine", ours(&list, 100, 100)),
            ("reference", reference(&list, 100, 100)),
        ] {
            let measured = coverage_sum(&picture, INK);
            assert!(
                (measured - expected).abs() < level(area),
                "{shape}: {name} inks {measured} px², {opacity} of {area} is {expected}"
            );
        }
    }
}

/// The pixel test: the blended shapes of this step, measured against the reference
/// at the corpus budget.
#[test]
fn the_blended_shapes_match_the_reference_within_budget() {
    let half = one(translucent(rect(10.0, 10.0, 40.0, 40.0), 0.0, INK, 0.5), None);
    let soft_corner = one(
        translucent(rect(10.0, 10.0, 60.0, 60.0), 20.0, INK, 0.35),
        None,
    );
    let overlapped = stack(vec![
        fill(rect(20.0, 20.0, 40.0, 40.0), 0.0, INK),
        translucent(rect(40.0, 40.0, 40.0, 40.0), 0.0, CLAY, 0.5),
    ]);
    let ring = one(translucent_ring(rect(10.0, 10.0, 100.0, 60.0), 16.0, 8.0, INK, 0.5), None);
    let shadow = one(
        translucent_shadow(rect(30.0, 30.0, 40.0, 40.0), 8.0, 4.0, 4.0, 6.0, INK, 0.5),
        None,
    );
    for (shape, list) in [
        ("a square at half opacity", &half),
        ("a rounded fill at 0.35", &soft_corner),
        ("a 8px ring with 16px corners at half opacity", &ring),
        ("a hard shadow at half opacity", &shadow),
        ("two overlapping fills", &overlapped),
    ] {
        let diff = Diff::between(
            &ours(list, 140, 140),
            &reference(list, 140, 140),
            Budget::CORPUS,
        );
        println!("{shape}: {}", diff.describe());
        diff.assert_within(shape);
    }
}
