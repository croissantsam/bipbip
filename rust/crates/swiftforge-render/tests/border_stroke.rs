//! The dash/dot pattern of a `dashed`/`dotted` border: a length along the side a
//! pixel belongs to, measured from the outer corner, so every corner starts a
//! dash.

use swiftforge_display::Rect;
use swiftforge_render::border_stroke_on;

/// A 120x120 border box at the origin with 10px borders on every side.
fn box_120() -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        width: 120.0,
        height: 120.0,
    }
}

fn widths(w: f32) -> (f32, f32, f32, f32) {
    (w, w, w, w)
}

#[test]
fn a_solid_border_paints_its_whole_ring() {
    let rect = box_120();
    for px in [0.5f32, 15.5, 29.5, 30.5, 59.5, 119.5] {
        assert!(
            border_stroke_on(&rect, widths(10.0), 0, px, 5.0),
            "a solid line has no gaps: {px}"
        );
    }
}

#[test]
fn a_dash_is_three_widths_long_and_the_gaps_take_up_the_slack() {
    let rect = box_120();
    let w = widths(10.0);
    // A 120px side fits two 30px dashes, so the gaps stretch to 60 and the last
    // dash ends on the corner: 0..30 on, 30..90 off, 90..120 on.
    let top = |px: f32| border_stroke_on(&rect, w, 1, px, 5.0);
    assert!(top(0.5), "the corner starts a dash");
    assert!(top(29.5), "the dash runs to 30");
    assert!(!top(30.5), "then the gap");
    assert!(!top(89.5), "which runs to 90");
    assert!(top(90.5), "and the last dash starts");
    assert!(top(119.5), "ending exactly on the far corner");

    // The left edge measures its own length from its own corner, in y.
    let left = |py: f32| border_stroke_on(&rect, w, 1, 5.0, py);
    assert!(left(0.5));
    assert!(!left(30.5));
    assert!(left(90.5));
    assert!(left(119.5));
}

#[test]
fn a_dot_is_one_width_with_a_gap_of_one() {
    let rect = box_120();
    let w = widths(10.0);
    // Six 10px dots fit a 120px side, so the gaps stretch to 12: a dot every
    // 22px, the last ending on the corner.
    let top = |px: f32| border_stroke_on(&rect, w, 2, px, 5.0);
    assert!(top(0.5), "the corner dot");
    assert!(top(9.5), "10 wide");
    assert!(!top(10.5), "then the stretched gap");
    assert!(!top(21.5));
    assert!(top(22.5), "and the next dot");
    assert!(top(31.5));
    assert!(top(110.5), "the last dot");
    assert!(top(119.5), "ends on the corner");
}

#[test]
fn a_one_pixel_border_alternates_every_pixel() {
    // A 1px dotted border is the classic alternating pixel line.
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let w = widths(1.0);
    let px = |x: f32| border_stroke_on(&rect, w, 2, x + 0.5, 0.5);
    assert!(px(0.0) && !px(1.0) && px(2.0) && !px(3.0));
    // A 1px dashed border is 3 on, 3 off.
    let px = |x: f32| border_stroke_on(&rect, w, 1, x + 0.5, 0.5);
    assert!(px(0.0) && px(1.0) && px(2.0));
    assert!(!px(3.0) && !px(4.0) && !px(5.0));
    assert!(px(6.0));
}

#[test]
fn every_side_uses_its_own_width_and_its_own_length() {
    // A 2px left border runs 6px dashes, a 10px top border 30px ones.
    let rect = box_120();
    let w = (10.0, 10.0, 10.0, 2.0);
    let left = |py: f32| border_stroke_on(&rect, w, 1, 0.5, py);
    assert!(left(0.5), "the left dash is 6 long, not 30");
    assert!(left(5.5));
    assert!(!left(6.5), "then a gap");
    assert!(left(119.5), "and the last one ends on the corner");
    // Along the top edge nothing changes.
    let top = |px: f32| border_stroke_on(&rect, w, 1, px, 0.5);
    assert!(top(29.5) && !top(30.5));
}

#[test]
fn the_nearest_side_owns_a_corner_pixel() {
    // In the 10px corner square, the pixel nearer the top edge follows the top
    // side's pattern and the one nearer the left edge follows the left side's.
    let rect = box_120();
    let w = widths(10.0);
    // (1.5, 9.5) is 9.5 from the top and 1.5 from the left: the left side, whose
    // own dash starts at the corner, paints it.
    assert!(border_stroke_on(&rect, w, 1, 1.5, 9.5));
    // (9.5, 1.5) is the mirror image and is painted by the top side.
    assert!(border_stroke_on(&rect, w, 1, 9.5, 1.5));
    // A zero-width side never paints, whatever the pattern says.
    let w = (10.0, 10.0, 10.0, 0.0);
    assert!(!border_stroke_on(&rect, w, 1, 0.5, 9.5));
}
