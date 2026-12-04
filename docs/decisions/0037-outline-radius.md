# 0037 — `border-radius` rounds the outline too

Status: accepted (2026-12-04).

## Context

0035/0036 paint an outline as a border ring on a square-cornered rect. A box with a
`border-radius` therefore gets a crisp rounded border with a square outline wrapped around it,
which is the one place where the ring visibly does not follow the box. CSS rounds the outline with
the box's radius (CSS 2.1 drew it as a rectangle; every browser now curves it, and `outline-offset`
grows the curve).

The renderer already has exactly the machinery: `Paint::BorderRect` takes a `border_radius`, draws
the ring as the outer rounded rect minus the rect inset by the band widths, antialiases both arcs
with the same 4×4 coverage measure, and masks dashes into that coverage. It derives the inner
radius itself, as `radius − max(band widths)`.

## Decision

**The ring's outer radius is `border_radius + outline_offset + outline_width`**, the same amount
the ring's rect is laid outwards by 0036. Since `draw_border` insets the radius by the band width,
the band's inner edge lands on `border_radius + outline_offset`:

- offset `0` → the ring is concentric with the border and starts at the border box's own curve;
- a positive offset → both arcs grow by it, so the gap is uniform along the curve, not just along
  the straight edges;
- a negative offset → the radius shrinks with the ring, and at `offset: -width` the ring sits on
  the border box with exactly the box's radius.

A **square box stays square**: with `border_radius: 0` the radius stays 0 whatever the offset, so
an offset never rounds a rectangular outline. The value is clamped at 0 for offsets more negative
than the radius, and the renderer still clamps it to half the rect's width and height.

Dashes need no new code: a dash is still cut along its side's axis, and the ring's rounded coverage
clips it, so a dash that reaches into a corner is bent by the arc and loses the part outside it.

## Consequences

- A `100 × 100` box at `(20, 20)` with `border-radius: 20px` and `outline: 10px solid` paints the
  `10px` band of a `120 × 120` rect at `(10, 10)` with `30px` corners:
  `(120² − (4−π)·30²) − (100² − (4−π)·20²) ≈ 3971` pixels, its corner at `(10, 10)` empty where a
  square ring would paint, and both arcs antialiased.
- Dashed, the first dash of the left side covers `y 10..40` — across the 30px corner arc — so
  `(10, 15)` paints on the square ring and stays white on the rounded one, while the rest of that
  dash at `(13, 35)` and the top side's first dash at `(35, 13)` paint, and the gap at `(10, 60)`
  remains a gap.
- Tests: `swiftforge-display/tests/outline.rs` (`the_ring_follows_the_box_border_radius`: the op
  carries `20 + 6 + 4 = 30` with a `6px` offset, `20` at `offset: -4px`, and `0` for a box with no
  radius) and `swiftforge-page/tests/outline.rs` (`a_rounded_outline_follows_the_border_radius`: the
  ring's mass within 2% of the analytic rounded annulus, both straight bands solid, the box's inside
  empty and the corner cropped; `rounded_outline_dashes_are_cut_by_the_corner_arcs`: the corner
  pixel a square ring paints is white, two dashes near the arcs still paint, a gap stays a gap, and
  the rounded ring is smaller than the square one).

## Limits

- **One radius for both arcs.** The renderer insets the radius by the widest band width, so the
  ring's corners are circular and concentric, as the border's are (0028) — not the ellipse a
  per-corner `border-radius` with two lengths would give, which is already refused for borders.
- **Dashes still run along the sides' axes**, phase measured from the rect's corner, so a dash near
  a large radius is a straight band cut by the arc rather than a stroke following the arc. At a
  radius of half the box the dash pattern can fall almost entirely outside the arc, and the ring
  nearly disappears; browsers distribute dashes along the actual path instead.
- The offset's radius growth applies to the ring's rect only: `border-radius` itself is still not
  interpreted per corner, and percentages are resolved against the containing block's width as
  everywhere else.
