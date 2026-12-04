//! The dash/dot pattern of a `dashed`/`dotted` border: a length along the ring's
//! path — arc length around a rounded corner, x or y along a straight edge — so a
//! dash wraps a corner instead of being cut by it. A ring whose four sides agree
//! runs one motif round the whole perimeter; a ring whose sides disagree measures
//! each side on its own, from the middle of the corner its share opens at.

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
            border_stroke_on(&rect, widths(10.0), 0.0, 0, px, 5.0),
            "a solid line has no gaps: {px}"
        );
    }
}

#[test]
fn a_dash_is_three_widths_long_and_the_ring_fits_whole_dashes() {
    let rect = box_120();
    let w = widths(10.0);
    // A uniform ring is one path of 2·(120 + 120) = 480px: seven 30px dashes fit
    // with only six gaps, so the gaps stretch to (480 − 210)/6 = 34.29 and the
    // motif starts at the top-left corner and comes back round to it.
    let top = |px: f32| border_stroke_on(&rect, w, 0.0, 1, px, 0.5);
    assert!(top(0.5), "the corner starts a dash");
    assert!(top(29.5), "30px long");
    assert!(!top(30.5), "then the gap");
    assert!(!top(64.0), "which runs 34.29px");
    assert!(top(64.5), "and the second dash starts");
    assert!(top(94.0), "30px later");
    assert!(!top(94.5), "then the third gap");
    // 480 is not a multiple of the 64.29 period, so the motif does not end where
    // it began: the top's far end is inside the gap that wraps the corner.
    assert!(!top(119.5), "the top ends in a gap");
    // The left side is walked from its bottom corner, so the ring's last dash
    // (450..480) is the one that reaches the top-left corner it began at.
    let left = |py: f32| border_stroke_on(&rect, w, 0.0, 1, 1.5, py);
    assert!(left(29.5), "the last dash of the ring, at the top of the left side");
    assert!(!left(30.5), "then the motif's first gap");
    assert!(!left(110.5), "which the ring's end wraps onto");
}

#[test]
fn a_dot_is_one_width_and_the_dots_share_the_ring() {
    let rect = box_120();
    let w = widths(10.0);
    // 24 dots of 10px fit the 480px ring, so the gaps are (480 − 240)/23 = 10.43.
    let top = |px: f32| border_stroke_on(&rect, w, 0.0, 2, px, 0.5);
    assert!(top(0.5), "the corner dot");
    assert!(top(9.5), "10 wide");
    assert!(!top(10.5), "then the stretched gap");
    assert!(!top(20.0), "10.43 long");
    assert!(top(21.5), "and the next dot");
    assert!(top(30.0), "10 wide");
    assert!(!top(31.5), "then the gap");
    assert!(top(110.5), "the eleventh dot");
    assert!(!top(119.5), "and the motif ends the top corner in a gap");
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
    let px = |x: f32| border_stroke_on(&rect, w, 0.0, 2, x + 0.5, 0.5);
    assert!(px(0.0) && !px(1.0) && px(2.0) && !px(3.0));
    // A 1px dashed border is 3 on, 3 off.
    let px = |x: f32| border_stroke_on(&rect, w, 0.0, 1, x + 0.5, 0.5);
    assert!(px(0.0) && px(1.0) && px(2.0));
    assert!(!px(3.0) && !px(4.0) && !px(5.0));
    assert!(px(6.0));
}

#[test]
fn every_side_uses_its_own_width_and_its_own_length() {
    // A 2px left border runs 6px dashes, a 10px top border 30px ones.
    let rect = box_120();
    let w = (10.0, 10.0, 10.0, 2.0);
    let left = |py: f32| border_stroke_on(&rect, w, 0.0, 1, 0.5, py);
    assert!(left(0.5), "the left dash is 6 long, not 30");
    assert!(left(5.5));
    assert!(!left(6.5), "then a gap");
    assert!(left(119.5), "and the last one ends on the corner");
    // Along the top edge nothing changes.
    let top = |px: f32| border_stroke_on(&rect, w, 0.0, 1, px, 0.5);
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
    assert!(border_stroke_on(&rect, w, 0.0, 1, 1.5, 9.5));
    // (9.5, 1.5) is the mirror image and is painted by the top side.
    assert!(border_stroke_on(&rect, w, 0.0, 1, 9.5, 1.5));
    // A side with no width is not part of the ring: the pixel it would have owned
    // now belongs to the nearest side that does paint, here the top one.
    let w = (10.0, 10.0, 10.0, 0.0);
    assert!(
        border_stroke_on(&rect, w, 0.0, 1, 0.5, 9.5),
        "the top side owns it now, and its dash starts at the corner"
    );
    // …and it follows the top side's pattern, which is measured in x: at y 30 the
    // left side's own pattern would be in its gap, but the top one still paints.
    assert!(border_stroke_on(&rect, w, 0.0, 1, 0.5, 30.5), "the top side's x pattern");
    assert!(
        !border_stroke_on(&rect, widths(10.0), 0.0, 1, 0.5, 30.5),
        "while with a left border the same pixel is in the left's gap"
    );
}

