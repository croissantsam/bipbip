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

Dashes need no new code here: the ring's rounded coverage clips them, 0038 measures them along the
path (corners included) and 0039 runs one motif round the whole ring, since an outline's four sides
always agree.

## Consequences

- A `100 × 100` box at `(20, 20)` with `border-radius: 20px` and `outline: 10px solid` paints the
  `10px` band of a `120 × 120` rect at `(10, 10)` with `30px` corners:
  `(120² − (4−π)·30²) − (100² − (4−π)·20²) ≈ 3971` pixels, its corner at `(10, 10)` empty where a
  square ring would paint, and both arcs antialiased.
- Dashed (0038–0039): the motif opens on the top-left corner's arc, so `(22, 22)` paints, and its
  first dash comes round the arc and ends at `x = 47` — `6.4px` past the `30px` a square ring
  measures in x — so `(45, 10)` paints here and is white on the square ring. The ring's last dash is
  the top of the left side, `(10, 45)`, where the square ring is already in a gap, and `(10, 70)`
  is a gap on both.
- Tests: `swiftforge-display/tests/outline.rs` (`the_ring_follows_the_box_border_radius`: the op
  carries `20 + 6 + 4 = 30` with a `6px` offset, `20` at `offset: -4px`, and `0` for a box with no
  radius) and `swiftforge-page/tests/outline.rs` (`a_rounded_outline_follows_the_border_radius`: the
  ring's mass within 2% of the analytic rounded annulus, both straight bands solid, the box's inside
  empty and the corner cropped; `rounded_outline_dashes_run_along_the_corner_arcs`: the corner arc
  painted, `(45, 10)` painted against a square ring's white, `(47, 10)` ending the dash, `(10, 45)`
  the ring's last dash, `(10, 70)` a gap, the box's inside empty;
  `a_uniform_dashed_outline_runs_one_motif_around_the_ring`: the motif carried onto the top edge and
  onto the bottom-right arc).

## Limits

- **One radius for both arcs.** The renderer insets the radius by the widest band width, so the
  ring's corners are circular and concentric, as the border's are (0028) — not the ellipse a
  per-corner `border-radius` with two lengths would give, which is already refused for borders.
- **Dashes ran along the sides' axes** at first, phase measured from the rect's corner, so a dash
  near a large radius was a straight band cut by the arc. 0038 measures them along the ring's path
  instead, and 0039 joins the four sides into one motif round the ring.
- The offset's radius growth applies to the ring's rect only: `border-radius` itself is still not
  interpreted per corner, and percentages are resolved against the containing block's width as
  everywhere else.
