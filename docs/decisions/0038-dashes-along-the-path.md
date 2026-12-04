# 0038 — Dashes measured along the ring's path, corners included

Status: accepted (2026-12-04).

## Context

0037 rounds the ring, but the dash pattern was still a length across an axis: `x` for the top and
bottom sides, `y` for the left and right ones, measured from the rect's corner. On a rounded ring
that is wrong in two ways: a dash that reaches a corner is clipped by the arc, so it is a straight
band cut off by a curve, and its phase no longer matches the length of the shape it is drawn on —
the side is longer than the axis span it is measured by, by `πr/2 − 2r`.

0037 listed this as a limit: browsers distribute dashes along the border's path.

## Decision

**The pattern is a length along the ring's outline path.** A side owns its straight stretch plus
half of each corner arc that ends it, because the nearest-edge rule splits a corner exactly at its
45° middle, so the two halves meet where the sides swap and the lengths add up to the perimeter:

- `side_path_length = (straight − 2r) + πr/2` — for a `120` ring with `30` corners that is `107.12`,
  not `120`;
- `side_path_offset` is the arc length from the start of that share (the middle of the corner arc
  that opens the side) to the path point nearest the pixel. A pixel inside a corner square is placed
  by its angle from the corner's centre, `r·(α − π/4)`; a pixel on a straight stretch by `πr/4 + (x
  or y from the arc's end)`;
- one frame serves all four sides: `u` = the side's distance from its **low-coordinate corner**
  (`x` for the top and bottom, `y` for the left and right — the measure the pattern already used),
  `v` = the distance into the band, `span` = the side's length. The share opens at `u < r` and closes
  at `u > span − r`, and each arm is the same two lines of trigonometry. Sides are traversed from
  their low-coordinate corner, which for two of them is the counter-clockwise end of a clockwise
  ring; a fitted pattern is palindromic (equal dashes at both ends, equal gaps between), so the
  direction only decides which side of a dash's end point a boundary pixel falls on;
- phase 0 is that corner middle, so **a dash starts at the corner and runs around it**, and the dash
  count and gap share the longer path length, exactly as before they shared the side's length.

0039 joins the four shares into one motif when the four sides have the same width and style, which
is the common case and always the outline's; this per-side frame is what a ring whose sides
disagree keeps.

The dash length is unchanged (`3 · width`, or one width for a dot), the mask is still intersected
with the ring's rounded coverage, and `r = 0` reduces every branch to the old "distance from the
corner across the axis": the square-ring behaviour, and the tests that pin it, do not move.

`border_stroke_on`/`border_side_stroke_on` take the ring's outer radius, so the phase is projected
from the outer boundary; `draw_border` passes the radius it already clamps for the coverage.

## Consequences

- A `120 × 120` ring with `30px` corners and a `5px` dashed border: each side owns `107.12px` of
  the `428.5px` ring. The pixel at `(20.5, 2.5)` — `20.5px` across `x`, but only `13.6px` along the
  arc — is inside the first dash, where a square ring (which measures `x`) is already in its gap,
  and further round the arc `(24.5, 2.5)` is past it at `17.6px`. Fitted over the whole ring (0039)
  the fourteen `15px` dashes leave gaps of `16.81`, so on the straight edge the second dash begins
  `8.25px` past the arc's end and runs from `x = 38.25` to `x = 53.25`: `(37.5, 2.5)` is still its
  gap and `(53.5, 2.5)` is past its end.
- The outline of 0035–0037 (`100 × 100` box, `border-radius: 20px`, `outline: 10px dashed`): the ring
  is `428.5px` and 0039 fits seven `30px` dashes round it with gaps of `36.42`. A dash paints the
  corner arc at `(22, 22)`, comes round it and ends at `x = 46.44` on the top edge — `6.4px` past the
  `30px` a square ring measures — so `(45, 10)` is painted against a square ring's white and
  `(47, 10)` is white. The ring's last dash (`398.5..428.5` of path) is the top of the left side, so
  `(10, 45)` is painted where the square ring's phase is already in its gap, and `(10, 70)` is in
  the gap that precedes it.
- **A square ring whose sides disagree answers exactly as before.** At `r = 0` the corner terms
  vanish and `u` is the old axis measure, so the mask is pixel for pixel the pre-0038 one for a ring
  with four different widths — pinned by `a_square_ring_keeps_the_phase_it_had_across_the_axis`,
  which compares every pixel of several rings (dashes and dots, uniform widths excluded since 0039
  gives those one motif) against a copy of the axis model. The first version
  traversed every side clockwise from its own start corner; that mirrored the bottom's and the
  left's phase, and the test caught the one-pixel difference it makes at the ends of a dash
  (`(39.5, 40.5)` of a `100 × 70` dotted ring), which is why the frame is anchored where it is.
- Tests: `swiftforge-render/tests/border_stroke.rs` (`a_rounded_ring_measures_its_dashes_along_the_arc`:
  the corner pixel painted on the arc and not at radius 0, the arc's own end at `17.6px`, the shifted
  start and end of the next dash on the straight edge, and four points of the first dash painting
  along the arc; `a_ring_whose_sides_disagree_keeps_a_pattern_per_side`: the pixels either side of
  the 45° diagonal both start at 0 of their own path) and
  `swiftforge-page/tests/outline.rs` (`rounded_outline_dashes_run_along_the_corner_arcs`: the corner
  arc painted, `(45, 10)` painted on the rounded ring and white on the square one, `(47, 10)` ending
  the dash, `(10, 45)` the left side's last dash against the square ring's white, `(10, 70)` still a
  gap, the box's inside empty).

## Limits

- **A ring whose sides disagree restarts the phase at each corner middle.** Sides can carry
  different styles and widths (`border-top: dashed`, `border-left: dotted`, 0034), so one continuous
  run around the whole ring would have to reconcile four patterns. Each side instead starts with a
  dash at the middle of the corner it shares with its neighbour, which is why the two halves of a
  corner meet without a gap; two sides with different styles need not line up across that point.
  When all four agree, 0039 runs one motif round the whole ring instead.
- **The path is the outer boundary.** A pixel deep in a thick band is placed by its angle from the
  outer arc, so a very thick dashed ring's inner pixels are slightly ahead or behind the phase a
  browser (which dashes the mid-band path) would give them. The difference is a fraction of a dash
  on a 40px band.
- **A dash still cannot leave the band**: the rounded coverage clips it, and `dotted` dots are not
  circles but one-width stubs, as before (0031).
- Dash length stays the side's own `3 · width`, so a corner shared by a 2px and a 10px side has a 6px
  dash meeting a 30px one — the same mismatch the per-side model already had in 0031–0034.