#[test]
fn a_ring_too_short_for_two_dashes_is_solid() {
    // Only one dash fits, so it takes the whole perimeter and the gap is 0: a 10px
    // dashed border on a 10x10 box is a 40px ring with a 30px dash in it.
    let rect = Rect { x: 0.0, y: 0.0, width: 10.0, height: 10.0 };
    for step in 0..10 {
        let x = step as f32 + 0.5;
        assert!(border_stroke_on(&rect, widths(10.0), 0.0, 1, x, 0.5), "x={x}");
    }
    // Twice as long, eight dots fit the 160px ring: 10 on, gaps of (160 − 80)/7.
    let rect = Rect { x: 0.0, y: 0.0, width: 40.0, height: 40.0 };
    assert!(border_stroke_on(&rect, widths(10.0), 0.0, 2, 5.5, 0.5), "the first dot");
    assert!(!border_stroke_on(&rect, widths(10.0), 0.0, 2, 15.5, 0.5), "the gap");
    assert!(border_stroke_on(&rect, widths(10.0), 0.0, 2, 25.5, 0.5), "the second dot");
}

#[test]
fn a_side_without_a_width_never_owns_a_pixel() {
    // `border-left: 2px dashed` only: the strip is 2px wide, and the rows nearest
    // the (zero-width) top edge used to be attributed to it and dropped, so the
    // paint started a few rows down. Every row of the strip belongs to the left.
    let rect = box_120();
    let w = (0.0, 0.0, 0.0, 2.0);
    assert!(
        border_stroke_on(&rect, w, 0.0, 1, 1.5, 0.5),
        "the very first row of the strip is painted"
    );
    assert!(border_stroke_on(&rect, w, 0.0, 1, 1.5, 2.5));
    assert!(border_stroke_on(&rect, w, 0.0, 1, 1.5, 5.5), "the 6px dash ends at 6");
    assert!(
        !border_stroke_on(&rect, w, 0.0, 1, 1.5, 6.5),
        "and the gap follows"
    );

    // The same for a bottom-only border, measured along the bottom side's x.
    let w = (0.0, 0.0, 10.0, 0.0);
    assert!(
        border_stroke_on(&rect, w, 0.0, 1, 0.5, 119.5),
        "the bottom strip's first column"
    );
    assert!(border_stroke_on(&rect, w, 0.0, 1, 29.5, 119.5), "its 30px dash");
    assert!(!border_stroke_on(&rect, w, 0.0, 1, 30.5, 119.5), "then the gap");

    // A right-only border keeps its pattern too, from its own corner.
    let w = (0.0, 4.0, 0.0, 0.0);
    assert!(border_stroke_on(&rect, w, 0.0, 1, 119.5, 0.5), "2 x 4px dash");
    assert!(!border_stroke_on(&rect, w, 0.0, 1, 119.5, 12.5));

    // No side paints, so nothing is painted.
    assert!(!border_stroke_on(&rect, widths(0.0), 0.0, 1, 1.5, 1.5));
}

