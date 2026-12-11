//! Step 5 — opacity, overlap and the clip under them: the ways a painter is asked to
//! *blend* rather than to replace.
//!
//! A partial opacity never reaches the reference's path with an alpha of one, so the
//! `f32` opacity is what both painters actually use; two fills that overlap are
//! composed twice, in order, which no single-shape test can see; and a translucent
//! op under a clip is where the reference stops filling the canvas and composites a
//! layer through a mask. A rounded clip puts that mask's corner bands in play, and
//! two clipped ops stacked is where one op's mask must not reach the other's layer.

use std::f32::consts::PI;

use swiftforge_display::{Clip, DisplayList};
use swiftforge_oracle::{
    coverage_sum, fill, layers, one, ours, rect, reference, ring_with_alpha, stack, translucent,
    translucent_shadow, Budget, Diff, CLAY, INK,
};

fn rounded_area(width: f32, height: f32, radius: f32) -> f32 {
    width * height - (4.0 - PI) * radius * radius
}

/// A ring's area: the outer rounded rect minus the rect inset by the border width,
/// whose radius the engine derives as `radius - width`.
fn ring_area(width: f32, height: f32, radius: f32, border: f32) -> f32 {
    rounded_area(width, height, radius)
        - rounded_area(
            width - 2.0 * border,
            height - 2.0 * border,
            (radius - border).max(0.0),
        )
}

/// One level of the ink moves `(255 − pixel) / 223` of coverage, so a shape of `n`
/// painted pixels can read off by `n / 223` px² before anything is wrong. Two
/// levels per pixel covers the one place the two painters differ by design — the
/// engine blends with the `f32` opacity, the reference with the 8-bit alpha it
/// rounds it to — and stays far below the error of an opacity applied twice.
fn level(area: f32) -> f32 {
    2.0 * area / 223.0
}

/// A 100x60 ring with 16px corners at half opacity, clipped to its left half: the
/// clip edge at `x = 60` is the ring's symmetry axis.
fn half_clipped_ring() -> DisplayList {
    one(
        ring_with_alpha(rect(10.0, 10.0, 100.0, 60.0), 16.0, 8.0, INK, 1.0, 0.5),
        Some(Clip {
            rect: rect(10.0, 10.0, 50.0, 60.0),
            corners: swiftforge_display::Corners::uniform(0.0),
        }),
    )
}

/// A hard shadow at half opacity, clipped to its left half: the silhouette is 52x52
/// at (28, 28), so `x = 54` is its symmetry axis.
fn half_clipped_shadow() -> DisplayList {
    one(
        translucent_shadow(rect(30.0, 30.0, 40.0, 40.0), 8.0, 4.0, 4.0, 6.0, INK, 0.5),
        Some(Clip {
            rect: rect(0.0, 0.0, 54.0, 100.0),
            corners: swiftforge_display::Corners::uniform(0.0),
        }),
    )
}

/// A square 100x60 ring at half opacity under a rounded clip on the ring's own box:
/// the clip's corner discs are centred on the ring's inner corners, so each outer
/// corner keeps exactly the quarter disc inside it, and the ring under the clip is
/// the clip's rounded rect minus its hollow. A clip treated as square — the shape is
/// wholly inside its box — would ink the ring whole, `55 px²` more.
fn rounded_clipped_ring() -> DisplayList {
    one(
        ring_with_alpha(rect(10.0, 10.0, 100.0, 60.0), 0.0, 8.0, INK, 1.0, 0.5),
        Some(Clip {
            rect: rect(10.0, 10.0, 100.0, 60.0),
            corners: swiftforge_display::Corners::uniform(8.0),
        }),
    )
}

/// A square 40x40 box's hard shadow grown by 6, at half opacity, under a rounded clip
/// on the silhouette's own box: the clip is strictly inside the silhouette, so the
/// shadow inks the clip's rounded area — corner bands included, which no square clip
/// ever touches.
fn rounded_clipped_shadow() -> DisplayList {
    one(
        translucent_shadow(rect(30.0, 30.0, 40.0, 40.0), 0.0, 4.0, 4.0, 6.0, INK, 0.5),
        Some(Clip {
            rect: rect(28.0, 28.0, 52.0, 52.0),
            corners: swiftforge_display::Corners::uniform(14.0),
        }),
    )
}

