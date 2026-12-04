# 0028 — The rounded border ring is antialiased

Status: accepted (2026-12-03).

## Context

The background (0027) and the clip (0026) were antialiased, but the border ring was
still binary: `draw_border` asked whether a pixel centre was inside the outer rounded
rect and outside the inner one. A bordered avatar or a pill button with a 50px radius
therefore drew a stepped ring — the last visibly crunched edge in a rounded box.

## Decision

**The ring is a difference of coverages**, not a membership test:

```
ring(x, y) = clamp(rounded_coverage(outer, rad, x, y)
                 − rounded_coverage(inner, inner_rad, x, y), 0, 1)
```

Both `rounded_coverage`s are the 4x4-supersampled helper the background and the clip
already use, so the outer arc and the inner arc are each soft, and the coverage is
then multiplied by the clip's and composited once through `Canvas::blend`.

The straight parts of the ring stay crisp for free: away from the corner bands
`rounded_coverage` is exactly 0 or 1, so a 10px border on a straight edge still writes
solid pixels with a hard inner and outer line, and only the four arcs are blended —
which is what a rasterizer is supposed to do.

## Consequences

- Tests: `swiftforge-page/tests/rounded_border.rs` (3 — a 100px box with a 10px border
  and a 50px radius paints 3628 px, the 120px border box minus its 100px content box
  with both arcs accounted for, within 2%, with more than 60 blended pixels, solid
  ring at the middle of each edge and an empty middle; the mid row stays exactly 0 or 1
  while the diagonal crosses both arcs through partial coverage; and a square 10px
  border is still exactly 4400 solid pixels with no blends).
- The measurement is again exact: red over white lowers `g` by exactly the coverage.

## Limits

- **`border-color` alpha** is applied multiplicatively with the coverage, so a
  translucent border on a rounded corner is darker than gamma-correct compositing
  would make it.
- **Per-side widths**: the inner radius is `rad − max(widths)` with `rad` clamped to
  half the box, which is an approximation for rings whose sides differ a lot.
- **No `outline`** ring, and no dashed/dotted borders, so only the solid ring is
  softened.
- The shell's own border drawing, if any, is CoreGraphics' business; this decision
  covers the software canvas the page image is made of.
