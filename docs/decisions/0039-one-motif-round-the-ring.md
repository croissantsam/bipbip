# 0039 — One dash motif round a ring whose sides agree

Status: accepted (2026-12-04).

## Context

0038 measures the dashes along the ring's path, but it restarts the pattern at the middle of
every corner: each side owns `(straight − 2r) + πr/2` of path and fits its own dashes into that
share. 0034 forced this — four sides can carry four styles and four widths, and four patterns
need not agree across the corner they share.

The rule is wrong for the common case. `border: 1px dashed` and every `outline` (which has no
per-side style at all) make four sides that agree, and the ring is then one closed shape, not
four. Restarting at each corner cuts a dash in half at every corner and gives the same two dashes
to a 120px side and to a 100px one, whatever the box's proportions. A browser dashes the border's
path, so a uniform dashed box runs one motif round it.

0038 listed this as a limit.

## Decision

**A ring whose four widths are equal and whose four styles are equal (and whose width is > 0) is
one closed path, and the pattern is fitted to its whole perimeter.**

- `horizontal = (w − 2r) + πr/2` and `vertical = (h − 2r) + πr/2` are the four shares of 0038;
  `perimeter = 2 · (horizontal + vertical)`.
- The ring is walked clockwise from the top side's low-coordinate end. `start` is `0` on the top,
  `horizontal` on the right, `horizontal + vertical` on the bottom and `2 · horizontal + vertical`
  on the left. The top and the right are walked towards their high-coordinate corner
  (`walked = along`), the bottom and the left towards their low-coordinate one
  (`walked = share − along`): the four shares then face the same way round, and 0038's `along`
  measure — which is anchored where the pattern used to start — is untouched.
- `path = (start + walked) mod perimeter`, fitted the 0031 way but over the perimeter:
  `count = floor((perimeter + dash) / (2 · dash))`, `gap = (perimeter − count · dash) / (count − 1)`,
  and a pixel paints when `path mod (dash + gap) < dash`.
- `ring_stroke_on` is the dispatch: a uniform ring goes to `perimeter_stroke_on`, anything else to
  the per-side frame of 0038. `draw_border` calls it, so borders and outlines both take this path
  and no second copy of the fitting exists.

The dash length is still `3 · width` (`1 · width` for a dot), a ring shorter than two dashes is
still painted solid, and `r = 0` still reduces every branch to plain axis arithmetic.

## Consequences

- A `100 × 100` ring with no radius and a `10px` dashed border is `400px` of path, so seven `30px`
  dashes fit with gaps of `31.67` and period `61.67`. The first dash still opens on the top-left
  corner, `29.5` still paints and `30.5` is already a gap, but the top's far end now falls in the
  gap that wraps the top-right corner (`(95.5, 5)` is white, where a per-side pattern started a
  fresh dash at 70 of its side and painted it). The third dash opens `23.33px` down the right side
  (`123.33` of path), so `(95, 35.5)` paints, and the fourth straddles the bottom-right corner:
  `15px` up the right side and `15px` along the bottom of one dash, so `(90.5, 95)` paints on the
  bottom and `(80.5, 95)` ends it. Pixel for pixel, a uniform square ring's phase therefore differs
  from the pre-0038 one — that is the point — and 0038's axis-model comparison keeps only the rings
  whose sides disagree.
- The outline of 0035–0037 (`100 × 100` box, `border-radius: 20px`, `outline: 10px dashed`) is
  `4 · (120 − 60 + π·30/2) = 428.5px`, so seven `30px` dashes fit with gaps of `36.42`. The second
  dash starts at `x = 82.86` on the top edge, so `(85, 10)` paints where the per-side pattern was in
  a gap and `(80, 10)` is white; the dash that begins at `199.25` of path covers `(117, 117)` on the
  bottom-right arc; and it carries on along the bottom to `(50, 125)`, which the per-side pattern
  left white. The motif still opens on the first corner, `(22, 22)`.
- A `10px` dashed border on a `10 × 10` box is a `40px` ring, shorter than two `30px` dashes, so it
  is painted solid.
- Uniform dashes and dots on a `120 × 120` rendered ring (`swiftforge-page/tests/dashed_border.rs`):
  eight dashes paint `2299` pixels, with the first at `x 100..129`, the gap `130..163` and the
  second dash `164..193`, the top ending in a gap; twenty-four dots paint `2222`.
- **The two paths differ in one thing: the length and the offset they are fitted over.**
  `ring_stroke_on` guards the style once, tests whether the four widths and the four styles
  agree, and hands the answer to `perimeter_stroke_on` (the path position and the perimeter)
  or to `side_stroke_on` (the side's offset and its share). Both fit with `dash_covers` and
  both size the dash with `dash_length`, so there is one copy of each rule; the unused
  `border_side_stroke_on` wrapper went with them.
- **A ring whose sides disagree is pixel for pixel the 0038 mask.** Every pixel of seven such
  rings — three sizes, three width sets, radius 0 and rounded, dashes and dots — hashed
  identically before and after this change, and `a_side_keeps_its_phase_whatever_its_neighbours_do`
  keeps the reason: a side's phase comes from its own width and its own share, so a neighbour's
  width cannot move it.
- Tests: `swiftforge-render/tests/border_stroke.rs` (`a_uniform_ring_runs_one_motif_around_the_perimeter`:
  the perimeter fit, the corner in a gap, the phase carried onto the right side, one dash straddling
  the bottom-right corner, and the top's far end white where the per-side model painted it;
  `a_ring_whose_sides_disagree_keeps_a_pattern_per_side` and
  `a_side_keeps_its_phase_whatever_its_neighbours_do` for what a disagreeing ring keeps;
  `a_ring_too_short_for_two_dashes_is_solid`)
  and `swiftforge-page/tests/outline.rs`
  (`a_uniform_dashed_outline_runs_one_motif_around_the_ring`: `(85, 10)` red and `(80, 10)` white on
  the top, `(117, 117)` red on the bottom-right arc, `(50, 125)` red on the bottom, the first corner
  still painted).

## Limits

- **A ring whose sides disagree still restarts at each corner** (0038): four different styles or
  widths are four patterns, and no single motif can carry them. Two sides of equal style but
  different width are in that case too, since the dash length differs with the width.
- **The pattern is fitted to the whole ring, not to the visible stretch.** A box whose ring is
  mostly hidden still spends its dashes on the hidden part, as a browser dashing the path would.
- **The path is the outer boundary** (0038): a thick band's inner pixels are placed by their angle
  from the outer arc, a fraction of a dash away from a browser's mid-band phase.
- A dash still cannot leave the band, and `dotted` dots are still one-width stubs, not circles
  (0031).