/// A 100x100 fill with 20px corners at half opacity, under a rounded clip on the same
/// box at radius 22: a wider radius cuts more, so the clip sits strictly inside the
/// fill and what is inked is the clip's rounded rect, halved. At 45 degrees the two
/// corner arcs run `0.82 px` apart — under a pixel — so the corner pixels are partly
/// inside the fill and partly inside the clip at once: the one scene where both
/// painters multiply two antialiased coverages instead of one.
fn corner_cut_rounded_fill() -> DisplayList {
    one(
        translucent(rect(10.0, 10.0, 100.0, 100.0), 20.0, INK, 0.5),
        Some(Clip {
            rect: rect(10.0, 10.0, 100.0, 100.0),
            corners: swiftforge_display::Corners::uniform(22.0),
        }),
    )
}

/// Two half-opacity fills of one ink, each under its own rounded clip, the inner clip
/// strictly inside the outer. One ink keeps the stack exact: two blends of 0.5 compose
/// to `1 − 0.5² = 0.75`, so the inner region is inked three quarters and the ring
/// between the two clips half. A painter that handed one clip to both ops would land
/// on `0.75 · inner`, `1800 px²` short.
fn double_clipped_fills() -> DisplayList {
    let paint = translucent(rect(10.0, 10.0, 100.0, 100.0), 0.0, INK, 0.5);
    layers(vec![
        (
            paint.clone(),
            Some(Clip {
                rect: rect(20.0, 20.0, 80.0, 80.0),
                corners: swiftforge_display::Corners::uniform(20.0),
            }),
        ),
        (
            paint,
            Some(Clip {
                rect: rect(10.0, 10.0, 100.0, 100.0),
                corners: swiftforge_display::Corners::uniform(20.0),
            }),
        ),
    ])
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

/// A ring at half opacity inks half of its ring, where an opacity the engine
/// forgets to pass through the border path reads the whole ring.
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
        let area = ring_area(box_rect.width, box_rect.height, radius, width);
        let expected = area * opacity;
        let list = one(ring_with_alpha(box_rect, radius, width, INK, 1.0, opacity), None);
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

/// The ring is the one op the display list gives two alphas: the colour's own, per
/// side, and the box's. The painter multiplies them, so `0.5` and `0.5` ink a
/// quarter — the same picture as a single `0.25` opacity, to the pixel, and twice
/// as far from either factor alone.
#[test]
fn a_ring_with_a_half_alpha_colour_and_half_opacity_inks_a_quarter() {
    let box_rect = rect(10.0, 10.0, 100.0, 60.0);
    let area = ring_area(100.0, 60.0, 16.0, 8.0);
    let expected = area * 0.25;
    let both = one(ring_with_alpha(box_rect, 16.0, 8.0, INK, 0.5, 0.5), None);
    for (name, picture) in [
        ("engine", ours(&both, 120, 120)),
        ("reference", reference(&both, 120, 120)),
    ] {
        let measured = coverage_sum(&picture, INK);
        assert!(
            (measured - expected).abs() < level(area),
            "{name} inks {measured} px², a quarter of {area} is {expected}"
        );
    }

    // The product, not one of its factors: 0.5 x 0.5 must be 0.25 exactly, and must
    // not pass for either 0.5 (one factor dropped) or 0.5 x 1.0.
    let quarter = one(ring_with_alpha(box_rect, 16.0, 8.0, INK, 1.0, 0.25), None);
    Diff::between(&ours(&both, 120, 120), &ours(&quarter, 120, 120), Budget::EXACT)
        .assert_within("0.5 x 0.5 against a 0.25 opacity");
    let half = one(ring_with_alpha(box_rect, 16.0, 8.0, INK, 0.5, 1.0), None);
    let diff = Diff::between(&ours(&both, 120, 120), &ours(&half, 120, 120), Budget::EXACT);
    assert!(
        !diff.passes(),
        "a ring at 0.5 must not pass for a quarter: {}",
        diff.describe()
    );
}

/// A hard shadow at partial opacity is the same silhouette, inked less: the spread
/// grows the area the same way, and a square box still has square corners.
///
/// The op carries one alpha, not two — the builder folds the colour's own into the
/// opacity (`opacity: box_opacity * shadow.color.3`), so `rgba(…, 0.5)` on an
/// `opacity: 0.5` box reaches the painter as `0.25`. That multiplication is pinned
/// in `swiftforge-display/tests/shadow_opacity.rs`; the corpus compares its result.
#[test]
fn a_partial_opacity_shadow_paints_its_share_of_the_silhouette() {
    let spread = 6.0;
    for (shape, radius, opacity) in [
        ("a 52px shadow with 14px corners at half opacity", 8.0, 0.5),
        ("a square 52px shadow at 0.35", 0.0, 0.35),
        ("a 52px shadow with 14px corners at a quarter", 8.0, 0.25),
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

/// A clip and an opacity compose: the reference builds a layer, paints it at half
/// alpha and composites it through the clip's mask, where the engine multiplies the
/// clip coverage into the shape's. Both must land on a quarter of the shape — half
/// by the clip, half by the opacity — and neither painter may lose either factor.
#[test]
fn a_translucent_ring_and_shadow_under_a_clip_ink_their_share() {
    for (shape, list, area) in [
        (
            "a ring at half opacity under a half clip",
            half_clipped_ring(),
            ring_area(100.0, 60.0, 16.0, 8.0),
        ),
        (
            "a shadow at half opacity under a half clip",
            half_clipped_shadow(),
            rounded_area(52.0, 52.0, 14.0),
        ),
    ] {
        let expected = area * 0.25;
        for (name, picture) in [
            ("engine", ours(&list, 140, 140)),
            ("reference", reference(&list, 140, 140)),
        ] {
            let measured = coverage_sum(&picture, INK);
            assert!(
                (measured - expected).abs() < level(area),
                "{shape}: {name} inks {measured} px², a quarter of {area} is {expected}"
            );
        }
    }
}

/// A rounded clip keeps its corner bands under an alpha: the ring loses the four
/// `r² − πr²/4` bites the clip takes and the shadow inks exactly the clip's rounded
/// area, each halved by the opacity. The reference composites these through a mask and
/// the engine folds the clip's coverage in per pixel; neither may lose a factor.
#[test]
fn a_translucent_ring_and_shadow_under_a_rounded_clip_ink_the_rounded_share() {
    // The clip's radius is the border width, so its corner discs sit on the ring's
    // inner corners: what it keeps is its own rounded rect minus the hollow.
    let border = 8.0;
    let ring = rounded_area(100.0, 60.0, border) - (100.0 - 2.0 * border) * (60.0 - 2.0 * border);
    let shadow = rounded_area(52.0, 52.0, 14.0);
    for (shape, list, area) in [
        (
            "a square ring at half opacity under an 8px rounded clip",
            rounded_clipped_ring(),
            ring,
        ),
        (
            "a square shadow at half opacity under a 14px rounded clip",
            rounded_clipped_shadow(),
            shadow,
        ),
    ] {
        let expected = area * 0.5;
        for (name, picture) in [
            ("engine", ours(&list, 140, 140)),
            ("reference", reference(&list, 140, 140)),
        ] {
            let measured = coverage_sum(&picture, INK);
            assert!(
                (measured - expected).abs() < level(area),
                "{shape}: {name} inks {measured} px², half of {area} is {expected}"
            );
        }
    }
}

/// Two ops stacked, one clip each: the inner region is inked twice, the ring between
/// the two clips once, and the whole area is exact because the ink is the same on both
/// sides. A clip reused for both ops moves the area by `1800 px²`, far outside a
/// one-level tolerance.
#[test]
fn two_clipped_fills_stack_one_layer_each() {
    let list = double_clipped_fills();
    let outer = rounded_area(100.0, 100.0, 20.0);
    let inner = rounded_area(80.0, 80.0, 20.0);
    let expected = 0.5 * outer + 0.25 * inner;
    for (name, picture) in [
        ("engine", ours(&list, 140, 140)),
        ("reference", reference(&list, 140, 140)),
    ] {
        let measured = coverage_sum(&picture, INK);
        assert!(
            (measured - expected).abs() < level(outer),
            "{name} inks {measured} px², half of {outer} plus a quarter of {inner} is {expected}"
        );
    }
}

/// The geometry: the clip's rounded rect, inked once at half opacity. A clip dropped
/// would read the whole fill (`5000 px²` against `4792`), and the fill's corner arc is
/// genuinely under the clip's edge — painting the clip region with a square fill comes
/// out lighter here only because the fill's edge coverage multiplies the clip's on the
/// same pixels. Identical pictures would mean the two arcs never met.
#[test]
fn a_translucent_rounded_fill_under_a_clip_that_cuts_its_corner_inks_the_clip_once() {
    let list = corner_cut_rounded_fill();
    let area = rounded_area(100.0, 100.0, 22.0);
    let expected = area * 0.5;
    for (name, picture) in [
        ("engine", ours(&list, 140, 140)),
        ("reference", reference(&list, 140, 140)),
    ] {
        let measured = coverage_sum(&picture, INK);
        assert!(
            (measured - expected).abs() < level(area),
            "{name} inks {measured} px², half of {area} is {expected}"
        );
    }

    let square = one(
        translucent(rect(10.0, 10.0, 100.0, 100.0), 0.0, INK, 0.5),
        Some(Clip {
            rect: rect(10.0, 10.0, 100.0, 100.0),
            corners: swiftforge_display::Corners::uniform(22.0),
        }),
    );
    let shared = Diff::between(&ours(&list, 140, 140), &ours(&square, 140, 140), Budget::EXACT);
    assert!(
        !shared.passes(),
        "the fill's corner arc must reach under the clip's edge: {}",
        shared.describe()
    );
    println!("both arcs on one pixel: {}", shared.describe());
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
    let ring = one(ring_with_alpha(rect(10.0, 10.0, 100.0, 60.0), 16.0, 8.0, INK, 1.0, 0.5), None);
    let shadow = one(
        translucent_shadow(rect(30.0, 30.0, 40.0, 40.0), 8.0, 4.0, 4.0, 6.0, INK, 0.5),
        None,
    );
    let quarter_ring = one(
        ring_with_alpha(rect(10.0, 10.0, 100.0, 60.0), 16.0, 8.0, INK, 0.5, 0.5),
        None,
    );
    let quarter_shadow = one(
        translucent_shadow(rect(30.0, 30.0, 40.0, 40.0), 8.0, 4.0, 4.0, 6.0, INK, 0.25),
        None,
    );
    let overlapped = stack(vec![
        fill(rect(20.0, 20.0, 40.0, 40.0), 0.0, INK),
        translucent(rect(40.0, 40.0, 40.0, 40.0), 0.0, CLAY, 0.5),
    ]);
    let clipped_ring = half_clipped_ring();
    let clipped_shadow = half_clipped_shadow();
    let rounded_clip_ring = rounded_clipped_ring();
    let rounded_clip_shadow = rounded_clipped_shadow();
    let corner_cut = corner_cut_rounded_fill();
    let double_clipped = double_clipped_fills();
    for (shape, list) in [
        ("a square at half opacity", &half),
        ("a rounded fill at 0.35", &soft_corner),
        ("a 8px ring with 16px corners at half opacity", &ring),
        ("a hard shadow at half opacity", &shadow),
        ("a ring at 0.5 colour alpha and 0.5 opacity", &quarter_ring),
        ("a shadow at a quarter", &quarter_shadow),
        ("a ring at half opacity under a half clip", &clipped_ring),
        ("a shadow at half opacity under a half clip", &clipped_shadow),
        (
            "a square ring at half opacity under an 8px rounded clip",
            &rounded_clip_ring,
        ),
        (
            "a square shadow at half opacity under a 14px rounded clip",
            &rounded_clip_shadow,
        ),
        (
            "a rounded fill at half opacity under a corner cutting clip",
            &corner_cut,
        ),
        ("two clipped fills stacked", &double_clipped),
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