/// The mask a square ring had before the pattern was measured along the path: a
/// length from the rect's corner — in x for the top and bottom, in y for the left
/// and right — with the same fitted dashes.
fn axis_phase(
    rect: &Rect,
    widths: (f32, f32, f32, f32),
    style: u8,
    px: f32,
    py: f32,
) -> bool {
    let w = [widths.0, widths.1, widths.2, widths.3];
    let mut best: Option<(f32, usize)> = None;
    for (distance, side) in [
        (py - rect.y, 0usize),
        (rect.y + rect.height - py, 2),
        (px - rect.x, 3),
        (rect.x + rect.width - px, 1),
    ] {
        if w[side] <= 0.0 {
            continue;
        }
        if best.map_or(true, |chosen| distance < chosen.0) {
            best = Some((distance, side));
        }
    }
    let Some((_, side)) = best else { return false };
    let width = w[side];
    let length = if side == 0 || side == 2 {
        rect.width
    } else {
        rect.height
    };
    let along = if side == 0 || side == 2 {
        px - rect.x
    } else {
        py - rect.y
    };
    if length <= 0.0 || along < 0.0 || along >= length {
        return false;
    }
    let dash = if style == 2 { width } else { width * 3.0 };
    let count = ((length + dash) / (dash * 2.0)).floor().max(1.0);
    let (dash, gap) = if count > 1.0 {
        (dash, (length - count * dash) / (count - 1.0))
    } else {
        (length, 0.0)
    };
    along.rem_euclid(dash + gap) < dash
}

#[test]
fn a_square_ring_keeps_the_phase_it_had_across_the_axis() {
    // A ring measures its pattern along the path now, and the bottom and left
    // sides start at the corner on their far end — so their phase is mirrored.
    // A fitted pattern is palindromic (equal dashes at both ends, equal gaps
    // between), so the mirrored mask is the same pixel for pixel: every pixel of
    // several rings at radius 0 must answer exactly as the axis model did.
    for (w, h) in [(100.0f32, 70.0f32), (120.0, 120.0), (43.0, 111.0)] {
        let rect = Rect {
            x: 7.0,
            y: 3.0,
            width: w,
            height: h,
        };
        // A uniform ring is one continuous motif now (see
        // `a_uniform_ring_runs_one_motif_around_the_perimeter`), so the per-side phase
        // is the one to pin here: the sides have to disagree to have one each.
        for widths in [(10.0, 4.0, 7.0, 2.0), (5.0, 0.0, 10.0, 3.0), (2.0, 2.0, 2.0, 3.0)] {
            for style in [1u8, 2] {
                for y in 0..h as usize {
                    for x in 0..w as usize {
                        let (px, py) = (rect.x + x as f32 + 0.5, rect.y + y as f32 + 0.5);
                        assert_eq!(
                            border_stroke_on(&rect, widths, 0.0, style, px, py),
                            axis_phase(&rect, widths, style, px, py),
                            "({px}, {py}) of {w}x{h}, widths {widths:?}, style {style}"
                        );
                    }
                }
            }
        }
    }
}

#[test]
fn a_rounded_ring_measures_its_dashes_along_the_arc() {
    // A 120x120 ring with 30px corners and a 5px dashed border. Each side owns
    // 120 - 60 + (π·30/2) = 107.12px of path, so the ring is 428.5px: fourteen
    // 15px dashes fit with gaps of 16.81, one motif round the ring.
    let rect = box_120();
    let w = widths(5.0);
    let r = 30.0;
    let top = |px: f32, py: f32| border_stroke_on(&rect, w, r, 1, px, py);

    // Inside the top-left corner square: 20.5px across x, but only 13.6px along
    // the arc (45° + 0.45 rad from the corner's centre), so it is inside the first
    // dash — where a square ring, which measures x, is already in its gap.
    assert!(top(20.5, 2.5), "the dash runs on around the corner");
    assert!(
        !border_stroke_on(&rect, w, 0.0, 1, 20.5, 2.5),
        "a square ring cuts it at 15px of x"
    );

    // Further round the same arc the first dash has ended, still in the corner.
    assert!(!top(24.5, 2.5), "at 17.6px of arc the dash is over");
    // And on the straight edge the next dash starts 7.1px past the arc's end —
    // 37.1px across x — because the phase came round the corner with it.
    assert!(!top(37.5, 2.5), "along 31.06: still the gap");
    assert!(top(38.5, 2.5), "along 32.06: the second dash");
    assert!(top(51.5, 2.5), "which runs to 46.81 of path, x 53.25");
    assert!(!top(53.5, 2.5), "and stops there");

    // The pattern is continuous across the arc: every point of the first dash
    // paints, from the corner's middle round to the top edge.
    for (px, py) in [(21.5f32, 21.5f32), (23.5, 19.5), (24.5, 18.5), (25.5, 17.5)] {
        assert!(
            border_stroke_on(&rect, (5.0, 5.0, 5.0, 5.0), r, 1, px, py),
            "({px}, {py}) is on the corner arc"
        );
    }
}

