//! Step 1 — the instrument itself.
//!
//! Before a single shape is compared, the measure has to be proven: only the
//! pixels either painter touched count, the worst pixel is named with its
//! coordinates, and a one-pixel shift is rejected by a zero budget. A measure that
//! cannot fail is not a measure.

use swiftforge_oracle::{coverage_sum, fill, one, ours, rect, reference, Budget, Diff, INK};

/// Two painters, one square, no radius, whole pixels: nothing to disagree about.
/// If this is not exact, the plumbing is wrong — the origin, the paper, the alpha
/// — and no later figure means anything.
#[test]
fn a_square_agrees_with_the_reference_exactly() {
    let list = one(fill(rect(10.0, 10.0, 20.0, 20.0), 0.0, INK), None);
    let diff = Diff::between(&ours(&list, 40, 40), &reference(&list, 40, 40), Budget::EXACT);
    assert_eq!(diff.covered, 400, "a 20x20 square paints 400 pixels");
    assert_eq!(diff.total, 1600, "on a 40x40 canvas");
    diff.assert_within("a square");
}

/// The mask: 900 pixels of paper are not 900 samples of agreement. A shape covers
/// a tenth of the canvas here, and the diff must say so.
#[test]
fn the_diff_counts_only_the_pixels_either_painter_touched() {
    let list = one(fill(rect(10.0, 10.0, 10.0, 10.0), 0.0, INK), None);
    let diff = Diff::between(&ours(&list, 30, 30), &reference(&list, 30, 30), Budget::EXACT);
    assert_eq!(
        (diff.covered, diff.total),
        (100, 900),
        "one tenth of the canvas is painted; the rest is not a sample"
    );
    assert_eq!(diff.mean, 0.0, "and the painters agree there");
}

/// The teeth: shift the square by one pixel and the measure has to reject it —
/// two whole columns of ink — and name the pixel where it is worst.
#[test]
fn a_one_pixel_shift_is_rejected_and_named() {
    let mine = one(fill(rect(10.0, 10.0, 20.0, 20.0), 0.0, INK), None);
    let shifted = one(fill(rect(11.0, 10.0, 20.0, 20.0), 0.0, INK), None);
    let diff = Diff::between(&ours(&mine, 40, 40), &reference(&shifted, 40, 40), Budget::EXACT);
    assert!(
        !diff.passes(),
        "a shifted square must not pass: {}",
        diff.describe()
    );
    assert_eq!(
        diff.over, 40,
        "the two 20px columns the shift exposes, and nothing else"
    );
    assert_eq!(
        diff.covered, 420,
        "the union of the two squares: 20 columns by 21"
    );
    assert_eq!(
        diff.max, 223,
        "ink against paper: 255 - 32, the channel INK moves furthest"
    );
    let worst = diff.worst.expect("a shifted square has a worst pixel");
    assert_eq!(worst.error, 223);
    assert_ne!(worst.ours, worst.reference);
}

/// The mean is over painted pixels, not over the canvas: 40 of 420 pixels off by
/// 223 is 21.24, not 5.58. A diluted mean would flatter every shape.
#[test]
fn the_mean_is_measured_over_the_painted_pixels_only() {
    let mine = one(fill(rect(10.0, 10.0, 20.0, 20.0), 0.0, INK), None);
    let shifted = one(fill(rect(11.0, 10.0, 20.0, 20.0), 0.0, INK), None);
    let diff = Diff::between(&ours(&mine, 40, 40), &reference(&shifted, 40, 40), Budget::EXACT);
    let expected = 223.0 * 40.0 / 420.0;
    assert!(
        (diff.mean - expected).abs() < 0.01,
        "mean {} vs {expected}",
        diff.mean
    );
}

/// A budget is a share of the painted pixels: a shape that paints nothing is
/// trivially close, and must not divide by zero.
#[test]
fn a_budget_is_a_share_of_what_was_painted() {
    let list = one(fill(rect(10.0, 10.0, 20.0, 20.0), 0.0, INK), None);
    let diff = Diff::between(&ours(&list, 40, 40), &reference(&list, 40, 40), Budget::EXACT);
    assert!((Budget::new(12, 0.02).allowance(400) - 8.0).abs() < 1e-9);
    assert!(diff.passes());
    let empty = one(fill(rect(-50.0, -50.0, 10.0, 10.0), 0.0, INK), None);
    let diff = Diff::between(&ours(&empty, 40, 40), &reference(&empty, 40, 40), Budget::EXACT);
    assert_eq!(diff.covered, 0, "off-canvas paints nothing");
    assert_eq!(diff.mean, 0.0);
    assert!(diff.passes());
}

/// The limit the corpus respects, measured rather than assumed.
///
/// The engine measures a straight edge at the pixel centre, so a pixel is wholly in
/// or wholly out; the reference covers it exactly. A square at `x = 10.3` paints
/// twenty whole columns here and nineteen whole plus two fractional ones there: the
/// area is right either way, the *place* is off by up to 56 levels on the two
/// columns the fraction lands in. That is why every shape in the corpus sits on
/// whole pixels. This test fails the day the engine antialiases a straight edge,
/// and that is the day the corpus can widen.
#[test]
fn a_straight_edge_is_binary_so_fractional_rects_are_out_of_reach() {
    let list = one(fill(rect(10.3, 10.0, 20.0, 20.0), 0.0, INK), None);
    let diff = Diff::between(&ours(&list, 40, 40), &reference(&list, 40, 40), Budget::CORPUS);
    assert_eq!(diff.over, 40, "two columns of twenty pixels");
    assert_eq!(diff.max, 56, "three tenths of the ink, on the column it lands in");
    assert!(
        (coverage_sum(&ours(&list, 40, 40), INK) - 400.0).abs() < 0.01,
        "the engine paints twenty whole columns"
    );
    assert!(
        (coverage_sum(&reference(&list, 40, 40), INK) - 400.0).abs() < 0.5,
        "and the reference the same area, split across twenty-one"
    );
}