#[test]
fn a_ring_whose_sides_disagree_keeps_a_pattern_per_side() {
    // One side at 2px means four different widths, so the ring cannot be one
    // motif: each side starts its own pattern at the middle of the corner arc it
    // shares, and the two halves meet there instead of overlapping in phase.
    let rect = box_120();
    let w = (10.0, 10.0, 10.0, 2.0);
    let r = 30.0;
    // The top-left corner's middle is 45° from its centre, at (30, 30).
    let on_arc = |px: f32, py: f32| border_stroke_on(&rect, w, r, 1, px, py);
    // A pixel just above the diagonal belongs to the top side, one just below it
    // to the left side — and both are at 0 of their own path, so both paint.
    assert!(on_arc(24.5, 23.5), "the top side's first pixel of its path");
    assert!(on_arc(23.5, 24.5), "and the left side's");
    // Each side's path length is the same, so its gap falls at the same distance
    // from its own start.
    let along = |px: f32, py: f32| border_stroke_on(&rect, w, r, 1, px, py);
    assert!(along(20.5, 26.5), "the left side, a little along its arc");
    assert!(!along(20.5, 40.5), "then its gap, on its straight edge");
}

#[test]
fn a_side_keeps_its_phase_whatever_its_neighbours_do() {
    // A ring whose sides disagree measures each side on its own, so the top's
    // pattern cannot move when only the right and the bottom change: these two
    // rings differ in exactly those widths, and every pixel of the top band's
    // straight stretch must answer the same in both.
    let rect = box_120();
    let r = 30.0;
    let a = (10.0, 10.0, 10.0, 2.0);
    let b = (10.0, 4.0, 7.0, 2.0);
    let mut painted = 0;
    for y in 0..10 {
        for x in 30..90 {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let on = border_stroke_on(&rect, a, r, 1, px, py);
            assert_eq!(
                on,
                border_stroke_on(&rect, b, r, 1, px, py),
                "({px}, {py}) of the top, unchanged by the other sides' widths"
            );
            painted += on as usize;
        }
    }
    assert!(painted > 0, "and the band is not simply empty: {painted}");
}

#[test]
fn a_uniform_ring_runs_one_motif_around_the_perimeter() {
    // A 100x100 ring of 10px dashes, every side alike: the perimeter is 400px, so
    // seven 30px dashes fit with gaps of (400 − 210)/6 = 31.67, and the pattern
    // runs straight through the corners.
    let rect = Rect {
        x: 0.0,
        y: 0.0,
        width: 100.0,
        height: 100.0,
    };
    let w = widths(10.0);
    let on = |px: f32, py: f32| border_stroke_on(&rect, w, 0.0, 1, px, py);

    // The first dash is the old one: it starts at the top-left corner.
    assert!(on(0.5, 0.5), "the corner dash");
    assert!(on(29.5, 0.5), "30px long");
    assert!(!on(30.5, 0.5), "then the gap");
    // The top's far end falls inside the gap that wraps the top-right corner: a
    // per-side pattern would have started a dash at 70 of the side and painted it.
    assert!(!on(95.5, 0.5), "the top ends in the gap of the shared motif");

    // The third dash opens 23.33px down the right side of the ring — it starts at
    // 123.33 of path — the phase having carried across the top-right corner.
    assert!(!on(95.0, 0.5), "the corner itself is in the gap");
    assert!(on(95.0, 35.5), "the dash that the top's gap became (g = 135.5)");
    assert!(on(95.0, 90.5), "and the next one, g = 190.5");

    // That dash straddles the bottom-right corner: the same 30px runs 15px up the
    // right side and 15px along the bottom, either side of it, where a per-side
    // pattern would have handed over to a fresh dash.
    assert!(on(90.5, 95.0), "the same dash, on the bottom");
    assert!(!on(80.5, 95.0), "and it ends 20px later, still on the bottom");
}
